//! Minimal event-driven `winit` + `glutin` + `egui-winit` + `egui_glow` runner
//! that replaces `eframe`'s native loop for ultra-low GPU and CPU usage.
//!
//! Why this exists instead of `eframe::run_native`:
//! 1. **Pre-tessellation frame deduplication**: hashes all `egui::epaint::ClippedShape`
//!    primitives before tessellation so visually unchanged frames (e.g. moving the
//!    cursor inside the same track row or over empty background) skip CPU tessellation,
//!    `glClear`, OpenGL draw calls, `swap_buffers`, and `DwmFlush` completely (0% GPU).
//! 2. **Raw mouse-motion suppression**: ignores `DeviceEvent::MouseMotion` (1000-8000 Hz
//!    gaming mouse input) so high-polling mice never flood the event loop.
//! 3. **Interactive frame pacing**: caps immediate repaints to 60 FPS (`16 ms`) even on
//!    240/254 Hz displays, preventing 4x redundant GPU burn while hovering or scrolling.
//! 4. **True `LogicOnly` while occluded or minimized**: on Windows, polls top-down
//!    Z-order occlusion (`spotifast::window::is_window_occluded`) and skips `ui()` plus
//!    all OpenGL work completely while covered (0.00% GPU even during playback).
//! 5. **Minimal OpenGL surface**: 0x MSAA, 0-bit depth, 0-bit stencil, no dithering.

use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::epaint::{ClippedShape, Shape};
use egui::{ViewportBuilder, ViewportId, ViewportInfo};
use egui_glow::glow::{self, HasContext as _};
use glutin::config::{ConfigTemplateBuilder, GlConfig as _};
use glutin::context::{
    ContextApi, ContextAttributesBuilder, NotCurrentGlContext as _, PossiblyCurrentContext, Version,
};
use glutin::display::{GetGlDisplay as _, GlDisplay as _};
use glutin::surface::{
    GlSurface as _, Surface, SurfaceAttributesBuilder, SwapInterval, WindowSurface,
};
use glutin_winit::DisplayBuilder;
use raw_window_handle::HasWindowHandle as _;
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::platform::run_on_demand::EventLoopExtRunOnDemand as _;
use winit::window::{Window, WindowId};

/// Minimum interval between active interactive frames (60 FPS cap even on 240/254 Hz monitors).
const MIN_FRAME_INTERVAL: Duration = Duration::from_millis(16);

/// Minimum interval between passive mouse-hover moves when no button is held (30 FPS cap).
const HOVER_FRAME_INTERVAL: Duration = Duration::from_millis(33);

/// Minimum interval between ticks when the window is minimized or invisible on Windows
/// (Windows stops sending `RedrawRequested` to minimized windows).
const HIDDEN_TICK_FLOOR: Duration = Duration::from_millis(100);

/// How often to re-check Windows Z-order occlusion while unfocused.
#[cfg(windows)]
const OCCLUSION_RECHECK: Duration = Duration::from_millis(250);

/// Minimal app interface driven by [`LowGpuRunner`].
pub(crate) trait LowGpuApp {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, _raw_input: &mut egui::RawInput) {}

    fn logic(&mut self, ctx: &egui::Context, window: &Window);

    fn ui(&mut self, ui: &mut egui::Ui, window: &Window);

    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        visuals.window_fill().to_normalized_gamma_f32()
    }

    fn is_animating(&self) -> bool {
        false
    }

    fn on_exit(&mut self, _gl: Option<&glow::Context>) {}
}

#[derive(Debug)]
enum UserEvent {
    RequestRepaint {
        when: Instant,
        cumulative_pass_nr: u64,
    },
}

/// Runs one native window on the thread-local reusable `winit` event loop,
/// returning once the window closes so `fastframe_shell::Shell` can hide to tray
/// or reopen a different window (main vs Winamp mini player).
pub(crate) fn run<'a, F>(options: eframe::NativeOptions, creator: F) -> eframe::Result<()>
where
    F: FnOnce(&egui::Context, &Window, &Arc<glow::Context>) -> Box<dyn LowGpuApp + 'a>,
{
    thread_local! {
        static EVENT_LOOP: RefCell<Option<EventLoop<UserEvent>>> = const { RefCell::new(None) };
    }

    EVENT_LOOP.with(|slot| {
        let mut guard = slot.borrow_mut();
        let event_loop = match &mut *guard {
            Some(existing) => existing,
            None => {
                let created = EventLoop::<UserEvent>::with_user_event()
                    .build()
                    .map_err(|err| eframe::Error::AppCreation(Box::new(err)))?;
                guard.insert(created)
            }
        };

        let proxy = event_loop.create_proxy();
        let mut runner = LowGpuRunner::new(options.viewport, proxy, creator);
        event_loop
            .run_app_on_demand(&mut runner)
            .map_err(|err| eframe::Error::AppCreation(Box::new(err)))?;
        runner.return_result
    })
}

struct GlState<'a> {
    window: Arc<Window>,
    gl_context: PossiblyCurrentContext,
    gl_surface: Surface<WindowSurface>,
    gl: Arc<glow::Context>,
    painter: egui_glow::Painter,
    batched: Option<BatchedDraw>,
    egui_winit: egui_winit::State,
    viewport_info: ViewportInfo,
    actions_requested: Vec<egui_winit::ActionRequested>,
    pending_deltas: egui::TexturesDelta,
    pending_raw_input: egui::RawInput,
    app: Box<dyn LowGpuApp + 'a>,
}

struct LowGpuRunner<'a, F> {
    egui_ctx: egui::Context,
    viewport_builder: Option<ViewportBuilder>,
    creator: Option<F>,
    state: Option<GlState<'a>>,
    beginning: Instant,
    last_frame_time: Instant,
    next_repaint_at: Option<Instant>,
    last_presented_hash: Option<u64>,
    force_present: bool,
    is_minimized: bool,
    os_occluded: bool,
    #[cfg(windows)]
    win_occluded: bool,
    #[cfg(windows)]
    occlusion_checked: Option<(Option<bool>, Instant)>,
    should_close: bool,
    suppress_bounce_pass: Option<u64>,
    return_result: eframe::Result<()>,
}

