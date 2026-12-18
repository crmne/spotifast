//! Checks saved window positions before restoring them.
//!
//! eframe already places the window on-screen. The session can still refer
//! to a monitor that was unplugged, so check before moving the window there.

/// Why a Wayland window cannot be kept above others from the app, and what
/// to do instead.
pub fn on_top_unavailable(locale: crate::i18n::Locale) -> std::borrow::Cow<'static, str> {
    use crate::i18n::gettext;
    gettext(
        locale,
        "On Wayland, use your desktop's Keep Above shortcut or window rule.",
    )
}

/// The download guide, which documents the OpenGL 2.0 requirement and is
/// the help page the no-window dialog offers.
pub const DOWNLOAD_PAGE: &str = "https://spotifast.rocks/download/";

/// The dialog fastframe-graphics shows when no window could open, in the
/// interface language: Windows on ARM is pointed at Microsoft's
/// compatibility pack, where its OpenGL comes from; anything else at the
/// graphics driver and the download guide.
pub fn no_window_dialog(
    locale: crate::i18n::Locale,
    trouble: &fastframe_graphics::Trouble<'_>,
) -> fastframe_graphics::Dialog {
    use crate::i18n::gettext;
    let english = fastframe_graphics::Dialog::english(trouble);
    fastframe_graphics::Dialog {
        title: gettext(locale, "Spotifast cannot open its window").into_owned(),
        body: no_window_body(locale, trouble.cause, trouble.help_url)
            .unwrap_or_else(|| english.body.clone()),
        open_label: gettext(locale, "Open page").into_owned(),
        close_label: gettext(locale, "Close").into_owned(),
        ..english
    }
}

/// The dialog's explanation for `cause`, or `None` for a cause fastframe
/// added later, which keeps fastframe's English.
fn no_window_body(
    locale: crate::i18n::Locale,
    cause: fastframe_graphics::Cause,
    help_url: Option<&str>,
) -> Option<String> {
    use crate::i18n::gettext;
    Some(match cause {
        fastframe_graphics::Cause::WindowsOnArm => gettext(
            locale,
            "On Windows on ARM, the OpenGL that Spotifast draws with comes from Microsoft's OpenCL, OpenGL & Vulkan Compatibility Pack. Open its Microsoft Store page to install or repair it?",
        )
        .into_owned(),
        fastframe_graphics::Cause::NoGraphicsDriver => gettext(
            locale,
            // Translators: Keep {url} exactly as written. It becomes the address
            // of the Spotifast download page.
            "Spotifast needs a graphics driver with OpenGL 2.0 or newer, and this PC or virtual machine does not provide one. Install the graphics driver, or turn on GPU acceleration for the virtual machine. Open {url} to read more?",
        )
        .replace("{url}", help_url.unwrap_or(DOWNLOAD_PAGE)),
        _ => return None,
    })
}

/// Minimize the active window without leaving egui's macOS viewport flag stale
/// when the user later restores it from the Dock.
pub fn minimize_window(ctx: &egui::Context) {
    #[cfg(target_os = "macos")]
    {
        use objc2::{MainThreadMarker, sel};
        use objc2_app_kit::NSApplication;
        use objc2_foundation::NSObjectNSDelayedPerforming;

        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let app = NSApplication::sharedApplication(mtm);
        let window = app.currentEvent().and_then(|event| event.window(mtm));
        if let Some(window) = window.or_else(|| app.keyWindow()) {
            // Let egui finish this frame before AppKit minimizes the window.
            // SAFETY: NSWindow's selector takes one optional sender argument.
            unsafe {
                window.performSelector_withObject_afterDelay(sel!(miniaturize:), None, 0.0);
            }
        }
    }
    #[cfg(not(target_os = "macos"))]
    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
    #[cfg(target_os = "macos")]
    let _ = ctx;
}

/// The active backend matters: a Wayland session can also host X11 windows.
/// winit's Wayland backend cannot change a window's stacking level.
pub fn supports_window_level(display: raw_window_handle::RawDisplayHandle) -> bool {
    !matches!(display, raw_window_handle::RawDisplayHandle::Wayland(_))
}

