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

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use egui::epaint::{ClippedShape, Shape};
use egui::{
    ImmediateViewport, OrderedViewportIdMap, ViewportBuilder, ViewportClass, ViewportId,
    ViewportIdPair, ViewportInfo, ViewportOutput,
};
use egui_glow::glow::{self, HasContext as _};
use egui_winit::accesskit_winit;
use egui_winit::{WindowGeometry, WindowSettings};
use glutin::config::{ConfigTemplateBuilder, GlConfig as _};
use glutin::context::{
    ContextApi, ContextAttributesBuilder, GlProfile, NotCurrentContext, NotCurrentGlContext as _,
    PossiblyCurrentContext, PossiblyCurrentGlContext as _, Version,
};
use glutin::display::{GetGlDisplay as _, GlDisplay as _};
use glutin::surface::{
    GlSurface as _, Surface, SurfaceAttributesBuilder, SwapInterval, WindowSurface,
};
use glutin_winit::DisplayBuilder;
use raw_window_handle::{HasDisplayHandle as _, HasWindowHandle as _, RawDisplayHandle};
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

/// Paced retry interval after a transient `swap_buffers` failure.
const SWAP_RETRY_INTERVAL: Duration = Duration::from_millis(100);

/// How long to wait for a requested `RedrawRequested` before running `LogicOnly`.
///
/// On Wayland, `RedrawRequested` waits for the compositor's frame callback, and
/// compositors may withhold those from a hidden window without sending `Occluded`.
const MISSED_REDRAW_TIMEOUT: Duration = Duration::from_millis(250);

/// How often to re-check Windows Z-order occlusion while unfocused.
#[cfg(windows)]
const OCCLUSION_RECHECK: Duration = Duration::from_millis(250);

/// Key used by `eframe` inside `app.ron` for native window geometry.
const STORAGE_WINDOW_KEY: &str = "window";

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
    RequestRepaint { when: Instant },
    AccessKitActionRequest(accesskit_winit::Event),
}

impl From<accesskit_winit::Event> for UserEvent {
    fn from(inner: accesskit_winit::Event) -> Self {
        Self::AccessKitActionRequest(inner)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PassMode {
    Full,
    LogicOnly,
}

// ----------------------------------------------------------------------------
// Thread-local active event loop context (for `show_viewport_immediate`) and
// UI-pass repaint observation guards.

thread_local! {
    static CURRENT_EVENT_LOOP: Cell<Option<*const ActiveEventLoop>> = const { Cell::new(None) };
    /// `true` on the UI thread ONLY while inside `egui::Context::run_ui`'s UI
    /// rendering / pass-finalization phase (NOT during `App::logic` and NEVER on
    /// background threads). Lets `set_repaint_observer` distinguish internal
    /// hover bounce repaints from external/logic wakes without ever losing wakes.
    static IN_UI_PASS: Cell<bool> = const { Cell::new(false) };
    /// Smallest non-zero repaint delay requested during the current UI pass, so
    /// suppressing a zero-delay passive hover settle pass still honours timed
    /// wakes (tooltips, marquees, timers) requested in the same frame.
    static PASS_MIN_NONZERO_DELAY: Cell<Option<Duration>> = const { Cell::new(None) };
}

struct EventLoopGuard(Option<*const ActiveEventLoop>);

impl EventLoopGuard {
    fn new(event_loop: &ActiveEventLoop) -> Self {
        let prev = CURRENT_EVENT_LOOP
            .with(|cell| cell.replace(Some(std::ptr::from_ref::<ActiveEventLoop>(event_loop))));
        Self(prev)
    }
}

impl Drop for EventLoopGuard {
    fn drop(&mut self) {
        CURRENT_EVENT_LOOP.with(|cell| cell.set(self.0));
    }
}

fn with_event_loop_context<R>(event_loop: &ActiveEventLoop, f: impl FnOnce() -> R) -> R {
    let _guard = EventLoopGuard::new(event_loop);
    f()
}

fn with_current_event_loop<F, R>(f: F) -> Option<R>
where
    F: FnOnce(&ActiveEventLoop) -> R,
{
    CURRENT_EVENT_LOOP.with(|cell| {
        cell.get().map(|ptr| {
            // SAFETY: `EventLoopGuard` is stack-scoped inside `ApplicationHandler`
            // callbacks and never leaked, so `ptr` is a live shared reference for
            // the duration of `f`.
            let event_loop = unsafe { &*ptr };
            f(event_loop)
        })
    })
}

struct UiPassGuard(bool);

impl UiPassGuard {
    fn set(value: bool) -> Self {
        let prev = IN_UI_PASS.with(|cell| cell.replace(value));
        Self(prev)
    }
}

impl Drop for UiPassGuard {
    fn drop(&mut self) {
        IN_UI_PASS.with(|cell| cell.set(self.0));
    }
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
                    .map_err(eframe::Error::WinitEventLoop)?;
                guard.insert(created)
            }
        };

        let proxy = event_loop.create_proxy();
        let mut runner = LowGpuRunner::new(options, proxy, creator);
        event_loop
            .run_app_on_demand(&mut runner)
            .map_err(eframe::Error::WinitEventLoop)?;
        runner.finish_pending_save();
        runner.return_result
    })
}

// ----------------------------------------------------------------------------
// Persistence helpers (compatible with eframe's `app.ron` `WindowSettings`)

fn resolve_persistence_path(options: &eframe::NativeOptions) -> Option<PathBuf> {
    if let Some(path) = &options.persistence_path {
        return Some(path.clone());
    }
    let app_id = options.viewport.app_id.as_deref().unwrap_or("spotifast");
    eframe::storage_dir(app_id).map(|dir| dir.join("app.ron"))
}

fn is_fixed_size_viewport(viewport: &ViewportBuilder) -> bool {
    viewport.min_inner_size.is_some() && viewport.min_inner_size == viewport.max_inner_size
}

fn read_ron_map(path: &Path) -> HashMap<String, String> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return HashMap::new();
    };
    match ron::from_str::<HashMap<String, String>>(&text) {
        Ok(map) => map,
        Err(err) => {
            log::warn!("Failed to parse {}: {err}", path.display());
            HashMap::new()
        }
    }
}

fn load_window_settings(path: &Path) -> Option<WindowSettings> {
    let map = read_ron_map(path);
    let raw = map.get(STORAGE_WINDOW_KEY)?;
    match ron::from_str::<WindowSettings>(raw) {
        Ok(settings) => Some(settings),
        Err(err) => {
            log::debug!("Failed to decode saved window settings: {err}");
            None
        }
    }
}

/// Persists `settings` under eframe's `"window"` key in `path`, preserving any
/// other stored keys and replacing the file atomically via `fastframe_file`.
///
/// Always run off the UI thread (never on the UI thread, where `fastframe_file`
/// panics in debug builds).
fn save_window_settings_off_thread(path: &Path, settings: &WindowSettings) {
    let mut map = read_ron_map(path);
    match ron::ser::to_string(settings) {
        Ok(encoded) => {
            map.insert(STORAGE_WINDOW_KEY.to_owned(), encoded);
        }
        Err(err) => {
            log::warn!("Failed to encode window settings: {err}");
            return;
        }
    }
    let bytes = match ron::Options::default().to_string_pretty(&map, ron::ser::PrettyConfig::new())
    {
        Ok(text) => text.into_bytes(),
        Err(err) => {
            log::warn!("Failed to serialize {}: {err}", path.display());
            return;
        }
    };
    if let Err(err) = fastframe_file::write(path, bytes) {
        log::warn!("Failed to save {}: {err}", path.display());
    }
}

fn largest_monitor_point_size(egui_zoom_factor: f32, event_loop: &ActiveEventLoop) -> egui::Vec2 {
    let mut max_size = egui::Vec2::ZERO;
    for monitor in event_loop.available_monitors() {
        let size = monitor
            .size()
            .to_logical::<f32>(f64::from(egui_zoom_factor) * monitor.scale_factor());
        max_size = max_size.max(egui::vec2(size.width, size.height));
    }
    if max_size == egui::Vec2::ZERO {
        egui::Vec2::splat(16000.0)
    } else {
        max_size
    }
}

// ----------------------------------------------------------------------------
// Pacing & swap-outcome helpers

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SwapPacing {
    swap_interval: SwapInterval,
    pace_with_compositor: bool,
}

/// Chooses GL swap interval and compositor pacing matching `eframe`:
/// - On Wayland, never block in `swap_buffers`; frame callbacks via
///   `pre_present_notify` pace presentation so hidden windows cannot freeze.
/// - On Windows with vsync, swap without waiting and pace via `DwmFlush()` so
///   NVIDIA drivers never flash a clear-colour frame (emilk/egui#8900).
/// - On X11 and macOS with vsync, wait for 1 vertical blank.
fn select_swap_pacing(vsync: bool, is_wayland: bool, is_windows: bool) -> SwapPacing {
    let pace_with_compositor = vsync && is_windows;
    let swap_interval = if vsync && !is_wayland && !pace_with_compositor {
        SwapInterval::Wait(NonZeroU32::MIN)
    } else {
        SwapInterval::DontWait
    };
    SwapPacing {
        swap_interval,
        pace_with_compositor,
    }
}

/// Updates frame-deduplication state from a `swap_buffers` result.
///
/// Only commits `shapes_hash` and clears `force_present` after a confirmed
/// successful swap. On failure, invalidates the hash baseline and requests a
/// retry so identical frames are never skipped while the front buffer is stale.
fn record_swap_outcome<E>(
    swap_result: Result<(), E>,
    shapes_hash: Option<u64>,
    last_presented_hash: &mut Option<u64>,
    force_present: &mut bool,
) -> Result<(), E> {
    match swap_result {
        Ok(()) => {
            *last_presented_hash = shapes_hash;
            *force_present = false;
            Ok(())
        }
        Err(err) => {
            *last_presented_hash = None;
            *force_present = true;
            Err(err)
        }
    }
}

/// Computes the next repaint delay after a UI pass, combining root,
/// secondary immediate child, and observed timed deadlines while
/// suppressing only a redundant zero-delay passive-hover settle pass on root.
fn resolve_pass_repaint_delay(
    root_delay: Option<Duration>,
    child_delay: Option<Duration>,
    pass_min_nonzero_delay: Option<Duration>,
    is_passive_hover_only: bool,
    keep_animating: bool,
) -> Option<Duration> {
    let min_opt = |a: Option<Duration>, b: Option<Duration>| match (a, b) {
        (Some(x), Some(y)) => Some(x.min(y)),
        (Some(x), None) | (None, Some(x)) => Some(x),
        (None, None) => None,
    };
    let timed = min_opt(child_delay, pass_min_nonzero_delay);
    if root_delay == Some(Duration::ZERO) && is_passive_hover_only && !keep_animating {
        timed
    } else {
        min_opt(root_delay, timed)
    }
}

/// Returns the 60 FPS interactive cap when appropriate, leaving explicit
/// visualizer pacing (e.g. 144 Hz / display rate / Uncapped) unclamped
/// whenever an active visualizer is animating.
fn interactive_min_interval(delay: Duration, app_animating: bool) -> Option<Duration> {
    (!app_animating && delay < MIN_FRAME_INTERVAL).then_some(MIN_FRAME_INTERVAL)
}