impl<'a, F> LowGpuRunner<'a, F>
where
    F: FnOnce(&egui::Context, &Window, &Arc<glow::Context>) -> Box<dyn LowGpuApp + 'a>,
{
    fn new(
        viewport_builder: ViewportBuilder,
        proxy: EventLoopProxy<UserEvent>,
        creator: F,
    ) -> Self {
        let egui_ctx = egui::Context::default();
        egui_ctx.set_embed_viewports(false);
        egui_ctx.options_mut(|o| {
            o.max_passes = 2.try_into().expect("2 is non-zero");
        });

        egui_ctx.set_request_repaint_callback(move |info| {
            let when = Instant::now() + info.delay;
            let _ = proxy.send_event(UserEvent::RequestRepaint {
                when,
                cumulative_pass_nr: info.current_cumulative_pass_nr,
            });
        });

        let now = Instant::now();
        Self {
            egui_ctx,
            viewport_builder: Some(viewport_builder),
            creator: Some(creator),
            state: None,
            beginning: now,
            last_frame_time: now - MIN_FRAME_INTERVAL,
            next_repaint_at: None,
            last_presented_hash: None,
            force_present: true,
            is_minimized: false,
            os_occluded: false,
            #[cfg(windows)]
            win_occluded: false,
            #[cfg(windows)]
            occlusion_checked: None,
            should_close: false,
            suppress_bounce_pass: None,
            return_result: Ok(()),
        }
    }

    fn schedule_repaint_at(&mut self, when: Instant, min_interval: Option<Duration>) {
        let target = match min_interval {
            Some(interval) => when.max(self.last_frame_time + interval),
            None => when,
        };
        self.next_repaint_at = Some(match self.next_repaint_at {
            Some(existing) => existing.min(target),
            None => target,
        });
    }

    fn update_control_flow(&self, event_loop: &ActiveEventLoop) {
        match self.next_repaint_at {
            None => event_loop.set_control_flow(ControlFlow::Wait),
            Some(at) => event_loop.set_control_flow(ControlFlow::WaitUntil(at)),
        }
    }

    fn is_hidden_window(&self) -> bool {
        self.is_minimized
            || self
                .state
                .as_ref()
                .is_some_and(|st| st.window.is_visible() == Some(false))
    }

    fn is_occluded(&self) -> bool {
        #[cfg(windows)]
        {
            self.os_occluded || self.win_occluded
        }
        #[cfg(not(windows))]
        {
            self.os_occluded
        }
    }

    #[cfg(windows)]
    fn refresh_windows_occlusion(&mut self, window: &Window) {
        let focused = Some(window.has_focus());
        if focused == Some(true) {
            self.win_occluded = false;
            self.occlusion_checked = Some((focused, Instant::now()));
            return;
        }
        if let Some((last_focused, checked_at)) = self.occlusion_checked
            && last_focused == focused
            && checked_at.elapsed() < OCCLUSION_RECHECK
        {
            return;
        }
        self.occlusion_checked = Some((focused, Instant::now()));
        self.win_occluded = window
            .window_handle()
            .ok()
            .is_some_and(|handle| spotifast::window::is_window_occluded(handle.as_raw()));
    }

    fn teardown(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(mut st) = self.state.take() {
            self.egui_ctx.on_exit();
            st.app.on_exit(Some(&st.gl));
            if let Some(batched) = st.batched.take() {
                batched.destroy(&st.gl);
            }
            st.painter.destroy();
        }
        event_loop.exit();
    }

    fn pump_due_redraws(&mut self, event_loop: &ActiveEventLoop) {
        let Some(due) = self.next_repaint_at else {
            self.update_control_flow(event_loop);
            return;
        };
        if Instant::now() < due {
            self.update_control_flow(event_loop);
            return;
        }
        self.next_repaint_at = None;
        if self.is_hidden_window() {
            self.render_frame(event_loop);
            if self.should_close {
                self.teardown(event_loop);
                return;
            }
            if let Some(next) = self.next_repaint_at {
                let floor = Instant::now() + HIDDEN_TICK_FLOOR;
                self.next_repaint_at = Some(next.max(floor));
            }
        } else if let Some(st) = &self.state {
            st.window.request_redraw();
        }
        self.update_control_flow(event_loop);
    }

    fn render_frame(&mut self, event_loop: &ActiveEventLoop) {
        if self.state.is_none() {
            return;
        }

        #[cfg(windows)]
        {
            let window = Arc::clone(&self.state.as_ref().expect("checked").window);
            self.refresh_windows_occlusion(&window);
        }

        let occluded = self.is_occluded();
        let minimized = self.is_minimized;

        let st = self.state.as_mut().expect("checked");
        self.last_frame_time = Instant::now();

        egui_winit::update_viewport_info(&mut st.viewport_info, &self.egui_ctx, &st.window, false);
        st.viewport_info.occluded = Some(occluded);

        let wants_paint = st
            .actions_requested
            .iter()
            .any(egui_winit::ActionRequested::wants_paint);
        let size = st.window.inner_size();
        let window_visible = !minimized
            && !occluded
            && size.width > 0
            && size.height > 0
            && st.window.is_visible() != Some(false);
        let is_visible = window_visible || (wants_paint && size.width > 0 && size.height > 0);

        let new_input = st.egui_winit.take_egui_input(&st.window);
        let mut raw_input = std::mem::take(&mut st.pending_raw_input);
        raw_input.append(new_input);
        raw_input.time = Some(self.beginning.elapsed().as_secs_f64());
        raw_input
            .viewports
            .insert(ViewportId::ROOT, st.viewport_info.clone());
        st.app.raw_input_hook(&self.egui_ctx, &mut raw_input);

        let close_requested = raw_input.viewport().close_requested();

        if !is_visible {
            // Window is minimized, invisible, or occluded behind other windows:
            // run ONLY logic (0% GPU, zero tessellation, zero OpenGL work).
            self.force_present = true;
            self.last_presented_hash = None;

            let window = Arc::clone(&st.window);
            let logic_output = self.egui_ctx.run_logic(&raw_input, |ctx| {
                st.app.logic(ctx, &window);
            });

            let mut saved_input = raw_input;
            saved_input.viewports.clear();
            st.pending_raw_input = saved_input;
            st.viewport_info.events.clear();

            st.egui_winit.handle_platform_output_with_event_loop(
                &window,
                event_loop,
                logic_output.platform_output,
            );

            let mut canceled = false;
            if let Some(commands) = logic_output.viewport_commands.get(&ViewportId::ROOT) {
                canceled = commands.contains(&egui::ViewportCommand::CancelClose);
                egui_winit::process_viewport_commands(
                    &self.egui_ctx,
                    &mut st.viewport_info,
                    commands.clone(),
                    &window,
                    &mut st.actions_requested,
                );
            }

            if close_requested && !canceled {
                self.should_close = true;
            } else if st
                .viewport_info
                .events
                .contains(&egui::ViewportEvent::Close)
            {
                // App emitted `ViewportCommand::Close`; schedule one immediate pass
                // so `note_close_request` runs and closes cleanly.
                self.schedule_repaint_at(Instant::now(), None);
            }
            return;
        }

        let is_passive_hover_only = !st.egui_winit.is_any_pointer_button_down()
            && !raw_input.events.is_empty()
            && raw_input
                .events
                .iter()
                .all(|e| matches!(e, egui::Event::PointerMoved(_) | egui::Event::PointerGone));

        // Visible window pass: run logic + UI.
        self.egui_ctx.options_mut(|opt| opt.begin_pass(&raw_input));
        let clear_color = st.app.clear_color(&self.egui_ctx.global_style().visuals);
        let window = Arc::clone(&st.window);

        let full_output = self.egui_ctx.run_ui(raw_input, |ui| {
            st.app.logic(ui.ctx(), &window);
            st.app.ui(ui, &window);
        });

        st.viewport_info.events.clear();

        let egui::FullOutput {
            platform_output,
            textures_delta,
            shapes,
            pixels_per_point,
            viewport_output,
        } = full_output;

        st.pending_deltas.append(textures_delta);

        // Always apply platform output (cursor icon, clipboard, open_url, IME)
        // even when we skip GPU painting on visually identical frames.
        st.egui_winit
            .handle_platform_output_with_event_loop(&window, event_loop, platform_output);

        let mut canceled = false;
        let mut requested_delay: Option<Duration> = None;
        if let Some(vp) = viewport_output.get(&ViewportId::ROOT) {
            canceled = vp.commands.contains(&egui::ViewportCommand::CancelClose);
            egui_winit::process_viewport_commands(
                &self.egui_ctx,
                &mut st.viewport_info,
                vp.commands.clone(),
                &window,
                &mut st.actions_requested,
            );
            if vp.repaint_delay < Duration::from_secs(3600) {
                requested_delay = Some(vp.repaint_delay);
            }
        }

        if close_requested && !canceled {
            self.should_close = true;
            return;
        }

        let screen_size_px: [u32; 2] = window.inner_size().into();
        if screen_size_px[0] > 0 && screen_size_px[1] > 0 {
            let has_texture_uploads = !st.pending_deltas.set.is_empty();
            let wants_paint_now = st
                .actions_requested
                .iter()
                .any(egui_winit::ActionRequested::wants_paint);
            let shapes_hash =
                hash_frame_output(&shapes, screen_size_px, pixels_per_point, clear_color);

            let needs_gpu_present = self.force_present
                || has_texture_uploads
                || wants_paint_now
                || shapes_hash.is_none()
                || shapes_hash != self.last_presented_hash;

            if needs_gpu_present {
                let clipped_primitives = self.egui_ctx.tessellate(shapes, pixels_per_point);

                unsafe {
                    st.gl.clear_color(
                        clear_color[0],
                        clear_color[1],
                        clear_color[2],
                        clear_color[3],
                    );
                    st.gl.clear(glow::COLOR_BUFFER_BIT);
                }

                for (id, image_deltas) in st.pending_deltas.set.drain() {
                    for image_delta in image_deltas {
                        st.painter.set_texture(id, &image_delta);
                    }
                }

                let has_non_mesh = clipped_primitives
                    .iter()
                    .any(|p| !matches!(p.primitive, egui::epaint::Primitive::Mesh(_)));
                if !has_non_mesh && let Some(batched) = st.batched.as_mut() {
                    batched.paint(
                        &st.gl,
                        &st.painter,
                        screen_size_px,
                        pixels_per_point,
                        &clipped_primitives,
                    );
                } else {
                    st.painter.paint_primitives(
                        screen_size_px,
                        pixels_per_point,
                        &clipped_primitives,
                    );
                }

                for id in st.pending_deltas.free.drain() {
                    st.painter.free_texture(id);
                }

                let mut screenshot_callbacks = Vec::new();
                for action in st.actions_requested.drain(..) {
                    match action {
                        egui_winit::ActionRequested::Screenshot(cb) => {
                            screenshot_callbacks.push(cb);
                        }
                        egui_winit::ActionRequested::PaintWhileHidden => {}
                        egui_winit::ActionRequested::Cut => {
                            st.egui_winit.egui_input_mut().events.push(egui::Event::Cut);
                        }
                        egui_winit::ActionRequested::Copy => {
                            st.egui_winit
                                .egui_input_mut()
                                .events
                                .push(egui::Event::Copy);
                        }
                        egui_winit::ActionRequested::Paste => {
                            if let Some(contents) = st.egui_winit.clipboard_text() {
                                let contents = contents.replace("\r\n", "\n");
                                if !contents.is_empty() {
                                    st.egui_winit
                                        .egui_input_mut()
                                        .events
                                        .push(egui::Event::Paste(contents));
                                }
                            } else if let Some(image) = st.egui_winit.clipboard_image() {
                                st.egui_winit
                                    .egui_input_mut()
                                    .events
                                    .push(egui::Event::PasteImage(Arc::new(image)));
                            }
                        }
                    }
                }

                if !screenshot_callbacks.is_empty() {
                    let screenshot = Arc::new(st.painter.read_screen_rgba(screen_size_px));
                    for cb in screenshot_callbacks {
                        cb.complete(Arc::clone(&screenshot));
                    }
                }

                window.pre_present_notify();
                if let Err(err) = st.gl_surface.swap_buffers(&st.gl_context) {
                    log::warn!("swap_buffers failed: {err}");
                }
                #[cfg(windows)]
                wait_for_compositor();

                self.last_presented_hash = shapes_hash;
                self.force_present = false;
            } else {
                // Visual output is 100% identical to the displayed front buffer:
                // skip tessellation, glClear, draw calls, swap_buffers, and DwmFlush (0% GPU).
                for id in st.pending_deltas.free.drain() {
                    st.painter.free_texture(id);
                }
                // Still process any clipboard actions queued without needing a paint.
                for action in st.actions_requested.drain(..) {
                    match action {
                        egui_winit::ActionRequested::Cut => {
                            st.egui_winit.egui_input_mut().events.push(egui::Event::Cut);
                        }
                        egui_winit::ActionRequested::Copy => {
                            st.egui_winit
                                .egui_input_mut()
                                .events
                                .push(egui::Event::Copy);
                        }
                        egui_winit::ActionRequested::Paste => {
                            if let Some(contents) = st.egui_winit.clipboard_text() {
                                let contents = contents.replace("\r\n", "\n");
                                if !contents.is_empty() {
                                    st.egui_winit
                                        .egui_input_mut()
                                        .events
                                        .push(egui::Event::Paste(contents));
                                }
                            } else if let Some(image) = st.egui_winit.clipboard_image() {
                                st.egui_winit
                                    .egui_input_mut()
                                    .events
                                    .push(egui::Event::PasteImage(Arc::new(image)));
                            }
                        }
                        egui_winit::ActionRequested::Screenshot(_)
                        | egui_winit::ActionRequested::PaintWhileHidden => {}
                    }
                }
            }
        }

        if st
            .viewport_info
            .events
            .contains(&egui::ViewportEvent::Close)
        {
            self.suppress_bounce_pass = None;
            self.schedule_repaint_at(Instant::now(), None);
        } else if let Some(delay) = requested_delay {
            let keep_animating = st.app.is_animating()
                || st.egui_winit.is_any_pointer_button_down()
                || self
                    .egui_ctx
                    .input(|i| i.smooth_scroll_delta.length_sq() > 0.25);
            if delay == Duration::ZERO && is_passive_hover_only && !keep_animating {
                // Suppress redundant zero-delay hover settle bounce pass.
                self.suppress_bounce_pass =
                    Some(self.egui_ctx.cumulative_pass_nr_for(ViewportId::ROOT));
            } else {
                self.suppress_bounce_pass = None;
                let interval = (delay < MIN_FRAME_INTERVAL).then_some(MIN_FRAME_INTERVAL);
                self.schedule_repaint_at(Instant::now() + delay, interval);
            }
        } else {
            self.suppress_bounce_pass = None;
        }
    }
}