/// Whether the mini player can keep its window without a taskbar entry.
/// Windows and X11 can; Wayland has no protocol for it, and macOS has the
/// Dock instead of a taskbar.
pub fn supports_hiding_from_taskbar(display: raw_window_handle::RawDisplayHandle) -> bool {
    use raw_window_handle::RawDisplayHandle;
    matches!(
        display,
        RawDisplayHandle::Windows(_) | RawDisplayHandle::Xlib(_) | RawDisplayHandle::Xcb(_)
    )
}

/// Keeps an X11 window out of the taskbar with `_NET_WM_STATE_SKIP_TASKBAR`.
///
/// winit can only do this on Windows, so this asks the window manager
/// directly. A window that is not mapped yet carries the state in its
/// property, which the window manager reads when it maps the window; a
/// mapped one asks the window manager, as EWMH requires. Any other handle is
/// left alone.
#[cfg(target_os = "linux")]
pub fn skip_x11_taskbar(window: raw_window_handle::RawWindowHandle) {
    use raw_window_handle::RawWindowHandle;
    let window = match window {
        RawWindowHandle::Xlib(handle) => match u32::try_from(handle.window) {
            Ok(window) => window,
            Err(_) => return,
        },
        RawWindowHandle::Xcb(handle) => handle.window.get(),
        _ => return,
    };
    if let Err(error) = x11::skip_taskbar(window) {
        log::warn!("could not hide the mini player from the taskbar: {error}");
    }
}

#[cfg(target_os = "linux")]
mod x11 {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{
        AtomEnum, ClientMessageEvent, ConnectionExt as _, EventMask, MapState, PropMode,
    };
    use x11rb::wrapper::ConnectionExt as _;

    /// `_NET_WM_STATE_ADD` in a `_NET_WM_STATE` client message.
    const ADD: u32 = 1;
    /// The request comes from an ordinary application.
    const FROM_APPLICATION: u32 = 1;

    pub(super) fn skip_taskbar(window: u32) -> Result<(), Box<dyn std::error::Error>> {
        let (connection, screen) = x11rb::connect(None)?;
        let root = connection.setup().roots[screen].root;
        let state = connection
            .intern_atom(false, b"_NET_WM_STATE")?
            .reply()?
            .atom;
        let skip = connection
            .intern_atom(false, b"_NET_WM_STATE_SKIP_TASKBAR")?
            .reply()?
            .atom;
        let mapped =
            connection.get_window_attributes(window)?.reply()?.map_state != MapState::UNMAPPED;
        if mapped {
            let event = ClientMessageEvent::new(32, window, state, message_data(skip));
            connection.send_event(
                false,
                root,
                EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
                event,
            )?;
        } else {
            connection.change_property32(
                PropMode::APPEND,
                window,
                state,
                AtomEnum::ATOM,
                &[skip],
            )?;
        }
        connection.flush()?;
        Ok(())
    }

    /// The `_NET_WM_STATE` request that adds one state.
    pub(super) fn message_data(atom: u32) -> [u32; 5] {
        [ADD, atom, 0, FROM_APPLICATION, 0]
    }
}

/// The main window's smallest size with no side panel open. The page and
/// its top bar fit beside the narrowest sidebar from here.
pub const MAIN_MIN_SIZE: [f32; 2] = [760.0, 520.0];

/// A remembered main window size to open at, or `None` for the default. Under
/// the minimum is not a size anyone chose, since the window cannot be dragged
/// that small, and opening at it leaves a window too small to find (#704).
pub fn usable_size(size: Option<[f32; 2]>) -> Option<[f32; 2]> {
    size.filter(|size| size[0] >= MAIN_MIN_SIZE[0] && size[1] >= MAIN_MIN_SIZE[1])
}