fn notify_presentation_paused(window: &Window) {
    #[cfg(target_os = "linux")]
    {
        use winit::platform::wayland::WindowExtWayland as _;
        window.notify_presentation_paused();
    }
    #[cfg(not(target_os = "linux"))]
    let _ = window;
}

// ----------------------------------------------------------------------------
// Multi-viewport state (`ViewportPool` + `SharedPainter`)

struct ViewportEntry {
    ids: egui::ViewportIdPair,
    class: ViewportClass,
    builder: ViewportBuilder,
    deferred_commands: Vec<egui::ViewportCommand>,
    info: ViewportInfo,
    actions_requested: Vec<egui_winit::ActionRequested>,
    pending_raw_input: egui::RawInput,
    window: Option<Arc<Window>>,
    gl_surface: Option<Surface<WindowSurface>>,
    egui_winit: Option<egui_winit::State>,
    last_presented_hash: Option<u64>,
    last_upload_gen: u64,
    force_present: bool,
    self_requested_redraw: bool,
    is_first_frame: bool,
    requested_visible: bool,
    os_occluded: bool,
    is_minimized: bool,
}

impl ViewportEntry {
    fn new(ids: ViewportIdPair, class: ViewportClass, builder: ViewportBuilder) -> Self {
        let requested_visible = builder.visible.unwrap_or(true);
        Self {
            ids,
            class,
            builder,
            deferred_commands: Vec::new(),
            info: ViewportInfo::default(),
            actions_requested: Vec::new(),
            pending_raw_input: egui::RawInput::default(),
            window: None,
            gl_surface: None,
            egui_winit: None,
            last_presented_hash: None,
            last_upload_gen: 0,
            force_present: true,
            self_requested_redraw: false,
            is_first_frame: true,
            requested_visible,
            os_occluded: false,
            is_minimized: false,
        }
    }

    fn process_commands(
        &mut self,
        egui_ctx: &egui::Context,
        mut commands: Vec<egui::ViewportCommand>,
    ) {
        self.deferred_commands.append(&mut commands);
        if let Some(window) = &self.window {
            let pending = std::mem::take(&mut self.deferred_commands);
            if !pending.is_empty() {
                egui_winit::process_viewport_commands(
                    egui_ctx,
                    &mut self.info,
                    pending,
                    window,
                    &mut self.actions_requested,
                );
            }
        }
    }
}

struct SharedPainter {
    gl: Arc<glow::Context>,
    painter: egui_glow::Painter,
    batched: Option<BatchedDraw>,
    /// Shared texture delta queue matching egui's single shared texture manager
    /// and GL context across all viewports. Whichever viewport paints next
    /// uploads all pending `set` entries first so failed or closed child
    /// viewports can never drop shared texture updates.
    pending_deltas: egui::TexturesDelta,
    /// Monotonically incremented each time `pending_deltas.set` is uploaded so
    /// sibling viewports whose meshes reference updated texture IDs repaint too.
    upload_generation: u64,
}

impl Drop for SharedPainter {
    fn drop(&mut self) {
        self.pending_deltas.clear();
    }
}

impl SharedPainter {
    fn paint_frame(
        &mut self,
        screen_size_px: [u32; 2],
        pixels_per_point: f32,
        clear_color: [f32; 4],
        clipped_primitives: &[egui::ClippedPrimitive],
    ) {
        unsafe {
            self.gl.clear_color(
                clear_color[0],
                clear_color[1],
                clear_color[2],
                clear_color[3],
            );
            self.gl.clear(glow::COLOR_BUFFER_BIT);
        }

        if !self.pending_deltas.set.is_empty() {
            for (id, image_deltas) in self.pending_deltas.set.drain() {
                for image_delta in image_deltas {
                    self.painter.set_texture(id, &image_delta);
                }
            }
            self.upload_generation = self.upload_generation.wrapping_add(1);
        }

        let has_non_mesh = clipped_primitives
            .iter()
            .any(|p| !matches!(p.primitive, egui::epaint::Primitive::Mesh(_)));
        if !has_non_mesh && let Some(batched) = self.batched.as_mut() {
            batched.paint(
                &self.gl,
                &self.painter,
                screen_size_px,
                pixels_per_point,
                clipped_primitives,
            );
        } else {
            self.painter
                .paint_primitives(screen_size_px, pixels_per_point, clipped_primitives);
        }

        for id in self.pending_deltas.free.drain() {
            self.painter.free_texture(id);
        }
    }

    fn free_pending_textures(&mut self) {
        for id in self.pending_deltas.free.drain() {
            self.painter.free_texture(id);
        }
    }

    fn destroy(&mut self) {
        self.pending_deltas.clear();
        if let Some(batched) = self.batched.take() {
            batched.destroy(&self.gl);
        }
        self.painter.destroy();
    }
}

struct ViewportPool {
    egui_ctx: egui::Context,
    gl_config: glutin::config::Config,
    pacing: SwapPacing,
    max_texture_side: Option<usize>,
    clipboard_shortcuts: bool,
    proxy: EventLoopProxy<UserEvent>,
    /// Shared single-thread GL context kept in place across viewport switches
    /// so a bind failure on a secondary child surface can never drop or lose
    /// the main window's context.
    gl_context: PossiblyCurrentContext,
    /// Tracked explicitly because on Windows WGL `Surface::is_current` checks
    /// only the context and ignores which surface is bound (emilk/egui#4289).
    current_viewport: Option<ViewportId>,
    viewports: OrderedViewportIdMap<ViewportEntry>,
    viewport_from_window: HashMap<WindowId, ViewportId>,
    window_from_viewport: OrderedViewportIdMap<WindowId>,
}

impl ViewportPool {
    fn make_current(&mut self, viewport_id: ViewportId) -> Result<(), glutin::error::Error> {
        let Some(gl_surface) = self
            .viewports
            .get(&viewport_id)
            .and_then(|vp| vp.gl_surface.as_ref())
        else {
            return Err(glutin::error::ErrorKind::BadSurface.into());
        };
        change_gl_context(
            &self.gl_context,
            &mut self.current_viewport,
            viewport_id,
            gl_surface,
        )
    }

    fn initialize_viewport_window(
        &mut self,
        viewport_id: ViewportId,
        event_loop: &ActiveEventLoop,
    ) -> eframe::Result<()> {
        let Some(viewport) = self.viewports.get_mut(&viewport_id) else {
            return Ok(());
        };

        let window = if let Some(window) = &viewport.window {
            Arc::clone(window)
        } else {
            let mut hidden_builder = viewport.builder.clone();
            // Create hidden until AccessKit is attached and the first frame paints.
            hidden_builder.visible = Some(false);
            let (window, viewport_info) = create_window_for_viewport(
                &self.egui_ctx,
                &self.gl_config,
                &hidden_builder,
                event_loop,
            )?;
            viewport.info = viewport_info;
            viewport.window = Some(Arc::clone(&window));
            window
        };

        if viewport.egui_winit.is_none() {
            let mut egui_winit = egui_winit::State::new(
                self.egui_ctx.clone(),
                viewport_id,
                event_loop,
                Some(window.scale_factor() as f32),
                window.theme().or_else(|| event_loop.system_theme()),
                self.max_texture_side,
            );
            egui_winit.set_clipboard_shortcuts(self.clipboard_shortcuts);
            egui_winit.init_accesskit(event_loop, &window, self.proxy.clone());
            viewport.egui_winit = Some(egui_winit);
        }

        if viewport.gl_surface.is_none() {
            let raw_window_handle = window
                .window_handle()
                .map_err(|err| eframe::Error::AppCreation(Box::new(err)))?
                .as_raw();
            let size = window.inner_size();
            let w = NonZeroU32::new(size.width.max(1)).expect("non-zero");
            let h = NonZeroU32::new(size.height.max(1)).expect("non-zero");
            let surface_attrs =
                SurfaceAttributesBuilder::<WindowSurface>::new().build(raw_window_handle, w, h);

            let gl_surface = unsafe {
                self.gl_config
                    .display()
                    .create_window_surface(&self.gl_config, &surface_attrs)
                    .map_err(eframe::Error::Glutin)?
            };

            change_gl_context(
                &self.gl_context,
                &mut self.current_viewport,
                viewport_id,
                &gl_surface,
            )
            .map_err(eframe::Error::Glutin)?;
            if let Err(err) =
                gl_surface.set_swap_interval(&self.gl_context, self.pacing.swap_interval)
            {
                log::warn!("Failed to set swap interval: {err}");
            }
            viewport.gl_surface = Some(gl_surface);
        }

        let win_id = window.id();
        self.viewport_from_window.insert(win_id, viewport_id);
        self.window_from_viewport.insert(viewport_id, win_id);
        Ok(())
    }

    fn resize_viewport(
        &mut self,
        viewport_id: ViewportId,
        physical_size: winit::dpi::PhysicalSize<u32>,
    ) {
        let Some(w) = NonZeroU32::new(physical_size.width) else {
            return;
        };
        let Some(h) = NonZeroU32::new(physical_size.height) else {
            return;
        };
        if let Err(err) = self.make_current(viewport_id) {
            log::warn!("Failed to make GL context current for resize: {err}");
            return;
        }
        if let Some(vp) = self.viewports.get_mut(&viewport_id) {
            if let Some(surface) = &vp.gl_surface {
                surface.resize(&self.gl_context, w, h);
            }
            vp.force_present = true;
            vp.last_presented_hash = None;
        }
    }

    fn remove_viewports_not_in(&mut self, viewport_output: &OrderedViewportIdMap<ViewportOutput>) {
        if let Some(current) = self.current_viewport
            && !viewport_output.contains_key(&current)
        {
            self.current_viewport = None;
        }
        self.viewports
            .retain(|id, _| *id == ViewportId::ROOT || viewport_output.contains_key(id));
        self.viewport_from_window
            .retain(|_, id| *id == ViewportId::ROOT || viewport_output.contains_key(id));
        self.window_from_viewport
            .retain(|id, _| *id == ViewportId::ROOT || viewport_output.contains_key(id));
    }

    fn is_entry_visible(&self, viewport_id: ViewportId) -> bool {
        let Some(vp) = self.viewports.get(&viewport_id) else {
            return false;
        };
        !vp.is_minimized
            && !vp.os_occluded
            && vp.window.as_ref().is_some_and(|w| {
                let s = w.inner_size();
                s.width > 0
                    && s.height > 0
                    && (w.is_visible() != Some(false)
                        || (vp.is_first_frame && vp.requested_visible))
            })
    }

    /// Whether any strict descendant of `parent_id` is currently visible.
    ///
    /// Intentionally excludes `parent_id` itself so root's effective occlusion
    /// (including Windows Z-order `win_occluded`) cannot be overridden by the
    /// root entry's `os_occluded == false`.
    fn has_visible_descendant(&self, parent_id: ViewportId) -> bool {
        self.viewports.values().any(|child| {
            child.ids.parent == parent_id
                && child.ids.this != parent_id
                && (self.is_entry_visible(child.ids.this)
                    || self.has_visible_descendant(child.ids.this))
        })
    }
}