impl<'a, F> ApplicationHandler<UserEvent> for LowGpuRunner<'a, F>
where
    F: FnOnce(&egui::Context, &Window, &Arc<glow::Context>) -> Box<dyn LowGpuApp + 'a>,
{
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.state.is_some() {
            return;
        }
        let Some(viewport_builder) = self.viewport_builder.take() else {
            return;
        };
        let Some(creator) = self.creator.take() else {
            return;
        };

        let transparent = viewport_builder.transparent.unwrap_or(false);
        let window_attrs =
            egui_winit::create_winit_window_attributes(&self.egui_ctx, viewport_builder.clone());

        let template = ConfigTemplateBuilder::new()
            .with_alpha_size(if transparent { 8 } else { 0 })
            .with_depth_size(0)
            .with_stencil_size(0)
            .with_transparency(transparent);

        let display_builder = DisplayBuilder::new().with_window_attributes(Some(window_attrs));
        let built = display_builder.build(event_loop, template, |configs| {
            // Prefer lowest-sample (0x MSAA) config for minimum GPU overhead.
            configs
                .reduce(|accum, config| {
                    let accum_trans = accum.supports_transparency().unwrap_or(false);
                    let cfg_trans = config.supports_transparency().unwrap_or(false);
                    if transparent && cfg_trans != accum_trans {
                        return if cfg_trans { config } else { accum };
                    }
                    if config.num_samples() < accum.num_samples() {
                        config
                    } else {
                        accum
                    }
                })
                .expect("no OpenGL config found")
        });

        let (window_opt, gl_config) = match built {
            Ok(pair) => pair,
            Err(err) => {
                self.return_result = Err(eframe::Error::AppCreation(Box::from(err.to_string())));
                event_loop.exit();
                return;
            }
        };

        let Some(window) = window_opt else {
            self.return_result = Err(eframe::Error::AppCreation(Box::from(
                "failed to create native window",
            )));
            event_loop.exit();
            return;
        };
        let window = Arc::new(window);
        egui_winit::apply_viewport_builder_to_window(&self.egui_ctx, &window, &viewport_builder);

        let raw_window_handle = match window.window_handle() {
            Ok(handle) => handle.as_raw(),
            Err(err) => {
                self.return_result = Err(eframe::Error::AppCreation(Box::new(err)));
                event_loop.exit();
                return;
            }
        };

        let gl_display = gl_config.display();
        let not_current = match create_gl_context(&gl_display, &gl_config, raw_window_handle) {
            Ok(ctx) => ctx,
            Err(err) => {
                self.return_result = Err(eframe::Error::AppCreation(Box::from(err.to_string())));
                event_loop.exit();
                return;
            }
        };

        let size = window.inner_size();
        let w = NonZeroU32::new(size.width.max(1)).expect("non-zero");
        let h = NonZeroU32::new(size.height.max(1)).expect("non-zero");
        let surface_attrs =
            SurfaceAttributesBuilder::<WindowSurface>::new().build(raw_window_handle, w, h);

        let gl_surface =
            match unsafe { gl_display.create_window_surface(&gl_config, &surface_attrs) } {
                Ok(surface) => surface,
                Err(err) => {
                    self.return_result = Err(eframe::Error::AppCreation(Box::new(err)));
                    event_loop.exit();
                    return;
                }
            };

        let gl_context = match not_current.make_current(&gl_surface) {
            Ok(ctx) => ctx,
            Err(err) => {
                self.return_result = Err(eframe::Error::AppCreation(Box::new(err)));
                event_loop.exit();
                return;
            }
        };

        // On Windows, pace presented frames with `DwmFlush()` instead of vsync swap
        // so NVIDIA drivers never show a clear-colour frame (emilk/egui#8900).
        let swap_interval = if cfg!(windows) {
            SwapInterval::DontWait
        } else {
            SwapInterval::Wait(NonZeroU32::new(1).expect("1 is non-zero"))
        };
        let _ = gl_surface.set_swap_interval(&gl_context, swap_interval);

        let gl = Arc::new(unsafe {
            glow::Context::from_loader_function_cstr(|sym| gl_display.get_proc_address(sym))
        });

        let painter = match egui_glow::Painter::new(Arc::clone(&gl), "", None, false) {
            Ok(painter) => painter,
            Err(err) => {
                self.return_result = Err(eframe::Error::AppCreation(Box::new(err)));
                event_loop.exit();
                return;
            }
        };

        let batched = BatchedDraw::new(&gl);
        let max_texture_side = Some(painter.max_texture_side());
        let egui_winit = egui_winit::State::new(
            self.egui_ctx.clone(),
            ViewportId::ROOT,
            event_loop,
            Some(window.scale_factor() as f32),
            window.theme(),
            max_texture_side,
        );

        let mut viewport_info = ViewportInfo::default();
        egui_winit::update_viewport_info(&mut viewport_info, &self.egui_ctx, &window, true);

        let app = creator(&self.egui_ctx, &window, &gl);

        self.state = Some(GlState {
            window: Arc::clone(&window),
            gl_context,
            gl_surface,
            gl,
            painter,
            batched,
            egui_winit,
            viewport_info,
            actions_requested: Vec::new(),
            pending_deltas: egui::TexturesDelta::default(),
            pending_raw_input: egui::RawInput::default(),
            app,
        });

        self.force_present = true;
        window.request_redraw();
    }

    // Intentionally ignore `DeviceEvent::MouseMotion` (1000-8000 Hz raw gaming mouse
    // polling) so high-polling mice never flood the event loop or wake the GPU.

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::RequestRepaint {
                when,
                cumulative_pass_nr,
            } => {
                let current_pass_nr = self.egui_ctx.cumulative_pass_nr_for(ViewportId::ROOT);
                if current_pass_nr == cumulative_pass_nr
                    || current_pass_nr == cumulative_pass_nr + 1
                {
                    let now = Instant::now();
                    if when <= now
                        && self
                            .suppress_bounce_pass
                            .is_some_and(|p| cumulative_pass_nr == p || cumulative_pass_nr + 1 == p)
                    {
                        return;
                    }
                    let earliest = self.last_frame_time + MIN_FRAME_INTERVAL;
                    let interval = (when < earliest).then_some(MIN_FRAME_INTERVAL);
                    self.schedule_repaint_at(when, interval);
                    self.pump_due_redraws(event_loop);
                }
            }
        }
    }

    fn new_events(&mut self, event_loop: &ActiveEventLoop, _cause: winit::event::StartCause) {
        self.pump_due_redraws(event_loop);
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        #[cfg(windows)]
        if matches!(event, WindowEvent::RedrawRequested) {
            dispatch_due_timers();
        }

        match &event {
            WindowEvent::CloseRequested => {
                if let Some(st) = self.state.as_mut() {
                    st.viewport_info.events.push(egui::ViewportEvent::Close);
                }
                self.render_frame(event_loop);
                if self.should_close {
                    self.teardown(event_loop);
                    return;
                }
                self.update_control_flow(event_loop);
                return;
            }
            WindowEvent::Resized(new_size) => {
                let physical_size = self
                    .state
                    .as_ref()
                    .map_or(*new_size, |st| st.window.inner_size());
                self.is_minimized = physical_size.width == 0 || physical_size.height == 0;
                if !self.is_minimized
                    && let Some(st) = &self.state
                    && let (Some(w), Some(h)) = (
                        NonZeroU32::new(physical_size.width),
                        NonZeroU32::new(physical_size.height),
                    )
                {
                    st.gl_surface.resize(&st.gl_context, w, h);
                    self.force_present = true;
                    self.last_presented_hash = None;
                }
                if let Some(st) = self.state.as_mut() {
                    let _ = st.egui_winit.on_window_event(&st.window, &event);
                }
                if !self.is_minimized {
                    // Synchronous resize repaint avoids Windows resize flicker.
                    self.render_frame(event_loop);
                    if self.should_close {
                        self.teardown(event_loop);
                        return;
                    }
                }
                self.update_control_flow(event_loop);
                return;
            }
            WindowEvent::ScaleFactorChanged { .. } => {
                self.force_present = true;
                self.last_presented_hash = None;
            }
            WindowEvent::Occluded(occluded) => {
                self.os_occluded = *occluded;
                if !*occluded {
                    self.force_present = true;
                    self.last_presented_hash = None;
                }
            }
            WindowEvent::Focused(focused) => {
                #[cfg(windows)]
                {
                    self.occlusion_checked = None;
                    if *focused {
                        self.win_occluded = false;
                    }
                }
                if *focused {
                    self.force_present = true;
                }
            }
            WindowEvent::RedrawRequested => {
                self.next_repaint_at = None;
                self.render_frame(event_loop);
                if self.should_close {
                    self.teardown(event_loop);
                    return;
                }
                self.update_control_flow(event_loop);
                return;
            }
            _ => {}
        }

        let should_repaint = if let Some(st) = self.state.as_mut() {
            st.egui_winit.on_window_event(&st.window, &event).repaint
        } else {
            false
        };

        if should_repaint {
            let interval = match &event {
                WindowEvent::CursorMoved { .. }
                | WindowEvent::CursorEntered { .. }
                | WindowEvent::CursorLeft { .. } => {
                    let dragging = self
                        .state
                        .as_ref()
                        .is_some_and(|st| st.egui_winit.is_any_pointer_button_down());
                    Some(if dragging {
                        MIN_FRAME_INTERVAL
                    } else {
                        HOVER_FRAME_INTERVAL
                    })
                }
                WindowEvent::MouseWheel { .. } | WindowEvent::Touch(_) => Some(MIN_FRAME_INTERVAL),
                _ => None,
            };
            self.schedule_repaint_at(Instant::now(), interval);
            self.pump_due_redraws(event_loop);
        } else {
            self.update_control_flow(event_loop);
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.pump_due_redraws(event_loop);
    }
}

