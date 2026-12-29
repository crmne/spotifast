//! The macOS desktop widgets' side of the app.
//!
//! WidgetKit speaks Swift only, so a small Swift library in the app bundle
//! (packaging/macos/widget) writes the song where the widgets read it. A build
//! without that library has no widgets, and every call here does nothing.

use std::cell::RefCell;
use std::ffi::{CStr, CString, c_char, c_void};
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use egui::Color32;

use crate::notch::{NotchCommand, push_command};

/// How many upcoming songs the largest widget shows.
pub const NEXT_SONGS: usize = 6;
/// How far playback may drift from what the widgets count by themselves
/// before they are told again, in milliseconds.
const DRIFT_MS: u32 = 2000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WidgetSong {
    pub uri: String,
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub can_control: bool,
    pub saved: Option<bool>,
    pub duration_ms: u32,
    pub art_path: Option<PathBuf>,
    pub dark: bool,
    /// The background's gradient, top to bottom.
    pub colors: [Color32; 2],
    pub next: Vec<WidgetNext>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WidgetNext {
    pub title: String,
    pub artist: String,
    pub art_path: Option<PathBuf>,
}

/// The gradient behind a widget: the song's colour blended into the window,
/// as behind a page's header, or the plain window without one.
pub fn gradient(window: Color32, tint: Option<Color32>) -> [Color32; 2] {
    tint.map_or([window; 2], |tint| {
        [0.55, 0.2].map(|strength| crate::ui::blend(window, tint, strength))
    })
}

impl WidgetSong {
    fn to_json(&self, position_ms: u32) -> String {
        let [top, bottom] = self
            .colors
            .map(|color| [color.r(), color.g(), color.b()].map(|c| f64::from(c) / 255.0));
        let as_of = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs_f64();
        let covers: Vec<_> = std::iter::once(&self.art_path)
            .chain(self.next.iter().map(|next| &next.art_path))
            .collect();
        let next: Vec<_> = self
            .next
            .iter()
            .map(|next| serde_json::json!({"title": next.title, "artist": next.artist}))
            .collect();
        serde_json::json!({
            "song": {
                "title": self.title,
                "artist": self.artist,
                "playing": self.playing,
                "canControl": self.can_control,
                "saved": self.saved,
                "duration": f64::from(self.duration_ms) / 1000.0,
                "position": f64::from(position_ms) / 1000.0,
                "asOf": as_of,
                "dark": self.dark,
                "top": top,
                "bottom": bottom,
                "next": next,
            },
            "covers": covers,
        })
        .to_string()
    }
}

struct Bridge {
    update: extern "C" fn(*const c_char),
    shows_queue: extern "C" fn() -> bool,
    clear: extern "C" fn(),
}

impl Bridge {
    fn load() -> Option<Self> {
        let library = std::env::current_exe()
            .ok()?
            .parent()?
            .parent()?
            .join("Frameworks/libSpotifastWidgetBridge.dylib");
        if !library.exists() {
            return None;
        }
        let path = CString::new(library.to_str()?).ok()?;
        unsafe {
            let handle = libc::dlopen(path.as_ptr(), libc::RTLD_NOW);
            if handle.is_null() {
                log::warn!("no desktop widgets: their library did not load");
                return None;
            }
            let start = symbol(handle, c"spotifast_widget_start")?;
            let update = symbol(handle, c"spotifast_widget_update")?;
            let shows_queue = symbol(handle, c"spotifast_widget_shows_queue")?;
            let clear = symbol(handle, c"spotifast_widget_clear")?;
            let start: extern "C" fn(extern "C" fn(u8)) = std::mem::transmute(start);
            start(on_command);
            Some(Self {
                update: std::mem::transmute::<*mut c_void, extern "C" fn(*const c_char)>(update),
                shows_queue: std::mem::transmute::<*mut c_void, extern "C" fn() -> bool>(
                    shows_queue,
                ),
                clear: std::mem::transmute::<*mut c_void, extern "C" fn()>(clear),
            })
        }
    }
}

unsafe fn symbol(handle: *mut c_void, name: &CStr) -> Option<*mut c_void> {
    let found = unsafe { libc::dlsym(handle, name.as_ptr()) };
    (!found.is_null()).then_some(found)
}

struct Told {
    song: WidgetSong,
    position_ms: u32,
    at: Instant,
    /// A press changed what a widget shows, so it must be told again.
    pressed: bool,
}

impl Told {
    /// Whether the widgets, counting on from this, still show the truth.
    fn holds(&self, song: &WidgetSong, position_ms: u32, elapsed: Duration) -> bool {
        let counted = if self.song.playing {
            let elapsed = u32::try_from(elapsed.as_millis()).unwrap_or(u32::MAX);
            self.position_ms
                .saturating_add(elapsed)
                .min(self.song.duration_ms)
        } else {
            self.position_ms
        };
        !self.pressed && self.song == *song && counted.abs_diff(position_ms) <= DRIFT_MS
    }
}

struct Widgets {
    bridge: Option<Bridge>,
    told: Option<Told>,
    /// The widgets are known to show no song.
    cleared: bool,
    /// The song the queue was last fetched for.
    queue_song: Option<String>,
}

thread_local! {
    static WIDGETS: RefCell<Widgets> = RefCell::new(Widgets {
        bridge: Bridge::load(),
        told: None,
        cleared: false,
        queue_song: None,
    });
}

fn command(code: u8, uri: Option<String>) -> Option<NotchCommand> {
    match code {
        0 => Some(NotchCommand::PlayPause),
        1 => Some(NotchCommand::Next),
        2 => Some(NotchCommand::Previous),
        3 => uri.map(NotchCommand::ToggleSaved),
        _ => None,
    }
}

extern "C" fn on_command(code: u8) {
    // A widget has already drawn the press. Telling it again afterwards puts
    // it right if the press changed nothing.
    let uri = WIDGETS.with(|widgets| {
        let mut widgets = widgets.try_borrow_mut().ok()?;
        let told = widgets.told.as_mut()?;
        told.pressed = true;
        Some(told.song.uri.clone())
    });
    if let Some(command) = command(code, uri) {
        push_command(command);
    }
}

/// Whether this build has widgets to keep up to date.
pub fn available() -> bool {
    WIDGETS.with(|widgets| widgets.borrow().bridge.is_some())
}

/// Whether an Up Next widget is in use.
pub fn shows_queue() -> bool {
    WIDGETS.with(|widgets| {
        let widgets = widgets.borrow();
        widgets.bridge.as_ref().is_some_and(|b| (b.shows_queue)())
    })
}

/// Whether an Up Next widget needs the queue fetched for this song. Says so
/// once for each song.
pub fn wants_queue(uri: &str) -> bool {
    if !shows_queue() {
        return false;
    }
    WIDGETS.with(|widgets| {
        let mut widgets = widgets.borrow_mut();
        if widgets.queue_song.as_deref() == Some(uri) {
            return false;
        }
        widgets.queue_song = Some(uri.to_owned());
        true
    })
}

/// Shows `song` in the widgets when it differs from what they have.
pub fn sync(song: WidgetSong, position_ms: u32) {
    WIDGETS.with(|widgets| {
        let mut widgets = widgets.borrow_mut();
        let Some(bridge) = &widgets.bridge else {
            return;
        };
        if widgets
            .told
            .as_ref()
            .is_some_and(|told| told.holds(&song, position_ms, told.at.elapsed()))
        {
            return;
        }
        if let Ok(json) = CString::new(song.to_json(position_ms)) {
            (bridge.update)(json.as_ptr());
        }
        widgets.cleared = false;
        widgets.told = Some(Told {
            song,
            position_ms,
            at: Instant::now(),
            pressed: false,
        });
    });
}

/// Tells the widgets that nothing is playing.
pub fn clear() {
    WIDGETS.with(|widgets| {
        let mut widgets = widgets.borrow_mut();
        if let Some(bridge) = &widgets.bridge
            && !widgets.cleared
        {
            (bridge.clear)();
            widgets.cleared = true;
            widgets.told = None;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song() -> WidgetSong {
        WidgetSong {
            uri: "spotify:track:1".into(),
            title: "A \"quoted\" title".into(),
            artist: "Artist".into(),
            playing: true,
            can_control: false,
            saved: None,
            duration_ms: 200_000,
            art_path: None,
            dark: true,
            colors: [Color32::from_rgb(255, 0, 0), Color32::BLACK],
            next: vec![WidgetNext {
                title: "Next".into(),
                artist: "Other".into(),
                art_path: Some("/covers/next".into()),
            }],
        }
    }

    fn told(song: WidgetSong) -> Told {
        Told {
            song,
            position_ms: 10_000,
            at: Instant::now(),
            pressed: false,
        }
    }

    #[test]
    fn the_song_reaches_the_widgets_in_the_shape_they_decode() {
        let json: serde_json::Value = serde_json::from_str(&song().to_json(1500)).unwrap();
        assert_eq!(json["song"]["title"], "A \"quoted\" title");
        assert_eq!(json["song"]["canControl"], false);
        assert!(json["song"]["saved"].is_null());
        assert_eq!(json["song"]["position"], 1.5);
        assert_eq!(json["song"]["top"], serde_json::json!([1.0, 0.0, 0.0]));
        assert_eq!(json["song"]["next"][0]["title"], "Next");
        assert_eq!(json["covers"], serde_json::json!([null, "/covers/next"]));
    }

    #[test]
    fn the_widgets_are_told_again_after_a_seek_or_press_and_not_as_the_song_plays() {
        let later = Duration::from_secs(30);
        let paused = WidgetSong {
            playing: false,
            ..song()
        };
        assert!(told(song()).holds(&song(), 40_300, later));
        assert!(!told(song()).holds(&song(), 90_000, later));
        assert!(!told(song()).holds(&paused, 40_000, later));
        assert!(told(paused.clone()).holds(&paused, 10_000, later));
        let pressed = Told {
            pressed: true,
            ..told(song())
        };
        assert!(!pressed.holds(&song(), 40_000, later));
    }

    #[test]
    fn a_like_needs_a_song() {
        assert_eq!(command(0, None), Some(NotchCommand::PlayPause));
        assert_eq!(command(3, None), None);
        assert_eq!(
            command(3, Some("uri".into())),
            Some(NotchCommand::ToggleSaved("uri".into()))
        );
        assert_eq!(command(9, None), None);
    }

    #[test]
    fn the_background_carries_the_songs_colour_most_at_the_top() {
        let window = Color32::from_rgb(18, 18, 18);
        let [top, bottom] = gradient(window, Some(Color32::from_rgb(150, 0, 0)));
        assert!(top.r() > bottom.r() && bottom.r() > window.r());
        assert_eq!(gradient(window, None), [window; 2]);
    }
}