fn change_gl_context(
    gl_context: &PossiblyCurrentContext,
    current_viewport: &mut Option<ViewportId>,
    viewport_id: ViewportId,
    gl_surface: &Surface<WindowSurface>,
) -> Result<(), glutin::error::Error> {
    if *current_viewport == Some(viewport_id) && gl_surface.is_current(gl_context) {
        return Ok(());
    }
    *current_viewport = None;
    gl_context.make_current(gl_surface)?;
    *current_viewport = Some(viewport_id);
    Ok(())
}

fn create_window_for_viewport(
    egui_ctx: &egui::Context,
    gl_config: &glutin::config::Config,
    builder: &ViewportBuilder,
    event_loop: &ActiveEventLoop,
) -> eframe::Result<(Arc<Window>, ViewportInfo)> {
    let window_attrs = egui_winit::apply_monitor_to_window_attributes(
        egui_winit::create_winit_window_attributes(egui_ctx, builder.clone()),
        builder,
        event_loop,
    );

    let window = if cfg!(target_os = "windows") && window_attrs.transparent() {
        // Preserve explicitly requested transparency for child windows even
        // when WGL reports no transparency support on the chosen GL config.
        event_loop
            .create_window(window_attrs)
            .map_err(eframe::Error::Winit)?
    } else {
        glutin_winit::finalize_window(event_loop, window_attrs, gl_config)
            .map_err(eframe::Error::Winit)?
    };
    egui_winit::apply_viewport_builder_to_window(egui_ctx, &window, builder);

    let mut viewport_info = ViewportInfo::default();
    egui_winit::update_viewport_info(&mut viewport_info, egui_ctx, &window, true);
    Ok((Arc::new(window), viewport_info))
}

fn initialize_or_update_viewport<'a>(
    viewports: &'a mut OrderedViewportIdMap<ViewportEntry>,
    current_viewport: &mut Option<ViewportId>,
    ids: ViewportIdPair,
    class: ViewportClass,
    mut builder: ViewportBuilder,
) -> &'a mut ViewportEntry {
    use std::collections::btree_map::Entry;

    if builder.icon.is_none() {
        builder.icon = viewports
            .get(&ids.parent)
            .and_then(|vp| vp.builder.icon.clone());
    }
    let root_transparent = viewports
        .get(&ViewportId::ROOT)
        .and_then(|vp| vp.builder.transparent);

    match viewports.entry(ids.this) {
        Entry::Vacant(entry) => {
            if ids.this != ViewportId::ROOT && builder.transparent.is_none() {
                builder.transparent = root_transparent;
            }
            entry.insert(ViewportEntry::new(ids, class, builder))
        }
        Entry::Occupied(mut entry) => {
            let vp = entry.get_mut();
            vp.ids.parent = ids.parent;
            vp.class = class;
            let (mut delta_commands, recreate) = vp.builder.patch(builder);
            if recreate {
                vp.window = None;
                vp.egui_winit = None;
                vp.gl_surface = None;
                vp.last_presented_hash = None;
                vp.force_present = true;
                vp.is_first_frame = true;
                if *current_viewport == Some(ids.this) {
                    *current_viewport = None;
                }
            }
            vp.deferred_commands.append(&mut delta_commands);
            entry.into_mut()
        }
    }
}

/// Immediate viewport renderer registered with `egui::Context::set_immediate_viewport_renderer`.
///
/// Enables secondary native windows such as Windows Media Player skin sub-views
/// (`src/ui/winamp/wmp.rs`) while keeping frame deduplication and batched drawing.
fn render_immediate_viewport(
    egui_ctx: &egui::Context,
    pool_cell: &RefCell<ViewportPool>,
    painter_cell: &RefCell<SharedPainter>,
    beginning: Instant,
    immediate_viewport: ImmediateViewport<'_>,
) {
    let ImmediateViewport {
        ids,
        builder,
        mut viewport_ui_cb,
    } = immediate_viewport;
    let viewport_id = ids.this;

    let mut needs_retry = false;
    {
        let mut pool = pool_cell.borrow_mut();
        let pool = &mut *pool;
        initialize_or_update_viewport(
            &mut pool.viewports,
            &mut pool.current_viewport,
            ids,
            ViewportClass::Immediate,
            builder,
        );
        let init_res = with_current_event_loop(|event_loop| {
            pool.initialize_viewport_window(viewport_id, event_loop)
        });
        if let Some(Err(err)) = init_res {
            log::error!(
                "Failed to initialize window for immediate viewport {viewport_id:?}: {err}"
            );
            needs_retry = true;
        }
    }

    let raw_input = {
        let mut pool = pool_cell.borrow_mut();
        let all_infos: egui::ViewportIdMap<ViewportInfo> = pool
            .viewports
            .iter()
            .map(|(id, vp)| (*id, vp.info.clone()))
            .collect();
        let mut raw_input = if let Some(vp) = pool.viewports.get_mut(&viewport_id)
            && let (Some(egui_winit), Some(window)) = (&mut vp.egui_winit, &vp.window)
        {
            egui_winit::update_viewport_info(&mut vp.info, egui_ctx, window, false);
            let new_input = egui_winit.take_egui_input(window);
            let mut input = std::mem::take(&mut vp.pending_raw_input);
            input.append(new_input);
            input
        } else {
            // Window initialization failed: still run `viewport_ui_cb` headlessly
            // so `egui::Context::show_viewport_immediate` never panics on a
            // missing return value.
            let mut input = egui::RawInput::default();
            if let Some(size) = pool
                .viewports
                .get(&viewport_id)
                .and_then(|vp| vp.builder.inner_size)
            {
                input.screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size));
            }
            input
        };
        raw_input.viewport_id = viewport_id;
        raw_input.viewports = all_infos;
        if let Some(vp) = pool.viewports.get(&viewport_id) {
            raw_input.viewports.insert(viewport_id, vp.info.clone());
        }
        raw_input.time = Some(beginning.elapsed().as_secs_f64());
        raw_input
    };

    // No RefCell borrows held while executing user UI (may recurse for nested viewports).
    let egui::FullOutput {
        platform_output,
        textures_delta,
        shapes,
        pixels_per_point,
        viewport_output,
    } = egui_ctx.run_ui(raw_input, |ui| {
        viewport_ui_cb(ui);
    });

    let mut pool = pool_cell.borrow_mut();
    let mut shared = painter_cell.borrow_mut();
    shared.pending_deltas.append(textures_delta);

    let Some(vp) = pool.viewports.get_mut(&viewport_id) else {
        if needs_retry {
            let _ = pool.proxy.send_event(UserEvent::RequestRepaint {
                when: Instant::now() + SWAP_RETRY_INTERVAL,
            });
        }
        return;
    };
    vp.info.events.clear();

    if let (Some(egui_winit), Some(window)) = (&mut vp.egui_winit, &vp.window) {
        let window = Arc::clone(window);
        let _ = with_current_event_loop(|event_loop| {
            egui_winit.handle_platform_output_with_event_loop(&window, event_loop, platform_output);
        });
    }
    if let Some(out) = viewport_output.get(&viewport_id) {
        let old_size = vp.window.as_ref().map(|w| w.inner_size());
        vp.process_commands(egui_ctx, out.commands.clone());
        if cfg!(target_os = "linux")
            && let Some(old_size) = old_size
            && let Some(new_size) = vp.window.as_ref().map(|w| w.inner_size())
            && new_size != old_size
        {
            pool.resize_viewport(viewport_id, new_size);
        }
    }

    if let Some(vp) = pool.viewports.get_mut(&viewport_id)
        && vp.gl_surface.is_some()
        && let Some(window) = vp.window.clone()
    {
        let screen_size_px: [u32; 2] = window.inner_size().into();
        let transparent = vp.builder.transparent.unwrap_or(false);
        let clear_color = if transparent {
            [0.0, 0.0, 0.0, 0.0]
        } else {
            egui_ctx
                .global_style()
                .visuals
                .window_fill()
                .to_normalized_gamma_f32()
        };

        if screen_size_px[0] > 0 && screen_size_px[1] > 0 {
            let has_texture_uploads = !shared.pending_deltas.set.is_empty()
                || vp.last_upload_gen != shared.upload_generation;
            let wants_paint = vp
                .actions_requested
                .iter()
                .any(egui_winit::ActionRequested::wants_paint);
            let shapes_hash =
                hash_frame_output(&shapes, screen_size_px, pixels_per_point, clear_color);
            let needs_present = vp.force_present
                || vp.is_first_frame
                || has_texture_uploads
                || wants_paint
                || shapes_hash.is_none()
                || shapes_hash != vp.last_presented_hash;

            if needs_present {
                let clipped_primitives = egui_ctx.tessellate(shapes, pixels_per_point);
                let pace_with_compositor = pool.pacing.pace_with_compositor;
                if let Err(err) = pool.make_current(viewport_id) {
                    log::warn!("Failed to bind GL context for viewport {viewport_id:?}: {err}");
                    needs_retry = true;
                } else {
                    let pool_ref = &mut *pool;
                    let gl_ctx = &pool_ref.gl_context;
                    let vp = pool_ref.viewports.get_mut(&viewport_id).expect("checked");
                    let gl_surface = vp.gl_surface.as_ref().expect("checked");

                    shared.paint_frame(
                        screen_size_px,
                        pixels_per_point,
                        clear_color,
                        &clipped_primitives,
                    );

                    let mut screenshot_callbacks = Vec::new();
                    if let Some(egui_winit) = &mut vp.egui_winit {
                        drain_actions(
                            &mut vp.actions_requested,
                            egui_winit,
                            Some(&mut screenshot_callbacks),
                        );
                    }
                    if !screenshot_callbacks.is_empty() {
                        let screenshot = Arc::new(shared.painter.read_screen_rgba(screen_size_px));
                        for cb in screenshot_callbacks {
                            cb.complete(Arc::clone(&screenshot));
                        }
                    }

                    if std::mem::take(&mut vp.is_first_frame) && vp.requested_visible {
                        window.set_visible(true);
                    }

                    window.pre_present_notify();
                    match record_swap_outcome(
                        gl_surface.swap_buffers(gl_ctx),
                        shapes_hash,
                        &mut vp.last_presented_hash,
                        &mut vp.force_present,
                    ) {
                        Ok(()) => {
                            vp.last_upload_gen = shared.upload_generation;
                            if pace_with_compositor {
                                wait_for_compositor();
                            }
                        }
                        Err(err) => {
                            log::warn!("swap_buffers failed for viewport {viewport_id:?}: {err}");
                            needs_retry = true;
                        }
                    }
                }
            } else {
                if let Some(egui_winit) = &mut vp.egui_winit {
                    drain_actions(&mut vp.actions_requested, egui_winit, None);
                }
                if !shared.pending_deltas.free.is_empty() && pool.make_current(viewport_id).is_ok()
                {
                    shared.free_pending_textures();
                }
            }
        }
    }

    if needs_retry {
        let _ = pool.proxy.send_event(UserEvent::RequestRepaint {
            when: Instant::now() + SWAP_RETRY_INTERVAL,
        });
    }
}