fn create_gl_context(
    gl_display: &glutin::display::Display,
    gl_config: &glutin::config::Config,
    raw_window_handle: raw_window_handle::RawWindowHandle,
) -> Result<glutin::context::NotCurrentContext, Box<dyn std::error::Error + Send + Sync>> {
    let attempts = [
        ContextAttributesBuilder::new()
            .with_context_api(ContextApi::OpenGl(Some(Version::new(3, 3))))
            .build(Some(raw_window_handle)),
        ContextAttributesBuilder::new()
            .with_context_api(ContextApi::Gles(Some(Version::new(2, 0))))
            .build(Some(raw_window_handle)),
        ContextAttributesBuilder::new().build(Some(raw_window_handle)),
    ];
    let mut last_err = None;
    for attrs in attempts {
        match unsafe { gl_display.create_context(gl_config, &attrs) } {
            Ok(ctx) => return Ok(ctx),
            Err(err) => last_err = Some(err),
        }
    }
    Err(last_err
        .map(|err| Box::new(err) as Box<dyn std::error::Error + Send + Sync>)
        .unwrap_or_else(|| Box::from("failed to create OpenGL context")))
}

#[cfg(windows)]
fn wait_for_compositor() {
    unsafe {
        windows_sys::Win32::Graphics::Dwm::DwmFlush();
    }
}