/// The size, in egui points at egui's `zoom`, to give back a main window
/// whose inner size `inner` the system left under the minimum, or `None`
/// when it is not. Windows does this when the monitor the window was on goes
/// away: it moves the window to another one at a size far under its minimum,
/// which no drag could make, so it is too small to find or use (#704). Only
/// the edges under the minimum grow; a size of zero is a window not shown.
pub fn refit_size(inner: egui::Vec2, zoom: f32) -> Option<egui::Vec2> {
    let size = inner * zoom;
    let min = egui::Vec2::from(MAIN_MIN_SIZE);
    // A point of slack for rounding between physical pixels and points.
    let under = size.x < min.x - 1.0 || size.y < min.y - 1.0;
    (under && size.x > 0.0 && size.y > 0.0).then(|| size.max(min) / zoom)
}

static FIXED_SIZE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the main window keeps one size it was given, as demo shots ask,
/// so the interface must not raise its minimum.
pub fn fixed_size() -> bool {
    FIXED_SIZE.load(std::sync::atomic::Ordering::Relaxed)
}

/// Pins the main window to the size it is created with.
pub fn set_fixed_size(on: bool) {
    FIXED_SIZE.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Whether the window is completely hidden behind other opaque windows,
/// minimised, invisible, or cloaked (for instance on another virtual desktop).
///
/// macOS, X11 and Wayland report occlusion through winit's `Occluded` event;
/// Windows does not, so this walks the desktop's Z-order above the window
/// conservatively (skipping layered/transparent/shaped windows and insetting
/// non-maximised rounded corners). Non-Windows targets always return `false`
/// here and rely on `ViewportInfo::occluded`.
pub fn is_window_occluded(window: raw_window_handle::RawWindowHandle) -> bool {
    #[cfg(windows)]
    {
        win_occlusion::is_occluded(window)
    }
    #[cfg(not(windows))]
    {
        let _ = window;
        false
    }
}

/// Maximum number of uncovered rectangle fragments tracked while subtracting
/// covering windows. Exceeding this bails out conservatively (`false`) so
/// worst-case work stays bounded.
#[cfg(any(windows, test))]
const MAX_OCCLUSION_PIECES: usize = 64;

/// Integer screen rectangle with half-open bounds `[left, right) x [top, bottom)`.
#[cfg(any(windows, test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ScreenRect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[cfg(any(windows, test))]
impl ScreenRect {
    const fn is_empty(self) -> bool {
        self.left >= self.right || self.top >= self.bottom
    }

    fn intersect(self, other: Self) -> Option<Self> {
        let rect = Self {
            left: self.left.max(other.left),
            top: self.top.max(other.top),
            right: self.right.min(other.right),
            bottom: self.bottom.min(other.bottom),
        };
        (!rect.is_empty()).then_some(rect)
    }

    fn inset(self, margin: i32) -> Self {
        Self {
            left: self.left.saturating_add(margin),
            top: self.top.saturating_add(margin),
            right: self.right.saturating_sub(margin),
            bottom: self.bottom.saturating_sub(margin),
        }
    }

    /// Pushes the parts of `self` not covered by `cover` into `out`.
    fn subtract(self, cover: Self, out: &mut Vec<Self>) {
        let Some(hit) = self.intersect(cover) else {
            out.push(self);
            return;
        };
        let strips = [
            Self {
                left: self.left,
                top: self.top,
                right: self.right,
                bottom: hit.top,
            },
            Self {
                left: self.left,
                top: hit.bottom,
                right: self.right,
                bottom: self.bottom,
            },
            Self {
                left: self.left,
                top: hit.top,
                right: hit.left,
                bottom: hit.bottom,
            },
            Self {
                left: hit.right,
                top: hit.top,
                right: self.right,
                bottom: hit.bottom,
            },
        ];
        for strip in strips {
            if !strip.is_empty() {
                out.push(strip);
            }
        }
    }
}

/// Returns `true` when every pixel of `target` is covered by the union of
/// `covers`.
#[cfg(any(windows, test))]
fn rect_covered_by(target: ScreenRect, covers: impl IntoIterator<Item = ScreenRect>) -> bool {
    if target.is_empty() {
        return true;
    }
    let mut uncovered = vec![target];
    let mut next = Vec::new();
    for cover in covers {
        if cover.is_empty() {
            continue;
        }
        next.clear();
        for piece in &uncovered {
            piece.subtract(cover, &mut next);
            if next.len() > MAX_OCCLUSION_PIECES {
                return false;
            }
        }
        if next.is_empty() {
            return true;
        }
        std::mem::swap(&mut uncovered, &mut next);
    }
    uncovered.is_empty()
}

#[cfg(windows)]
mod win_occlusion {
    use super::{ScreenRect, rect_covered_by};
    use raw_window_handle::RawWindowHandle;
    use windows_sys::Win32::Foundation::{HWND, RECT};
    use windows_sys::Win32::Graphics::Dwm::{
        DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
    };
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, GetWindowRgnBox, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
        RGN_ERROR,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GA_ROOT, GW_HWNDNEXT, GWL_EXSTYLE, GetAncestor, GetForegroundWindow,
        GetLayeredWindowAttributes, GetTopWindow, GetWindow, GetWindowLongW, GetWindowRect,
        IsIconic, IsWindowVisible, IsZoomed, LWA_ALPHA, LWA_COLORKEY, WS_EX_LAYERED,
        WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
    };

    /// Safety cap on how many top-level Z-order windows we inspect before
    /// reaching the target. Windows desktops routinely keep hundreds of hidden
    /// system/helper HWNDs in the list, and walking top-down reaches real
    /// covering windows first.
    const MAX_ZORDER_STEPS: usize = 2048;
    /// Margin inset from non-maximised, non-fullscreen covering windows so
    /// Windows 11 rounded corners never cause a false positive.
    const ROUNDED_CORNER_MARGIN: i32 = 12;

    fn to_screen_rect(rect: RECT) -> ScreenRect {
        ScreenRect {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        }
    }

    fn is_cloaked(hwnd: HWND) -> Option<bool> {
        let mut cloaked: u32 = 0;
        let hr = unsafe {
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED as u32,
                (&raw mut cloaked).cast(),
                std::mem::size_of::<u32>() as u32,
            )
        };
        (hr == 0).then_some(cloaked != 0)
    }

    fn window_bounds(hwnd: HWND) -> Option<ScreenRect> {
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        let hr = unsafe {
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS as u32,
                (&raw mut rect).cast(),
                std::mem::size_of::<RECT>() as u32,
            )
        };
        if hr == 0 {
            return Some(to_screen_rect(rect));
        }
        let ok = unsafe { GetWindowRect(hwnd, &raw mut rect) };
        (ok != 0).then(|| to_screen_rect(rect))
    }

    fn fills_monitor(hwnd: HWND, bounds: ScreenRect) -> bool {
        let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
        if monitor.is_null() {
            return false;
        }
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            rcMonitor: RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            rcWork: RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            dwFlags: 0,
        };
        if unsafe { GetMonitorInfoW(monitor, &raw mut info) } == 0 {
            return false;
        }
        let mon = to_screen_rect(info.rcMonitor);
        bounds.left <= mon.left
            && bounds.top <= mon.top
            && bounds.right >= mon.right
            && bounds.bottom >= mon.bottom
    }

    fn is_opaque_occluder(hwnd: HWND) -> bool {
        if unsafe { IsWindowVisible(hwnd) } == 0 || unsafe { IsIconic(hwnd) } != 0 {
            return false;
        }
        let ex = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32;
        // Skip transparent/click-through overlays, tool windows, and
        // DirectComposition windows without a GDI redirection bitmap (which
        // can present transparent content without `WS_EX_LAYERED`).
        if ex & (WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP) != 0 {
            return false;
        }
        // If DWM cannot report cloaking (or says it is cloaked), skip it.
        if is_cloaked(hwnd) != Some(false) {
            return false;
        }
        if ex & WS_EX_LAYERED != 0 {
            let mut alpha: u8 = 0;
            let mut flags: u32 = 0;
            let ok = unsafe {
                GetLayeredWindowAttributes(
                    hwnd,
                    std::ptr::null_mut(),
                    &raw mut alpha,
                    &raw mut flags,
                )
            };
            // Per-pixel alpha (`UpdateLayeredWindow`) fails here, colour-keyed
            // windows have holes, and alpha < 255 is translucent.
            if ok == 0 || (flags & LWA_COLORKEY) != 0 || ((flags & LWA_ALPHA) != 0 && alpha < 255) {
                return false;
            }
        }
        let mut rgn = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        // Skip shaped windows with a custom window region.
        if unsafe { GetWindowRgnBox(hwnd, &raw mut rgn) } != RGN_ERROR {
            return false;
        }
        // Note: Win32 exposes no public query for another process's
        // `DwmEnableBlurBehindWindow` alpha state without `WS_EX_LAYERED` or
        // `WS_EX_NOREDIRECTIONBITMAP`; rejecting all non-layered windows would
        // defeat normal occlusion detection, so that rare case is accepted.
        true
    }

    pub(super) fn is_occluded(handle: RawWindowHandle) -> bool {
        let RawWindowHandle::Win32(win32) = handle else {
            return false;
        };
        let hwnd = win32.hwnd.get() as HWND;
        if hwnd.is_null() {
            return false;
        }
        if unsafe { IsWindowVisible(hwnd) } == 0 || unsafe { IsIconic(hwnd) } != 0 {
            return true;
        }
        if is_cloaked(hwnd) == Some(true) {
            return true;
        }
        if unsafe { GetForegroundWindow() } == hwnd {
            return false;
        }
        // Only walk top-level windows, which are the siblings `GetTopWindow`
        // visits. A child HWND would never be encountered in that list.
        if unsafe { GetAncestor(hwnd, GA_ROOT) } != hwnd {
            return false;
        }
        let Some(target) = window_bounds(hwnd) else {
            return false;
        };
        if target.is_empty() {
            return false;
        }

        // Walk top-down from the highest Z-order window until we reach `hwnd`.
        // This reaches real covering windows (like a maximised browser) in a
        // handful of steps and short-circuits as soon as `target` is covered,
        // instead of wading through hundreds of hidden bottom-of-stack HWNDs.
        let mut cur = unsafe { GetTopWindow(std::ptr::null_mut()) };
        let mut steps = 0;
        let covers = std::iter::from_fn(move || {
            while !cur.is_null() && cur != hwnd && steps < MAX_ZORDER_STEPS {
                steps += 1;
                let candidate = cur;
                cur = unsafe { GetWindow(candidate, GW_HWNDNEXT) };
                if is_opaque_occluder(candidate)
                    && let Some(mut cover) = window_bounds(candidate)
                    && target.intersect(cover).is_some()
                {
                    if unsafe { IsZoomed(candidate) } == 0 && !fills_monitor(candidate, cover) {
                        cover = cover.inset(ROUNDED_CORNER_MARGIN);
                    }
                    if !cover.is_empty() {
                        return Some(cover);
                    }
                }
            }
            None
        });
        rect_covered_by(target, covers) && unsafe { GetForegroundWindow() } != hwnd
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_window_points_arm_at_the_store_pack_and_others_at_the_guide() {
        use fastframe_graphics::{Cause, Trouble};
        let english = crate::i18n::Locale::English;
        let details = "egui_glow requires opengl 2.0+";
        let arm = no_window_dialog(
            english,
            &Trouble::new(
                "Spotifast",
                Cause::WindowsOnArm,
                details,
                Some(DOWNLOAD_PAGE),
            ),
        );
        assert!(arm.body.contains("Compatibility Pack"));
        assert!(
            arm.link
                .as_deref()
                .is_some_and(|link| link.starts_with("ms-windows-store:"))
        );

        let x64 = no_window_dialog(
            english,
            &Trouble::new(
                "Spotifast",
                Cause::NoGraphicsDriver,
                details,
                Some(DOWNLOAD_PAGE),
            ),
        );
        assert_eq!(x64.title, "Spotifast cannot open its window");
        assert_eq!(x64.link.as_deref(), Some(DOWNLOAD_PAGE));
        assert!(x64.body.contains("OpenGL 2.0"));
        assert!(x64.body.contains("virtual machine"));
        assert!(x64.body.contains(DOWNLOAD_PAGE));
        assert!(!x64.body.contains("{url}"));
        assert_eq!(
            (x64.open_label.as_str(), x64.close_label.as_str()),
            ("Open page", "Close")
        );
    }

    #[test]
    fn only_the_wayland_backend_lacks_window_level_control() {
        use raw_window_handle::{
            RawDisplayHandle, WaylandDisplayHandle, XcbDisplayHandle, XlibDisplayHandle,
        };
        let wayland = WaylandDisplayHandle::new(std::ptr::NonNull::dangling());
        assert!(!supports_window_level(RawDisplayHandle::Wayland(wayland)));
        assert!(supports_window_level(RawDisplayHandle::Xlib(
            XlibDisplayHandle::new(None, 0)
        )));
        assert!(supports_window_level(RawDisplayHandle::Xcb(
            XcbDisplayHandle::new(None, 0)
        )));
    }

    #[test]
    fn only_windows_and_x11_can_hide_the_mini_player_from_the_taskbar() {
        use raw_window_handle::{
            AppKitDisplayHandle, RawDisplayHandle, WaylandDisplayHandle, WindowsDisplayHandle,
            XcbDisplayHandle, XlibDisplayHandle,
        };
        let wayland = WaylandDisplayHandle::new(std::ptr::NonNull::dangling());
        assert!(!supports_hiding_from_taskbar(RawDisplayHandle::Wayland(
            wayland
        )));
        assert!(!supports_hiding_from_taskbar(RawDisplayHandle::AppKit(
            AppKitDisplayHandle::new()
        )));
        assert!(supports_hiding_from_taskbar(RawDisplayHandle::Windows(
            WindowsDisplayHandle::new()
        )));
        assert!(supports_hiding_from_taskbar(RawDisplayHandle::Xlib(
            XlibDisplayHandle::new(None, 0)
        )));
        assert!(supports_hiding_from_taskbar(RawDisplayHandle::Xcb(
            XcbDisplayHandle::new(None, 0)
        )));
    }

    /// EWMH's layout: add, the state, no second state, from an application.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_skip_taskbar_request_adds_one_state_as_an_application() {
        assert_eq!(x11::message_data(42), [1, 42, 0, 1, 0]);
    }

    /// Needs an X server (`DISPLAY`), so it is not part of the ordinary
    /// suite. The window is never mapped, so nothing appears on screen.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "needs an X server"]
    fn an_unmapped_x11_window_keeps_its_states_and_skips_the_taskbar() {
        use x11rb::connection::Connection;
        use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, CreateWindowAux, WindowClass};
        use x11rb::wrapper::ConnectionExt as _;

        let (connection, screen) = x11rb::connect(None).expect("an X server");
        let root = connection.setup().roots[screen].root;
        let window = connection.generate_id().unwrap();
        connection
            .create_window(
                0,
                window,
                root,
                0,
                0,
                1,
                1,
                0,
                WindowClass::INPUT_OUTPUT,
                0,
                &CreateWindowAux::new(),
            )
            .unwrap();
        let atom = |name: &[u8]| {
            connection
                .intern_atom(false, name)
                .unwrap()
                .reply()
                .unwrap()
                .atom
        };
        let state = atom(b"_NET_WM_STATE");
        let above = atom(b"_NET_WM_STATE_ABOVE");
        let skip = atom(b"_NET_WM_STATE_SKIP_TASKBAR");
        connection
            .change_property32(
                x11rb::protocol::xproto::PropMode::REPLACE,
                window,
                state,
                AtomEnum::ATOM,
                &[above],
            )
            .unwrap();
        connection.flush().unwrap();

        x11::skip_taskbar(window).unwrap();

        let states: Vec<u32> = connection
            .get_property(false, window, state, AtomEnum::ATOM, 0, 16)
            .unwrap()
            .reply()
            .unwrap()
            .value32()
            .unwrap()
            .collect();
        connection.destroy_window(window).unwrap();
        connection.flush().unwrap();
        assert_eq!(states, vec![above, skip]);
    }

    /// A main window left far under its minimum, as Windows leaves one after
    /// its monitor goes away (#704), grows back to the minimum on the edges
    /// that are short; one at or above it is left alone.
    #[test]
    fn a_window_left_under_the_minimum_grows_back_to_it() {
        use egui::vec2;
        let min = vec2(MAIN_MIN_SIZE[0], MAIN_MIN_SIZE[1]);
        assert_eq!(refit_size(vec2(247.0, 261.0), 1.0), Some(min));
        assert_eq!(
            refit_size(vec2(1240.0, 261.0), 1.0),
            Some(vec2(1240.0, MAIN_MIN_SIZE[1]))
        );
        // egui's zoom shrinks the points the window is measured in.
        assert_eq!(refit_size(vec2(200.0, 200.0), 2.0), Some(min / 2.0));
        assert_eq!(refit_size(min / 2.0, 2.0), None);
        for size in [min, min - vec2(0.5, 0.5), vec2(1240.0, 800.0)] {
            assert_eq!(refit_size(size, 1.0), None);
        }
        // Nothing to grow when the window reports no size at all.
        assert_eq!(refit_size(egui::Vec2::ZERO, 1.0), None);
    }

    /// A remembered size under the minimum is not one anyone chose, since the
    /// window cannot be dragged that small. It is not restored, so the window
    /// opens at its default size instead.
    #[test]
    fn a_remembered_size_below_the_minimum_is_not_restored() {
        assert_eq!(usable_size(Some([64.0, 64.0])), None);
        assert_eq!(usable_size(Some([MAIN_MIN_SIZE[0] - 1.0, 800.0])), None);
        assert_eq!(usable_size(Some([1240.0, MAIN_MIN_SIZE[1] - 1.0])), None);
        assert_eq!(usable_size(None), None);
        for size in [MAIN_MIN_SIZE, [1240.0, 800.0], [1920.0, 1129.0]] {
            assert_eq!(usable_size(Some(size)), Some(size));
        }
    }

    #[test]
    fn occlusion_rect_subtraction_tracks_full_and_partial_coverage() {
        let target = ScreenRect {
            left: 100,
            top: 100,
            right: 500,
            bottom: 400,
        };
        assert!(!rect_covered_by(target, []));
        // Single covering window (exact match and larger).
        assert!(rect_covered_by(target, [target]));
        assert!(rect_covered_by(
            target,
            [ScreenRect {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            }]
        ));
        // One-pixel sliver uncovered on the right edge.
        assert!(!rect_covered_by(
            target,
            [ScreenRect {
                left: 0,
                top: 0,
                right: 499,
                bottom: 1080,
            }]
        ));
        // Two side-by-side tiled windows cover the whole target.
        assert!(rect_covered_by(
            target,
            [
                ScreenRect {
                    left: 0,
                    top: 0,
                    right: 300,
                    bottom: 1080,
                },
                ScreenRect {
                    left: 300,
                    top: 0,
                    right: 1920,
                    bottom: 1080,
                },
            ]
        ));
        // Rounded-corner inset leaves a barely-aligned floating window non-occluding.
        let barely = target.inset(12);
        assert!(!rect_covered_by(target, [barely]));
        let generous = ScreenRect {
            left: target.left - 12,
            top: target.top - 12,
            right: target.right + 12,
            bottom: target.bottom + 12,
        }
        .inset(12);
        assert!(rect_covered_by(target, [generous]));
    }

    #[test]
    fn occlusion_caps_fragment_growth_conservatively() {
        let target = ScreenRect {
            left: 0,
            top: 0,
            right: 1000,
            bottom: 1000,
        };
        // Punch many small interior holes to force fragment splitting past the
        // cap, then append the full target as the final cover. With the cap,
        // `rect_covered_by` must exit early with `false` before consuming that
        // final cover; without the cap it would return `true`.
        let covers = (0..40)
            .map(|i| ScreenRect {
                left: 10 + i * 20,
                top: 10 + i * 20,
                right: 20 + i * 20,
                bottom: 20 + i * 20,
            })
            .chain(std::iter::once(target));
        assert!(!rect_covered_by(target, covers));
    }

    #[test]
    fn non_windows_handles_never_report_win32_occlusion() {
        use raw_window_handle::{RawWindowHandle, XlibWindowHandle};
        assert!(!is_window_occluded(RawWindowHandle::Xlib(
            XlibWindowHandle::new(1)
        )));
    }
}