fn drain_actions(
    actions: &mut Vec<egui_winit::ActionRequested>,
    egui_winit: &mut egui_winit::State,
    mut screenshots: Option<&mut Vec<egui::ScreenshotCallback>>,
) {
    for action in actions.drain(..) {
        match action {
            egui_winit::ActionRequested::Screenshot(cb) => {
                if let Some(list) = screenshots.as_mut() {
                    list.push(cb);
                }
            }
            egui_winit::ActionRequested::PaintWhileHidden => {}
            egui_winit::ActionRequested::Cut => {
                egui_winit.egui_input_mut().events.push(egui::Event::Cut);
            }
            egui_winit::ActionRequested::Copy => {
                egui_winit.egui_input_mut().events.push(egui::Event::Copy);
            }
            egui_winit::ActionRequested::Paste => {
                if let Some(contents) = egui_winit.clipboard_text() {
                    let contents = contents.replace("\r\n", "\n");
                    if !contents.is_empty() {
                        egui_winit
                            .egui_input_mut()
                            .events
                            .push(egui::Event::Paste(contents));
                    }
                } else if let Some(image) = egui_winit.clipboard_image() {
                    egui_winit
                        .egui_input_mut()
                        .events
                        .push(egui::Event::PasteImage(Arc::new(image)));
                }
            }
        }
    }
}

// ----------------------------------------------------------------------------
// Main runner

struct RunningState<'a> {
    pool: Rc<RefCell<ViewportPool>>,
    shared: Rc<RefCell<SharedPainter>>,
    app: Box<dyn LowGpuApp + 'a>,
    restored_window_settings: Option<WindowSettings>,
    normal_geometry: Option<WindowGeometry>,
}

struct LowGpuRunner<'a, F> {
    egui_ctx: egui::Context,
    native_options: Option<eframe::NativeOptions>,
    persist_window: bool,
    storage_path: Option<PathBuf>,
    save_join: Option<std::thread::JoinHandle<()>>,
    proxy: EventLoopProxy<UserEvent>,
    external_immediate_queued: Arc<AtomicBool>,
    creator: Option<F>,
    running: Option<RunningState<'a>>,
    beginning: Instant,
    last_frame_time: Instant,
    next_repaint_at: Option<Instant>,
    redraw_deadline: Option<Instant>,
    #[cfg(windows)]
    win_occluded: bool,
    #[cfg(windows)]
    occlusion_checked: Option<(Option<bool>, Instant)>,
    #[cfg(windows)]
    occlusion_recheck_at: Option<Instant>,
    should_close: bool,
    return_result: eframe::Result<()>,
}