/// Dispatch due `WM_TIMER` messages before painting so Windows precision
/// touchpad scroll inertia is never starved by redraws (emilk/egui#4350).
#[cfg(windows)]
fn dispatch_due_timers() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, MSG, PM_QS_POSTMESSAGE, PM_REMOVE, PeekMessageW, WM_TIMER,
    };

    const MAX_TIMERS: usize = 16;
    for _ in 0..MAX_TIMERS {
        let mut msg: MSG = unsafe { std::mem::zeroed() };
        let flags = PM_REMOVE | PM_QS_POSTMESSAGE;
        unsafe {
            if PeekMessageW(
                &raw mut msg,
                std::ptr::null_mut(),
                WM_TIMER,
                WM_TIMER,
                flags,
            ) == 0
            {
                break;
            }
            DispatchMessageW(&raw const msg);
        }
    }
}

/// Fast deterministic visual hash of all `egui` shapes before tessellation.
///
/// Returns `None` if any `Shape::Callback` is present (since custom GL callbacks
/// may depend on external state invisible to the shape list), forcing a paint.
fn hash_frame_output(
    shapes: &[ClippedShape],
    screen_size_px: [u32; 2],
    pixels_per_point: f32,
    clear_color: [f32; 4],
) -> Option<u64> {
    let mut h = DefaultHasher::new();
    screen_size_px.hash(&mut h);
    pixels_per_point.to_bits().hash(&mut h);
    for c in clear_color {
        c.to_bits().hash(&mut h);
    }
    shapes.len().hash(&mut h);
    for cs in shapes {
        hash_rect(&cs.clip_rect, &mut h);
        cs.transform_after_tessellation
            .scaling
            .to_bits()
            .hash(&mut h);
        cs.transform_after_tessellation
            .translation
            .x
            .to_bits()
            .hash(&mut h);
        cs.transform_after_tessellation
            .translation
            .y
            .to_bits()
            .hash(&mut h);
        if !hash_shape(&cs.shape, &mut h) {
            return None;
        }
    }
    Some(h.finish())
}

