//! Cross-platform notch widget interface.

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotchCommand {
    PlayPause,
    Next,
    Previous,
    ShowWindow,
    ToggleSaved(String),
    Seek(u32),
    ToggleShuffle,
    CycleRepeat,
}

impl NotchCommand {
    pub fn action(&self) -> crate::model::Action {
        match self {
            Self::PlayPause => crate::model::Action::TogglePlay,
            Self::Next => crate::model::Action::Next,
            Self::Previous => crate::model::Action::Previous,
            Self::ShowWindow => crate::model::Action::ShowWindow,
            Self::ToggleSaved(uri) => crate::model::Action::ToggleSaved(uri.clone()),
            Self::Seek(pos) => crate::model::Action::Seek(*pos),
            Self::ToggleShuffle => crate::model::Action::ToggleShuffle,
            Self::CycleRepeat => crate::model::Action::CycleRepeat,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct NotchTrackInfo {
    pub playing: bool,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_ms: u32,
    pub position_ms: u32,
    pub art_path: Option<std::path::PathBuf>,
    pub uri: String,
    pub saved: bool,
    pub accent: Option<[u8; 3]>,
    pub is_episode: bool,
    pub is_remote: bool,
    pub shuffle: bool,
    pub repeat: crate::player::RepeatMode,
}

/// Pure helper to determine whether the notch overlay window should be visible on screen.
pub fn should_show_notch_window(
    enabled: bool,
    in_foreground: bool,
    has_track: bool,
    has_notch: bool,
) -> bool {
    enabled && !in_foreground && has_track && has_notch
}

/// A change to the overlay window's place on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowOrder {
    Show,
    Hide,
}

/// What the overlay window needs, given whether it should show and whether
/// it is on screen now. The notch syncs every frame, and ordering a window
/// is a round trip to the WindowServer, so a window already where it belongs
/// is left alone. Its real visibility, not a remembered one, decides: if
/// AppKit hides or shows it behind the app's back, the next frame puts it
/// right.
pub fn window_order(should_show: bool, is_visible: bool) -> Option<WindowOrder> {
    match (should_show, is_visible) {
        (true, false) => Some(WindowOrder::Show),
        (false, true) => Some(WindowOrder::Hide),
        _ => None,
    }
}

/// Whether the overlay, meant to be hidden, must drop what it was in the
/// middle of: once when this sync hides it, and on any frame that finds it
/// hidden with something still under way, as when AppKit hid it mid-expand.
/// A hidden overlay with nothing under way is left alone.
pub fn should_reset_hidden(should_show: bool, order: Option<WindowOrder>, busy: bool) -> bool {
    order == Some(WindowOrder::Hide) || (!should_show && busy)
}

/// Pure helper to determine whether entering the notch area should schedule an expansion timer.
pub fn should_schedule_expand(
    enabled: bool,
    in_foreground: bool,
    has_track: bool,
    is_expanded: bool,
    has_pending_expand: bool,
) -> bool {
    enabled && !in_foreground && has_track && !is_expanded && !has_pending_expand
}

/// Pure helper to determine whether cursor exit should schedule a collapse timer.
pub fn should_schedule_collapse(is_expanded: bool) -> bool {
    is_expanded
}

/// Pure helper to verify whether an expand timer callback should execute expansion.
pub fn should_perform_expand(
    enabled: bool,
    in_foreground: bool,
    has_track: bool,
    is_expanded: bool,
) -> bool {
    enabled && !in_foreground && has_track && !is_expanded
}

/// Pure helper to verify whether a collapse timer callback should execute collapse.
pub fn should_perform_collapse(is_expanded: bool) -> bool {
    is_expanded
}

/// Pure helper to determine whether the controller is actively animating,
/// expanded, or waiting on scheduled transitions.
pub fn is_controller_active(
    is_expanded: bool,
    has_pending_expand: bool,
    has_pending_collapse: bool,
    is_collapsing: bool,
) -> bool {
    is_expanded || has_pending_expand || has_pending_collapse || is_collapsing
}

/// Pure helper to determine if incoming track metadata differs from cached track metadata.
pub fn is_track_metadata_different(
    cached: Option<&NotchTrackInfo>,
    incoming: Option<&NotchTrackInfo>,
) -> bool {
    match (cached, incoming) {
        (Some(c), Some(t)) => {
            c.uri != t.uri
                || c.title != t.title
                || c.artist != t.artist
                || c.album != t.album
                || c.is_episode != t.is_episode
        }
        (None, None) => false,
        _ => true,
    }
}

/// Pure helper to determine whether changing tracks warrants a crossfade transition animation.
/// Transitions are only animated when the notch widget is currently expanded and visible.
pub fn should_animate_track_transition(
    is_expanded: bool,
    cached: Option<&NotchTrackInfo>,
    incoming: Option<&NotchTrackInfo>,
) -> bool {
    is_expanded
        && cached.is_some()
        && incoming.is_some()
        && is_track_metadata_different(cached, incoming)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct IncrementalChanges {
    pub progress_changed: bool,
    pub duration_changed: bool,
    pub play_changed: bool,
    pub saved_changed: bool,
    pub episode_changed: bool,
    pub art_changed: bool,
    pub accent_changed: bool,
    pub remote_changed: bool,
    pub shuffle_changed: bool,
    pub repeat_changed: bool,
}

pub fn detect_incremental_changes(
    cached: &NotchTrackInfo,
    latest: &NotchTrackInfo,
) -> IncrementalChanges {
    IncrementalChanges {
        progress_changed: cached.position_ms / 1000 != latest.position_ms / 1000,
        duration_changed: cached.duration_ms / 1000 != latest.duration_ms / 1000,
        play_changed: cached.playing != latest.playing,
        saved_changed: cached.saved != latest.saved,
        episode_changed: cached.is_episode != latest.is_episode,
        art_changed: cached.art_path != latest.art_path,
        accent_changed: cached.accent != latest.accent,
        remote_changed: cached.is_remote != latest.is_remote,
        shuffle_changed: cached.shuffle != latest.shuffle,
        repeat_changed: cached.repeat != latest.repeat,
    }
}

/// Pure helper to determine whether toggling saved status is allowed for a media item.
pub fn can_toggle_saved(is_episode: bool) -> bool {
    !is_episode
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NotchDimensions {
    pub collapsed_x: f64,
    pub collapsed_y: f64,
    pub collapsed_w: f64,
    pub collapsed_h: f64,
    pub expanded_x: f64,
    pub expanded_y: f64,
    pub expanded_w: f64,
    pub expanded_h: f64,
}

/// Pure helper to compute notch window geometry.
/// Returns None if the display does not have a physical notch (top_inset <= 0.0)
/// or if any geometry parameters are non-finite or non-positive.
pub fn compute_notch_geometry(
    screen_origin_x: f64,
    screen_origin_y: f64,
    screen_w: f64,
    screen_h: f64,
    top_inset: f64,
) -> Option<NotchDimensions> {
    if top_inset <= 0.0
        || !top_inset.is_finite()
        || screen_w <= 0.0
        || screen_h <= 0.0
        || !screen_w.is_finite()
        || !screen_h.is_finite()
        || !screen_origin_x.is_finite()
        || !screen_origin_y.is_finite()
    {
        return None;
    }
    let center_x = screen_origin_x + screen_w / 2.0;
    let screen_top = screen_origin_y + screen_h;
    let notch_h = top_inset;
    let notch_w = 200.0f64.min(screen_w);
    let gap = 8.0;
    let card_w = 400.0f64.min(screen_w);
    let card_h = 148.0;
    let total_h = notch_h + gap + card_h;

    Some(NotchDimensions {
        collapsed_x: center_x - notch_w / 2.0,
        collapsed_y: screen_top - notch_h,
        collapsed_w: notch_w,
        collapsed_h: notch_h,
        expanded_x: center_x - card_w / 2.0,
        expanded_y: screen_top - total_h,
        expanded_w: card_w,
        expanded_h: total_h,
    })
}

use std::sync::Mutex;

static COMMANDS: Mutex<Vec<NotchCommand>> = Mutex::new(Vec::new());
static WAKER: Mutex<Option<Box<dyn Fn() + Send + Sync>>> = Mutex::new(None);

pub fn set_waker(wake: impl Fn() + Send + Sync + 'static) {
    if let Ok(mut w) = WAKER.lock() {
        *w = Some(Box::new(wake));
    }
}

pub fn wake() {
    if let Ok(w) = WAKER.lock()
        && let Some(wake) = w.as_ref()
    {
        wake();
    }
}

pub fn push_command(cmd: NotchCommand) {
    if let Ok(mut list) = COMMANDS.lock() {
        list.push(cmd);
    }
    wake();
}

pub fn drain_commands() -> Vec<NotchCommand> {
    if let Ok(mut list) = COMMANDS.lock() {
        std::mem::take(&mut *list)
    } else {
        Vec::new()
    }
}

#[cfg(target_os = "macos")]
pub use crate::mac_notch::{init, is_active, sync_state};

#[cfg(not(target_os = "macos"))]
pub fn init() {}

#[cfg(not(target_os = "macos"))]
pub fn sync_state(
    _enabled: bool,
    _is_background: bool,
    _locale: crate::i18n::Locale,
    _track: Option<&NotchTrackInfo>,
) {
}

#[cfg(not(target_os = "macos"))]
pub fn is_active() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notch_command_queuing_and_draining() {
        push_command(NotchCommand::PlayPause);
        push_command(NotchCommand::Next);
        push_command(NotchCommand::Previous);
        push_command(NotchCommand::ShowWindow);

        let commands = drain_commands();
        assert_eq!(
            commands,
            vec![
                NotchCommand::PlayPause,
                NotchCommand::Next,
                NotchCommand::Previous,
                NotchCommand::ShowWindow,
            ]
        );

        let empty = drain_commands();
        assert!(empty.is_empty());
    }

    #[test]
    fn notch_track_info_equality() {
        let a = NotchTrackInfo {
            playing: true,
            title: "Test Track".into(),
            artist: "Test Artist".into(),
            album: "Test Album".into(),
            duration_ms: 180000,
            position_ms: 45000,
            art_path: None,
            uri: "spotify:track:test".into(),
            saved: false,
            accent: Some([30, 215, 96]),
            is_episode: false,
            is_remote: false,
            shuffle: false,
            repeat: crate::player::RepeatMode::Off,
        };
        let b = a.clone();
        assert_eq!(a, b);
    }

    #[test]
    fn notch_command_actions() {
        use crate::model::Action;
        assert!(matches!(
            NotchCommand::PlayPause.action(),
            Action::TogglePlay
        ));
        assert!(matches!(NotchCommand::Next.action(), Action::Next));
        assert!(matches!(NotchCommand::Previous.action(), Action::Previous));
        assert!(matches!(
            NotchCommand::ShowWindow.action(),
            Action::ShowWindow
        ));
        assert!(matches!(
            NotchCommand::ToggleSaved("spotify:track:abc".into()).action(),
            Action::ToggleSaved(uri) if uri == "spotify:track:abc"
        ));
        assert!(matches!(
            NotchCommand::Seek(12345).action(),
            Action::Seek(12345)
        ));
        assert!(matches!(
            NotchCommand::ToggleShuffle.action(),
            Action::ToggleShuffle
        ));
        assert!(matches!(
            NotchCommand::CycleRepeat.action(),
            Action::CycleRepeat
        ));
    }

    #[test]
    fn episode_save_restrictions() {
        // Episodes do not allow saving
        assert!(!can_toggle_saved(true));

        // Regular tracks allow saving
        assert!(can_toggle_saved(false));
    }

    #[test]
    fn compute_notch_geometry_rules() {
        // Displays without physical notch (top_inset <= 0.0) return None
        assert_eq!(compute_notch_geometry(0.0, 0.0, 1920.0, 1080.0, 0.0), None);
        assert_eq!(
            compute_notch_geometry(0.0, 0.0, 1920.0, 1080.0, -10.0),
            None
        );

        // MacBook display with notch (e.g. 1728 x 1117 with 34pt top inset)
        let dims = compute_notch_geometry(0.0, 0.0, 1728.0, 1117.0, 34.0)
            .expect("should compute notch dimensions");
        assert_eq!(dims.collapsed_w, 200.0);
        assert_eq!(dims.collapsed_h, 34.0);
        assert_eq!(dims.collapsed_x, 1728.0 / 2.0 - 100.0);
        assert_eq!(dims.collapsed_y, 1117.0 - 34.0);

        assert_eq!(dims.expanded_w, 400.0);
        let total_h = 34.0 + 8.0 + 148.0;
        assert_eq!(dims.expanded_h, total_h);
        assert_eq!(dims.expanded_x, 1728.0 / 2.0 - 200.0);
        assert_eq!(dims.expanded_y, 1117.0 - total_h);

        // Defensive against non-finite or invalid inputs
        assert!(compute_notch_geometry(0.0, 0.0, 1512.0, 982.0, f64::NAN).is_none());
        assert!(compute_notch_geometry(0.0, 0.0, 1512.0, 982.0, f64::INFINITY).is_none());
        assert!(compute_notch_geometry(f64::NAN, 0.0, 1512.0, 982.0, 32.0).is_none());
        assert!(compute_notch_geometry(0.0, 0.0, -100.0, 982.0, 32.0).is_none());
        assert!(compute_notch_geometry(0.0, 0.0, 1512.0, 0.0, 32.0).is_none());

        // Narrow screen clamps width to screen width
        let narrow = compute_notch_geometry(0.0, 0.0, 300.0, 500.0, 24.0).unwrap();
        assert_eq!(narrow.expanded_w, 300.0);
        assert_eq!(narrow.collapsed_w, 200.0);
    }

    #[test]
    fn should_show_notch_window_rules() {
        // All four conditions must be true: enabled, !in_foreground, has_track, has_notch
        assert!(should_show_notch_window(true, false, true, true));

        // If disabled, never show
        assert!(!should_show_notch_window(false, false, true, true));

        // If app is in foreground, keep suppressed so main window has focus
        assert!(!should_show_notch_window(true, true, true, true));

        // If no track is present, never show
        assert!(!should_show_notch_window(true, false, false, true));

        // If display lacks a physical notch (clamshell mode or external monitor), never show
        assert!(!should_show_notch_window(true, false, true, false));
    }

    /// The window is ordered only when it is not where it belongs: a frame
    /// that finds it already shown or already hidden leaves the WindowServer
    /// alone, which every visualizer frame used to call.
    #[test]
    fn the_overlay_is_ordered_only_when_its_visibility_changes() {
        assert_eq!(window_order(true, false), Some(WindowOrder::Show));
        assert_eq!(window_order(false, true), Some(WindowOrder::Hide));
        assert_eq!(window_order(true, true), None);
        assert_eq!(window_order(false, false), None);
    }

    /// Hiding the overlay drops its state, and so does finding it hidden
    /// by AppKit with a card still expanded, so a later show starts from a
    /// collapsed card. A hidden, settled overlay costs nothing per frame.
    #[test]
    fn a_hidden_overlay_drops_what_it_was_doing() {
        assert!(should_reset_hidden(false, Some(WindowOrder::Hide), false));
        assert!(
            should_reset_hidden(false, None, true),
            "hidden by AppKit mid-expand"
        );
        assert!(!should_reset_hidden(false, None, false));
        assert!(!should_reset_hidden(true, None, true), "shown and expanded");
        assert!(!should_reset_hidden(true, Some(WindowOrder::Show), false));
    }

    #[test]
    fn hover_timer_transition_rules() {
        // Entering notch: schedules expand only if enabled, in background, has track, collapsed, and no pending expand
        assert!(should_schedule_expand(true, false, true, false, false));
        assert!(!should_schedule_expand(false, false, true, false, false));
        assert!(!should_schedule_expand(true, true, true, false, false));
        assert!(!should_schedule_expand(true, false, false, false, false));
        assert!(!should_schedule_expand(true, false, true, true, false));
        assert!(!should_schedule_expand(true, false, true, false, true));

        // Exiting notch: schedules collapse only if currently expanded
        assert!(should_schedule_collapse(true));
        assert!(!should_schedule_collapse(false));

        // Expand timer fires: executes only if still valid
        assert!(should_perform_expand(true, false, true, false));
        assert!(!should_perform_expand(false, false, true, false));
        assert!(!should_perform_expand(true, true, true, false));
        assert!(!should_perform_expand(true, false, false, false));
        assert!(!should_perform_expand(true, false, true, true));

        // Collapse timer fires: executes only if expanded
        assert!(should_perform_collapse(true));
        assert!(!should_perform_collapse(false));
    }

    #[test]
    fn controller_active_state_rules() {
        // Controller is active if expanded, pending expand, pending collapse, or collapsing
        assert!(!is_controller_active(false, false, false, false));
        assert!(is_controller_active(true, false, false, false));
        assert!(is_controller_active(false, true, false, false));
        assert!(is_controller_active(false, false, true, false));
        assert!(is_controller_active(false, false, false, true));
    }

    #[test]
    fn track_metadata_difference_and_transition_rules() {
        let t1 = NotchTrackInfo {
            playing: true,
            title: "Song A".into(),
            artist: "Artist A".into(),
            album: "Album A".into(),
            duration_ms: 200000,
            position_ms: 10000,
            art_path: Some("/tmp/a.jpg".into()),
            uri: "spotify:track:a".into(),
            saved: false,
            accent: Some([20, 30, 40]),
            is_episode: false,
            is_remote: false,
            shuffle: false,
            repeat: crate::player::RepeatMode::Off,
        };
        let mut t2 = t1.clone();

        // Identical track info
        assert!(!is_track_metadata_different(Some(&t1), Some(&t2)));
        assert!(!should_animate_track_transition(true, Some(&t1), Some(&t2)));
        assert!(!should_animate_track_transition(
            false,
            Some(&t1),
            Some(&t2)
        ));

        // Difference in title triggers metadata difference, but only animates when expanded
        t2.title = "Song B".into();
        assert!(is_track_metadata_different(Some(&t1), Some(&t2)));
        assert!(should_animate_track_transition(true, Some(&t1), Some(&t2)));
        assert!(!should_animate_track_transition(
            false,
            Some(&t1),
            Some(&t2)
        ));

        // Difference only in art_path does not trigger metadata difference or track transition
        t2 = t1.clone();
        t2.art_path = Some("/tmp/new_art.jpg".into());
        assert!(!is_track_metadata_different(Some(&t1), Some(&t2)));
        assert!(!should_animate_track_transition(true, Some(&t1), Some(&t2)));

        // None to None has no difference
        assert!(!is_track_metadata_different(None, None));
        assert!(!should_animate_track_transition(true, None, None));

        // None to Some (initial track load) or Some to None (stop) differs, but does not crossfade animate
        assert!(is_track_metadata_different(None, Some(&t1)));
        assert!(!should_animate_track_transition(true, None, Some(&t1)));
        assert!(is_track_metadata_different(Some(&t1), None));
        assert!(!should_animate_track_transition(true, Some(&t1), None));
    }

    #[test]
    fn incremental_changes_detection_rules() {
        let t1 = NotchTrackInfo {
            playing: true,
            title: "Song".into(),
            artist: "Artist".into(),
            album: "Album".into(),
            duration_ms: 200000,
            position_ms: 10100, // 10s
            art_path: None,
            uri: "spotify:track:s".into(),
            saved: false,
            accent: None,
            is_episode: false,
            is_remote: false,
            shuffle: false,
            repeat: crate::player::RepeatMode::Off,
        };

        // Same second (10100 -> 10900) does not flag progress changed
        let mut t2 = t1.clone();
        t2.position_ms = 10900;
        let c = detect_incremental_changes(&t1, &t2);
        assert_eq!(
            c,
            IncrementalChanges {
                progress_changed: false,
                duration_changed: false,
                play_changed: false,
                saved_changed: false,
                episode_changed: false,
                art_changed: false,
                accent_changed: false,
                remote_changed: false,
                shuffle_changed: false,
                repeat_changed: false,
            }
        );

        // Position crosses second boundary (10100 -> 11050)
        t2.position_ms = 11050;
        assert!(detect_incremental_changes(&t1, &t2).progress_changed);

        // Duration crosses second boundary (200000 -> 205000)
        t2 = t1.clone();
        t2.duration_ms = 205000;
        assert!(detect_incremental_changes(&t1, &t2).duration_changed);

        // Playing status toggles
        t2 = t1.clone();
        t2.playing = false;
        assert!(detect_incremental_changes(&t1, &t2).play_changed);

        // Saved status toggles
        t2 = t1.clone();
        t2.saved = true;
        assert!(detect_incremental_changes(&t1, &t2).saved_changed);

        // Episode toggles
        t2 = t1.clone();
        t2.is_episode = true;
        assert!(detect_incremental_changes(&t1, &t2).episode_changed);

        // Art path updates
        t2 = t1.clone();
        t2.art_path = Some("/tmp/cover.jpg".into());
        assert!(detect_incremental_changes(&t1, &t2).art_changed);

        // Accent updates
        t2 = t1.clone();
        t2.accent = Some([30, 40, 50]);
        assert!(detect_incremental_changes(&t1, &t2).accent_changed);

        // Remote status updates
        t2 = t1.clone();
        t2.is_remote = true;
        assert!(detect_incremental_changes(&t1, &t2).remote_changed);

        // Shuffle status updates
        t2 = t1.clone();
        t2.shuffle = true;
        assert!(detect_incremental_changes(&t1, &t2).shuffle_changed);

        // Repeat status updates
        t2 = t1.clone();
        t2.repeat = crate::player::RepeatMode::Context;
        assert!(detect_incremental_changes(&t1, &t2).repeat_changed);
    }
}