impl<'a, F> LowGpuRunner<'a, F>
where
    F: FnOnce(&egui::Context, &Window, &Arc<glow::Context>) -> Box<dyn LowGpuApp + 'a>,
{
    fn new(options: eframe::NativeOptions, proxy: EventLoopProxy<UserEvent>, creator: F) -> Self {
        let egui_ctx = egui::Context::default();
        egui_ctx.set_embed_viewports(false);
        egui_ctx.options_mut(|o| {
            o.max_passes = 2.try_into().expect("2 is non-zero");
        });

        let external_immediate_queued = Arc::new(AtomicBool::new(false));
        let observer_proxy = proxy.clone();
        let observer_queued = Arc::clone(&external_immediate_queued);
        // `set_repaint_observer` fires on EVERY `request_repaint*` call even
        // when egui's internal `repaint_delay` is already `Duration::ZERO`.
        // That lets us suppress internal passive-hover bounce passes without
        // ever dropping a backend, tray, or menu wake.
        egui_ctx.set_repaint_observer(move |info| {
            if IN_UI_PASS.with(Cell::get) {
                if !info.delay.is_zero() {
                    PASS_MIN_NONZERO_DELAY.with(|cell| {
                        let cur = cell.get();
                        cell.set(Some(cur.map_or(info.delay, |prev| prev.min(info.delay))));
                    });
                }
                return;
            }
            if info.delay.is_zero() && observer_queued.swap(true, Ordering::AcqRel) {
                return;
            }
            let _ = observer_proxy.send_event(UserEvent::RequestRepaint {
                when: Instant::now() + info.delay,
            });
        });

        let persist_window = options.persist_window;
        let storage_path = resolve_persistence_path(&options);
        let now = Instant::now();
        Self {
            egui_ctx,
            native_options: Some(options),
            persist_window,
            storage_path,
            save_join: None,
            proxy,
            external_immediate_queued,
            creator: Some(creator),
            running: None,
            beginning: now,
            last_frame_time: now - MIN_FRAME_INTERVAL,
            next_repaint_at: None,
            redraw_deadline: None,
            #[cfg(windows)]
            win_occluded: false,
            #[cfg(windows)]
            occlusion_checked: None,
            #[cfg(windows)]
            occlusion_recheck_at: None,
            should_close: false,
            return_result: Ok(()),
        }
    }

    fn finish_pending_save(&mut self) {
        if let Some(handle) = self.save_join.take() {
            let _ = handle.join();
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

    fn next_wake_time(&self) -> Option<Instant> {
        let mut soonest = self.next_repaint_at;
        if let Some(deadline) = self.redraw_deadline {
            soonest = Some(soonest.map_or(deadline, |cur| cur.min(deadline)));
        }
        #[cfg(windows)]
        if let Some(recheck) = self.occlusion_recheck_at {
            soonest = Some(soonest.map_or(recheck, |cur| cur.min(recheck)));
        }
        soonest
    }

    fn update_control_flow(&self, event_loop: &ActiveEventLoop) {
        match self.next_wake_time() {
            None => event_loop.set_control_flow(ControlFlow::Wait),
            Some(at) => event_loop.set_control_flow(ControlFlow::WaitUntil(at)),
        }
    }

    #[cfg(windows)]
    fn root_window(&self) -> Option<Arc<Window>> {
        let running = self.running.as_ref()?;
        let pool = running.pool.borrow();
        pool.viewports.get(&ViewportId::ROOT)?.window.clone()
    }

    fn is_hidden_root(&self) -> bool {
        let Some(running) = self.running.as_ref() else {
            return false;
        };
        let pool = running.pool.borrow();
        let Some(root) = pool.viewports.get(&ViewportId::ROOT) else {
            return false;
        };
        root.is_minimized
            || root
                .window
                .as_ref()
                .is_some_and(|w| w.is_visible() == Some(false))
    }

    fn is_root_occluded(&self) -> bool {
        let os_occluded = self
            .running
            .as_ref()
            .and_then(|r| {
                r.pool
                    .borrow()
                    .viewports
                    .get(&ViewportId::ROOT)
                    .map(|vp| vp.os_occluded)
            })
            .unwrap_or(false);
        #[cfg(windows)]
        {
            os_occluded || self.win_occluded
        }
        #[cfg(not(windows))]
        {
            os_occluded
        }
    }

    #[cfg(windows)]
    fn refresh_windows_occlusion(&mut self, window: &Window) {
        let focused = Some(window.has_focus());
        if focused == Some(true) {
            self.win_occluded = false;
            self.occlusion_checked = Some((focused, Instant::now()));
            self.occlusion_recheck_at = None;
            return;
        }
        if let Some((last_focused, checked_at)) = self.occlusion_checked
            && last_focused == focused
            && checked_at.elapsed() < OCCLUSION_RECHECK
        {
            if self.win_occluded && !self.is_hidden_root() {
                self.occlusion_recheck_at = Some(checked_at + OCCLUSION_RECHECK);
            } else {
                self.occlusion_recheck_at = None;
            }
            return;
        }
        let now = Instant::now();
        self.occlusion_checked = Some((focused, now));
        self.win_occluded = window
            .window_handle()
            .ok()
            .is_some_and(|handle| spotifast::window::is_window_occluded(handle.as_raw()));
        self.occlusion_recheck_at =
            (self.win_occluded && !self.is_hidden_root()).then_some(now + OCCLUSION_RECHECK);
    }

    fn update_normal_geometry(&mut self) {
        let Some(running) = self.running.as_mut() else {
            return;
        };
        let Some(window) = running
            .pool
            .borrow()
            .viewports
            .get(&ViewportId::ROOT)
            .and_then(|vp| vp.window.clone())
        else {
            return;
        };
        if window.is_minimized() != Some(true)
            && !window.is_maximized()
            && window.fullscreen().is_none()
        {
            let size = window.inner_size();
            if size.width > 0 && size.height > 0 {
                running.normal_geometry = Some(WindowGeometry::from_window(
                    self.egui_ctx.zoom_factor(),
                    &window,
                ));
            }
        }
    }

    fn teardown(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(mut running) = self.running.take() {
            // Save native window placement off the UI thread before destroying
            // the window so `app.ron` stays compatible across upgrades/rollbacks.
            if self.persist_window
                && let Some(path) = self.storage_path.clone()
                && let Some(window) = running
                    .pool
                    .borrow()
                    .viewports
                    .get(&ViewportId::ROOT)
                    .and_then(|vp| vp.window.clone())
            {
                let settings = WindowSettings::from_window(
                    self.egui_ctx.zoom_factor(),
                    &window,
                    running.normal_geometry,
                );
                self.finish_pending_save();
                match std::thread::Builder::new()
                    .name("window-persist".to_owned())
                    .spawn(move || save_window_settings_off_thread(&path, &settings))
                {
                    Ok(handle) => self.save_join = Some(handle),
                    Err(err) => log::warn!("Failed to spawn window persistence thread: {err}"),
                }
            }

            // Ensure the GL context is current on the root surface before
            // tearing down app GL resources, BatchedDraw, and egui_glow::Painter.
            let _ = running.pool.borrow_mut().make_current(ViewportId::ROOT);
            self.egui_ctx.on_exit();
            {
                let mut shared = running.shared.borrow_mut();
                running.app.on_exit(Some(&shared.gl));
                shared.destroy();
            }
            drop(running);
        }
        event_loop.exit();
    }

    fn pump_due_redraws(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();

        // Check whether a cached/active Windows covered state has expired so a
        // passive uncover (e.g. moving a covering window away without focusing
        // Spotifast) resumes drawing cleanly without waking `app.logic()` while
        // still covered.
        #[cfg(windows)]
        if let Some(recheck_at) = self.occlusion_recheck_at
            && now >= recheck_at
        {
            self.occlusion_recheck_at = None;
            if let Some(window) = self.root_window() {
                let was_occluded = self.win_occluded;
                self.refresh_windows_occlusion(&window);
                if was_occluded && !self.win_occluded {
                    if let Some(running) = self.running.as_ref()
                        && let Some(root) = running
                            .pool
                            .borrow_mut()
                            .viewports
                            .get_mut(&ViewportId::ROOT)
                    {
                        root.force_present = true;
                        root.last_presented_hash = None;
                    }
                    self.schedule_repaint_at(now, None);
                }
            }
        }

        if let Some(due) = self.next_repaint_at
            && now >= due
        {
            self.next_repaint_at = None;
            if self.is_hidden_root() {
                self.render_frame(event_loop, PassMode::Full);
                if self.should_close {
                    self.teardown(event_loop);
                    return;
                }
                if let Some(next) = self.next_repaint_at {
                    let floor = Instant::now() + HIDDEN_TICK_FLOOR;
                    self.next_repaint_at = Some(next.max(floor));
                }
            } else if let Some(running) = self.running.as_ref() {
                let mut pool = running.pool.borrow_mut();
                if let Some(root) = pool.viewports.get_mut(&ViewportId::ROOT)
                    && let Some(window) = &root.window
                {
                    root.self_requested_redraw = true;
                    window.request_redraw();
                    self.redraw_deadline
                        .get_or_insert(now + MISSED_REDRAW_TIMEOUT);
                }
            }
        }

        // Wayland safeguard: if `RedrawRequested` never arrived by the deadline
        // (compositor withholding frame callbacks from a hidden window), run
        // logic only so playback, MPRIS, and timers never freeze (#266).
        if let Some(deadline) = self.redraw_deadline
            && now >= deadline
        {
            self.redraw_deadline = None;
            self.render_frame(event_loop, PassMode::LogicOnly);
            if self.should_close {
                self.teardown(event_loop);
                return;
            }
        }

        self.update_control_flow(event_loop);
    }

    fn render_frame(&mut self, event_loop: &ActiveEventLoop, mode: PassMode) {
        if self.running.is_none() {
            return;
        }
        self.external_immediate_queued
            .store(false, Ordering::Release);

        let root_first_frame_visible = self
            .running
            .as_ref()
            .and_then(|r| {
                r.pool
                    .borrow()
                    .viewports
                    .get(&ViewportId::ROOT)
                    .map(|vp| vp.is_first_frame && vp.requested_visible)
            })
            .unwrap_or(false);

        #[cfg(windows)]
        if !root_first_frame_visible && let Some(window) = self.root_window() {
            self.refresh_windows_occlusion(&window);
        }

        let occluded = !root_first_frame_visible && self.is_root_occluded();
        self.last_frame_time = Instant::now();

        let (window, raw_input, root_visible, show_ui, is_passive_hover_only) = {
            let running = self.running.as_ref().expect("checked");
            let mut pool = running.pool.borrow_mut();

            let root_visible = {
                let Some(root) = pool.viewports.get_mut(&ViewportId::ROOT) else {
                    return;
                };
                let Some(window) = root.window.clone() else {
                    return;
                };
                egui_winit::update_viewport_info(&mut root.info, &self.egui_ctx, &window, false);
                let wants_paint = root
                    .actions_requested
                    .iter()
                    .any(egui_winit::ActionRequested::wants_paint);
                root.info.occluded = Some(occluded && !wants_paint);
                let size = window.inner_size();
                let window_visible = !root.is_minimized
                    && !occluded
                    && size.width > 0
                    && size.height > 0
                    && (window.is_visible() != Some(false) || root_first_frame_visible);
                window_visible || (wants_paint && size.width > 0 && size.height > 0)
            };

            let any_descendant_visible = pool.has_visible_descendant(ViewportId::ROOT);
            let show_ui = mode == PassMode::Full && (root_visible || any_descendant_visible);

            let all_infos: egui::ViewportIdMap<ViewportInfo> = pool
                .viewports
                .iter()
                .map(|(id, vp)| (*id, vp.info.clone()))
                .collect();
            let root = pool.viewports.get_mut(&ViewportId::ROOT).expect("checked");
            let window = root.window.clone().expect("checked");
            let egui_winit = root.egui_winit.as_mut().expect("checked");

            let new_input = egui_winit.take_egui_input(&window);
            let mut raw_input = std::mem::take(&mut root.pending_raw_input);
            raw_input.append(new_input);
            raw_input.time = Some(self.beginning.elapsed().as_secs_f64());
            raw_input.viewports = all_infos;

            let is_passive_hover_only = !egui_winit.is_any_pointer_button_down()
                && !raw_input.events.is_empty()
                && raw_input
                    .events
                    .iter()
                    .all(|e| matches!(e, egui::Event::PointerMoved(_) | egui::Event::PointerGone));

            (
                window,
                raw_input,
                root_visible,
                show_ui,
                is_passive_hover_only,
            )
        };

        let mut raw_input = raw_input;
        {
            let running = self.running.as_mut().expect("checked");
            running.app.raw_input_hook(&self.egui_ctx, &mut raw_input);
        }

        let close_requested = raw_input.viewport().close_requested();

        if !show_ui {
            // Window (and any child viewport) is minimized, invisible, or occluded:
            // run ONLY logic (0% GPU, zero tessellation, zero OpenGL work).
            {
                let running = self.running.as_ref().expect("checked");
                if let Some(root) = running
                    .pool
                    .borrow_mut()
                    .viewports
                    .get_mut(&ViewportId::ROOT)
                {
                    root.force_present = true;
                    root.last_presented_hash = None;
                }
            }

            let logic_output = {
                let running = self.running.as_mut().expect("checked");
                self.egui_ctx.run_logic(&raw_input, |ctx| {
                    running.app.logic(ctx, &window);
                })
            };

            let mut canceled = false;
            let mut close_queued = false;
            {
                let running = self.running.as_ref().expect("checked");
                let mut pool = running.pool.borrow_mut();
                if let Some(root) = pool.viewports.get_mut(&ViewportId::ROOT) {
                    let mut saved_input = raw_input;
                    saved_input.viewports.clear();
                    root.pending_raw_input = saved_input;
                    root.info.events.clear();
                    if let Some(egui_winit) = &mut root.egui_winit {
                        egui_winit.handle_platform_output_with_event_loop(
                            &window,
                            event_loop,
                            logic_output.platform_output,
                        );
                    }
                }
                for (vp_id, commands) in logic_output.viewport_commands {
                    if let Some(vp) = pool.viewports.get_mut(&vp_id) {
                        if vp_id == ViewportId::ROOT {
                            canceled = commands.contains(&egui::ViewportCommand::CancelClose);
                        }
                        vp.process_commands(&self.egui_ctx, commands);
                    }
                }
                if let Some(root) = pool.viewports.get(&ViewportId::ROOT) {
                    close_queued = root.info.events.contains(&egui::ViewportEvent::Close);
                }
            }

            if close_requested && !canceled {
                self.should_close = true;
            } else if close_queued {
                // App emitted `ViewportCommand::Close`; schedule one immediate pass
                // so `note_close_request` runs and closes cleanly.
                self.schedule_repaint_at(Instant::now(), None);
            }
            return;
        }

        // Visible window pass: run logic + UI.
        self.egui_ctx.options_mut(|opt| opt.begin_pass(&raw_input));
        let clear_color = {
            let running = self.running.as_ref().expect("checked");
            running
                .app
                .clear_color(&self.egui_ctx.global_style().visuals)
        };

        PASS_MIN_NONZERO_DELAY.with(|cell| cell.set(None));
        let full_output = {
            let _ui_guard = UiPassGuard::set(true);
            let running = self.running.as_mut().expect("checked");
            self.egui_ctx.run_ui(raw_input, |ui| {
                {
                    // `App::logic` wakes are never passive hover bounces; allow
                    // its `request_repaint*` calls through the observer directly.
                    let _logic_guard = UiPassGuard::set(false);
                    running.app.logic(ui.ctx(), &window);
                }
                running.app.ui(ui, &window);
            })
        };
        let pass_min_nonzero_delay = PASS_MIN_NONZERO_DELAY.with(Cell::take);

        let egui::FullOutput {
            platform_output,
            textures_delta,
            shapes,
            pixels_per_point,
            viewport_output,
        } = full_output;

        let mut canceled = false;
        let mut root_delay: Option<Duration> = None;
        let mut child_delay: Option<Duration> = None;
        let mut close_queued = false;
        let mut retry_swap = false;
        let mut any_button_down = false;

        {
            let running = self.running.as_ref().expect("checked");
            let mut pool = running.pool.borrow_mut();
            let mut shared = running.shared.borrow_mut();
            shared.pending_deltas.append(textures_delta);

            pool.remove_viewports_not_in(&viewport_output);

            if let Some(root) = pool.viewports.get_mut(&ViewportId::ROOT) {
                root.info.events.clear();

                if let Some(egui_winit) = &mut root.egui_winit {
                    egui_winit.handle_platform_output_with_event_loop(
                        &window,
                        event_loop,
                        platform_output,
                    );
                    any_button_down = egui_winit.is_any_pointer_button_down();
                }
            }

            // Process commands and collect repaint deadlines for EVERY live
            // viewport (egui collects commands from nested immediate viewports
            // in the outermost `viewport_output`).
            for (&vp_id, vp_out) in &viewport_output {
                let finite_delay = (vp_out.repaint_delay < Duration::from_secs(3600))
                    .then_some(vp_out.repaint_delay);
                if vp_id == ViewportId::ROOT {
                    canceled = vp_out
                        .commands
                        .contains(&egui::ViewportCommand::CancelClose);
                    root_delay = finite_delay;
                } else if let Some(delay) = finite_delay {
                    child_delay = Some(child_delay.map_or(delay, |cur| cur.min(delay)));
                }

                let old_size = pool
                    .viewports
                    .get(&vp_id)
                    .and_then(|vp| vp.window.as_ref().map(|w| w.inner_size()));
                if let Some(vp) = pool.viewports.get_mut(&vp_id) {
                    vp.process_commands(&self.egui_ctx, vp_out.commands.clone());
                }
                if cfg!(target_os = "linux")
                    && let Some(old_size) = old_size
                    && let Some(new_size) = pool
                        .viewports
                        .get(&vp_id)
                        .and_then(|vp| vp.window.as_ref().map(|w| w.inner_size()))
                    && new_size != old_size
                {
                    pool.resize_viewport(vp_id, new_size);
                }
            }
            if let Some(root) = pool.viewports.get(&ViewportId::ROOT) {
                close_queued = root.info.events.contains(&egui::ViewportEvent::Close);
            }

            if close_requested && !canceled {
                self.should_close = true;
                return;
            }

            let screen_size_px: [u32; 2] = window.inner_size().into();
            if root_visible && screen_size_px[0] > 0 && screen_size_px[1] > 0 {
                let root = pool.viewports.get_mut(&ViewportId::ROOT).expect("checked");
                let has_texture_uploads = !shared.pending_deltas.set.is_empty()
                    || root.last_upload_gen != shared.upload_generation;
                let wants_paint_now = root
                    .actions_requested
                    .iter()
                    .any(egui_winit::ActionRequested::wants_paint);
                let shapes_hash =
                    hash_frame_output(&shapes, screen_size_px, pixels_per_point, clear_color);

                let needs_gpu_present = root.force_present
                    || root.is_first_frame
                    || has_texture_uploads
                    || wants_paint_now
                    || shapes_hash.is_none()
                    || shapes_hash != root.last_presented_hash;

                if needs_gpu_present {
                    let clipped_primitives = self.egui_ctx.tessellate(shapes, pixels_per_point);
                    let pace_with_compositor = pool.pacing.pace_with_compositor;

                    // Immediate child viewports may have switched the GL surface.
                    if let Err(err) = pool.make_current(ViewportId::ROOT) {
                        log::warn!("Failed to make root GL context current: {err}");
                        retry_swap = true;
                    } else {
                        let pool_ref = &mut *pool;
                        let gl_ctx = &pool_ref.gl_context;
                        let root = pool_ref
                            .viewports
                            .get_mut(&ViewportId::ROOT)
                            .expect("checked");
                        let gl_surface = root.gl_surface.as_ref().expect("checked");

                        shared.paint_frame(
                            screen_size_px,
                            pixels_per_point,
                            clear_color,
                            &clipped_primitives,
                        );

                        let mut screenshot_callbacks = Vec::new();
                        if let Some(egui_winit) = &mut root.egui_winit {
                            drain_actions(
                                &mut root.actions_requested,
                                egui_winit,
                                Some(&mut screenshot_callbacks),
                            );
                        }
                        if !screenshot_callbacks.is_empty() {
                            let screenshot =
                                Arc::new(shared.painter.read_screen_rgba(screen_size_px));
                            for cb in screenshot_callbacks {
                                cb.complete(Arc::clone(&screenshot));
                            }
                        }

                        if std::mem::take(&mut root.is_first_frame) && root.requested_visible {
                            if let Some(settings) = &running.restored_window_settings {
                                settings.before_first_show(&window);
                            }
                            window.set_visible(true);
                            if let Some(settings) = &running.restored_window_settings {
                                settings.after_first_show(&window);
                            }
                        }

                        window.pre_present_notify();
                        match record_swap_outcome(
                            gl_surface.swap_buffers(gl_ctx),
                            shapes_hash,
                            &mut root.last_presented_hash,
                            &mut root.force_present,
                        ) {
                            Ok(()) => {
                                root.last_upload_gen = shared.upload_generation;
                                if pace_with_compositor {
                                    wait_for_compositor();
                                }
                            }
                            Err(err) => {
                                log::warn!("swap_buffers failed: {err}");
                                retry_swap = true;
                            }
                        }
                    }
                } else {
                    // Visual output is 100% identical to the displayed front buffer:
                    // skip tessellation, glClear, draw calls, swap_buffers, and DwmFlush (0% GPU).
                    if let Some(egui_winit) = &mut root.egui_winit {
                        drain_actions(&mut root.actions_requested, egui_winit, None);
                    }
                    if !shared.pending_deltas.free.is_empty()
                        && pool.make_current(ViewportId::ROOT).is_ok()
                    {
                        shared.free_pending_textures();
                    }
                }
            }
        }

        if retry_swap {
            self.schedule_repaint_at(Instant::now() + SWAP_RETRY_INTERVAL, None);
        }

        if close_queued {
            self.schedule_repaint_at(Instant::now(), None);
        } else {
            let app_animating = self.running.as_ref().is_some_and(|r| r.app.is_animating());
            let keep_animating = app_animating
                || any_button_down
                || self
                    .egui_ctx
                    .input(|i| i.smooth_scroll_delta.length_sq() > 0.25);
            if let Some(delay) = resolve_pass_repaint_delay(
                root_delay,
                child_delay,
                pass_min_nonzero_delay,
                is_passive_hover_only,
                keep_animating,
            ) {
                let interval = interactive_min_interval(delay, app_animating);
                self.schedule_repaint_at(Instant::now() + delay, interval);
            }
        }
    }
}

impl<'a, F> ApplicationHandler<UserEvent> for LowGpuRunner<'a, F>
where
    F: FnOnce(&egui::Context, &Window, &Arc<glow::Context>) -> Box<dyn LowGpuApp + 'a>,
{
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        with_event_loop_context(event_loop, || {
            if self.running.is_some() {
                return;
            }
            let Some(mut options) = self.native_options.take() else {
                return;
            };
            let Some(creator) = self.creator.take() else {
                return;
            };

            let fixed_size = is_fixed_size_viewport(&options.viewport);
            let mut restored_window_settings = if !fixed_size && let Some(path) = &self.storage_path
            {
                load_window_settings(path)
            } else {
                None
            };

            let requested_visible = options.viewport.visible.unwrap_or(true);
            let mut viewport_builder = options.viewport.clone();
            let clamp_size = viewport_builder.clamp_size_to_monitor_size.unwrap_or(true);
            let zoom = self.egui_ctx.zoom_factor();

            if let Some(settings) = &mut restored_window_settings {
                settings.convert_to_zoom_factor(zoom);
                if clamp_size {
                    settings
                        .clamp_size_to_sane_values(largest_monitor_point_size(zoom, event_loop));
                }
                settings.clamp_position_to_monitors(zoom, event_loop);
                viewport_builder = settings.initialize_viewport_builder(zoom, viewport_builder);
            } else if clamp_size && let Some(size) = viewport_builder.inner_size {
                let clamped =
                    egui::NumExt::at_most(size, largest_monitor_point_size(zoom, event_loop));
                viewport_builder = viewport_builder.with_inner_size(clamped);
            }

            if let Some(hook) = options.window_builder.take() {
                viewport_builder = hook(viewport_builder);
            }

            let transparent = viewport_builder.transparent.unwrap_or(false);
            let mut hidden_builder = viewport_builder.clone();
            hidden_builder.visible = Some(false);
            let window_attrs = egui_winit::apply_monitor_to_window_attributes(
                egui_winit::create_winit_window_attributes(&self.egui_ctx, hidden_builder),
                &viewport_builder,
                event_loop,
            );

            let template = ConfigTemplateBuilder::new()
                .with_alpha_size(if transparent { 8 } else { 0 })
                .with_depth_size(0)
                .with_stencil_size(0)
                .with_transparency(transparent);

            let display_builder = DisplayBuilder::new()
                .with_preference(glutin_winit::ApiPreference::FallbackEgl)
                .with_window_attributes(Some(window_attrs));
            let built = display_builder.build(event_loop, template.clone(), |configs| {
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
                    self.return_result = Err(eframe::Error::NoGlutinConfigs(template.build(), err));
                    event_loop.exit();
                    return;
                }
            };

            let Some(window) = window_opt else {
                self.return_result = Err(eframe::Error::NoGlutinConfigs(
                    template.build(),
                    Box::from("failed to create native window"),
                ));
                event_loop.exit();
                return;
            };
            let window = Arc::new(window);
            egui_winit::apply_viewport_builder_to_window(
                &self.egui_ctx,
                &window,
                &viewport_builder,
            );
            if let Some(settings) = &restored_window_settings {
                settings.initialize_window(&window);
            }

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
                    self.return_result = Err(eframe::Error::Glutin(err));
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
                        self.return_result = Err(eframe::Error::Glutin(err));
                        event_loop.exit();
                        return;
                    }
                };

            let gl_context = match not_current.make_current(&gl_surface) {
                Ok(ctx) => ctx,
                Err(err) => {
                    self.return_result = Err(eframe::Error::Glutin(err));
                    event_loop.exit();
                    return;
                }
            };

            let is_wayland = event_loop
                .display_handle()
                .is_ok_and(|handle| matches!(handle.as_raw(), RawDisplayHandle::Wayland(_)));
            let pacing = select_swap_pacing(options.glow_options.vsync, is_wayland, cfg!(windows));
            if let Err(err) = gl_surface.set_swap_interval(&gl_context, pacing.swap_interval) {
                log::warn!("Failed to set swap interval: {err}");
            }

            let gl = Arc::new(unsafe {
                glow::Context::from_loader_function_cstr(|sym| gl_display.get_proc_address(sym))
            });

            let painter = match egui_glow::Painter::new(
                Arc::clone(&gl),
                "",
                options.glow_options.shader_version,
                false,
            ) {
                Ok(painter) => painter,
                Err(err) => {
                    self.return_result = Err(eframe::Error::OpenGL(err));
                    event_loop.exit();
                    return;
                }
            };

            let batched = BatchedDraw::new(&gl);
            let max_texture_side = Some(painter.max_texture_side());
            let mut egui_winit = egui_winit::State::new(
                self.egui_ctx.clone(),
                ViewportId::ROOT,
                event_loop,
                Some(window.scale_factor() as f32),
                window.theme().or_else(|| event_loop.system_theme()),
                max_texture_side,
            );
            egui_winit.set_clipboard_shortcuts(options.clipboard_shortcuts);
            // Attach AccessKit before the window is revealed so screen readers
            // can inspect and operate every control.
            egui_winit.init_accesskit(event_loop, &window, self.proxy.clone());

            let mut viewport_info = ViewportInfo::default();
            egui_winit::update_viewport_info(&mut viewport_info, &self.egui_ctx, &window, true);
            let pixels_per_point = egui_winit::pixels_per_point(&self.egui_ctx, &window);
            self.egui_ctx.input_mut(|i| {
                i.raw
                    .viewports
                    .insert(ViewportId::ROOT, viewport_info.clone());
                i.pixels_per_point = pixels_per_point;
            });

            let normal_geometry = restored_window_settings
                .map(|settings| settings.normal_geometry())
                .or_else(|| {
                    (!window.is_maximized() && window.fullscreen().is_none())
                        .then(|| WindowGeometry::from_window(self.egui_ctx.zoom_factor(), &window))
                });

            let mut root_entry =
                ViewportEntry::new(ViewportIdPair::ROOT, ViewportClass::Root, viewport_builder);
            root_entry.requested_visible = requested_visible;
            root_entry.info = viewport_info;
            root_entry.window = Some(Arc::clone(&window));
            root_entry.gl_surface = Some(gl_surface);
            root_entry.egui_winit = Some(egui_winit);

            let win_id = window.id();
            let mut viewports = OrderedViewportIdMap::default();
            viewports.insert(ViewportId::ROOT, root_entry);
            let mut viewport_from_window = HashMap::new();
            viewport_from_window.insert(win_id, ViewportId::ROOT);
            let mut window_from_viewport = OrderedViewportIdMap::default();
            window_from_viewport.insert(ViewportId::ROOT, win_id);

            let pool = Rc::new(RefCell::new(ViewportPool {
                egui_ctx: self.egui_ctx.clone(),
                gl_config,
                pacing,
                max_texture_side,
                clipboard_shortcuts: options.clipboard_shortcuts,
                proxy: self.proxy.clone(),
                gl_context,
                current_viewport: Some(ViewportId::ROOT),
                viewports,
                viewport_from_window,
                window_from_viewport,
            }));

            let shared = Rc::new(RefCell::new(SharedPainter {
                gl: Arc::clone(&gl),
                painter,
                batched,
                pending_deltas: egui::TexturesDelta::default(),
                upload_generation: 0,
            }));

            let app = creator(&self.egui_ctx, &window, &gl);

            {
                let weak_pool = Rc::downgrade(&pool);
                let weak_shared = Rc::downgrade(&shared);
                let beginning = self.beginning;
                egui::Context::set_immediate_viewport_renderer(
                    move |egui_ctx, immediate_viewport| {
                        if let (Some(pool), Some(shared)) =
                            (weak_pool.upgrade(), weak_shared.upgrade())
                        {
                            render_immediate_viewport(
                                egui_ctx,
                                &pool,
                                &shared,
                                beginning,
                                immediate_viewport,
                            );
                        }
                    },
                );
            }

            self.running = Some(RunningState {
                pool,
                shared,
                app,
                restored_window_settings,
                normal_geometry,
            });

            // Paint the first frame immediately (which also reveals the window
            // on the first paint if `requested_visible` is true).
            self.schedule_repaint_at(Instant::now(), None);
            self.pump_due_redraws(event_loop);
        });
    }

    // Intentionally ignore `DeviceEvent::MouseMotion` (1000-8000 Hz raw gaming mouse
    // polling) so high-polling mice never flood the event loop or wake the GPU.

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        with_event_loop_context(event_loop, || match event {
            UserEvent::RequestRepaint { when } => {
                let app_animating = self.running.as_ref().is_some_and(|r| r.app.is_animating());
                let wait = when.saturating_duration_since(self.last_frame_time);
                let interval = interactive_min_interval(wait, app_animating);
                self.schedule_repaint_at(when, interval);
                self.pump_due_redraws(event_loop);
            }
            UserEvent::AccessKitActionRequest(ak_event) => {
                let mut repaint_now = false;
                let mut repaint_next = false;
                if let Some(running) = self.running.as_ref() {
                    let mut pool = running.pool.borrow_mut();
                    if let Some(&viewport_id) = pool.viewport_from_window.get(&ak_event.window_id)
                        && let Some(vp) = pool.viewports.get_mut(&viewport_id)
                        && let Some(egui_winit) = &mut vp.egui_winit
                    {
                        match &ak_event.window_event {
                            accesskit_winit::WindowEvent::InitialTreeRequested => {
                                egui_winit.egui_ctx().enable_accesskit();
                                vp.force_present = true;
                                repaint_now = true;
                            }
                            accesskit_winit::WindowEvent::ActionRequested(request) => {
                                egui_winit.on_accesskit_action_request(request.clone());
                                repaint_next = true;
                            }
                            accesskit_winit::WindowEvent::AccessibilityDeactivated => {
                                egui_winit.egui_ctx().disable_accesskit();
                            }
                        }
                    }
                }
                if repaint_now {
                    self.render_frame(event_loop, PassMode::Full);
                    if self.should_close {
                        self.teardown(event_loop);
                        return;
                    }
                    self.update_control_flow(event_loop);
                } else if repaint_next {
                    self.schedule_repaint_at(Instant::now(), None);
                    self.pump_due_redraws(event_loop);
                }
            }
        });
    }

    fn new_events(&mut self, event_loop: &ActiveEventLoop, _cause: winit::event::StartCause) {
        with_event_loop_context(event_loop, || {
            self.pump_due_redraws(event_loop);
        });
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        with_event_loop_context(event_loop, || {
            #[cfg(windows)]
            if matches!(event, WindowEvent::RedrawRequested) {
                dispatch_due_timers();
            }

            let Some(viewport_id) = self.running.as_ref().and_then(|r| {
                r.pool
                    .borrow()
                    .viewport_from_window
                    .get(&window_id)
                    .copied()
            }) else {
                return;
            };

            let is_root = viewport_id == ViewportId::ROOT;

            match &event {
                WindowEvent::CloseRequested => {
                    if let Some(running) = self.running.as_ref()
                        && let Some(vp) = running.pool.borrow_mut().viewports.get_mut(&viewport_id)
                    {
                        vp.info.events.push(egui::ViewportEvent::Close);
                    }
                    self.render_frame(event_loop, PassMode::Full);
                    if self.should_close {
                        self.teardown(event_loop);
                        return;
                    }
                    self.update_control_flow(event_loop);
                    return;
                }
                WindowEvent::Resized(new_size) => {
                    let physical_size = self
                        .running
                        .as_ref()
                        .and_then(|r| {
                            r.pool
                                .borrow()
                                .viewports
                                .get(&viewport_id)
                                .and_then(|vp| vp.window.as_ref().map(|w| w.inner_size()))
                        })
                        .unwrap_or(*new_size);
                    let minimized = physical_size.width == 0 || physical_size.height == 0;
                    if let Some(running) = self.running.as_ref() {
                        let mut pool = running.pool.borrow_mut();
                        if let Some(vp) = pool.viewports.get_mut(&viewport_id) {
                            vp.is_minimized = minimized;
                        }
                        if !minimized {
                            pool.resize_viewport(viewport_id, physical_size);
                        }
                        if let Some(vp) = pool.viewports.get_mut(&viewport_id)
                            && let (Some(egui_winit), Some(window)) =
                                (&mut vp.egui_winit, &vp.window)
                        {
                            let _ = egui_winit.on_window_event(window, &event);
                        }
                    }
                    if is_root {
                        self.update_normal_geometry();
                    }
                    if !minimized {
                        // Synchronous resize repaint avoids Windows resize flicker.
                        self.render_frame(event_loop, PassMode::Full);
                        if self.should_close {
                            self.teardown(event_loop);
                            return;
                        }
                    }
                    self.update_control_flow(event_loop);
                    return;
                }
                WindowEvent::Moved(_) if is_root => {
                    self.update_normal_geometry();
                }
                WindowEvent::ScaleFactorChanged { .. } => {
                    if let Some(running) = self.running.as_ref()
                        && let Some(vp) = running.pool.borrow_mut().viewports.get_mut(&viewport_id)
                    {
                        vp.force_present = true;
                        vp.last_presented_hash = None;
                    }
                }
                WindowEvent::Occluded(occluded) => {
                    if let Some(running) = self.running.as_ref()
                        && let Some(vp) = running.pool.borrow_mut().viewports.get_mut(&viewport_id)
                    {
                        vp.os_occluded = *occluded;
                        if *occluded {
                            if let Some(window) = &vp.window {
                                notify_presentation_paused(window);
                            }
                        } else {
                            vp.force_present = true;
                            vp.last_presented_hash = None;
                        }
                    }
                }
                WindowEvent::Focused(focused) => {
                    #[cfg(windows)]
                    if is_root {
                        self.occlusion_checked = None;
                        if *focused {
                            self.win_occluded = false;
                            self.occlusion_recheck_at = None;
                        }
                    }
                    if *focused
                        && let Some(running) = self.running.as_ref()
                        && let Some(vp) = running.pool.borrow_mut().viewports.get_mut(&viewport_id)
                    {
                        vp.force_present = true;
                    }
                }
                WindowEvent::RedrawRequested => {
                    if let Some(running) = self.running.as_ref()
                        && let Some(vp) = running.pool.borrow_mut().viewports.get_mut(&viewport_id)
                        && !std::mem::replace(&mut vp.self_requested_redraw, false)
                    {
                        // OS-initiated expose / WM_PAINT: ensure fresh pixels are presented.
                        vp.force_present = true;
                        vp.last_presented_hash = None;
                    }
                    if is_root {
                        self.next_repaint_at = None;
                        self.redraw_deadline = None;
                        self.render_frame(event_loop, PassMode::Full);
                        if self.should_close {
                            self.teardown(event_loop);
                            return;
                        }
                    } else {
                        // Immediate child viewports are drawn during their parent's pass.
                        self.schedule_repaint_at(Instant::now(), None);
                        self.pump_due_redraws(event_loop);
                    }
                    self.update_control_flow(event_loop);
                    return;
                }
                _ => {}
            }

            let (should_repaint, dragging) = if let Some(running) = self.running.as_ref() {
                let mut pool = running.pool.borrow_mut();
                if let Some(vp) = pool.viewports.get_mut(&viewport_id)
                    && let (Some(egui_winit), Some(window)) = (&mut vp.egui_winit, &vp.window)
                {
                    let repaint = egui_winit.on_window_event(window, &event).repaint;
                    (repaint, egui_winit.is_any_pointer_button_down())
                } else {
                    (false, false)
                }
            } else {
                (false, false)
            };

            if should_repaint {
                let interval = match &event {
                    WindowEvent::CursorMoved { .. }
                    | WindowEvent::CursorEntered { .. }
                    | WindowEvent::CursorLeft { .. } => Some(if dragging {
                        MIN_FRAME_INTERVAL
                    } else {
                        HOVER_FRAME_INTERVAL
                    }),
                    WindowEvent::MouseWheel { .. } | WindowEvent::Touch(_) => {
                        Some(MIN_FRAME_INTERVAL)
                    }
                    _ => None,
                };
                self.schedule_repaint_at(Instant::now(), interval);
                self.pump_due_redraws(event_loop);
            } else {
                self.update_control_flow(event_loop);
            }
        });
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        with_event_loop_context(event_loop, || {
            self.pump_due_redraws(event_loop);
        });
    }

    fn exiting(&mut self, event_loop: &ActiveEventLoop) {
        with_event_loop_context(event_loop, || {
            self.teardown(event_loop);
        });
    }
}