fn hash_rect(r: &egui::Rect, h: &mut DefaultHasher) {
    r.min.x.to_bits().hash(h);
    r.min.y.to_bits().hash(h);
    r.max.x.to_bits().hash(h);
    r.max.y.to_bits().hash(h);
}

fn hash_pos(p: &egui::Pos2, h: &mut DefaultHasher) {
    p.x.to_bits().hash(h);
    p.y.to_bits().hash(h);
}

fn hash_color(c: &egui::Color32, h: &mut DefaultHasher) {
    c.to_array().hash(h);
}

fn hash_stroke(s: &egui::Stroke, h: &mut DefaultHasher) {
    s.width.to_bits().hash(h);
    hash_color(&s.color, h);
}

fn hash_stroke_kind(kind: egui::StrokeKind, h: &mut DefaultHasher) {
    let tag: u8 = match kind {
        egui::StrokeKind::Inside => 0,
        egui::StrokeKind::Middle => 1,
        egui::StrokeKind::Outside => 2,
    };
    tag.hash(h);
}

fn hash_path_stroke(s: &egui::epaint::PathStroke, h: &mut DefaultHasher) {
    s.width.to_bits().hash(h);
    hash_stroke_kind(s.kind, h);
    match &s.color {
        egui::epaint::ColorMode::Solid(c) => {
            0u8.hash(h);
            hash_color(c, h);
        }
        egui::epaint::ColorMode::UV(_) => {
            1u8.hash(h);
        }
    }
}

fn hash_shape(shape: &Shape, h: &mut DefaultHasher) -> bool {
    match shape {
        Shape::Noop => {
            0u8.hash(h);
            true
        }
        Shape::Vec(list) => {
            1u8.hash(h);
            list.len().hash(h);
            for s in list {
                if !hash_shape(s, h) {
                    return false;
                }
            }
            true
        }
        Shape::Circle(c) => {
            2u8.hash(h);
            hash_pos(&c.center, h);
            c.radius.to_bits().hash(h);
            hash_color(&c.fill, h);
            hash_stroke(&c.stroke, h);
            true
        }
        Shape::Ellipse(e) => {
            3u8.hash(h);
            hash_pos(&e.center, h);
            e.radius.x.to_bits().hash(h);
            e.radius.y.to_bits().hash(h);
            hash_color(&e.fill, h);
            hash_stroke(&e.stroke, h);
            true
        }
        Shape::LineSegment { points, stroke } => {
            4u8.hash(h);
            hash_pos(&points[0], h);
            hash_pos(&points[1], h);
            hash_stroke(stroke, h);
            true
        }
        Shape::Path(p) => {
            5u8.hash(h);
            p.closed.hash(h);
            hash_color(&p.fill, h);
            hash_path_stroke(&p.stroke, h);
            p.points.len().hash(h);
            for pt in &p.points {
                hash_pos(pt, h);
            }
            true
        }
        Shape::Band(b) => {
            6u8.hash(h);
            hash_color(&b.fill, h);
            hash_stroke(&b.stroke, h);
            hash_stroke_kind(b.stroke_kind, h);
            b.angle.to_bits().hash(h);
            b.points.len().hash(h);
            for pt in &b.points {
                pt.x.to_bits().hash(h);
                pt.y.min.to_bits().hash(h);
                pt.y.max.to_bits().hash(h);
            }
            true
        }
        Shape::Rect(r) => {
            7u8.hash(h);
            hash_rect(&r.rect, h);
            [
                r.corner_radius.nw,
                r.corner_radius.ne,
                r.corner_radius.sw,
                r.corner_radius.se,
            ]
            .hash(h);
            hash_color(&r.fill, h);
            hash_stroke(&r.stroke, h);
            hash_stroke_kind(r.stroke_kind, h);
            r.round_to_pixels.hash(h);
            r.blur_width.to_bits().hash(h);
            r.angle.to_bits().hash(h);
            if let Some(brush) = &r.brush {
                1u8.hash(h);
                brush.fill_texture_id.hash(h);
                hash_rect(&brush.uv, h);
            } else {
                0u8.hash(h);
            }
            true
        }
        Shape::Text(t) => {
            8u8.hash(h);
            hash_pos(&t.pos, h);
            t.override_text_color.map(|c| c.to_array()).hash(h);
            hash_color(&t.fallback_color, h);
            t.opacity_factor.to_bits().hash(h);
            t.angle.to_bits().hash(h);
            hash_stroke(&t.underline, h);
            hash_rect(&t.galley.rect, h);
            t.galley.pixels_per_point.to_bits().hash(h);
            t.galley.job.text.hash(h);
            t.galley.job.sections.len().hash(h);
            for sec in &t.galley.job.sections {
                sec.byte_range.start.hash(h);
                sec.byte_range.end.hash(h);
                sec.format.font_id.hash(h);
                hash_color(&sec.format.color, h);
                hash_color(&sec.format.background, h);
                hash_stroke(&sec.format.underline, h);
                hash_stroke(&sec.format.strikethrough, h);
            }
            true
        }
        Shape::Mesh(m) => {
            9u8.hash(h);
            m.texture_id.hash(h);
            m.vertices.len().hash(h);
            m.indices.hash(h);
            for v in &m.vertices {
                hash_pos(&v.pos, h);
                hash_pos(&v.uv, h);
                hash_color(&v.color, h);
            }
            true
        }
        Shape::QuadraticBezier(q) => {
            10u8.hash(h);
            for pt in &q.points {
                hash_pos(pt, h);
            }
            q.closed.hash(h);
            hash_color(&q.fill, h);
            hash_path_stroke(&q.stroke, h);
            true
        }
        Shape::CubicBezier(c) => {
            11u8.hash(h);
            for pt in &c.points {
                hash_pos(pt, h);
            }
            c.closed.hash(h);
            hash_color(&c.fill, h);
            hash_path_stroke(&c.stroke, h);
            true
        }
        Shape::Callback(_) => false,
        Shape::Clear(rect) => {
            12u8.hash(h);
            hash_rect(rect, h);
            true
        }
    }
}