fn create_gl_context(
    gl_display: &glutin::display::Display,
    gl_config: &glutin::config::Config,
    raw_window_handle: raw_window_handle::RawWindowHandle,
) -> Result<NotCurrentContext, glutin::error::Error> {
    let attempts = [
        ContextAttributesBuilder::new()
            .with_context_api(ContextApi::OpenGl(Some(Version::new(3, 3))))
            .build(Some(raw_window_handle)),
        ContextAttributesBuilder::new()
            .with_context_api(ContextApi::Gles(None))
            .build(Some(raw_window_handle)),
        ContextAttributesBuilder::new()
            .with_profile(GlProfile::Compatibility)
            .build(Some(raw_window_handle)),
    ];
    let mut last_err = None;
    for attrs in attempts {
        match unsafe { gl_display.create_context(gl_config, &attrs) } {
            Ok(ctx) => return Ok(ctx),
            Err(err) => last_err = Some(err),
        }
    }
    Err(last_err.unwrap_or_else(|| glutin::error::ErrorKind::BadContext.into()))
}

#[cfg(windows)]
fn wait_for_compositor() {
    unsafe {
        windows_sys::Win32::Graphics::Dwm::DwmFlush();
    }
}

#[cfg(not(windows))]
fn wait_for_compositor() {}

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