/// Single-VBO / single-EBO batched OpenGL 3.3+ painter for `egui` meshes.
///
/// Replaces `egui_glow::Painter::paint_primitives`'s per-mesh `glBufferData`
/// loop (which issues 2 buffer allocations per `ClippedPrimitive`, ~360 per
/// frame in Spotifast) with 1 VBO upload + 1 EBO upload per frame, coalescing
/// consecutive identical `(scissor, texture)` batches and skipping redundant
/// `glScissor` / `glBindTexture` state changes.
struct BatchedDraw {
    program: glow::Program,
    u_screen_size: glow::UniformLocation,
    u_sampler: glow::UniformLocation,
    vao: glow::VertexArray,
    vbo: glow::Buffer,
    ebo: glow::Buffer,
    supports_srgb_framebuffer: bool,
    vertices: Vec<egui::epaint::Vertex>,
    indices: Vec<u32>,
    draws: Vec<DrawCmd>,
}

#[derive(Clone, Copy)]
struct DrawCmd {
    scissor: [i32; 4],
    tex: glow::Texture,
    index_offset: usize,
    index_count: i32,
}

impl BatchedDraw {
    fn new(gl: &glow::Context) -> Option<Self> {
        let ver = gl.version();
        if ver.is_embedded || ver.major < 3 || (ver.major == 3 && ver.minor < 3) {
            return None;
        }
        let supports_srgb_framebuffer = gl
            .supported_extensions()
            .iter()
            .any(|ext| ext.ends_with("ARB_framebuffer_sRGB"));

        const VERT: &str = "\
#version 330 core
uniform vec2 u_screen_size;
layout(location = 0) in vec2 a_pos;
layout(location = 1) in vec2 a_tc;
layout(location = 2) in vec4 a_srgba;
out vec4 v_rgba_in_gamma;
out vec2 v_tc;
void main() {
    gl_Position = vec4(
        2.0 * a_pos.x / u_screen_size.x - 1.0,
        1.0 - 2.0 * a_pos.y / u_screen_size.y,
        0.0,
        1.0
    );
    v_rgba_in_gamma = a_srgba;
    v_tc = a_tc;
}
";
        const FRAG: &str = "\
#version 330 core
uniform sampler2D u_sampler;
in vec4 v_rgba_in_gamma;
in vec2 v_tc;
out vec4 f_color;
void main() {
    f_color = v_rgba_in_gamma * texture(u_sampler, v_tc);
}
";

        unsafe {
            let vs = gl.create_shader(glow::VERTEX_SHADER).ok()?;
            gl.shader_source(vs, VERT);
            gl.compile_shader(vs);
            if !gl.get_shader_compile_status(vs) {
                log::warn!(
                    "BatchedDraw vertex shader failed: {}",
                    gl.get_shader_info_log(vs)
                );
                gl.delete_shader(vs);
                return None;
            }
            let fs = gl.create_shader(glow::FRAGMENT_SHADER).ok()?;
            gl.shader_source(fs, FRAG);
            gl.compile_shader(fs);
            if !gl.get_shader_compile_status(fs) {
                log::warn!(
                    "BatchedDraw fragment shader failed: {}",
                    gl.get_shader_info_log(fs)
                );
                gl.delete_shader(vs);
                gl.delete_shader(fs);
                return None;
            }
            let program = gl.create_program().ok()?;
            gl.attach_shader(program, vs);
            gl.attach_shader(program, fs);
            gl.link_program(program);
            gl.detach_shader(program, vs);
            gl.detach_shader(program, fs);
            gl.delete_shader(vs);
            gl.delete_shader(fs);
            if !gl.get_program_link_status(program) {
                log::warn!(
                    "BatchedDraw program link failed: {}",
                    gl.get_program_info_log(program)
                );
                gl.delete_program(program);
                return None;
            }
            let u_screen_size = gl.get_uniform_location(program, "u_screen_size")?;
            let u_sampler = gl.get_uniform_location(program, "u_sampler")?;

            let vao = gl.create_vertex_array().ok()?;
            let vbo = gl.create_buffer().ok()?;
            let ebo = gl.create_buffer().ok()?;

            gl.bind_vertex_array(Some(vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
            gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(ebo));

            let stride = std::mem::size_of::<egui::epaint::Vertex>() as i32;
            let pos_off = std::mem::offset_of!(egui::epaint::Vertex, pos) as i32;
            let uv_off = std::mem::offset_of!(egui::epaint::Vertex, uv) as i32;
            let col_off = std::mem::offset_of!(egui::epaint::Vertex, color) as i32;

            gl.enable_vertex_attrib_array(0);
            gl.vertex_attrib_pointer_f32(0, 2, glow::FLOAT, false, stride, pos_off);
            gl.enable_vertex_attrib_array(1);
            gl.vertex_attrib_pointer_f32(1, 2, glow::FLOAT, false, stride, uv_off);
            gl.enable_vertex_attrib_array(2);
            gl.vertex_attrib_pointer_f32(2, 4, glow::UNSIGNED_BYTE, true, stride, col_off);

            gl.bind_vertex_array(None);
            gl.bind_buffer(glow::ARRAY_BUFFER, None);
            gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, None);

            Some(Self {
                program,
                u_screen_size,
                u_sampler,
                vao,
                vbo,
                ebo,
                supports_srgb_framebuffer,
                vertices: Vec::with_capacity(16_384),
                indices: Vec::with_capacity(49_152),
                draws: Vec::with_capacity(256),
            })
        }
    }