/// Cleanup guard for partially initialized GL objects during [`BatchedDraw::new`].
struct GlGuard<T, F: FnOnce(T)> {
    handle: Option<T>,
    delete: Option<F>,
}

impl<T: Copy, F: FnOnce(T)> GlGuard<T, F> {
    fn new(handle: T, delete: F) -> Self {
        Self {
            handle: Some(handle),
            delete: Some(delete),
        }
    }

    fn get(&self) -> T {
        self.handle.expect("live GL guard")
    }

    fn into_inner(mut self) -> T {
        self.delete = None;
        self.handle.take().expect("live GL guard")
    }
}

impl<T, F: FnOnce(T)> Drop for GlGuard<T, F> {
    fn drop(&mut self) {
        if let (Some(handle), Some(delete)) = (self.handle.take(), self.delete.take()) {
            delete(handle);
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
            let vs = GlGuard::new(gl.create_shader(glow::VERTEX_SHADER).ok()?, |s| {
                gl.delete_shader(s);
            });
            gl.shader_source(vs.get(), VERT);
            gl.compile_shader(vs.get());
            if !gl.get_shader_compile_status(vs.get()) {
                log::warn!(
                    "BatchedDraw vertex shader failed: {}",
                    gl.get_shader_info_log(vs.get())
                );
                return None;
            }

            let fs = GlGuard::new(gl.create_shader(glow::FRAGMENT_SHADER).ok()?, |s| {
                gl.delete_shader(s);
            });
            gl.shader_source(fs.get(), FRAG);
            gl.compile_shader(fs.get());
            if !gl.get_shader_compile_status(fs.get()) {
                log::warn!(
                    "BatchedDraw fragment shader failed: {}",
                    gl.get_shader_info_log(fs.get())
                );
                return None;
            }

            let program = GlGuard::new(gl.create_program().ok()?, |p| {
                gl.delete_program(p);
            });
            gl.attach_shader(program.get(), vs.get());
            gl.attach_shader(program.get(), fs.get());
            gl.link_program(program.get());
            gl.detach_shader(program.get(), vs.get());
            gl.detach_shader(program.get(), fs.get());
            drop(vs);
            drop(fs);
            if !gl.get_program_link_status(program.get()) {
                log::warn!(
                    "BatchedDraw program link failed: {}",
                    gl.get_program_info_log(program.get())
                );
                return None;
            }

            let u_screen_size = gl.get_uniform_location(program.get(), "u_screen_size")?;
            let u_sampler = gl.get_uniform_location(program.get(), "u_sampler")?;

            let vao = GlGuard::new(gl.create_vertex_array().ok()?, |v| {
                gl.delete_vertex_array(v);
            });
            let vbo = GlGuard::new(gl.create_buffer().ok()?, |b| {
                gl.delete_buffer(b);
            });
            let ebo = GlGuard::new(gl.create_buffer().ok()?, |b| {
                gl.delete_buffer(b);
            });

            gl.bind_vertex_array(Some(vao.get()));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo.get()));
            gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(ebo.get()));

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
                program: program.into_inner(),
                u_screen_size,
                u_sampler,
                vao: vao.into_inner(),
                vbo: vbo.into_inner(),
                ebo: ebo.into_inner(),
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
    use std::sync::atomic::AtomicUsize;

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

    #[test]
    fn swap_interval_is_nonblocking_on_wayland_and_windows() {
        let wayland = select_swap_pacing(true, true, false);
        assert_eq!(wayland.swap_interval, SwapInterval::DontWait);
        assert!(!wayland.pace_with_compositor);

        let windows = select_swap_pacing(true, false, true);
        assert_eq!(windows.swap_interval, SwapInterval::DontWait);
        assert!(windows.pace_with_compositor);

        let x11_or_mac = select_swap_pacing(true, false, false);
        assert_eq!(
            x11_or_mac.swap_interval,
            SwapInterval::Wait(NonZeroU32::MIN)
        );
        assert!(!x11_or_mac.pace_with_compositor);

        let no_vsync = select_swap_pacing(false, false, false);
        assert_eq!(no_vsync.swap_interval, SwapInterval::DontWait);
        assert!(!no_vsync.pace_with_compositor);
    }

    #[test]
    fn swap_failure_invalidates_hash_and_keeps_force_present() {
        let mut last_hash = Some(42);
        let mut force_present = false;

        let err = record_swap_outcome(
            Err("lost surface"),
            Some(99),
            &mut last_hash,
            &mut force_present,
        );
        assert!(err.is_err());
        assert_eq!(last_hash, None);
        assert!(force_present);

        let ok = record_swap_outcome::<()>(Ok(()), Some(99), &mut last_hash, &mut force_present);
        assert!(ok.is_ok());
        assert_eq!(last_hash, Some(99));
        assert!(!force_present);
    }

    #[test]
    fn external_repaint_wakes_even_after_zero_delay_hover_pass() {
        let ctx = egui::Context::default();
        let external_wakes = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&external_wakes);
        ctx.set_repaint_observer(move |info| {
            if IN_UI_PASS.with(Cell::get) {
                if !info.delay.is_zero() {
                    PASS_MIN_NONZERO_DELAY.with(|cell| {
                        let cur = cell.get();
                        cell.set(Some(cur.map_or(info.delay, |prev| prev.min(info.delay))));
                    });
                }
                return;
            }
            counter.fetch_add(1, Ordering::SeqCst);
        });

        PASS_MIN_NONZERO_DELAY.with(|cell| cell.set(None));
        let mut output = {
            let _ui = UiPassGuard::set(true);
            ctx.run_ui(egui::RawInput::default(), |ui| {
                // Simulate hover triggering a zero-delay settle repaint plus a
                // timed tooltip repaint in the same UI pass.
                ui.ctx().request_repaint();
                ui.ctx().request_repaint_after(Duration::from_millis(500));
            })
        };
        output.textures_delta.clear();
        assert_eq!(external_wakes.load(Ordering::SeqCst), 0);
        assert_eq!(
            PASS_MIN_NONZERO_DELAY.with(Cell::take),
            Some(Duration::from_millis(500))
        );

        // Even though egui's internal `repaint_delay` is already `Duration::ZERO`,
        // an external wake from the UI thread OR a background thread must still fire.
        ctx.request_repaint();
        assert_eq!(external_wakes.load(Ordering::SeqCst), 1);

        let bg_ctx = ctx.clone();
        std::thread::spawn(move || bg_ctx.request_repaint())
            .join()
            .expect("background thread");
        assert_eq!(external_wakes.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn window_settings_round_trip_preserves_other_keys_in_app_ron() {
        let dir =
            std::env::temp_dir().join(format!("spotifast-runner-ron-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("app.ron");

        let saved_window = "(normal_geometry:(outer_position_pixels:Some((x:120.0,y:80.0)),scale_factor:1.0,inner_size_points:(x:1100.0,y:720.0),zoom_factor:Some(1.0)),fullscreen:false,maximized:false)";
        let mut initial = HashMap::new();
        initial.insert(STORAGE_WINDOW_KEY.to_owned(), saved_window.to_owned());
        initial.insert("other_key".to_owned(), "keep_me".to_owned());
        std::fs::write(
            &path,
            ron::Options::default()
                .to_string_pretty(&initial, ron::ser::PrettyConfig::new())
                .expect("serialize"),
        )
        .expect("write initial app.ron");

        let loaded = load_window_settings(&path).expect("loaded saved window settings");
        assert_eq!(loaded.inner_size_points(), egui::vec2(1100.0, 720.0));

        // Write back via off-thread helper and confirm unrelated keys survive.
        let save_path = path.clone();
        std::thread::spawn(move || save_window_settings_off_thread(&save_path, &loaded))
            .join()
            .expect("save thread");

        let reloaded_map = read_ron_map(&path);
        assert_eq!(
            reloaded_map.get("other_key").map(String::as_str),
            Some("keep_me")
        );
        let reloaded = load_window_settings(&path).expect("reloaded window settings");
        assert_eq!(reloaded.inner_size_points(), egui::vec2(1100.0, 720.0));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn graphics_errors_trigger_fastframe_recovery_dialog_classification() {
        let opengl = eframe::Error::OpenGL(egui_glow::PainterError::from(
            "egui_glow requires opengl 2.0+".to_owned(),
        ));
        assert!(fastframe_graphics::is_graphics_failure(&opengl));

        let glutin = eframe::Error::Glutin(glutin::error::ErrorKind::BadContext.into());
        assert!(fastframe_graphics::is_graphics_failure(&glutin));

        let no_configs = eframe::Error::NoGlutinConfigs(
            ConfigTemplateBuilder::new().build(),
            Box::from("no configs"),
        );
        assert!(fastframe_graphics::is_graphics_failure(&no_configs));
    }

    #[test]
    fn child_repaint_deadlines_survive_when_root_has_no_deadline_or_suppresses_hover() {
        // Root requested nothing, child requested a timed wake: must survive.
        assert_eq!(
            resolve_pass_repaint_delay(None, Some(Duration::from_millis(220)), None, false, false),
            Some(Duration::from_millis(220))
        );
        assert_eq!(
            resolve_pass_repaint_delay(None, None, Some(Duration::from_millis(150)), false, false),
            Some(Duration::from_millis(150))
        );

        // Passive hover zero-delay settle bounce on root is suppressed when alone,
        // while preserving any child or observed timed deadline.
        assert_eq!(
            resolve_pass_repaint_delay(Some(Duration::ZERO), None, None, true, false),
            None
        );
        assert_eq!(
            resolve_pass_repaint_delay(
                Some(Duration::ZERO),
                Some(Duration::from_millis(220)),
                Some(Duration::from_millis(500)),
                true,
                false
            ),
            Some(Duration::from_millis(220))
        );

        // Active animation keeps root's zero-delay request intact.
        assert_eq!(
            resolve_pass_repaint_delay(
                Some(Duration::ZERO),
                Some(Duration::from_millis(220)),
                None,
                true,
                true
            ),
            Some(Duration::ZERO)
        );
    }

    #[test]
    fn visualizer_animation_bypasses_interactive_60fps_clamp() {
        // 144 Hz visualizer (~6.9 ms) and Uncapped (0 ms) must not be clamped to 16 ms.
        assert_eq!(
            interactive_min_interval(Duration::from_millis(7), true),
            None
        );
        assert_eq!(interactive_min_interval(Duration::ZERO, true), None);

        // Interactive UI without an active visualizer stays capped at 60 FPS (16 ms).
        assert_eq!(
            interactive_min_interval(Duration::from_millis(4), false),
            Some(MIN_FRAME_INTERVAL)
        );
        assert_eq!(
            interactive_min_interval(Duration::ZERO, false),
            Some(MIN_FRAME_INTERVAL)
        );
        assert_eq!(
            interactive_min_interval(Duration::from_millis(50), false),
            None
        );
    }

    #[test]
    fn headless_immediate_child_input_runs_nested_without_root_collision() {
        let ctx = egui::Context::default();
        ctx.set_embed_viewports(false);
        let child_id = ViewportId::from_hash_of("headless-child-test");
        let child_ran = Arc::new(AtomicBool::new(false));
        let child_ran_flag = Arc::clone(&child_ran);

        egui::Context::set_immediate_viewport_renderer(move |egui_ctx, mut immediate| {
            let mut input = egui::RawInput {
                viewport_id: immediate.ids.this,
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(200.0, 100.0),
                )),
                ..Default::default()
            };
            input
                .viewports
                .insert(immediate.ids.this, ViewportInfo::default());
            let mut out = egui_ctx.run_ui(input, |ui| {
                (immediate.viewport_ui_cb)(ui);
            });
            out.textures_delta.clear();
        });

        let mut root_out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let result = ui.ctx().show_viewport_immediate(
                child_id,
                ViewportBuilder::default().with_inner_size([200.0, 100.0]),
                |child_ui, _| {
                    child_ran_flag.store(true, Ordering::SeqCst);
                    child_ui.label("child");
                    42usize
                },
            );
            assert_eq!(result, 42);
        });
        root_out.textures_delta.clear();
        assert!(child_ran.load(Ordering::SeqCst));
    }
}