    fn paint(
        &mut self,
        gl: &glow::Context,
        painter: &egui_glow::Painter,
        [width_px, height_px]: [u32; 2],
        pixels_per_point: f32,
        clipped_primitives: &[egui::ClippedPrimitive],
    ) {
        self.vertices.clear();
        self.indices.clear();
        self.draws.clear();

        for egui::ClippedPrimitive {
            clip_rect,
            primitive,
        } in clipped_primitives
        {
            let egui::epaint::Primitive::Mesh(mesh) = primitive else {
                continue;
            };
            if mesh.indices.is_empty() || mesh.vertices.is_empty() {
                continue;
            }
            let Some(tex) = painter.texture(mesh.texture_id) else {
                continue;
            };
            let Some(scissor) =
                clip_to_scissor(*clip_rect, [width_px, height_px], pixels_per_point)
            else {
                continue;
            };

            let base_vertex = self.vertices.len() as u32;
            let index_offset = self.indices.len();
            self.vertices.extend_from_slice(&mesh.vertices);
            self.indices
                .extend(mesh.indices.iter().map(|&idx| idx + base_vertex));
            let index_count = mesh.indices.len() as i32;

            if let Some(last) = self.draws.last_mut()
                && last.scissor == scissor
                && last.tex == tex
            {
                last.index_count += index_count;
            } else {
                self.draws.push(DrawCmd {
                    scissor,
                    tex,
                    index_offset,
                    index_count,
                });
            }
        }

        if self.draws.is_empty() {
            return;
        }

        unsafe {
            gl.enable(glow::SCISSOR_TEST);
            gl.disable(glow::CULL_FACE);
            gl.disable(glow::DEPTH_TEST);
            gl.color_mask(true, true, true, true);
            gl.enable(glow::BLEND);
            gl.blend_equation_separate(glow::FUNC_ADD, glow::FUNC_ADD);
            gl.blend_func_separate(
                glow::ONE,
                glow::ONE_MINUS_SRC_ALPHA,
                glow::ONE_MINUS_DST_ALPHA,
                glow::ONE,
            );
            if self.supports_srgb_framebuffer {
                gl.disable(glow::FRAMEBUFFER_SRGB);
            }

            let width_pts = width_px as f32 / pixels_per_point;
            let height_pts = height_px as f32 / pixels_per_point;
            gl.viewport(0, 0, width_px as i32, height_px as i32);
            gl.use_program(Some(self.program));
            gl.uniform_2_f32(Some(&self.u_screen_size), width_pts, height_pts);
            gl.uniform_1_i32(Some(&self.u_sampler), 0);
            gl.active_texture(glow::TEXTURE0);

            gl.bind_vertex_array(Some(self.vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.vbo));
            let vbytes = std::slice::from_raw_parts(
                self.vertices.as_ptr().cast::<u8>(),
                std::mem::size_of_val(self.vertices.as_slice()),
            );
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, vbytes, glow::STREAM_DRAW);

            gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(self.ebo));
            let ibytes = std::slice::from_raw_parts(
                self.indices.as_ptr().cast::<u8>(),
                std::mem::size_of_val(self.indices.as_slice()),
            );
            gl.buffer_data_u8_slice(glow::ELEMENT_ARRAY_BUFFER, ibytes, glow::STREAM_DRAW);

            let mut last_scissor: Option<[i32; 4]> = None;
            let mut last_tex: Option<glow::Texture> = None;
            for cmd in &self.draws {
                if last_scissor != Some(cmd.scissor) {
                    let [x, y, w, h] = cmd.scissor;
                    gl.scissor(x, y, w, h);
                    last_scissor = Some(cmd.scissor);
                }
                if last_tex != Some(cmd.tex) {
                    gl.bind_texture(glow::TEXTURE_2D, Some(cmd.tex));
                    last_tex = Some(cmd.tex);
                }
                gl.draw_elements(
                    glow::TRIANGLES,
                    cmd.index_count,
                    glow::UNSIGNED_INT,
                    (cmd.index_offset * std::mem::size_of::<u32>()) as i32,
                );
            }

            gl.bind_vertex_array(None);
            gl.bind_buffer(glow::ARRAY_BUFFER, None);
            gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, None);
            gl.disable(glow::SCISSOR_TEST);
        }
    }

    fn destroy(self, gl: &glow::Context) {
        unsafe {
            gl.delete_program(self.program);
            gl.delete_vertex_array(self.vao);
            gl.delete_buffer(self.vbo);
            gl.delete_buffer(self.ebo);
        }
    }
}

fn clip_to_scissor(
    clip_rect: egui::Rect,
    [width_px, height_px]: [u32; 2],
    pixels_per_point: f32,
) -> Option<[i32; 4]> {
    let min_x = (pixels_per_point * clip_rect.min.x).round() as i32;
    let min_y = (pixels_per_point * clip_rect.min.y).round() as i32;
    let max_x = (pixels_per_point * clip_rect.max.x).round() as i32;
    let max_y = (pixels_per_point * clip_rect.max.y).round() as i32;

    let min_x = min_x.clamp(0, width_px as i32);
    let min_y = min_y.clamp(0, height_px as i32);
    let max_x = max_x.clamp(min_x, width_px as i32);
    let max_y = max_y.clamp(min_y, height_px as i32);

    let w = max_x - min_x;
    let h = max_y - min_y;
    if w <= 0 || h <= 0 {
        return None;
    }
    Some([min_x, height_px as i32 - max_y, w, h])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_hash_matches_identical_shapes_and_detects_changes() {
        let clip = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(100.0, 100.0));
        let rect_a = ClippedShape::new(
            clip,
            Shape::rect_filled(clip, 4.0, egui::Color32::from_rgb(20, 20, 20)),
        );
        let rect_b = ClippedShape::new(
            clip,
            Shape::rect_filled(clip, 4.0, egui::Color32::from_rgb(30, 30, 30)),
        );
        let mut rect_moved = rect_a.clone();
        rect_moved.transform_after_tessellation =
            egui::emath::TSTransform::from_translation(egui::vec2(5.0, 0.0));

        let h1 = hash_frame_output(
            std::slice::from_ref(&rect_a),
            [800, 600],
            1.0,
            [0.0, 0.0, 0.0, 1.0],
        );
        let h2 = hash_frame_output(
            std::slice::from_ref(&rect_a),
            [800, 600],
            1.0,
            [0.0, 0.0, 0.0, 1.0],
        );
        let h3 = hash_frame_output(&[rect_b], [800, 600], 1.0, [0.0, 0.0, 0.0, 1.0]);
        let h4 = hash_frame_output(&[rect_a], [800, 601], 1.0, [0.0, 0.0, 0.0, 1.0]);
        let h5 = hash_frame_output(&[rect_moved], [800, 600], 1.0, [0.0, 0.0, 0.0, 1.0]);

        assert!(h1.is_some());
        assert_eq!(h1, h2);
        assert_ne!(h1, h3);
        assert_ne!(h1, h4);
        assert_ne!(h1, h5);
    }

    #[test]
    fn frame_hash_bails_out_for_custom_paint_callbacks() {
        let clip = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(100.0, 100.0));
        let cb = ClippedShape::new(
            clip,
            Shape::Callback(egui::PaintCallback {
                rect: clip,
                callback: Arc::new(()),
            }),
        );
        assert_eq!(
            hash_frame_output(&[cb], [800, 600], 1.0, [0.0; 4]),
            None,
            "callbacks must never be deduplicated"
        );
    }

    #[test]
    fn clip_to_scissor_flips_y_and_rejects_empty_rects() {
        let rect = egui::Rect::from_min_max(egui::pos2(10.0, 20.0), egui::pos2(110.0, 70.0));
        assert_eq!(
            clip_to_scissor(rect, [800, 600], 1.0),
            Some([10, 530, 100, 50])
        );
        assert_eq!(
            clip_to_scissor(rect, [800, 600], 2.0),
            Some([20, 460, 200, 100])
        );
        assert_eq!(clip_to_scissor(egui::Rect::NOTHING, [800, 600], 1.0), None);
    }
}
