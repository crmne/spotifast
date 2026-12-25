//! The application: state, event handling, and the actions views ask for.

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use egui::Color32;

use crate::api::PlayRequest;
use crate::api::models::{
    ArtistRef, Device, PlayableItem, PlaybackState, Playlist, Queue, Track, User,
};
use crate::backend::{
    ApiRequest, ApiResponse, AuthStatus, Backend, Command, Event, LocalPlayback, LyricsRequest,
    PLAYLIST_PAGE_SIZE, RemoteAction, TranslateRequest, Waker,
};
use crate::media::{MediaCommand, MediaState, MediaTrack};
use crate::media_controls::MediaService;
use crate::model::*;
use crate::paths::AppDirs;
use crate::player::{EngineConfig, LoadSpec, LocalState, Playback, PlayerCommand, RepeatMode};
use crate::settings::{SessionState, Settings, ThemeChoice};
use crate::single_instance::ControlCommand;
use crate::theme::{self, Palette};
use crate::tray::{TrayCommand, TrayService};
use crate::util;

const REMOTE_POLL_ACTIVE: Duration = Duration::from_secs(4);
const REMOTE_POLL_IDLE: Duration = Duration::from_secs(20);
/// The shortest regular gap between playback polls, which spend the Web API
/// quota every install shares.
const REMOTE_POLL_MIN: Duration = Duration::from_secs(15);
/// The gap while the playback session is up. Spotify pushes every change on
/// another device there and each push polls, so this is only a safety net.
const REMOTE_POLL_PUSHED: Duration = Duration::from_secs(60);
/// Least time between polls that pushes ask for: a turned volume knob or a
/// scrubbed song pushes several a second.
const REMOTE_PUSH_SPACING: Duration = Duration::from_secs(1);
/// The longest the logic sleeps in the tray with nothing due.
const HEADLESS_SLEEP: Duration = Duration::from_secs(2);
/// The shortest, which a play still pending keeps to.
const HEADLESS_TICK: Duration = Duration::from_millis(150);
/// How long after a command to another device, or a switch to one, polls are
/// not held to `REMOTE_POLL_MIN`, so the result is confirmed before the
/// optimistic holds run out.
const REMOTE_COMMAND_WINDOW: Duration = Duration::from_secs(10);
/// How long an answer about another device is believed: past the longest gap
/// between polls, or its song would vanish for a moment before each one.
const REMOTE_FRESH: Duration = Duration::from_secs(90);
/// How old the saved resume point may grow while music plays.
const SESSION_REFRESH: Duration = Duration::from_secs(30);
/// How far into a song Previous restarts it rather than stepping back,
/// matching what librespot does during playback.
const RESTART_BEFORE_PREVIOUS: u32 = 3_000;
/// How long to wait before each new try at lyrics that failed.
const LYRICS_RETRIES: [Duration; 4] = [
    Duration::from_secs(5),
    Duration::from_secs(15),
    Duration::from_secs(45),
    Duration::from_secs(120),
];
const DEVICES_FRESH: Duration = Duration::from_secs(12);
const SEARCH_DEBOUNCE: Duration = Duration::from_millis(280);
const OPTIMISTIC_HOLD: Duration = Duration::from_millis(2500);

/// How long a context the app just started is shown as playing while
/// Spotify's state catches up. During a local takeover the cluster can
/// report the old context, then the new, then the old again; the whole
/// dance settles well inside this window, so no early hand-back.
const ASSUMED_CONTEXT_HOLD: Duration = Duration::from_secs(8);
/// How long the interface trusts its own play/pause over a polled state that
/// has not caught up yet. Spotify can take a moment to report a command it
/// has already carried out, and a button that springs back looks broken.
const PLAYBACK_HOLD: Duration = Duration::from_secs(6);
/// A second look after a command, so the button settles quickly rather than
/// waiting for the ordinary poll.
const REMOTE_RECHECK: Duration = Duration::from_millis(1200);
const CONTAINS_BATCH: usize = 40;

pub struct RemoteSnapshot {
    pub state: PlaybackState,
    pub received_at: Instant,
}

/// A context the interface asked Spotify to play and shows as playing
/// before any state says so.
struct AssumedContext {
    uri: String,
    at: Instant,
}

struct ManualPlugin {
    manifest: crate::plugins::PluginManifest,
    bytes: Vec<u8>,
    digest: String,
}

enum PendingPluginInstall {
    Inspecting {
        receiver: std::sync::mpsc::Receiver<Result<ManualPlugin, String>>,
    },
    /// The slug is being looked up in the catalog.
    Resolving {
        receiver: std::sync::mpsc::Receiver<Result<crate::plugins::catalog::CatalogEntry, String>>,
    },
    /// The offer the user confirmed, downloading. The dialog stays open
    /// with its buttons swapped for a spinner until the answer lands.
    Downloading {
        offer: Dialog,
        // pin the exact catalog entry confirmed before the worker started.
        expected: Option<Box<crate::plugins::catalog::CatalogEntry>>,
        receiver: std::sync::mpsc::Receiver<Result<Vec<u8>, String>>,
    },
    // keep the permission dialog visible until the worker publishes both files.
    Installing {
        receiver: std::sync::mpsc::Receiver<Result<crate::plugins::manager::Plugin, String>>,
    },
}

/// The playing item as the interface sees it, whichever device plays it.
#[derive(Clone, Debug, PartialEq)]
pub struct NowPlaying {
    pub local: bool,
    pub device_name: Option<String>,
    pub uri: String,
    pub id: Option<String>,
    pub title: String,
    pub artists: Vec<ArtistRef>,
    pub subtitle: String,
    pub album_name: String,
    pub album_id: Option<String>,
    pub show_id: Option<String>,
    pub art_url: Option<String>,
    pub art_small: Option<String>,
    pub duration_ms: u32,
    pub position_ms: u32,
    pub playing: bool,
    pub loading: bool,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    pub volume_percent: u8,
    pub can_control: bool,
    pub is_episode: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Local,
    Remote(Option<String>),
}

/// How the application is being started.
#[derive(Clone, Copy, Debug)]
pub struct AppOptions {
    /// Register the MPRIS media-control service (Linux).
    pub media_controls: bool,
    /// Register the system-tray item (Linux).
    pub tray: bool,
}

impl Default for AppOptions {
    fn default() -> Self {
        Self {
            media_controls: true,
            tray: true,
        }
    }
}

pub struct App {
    pub dirs: AppDirs,
    pub settings: Settings,
    settings_dirty: bool,
    last_settings_save: Instant,
    pub backend: Backend,
    media_controls: Option<MediaService>,
    /// The artwork file most recently handed to native media controls. A
    /// frame sync runs often, while the cache lookup touches disk, so retain
    /// the answer until the track's artwork changes.
    media_art: Option<(String, PathBuf)>,
    tray: Option<TrayService>,
    pub window_hidden: bool,
    /// The window should close but the process should stay in the tray.
    pub hide_intent: bool,
    /// A hidden app was asked to show itself; the outer loop recreates the
    /// window.
    pub wants_show: bool,
    /// The window should close and reopen at once as the other kind: the
    /// big window or the Winamp mini player.
    pub switch_intent: bool,
    /// Commands from control clients (a second `woofer <verb>` launch,
    /// a Raycast script), on the platforms where they do not arrive through
    /// MPRIS. Drained every frame.
    control_commands: Option<std::sync::Arc<std::sync::Mutex<Vec<ControlCommand>>>>,
    /// Where the now-playing snapshot goes for the control channel's
    /// `nowplaying` verb to answer from.
    control_now_playing: Option<std::sync::Arc<std::sync::Mutex<String>>>,
    /// The same, for its `devices` verb.
    control_devices: Option<std::sync::Arc<std::sync::Mutex<String>>>,
    /// Whether that device slot still matches [`Self::devices`]. The
    /// now-playing snapshot is rebuilt every frame because its position
    /// moves every frame; a device list changes when Spotify answers, which
    /// is seconds apart, so it is written when it changes instead.
    control_devices_stale: bool,
    /// Sample data is loaded and nothing is asked of Spotify.
    pub offline: bool,
    pub palette: Palette,
    applied_dark: Option<bool>,

    pub auth: AuthStatus,
    pub user: Option<User>,
    pub local_device_id: Option<String>,
    /// Local playback is authorized and the engine is connected.
    pub local_ready: bool,
    pub local_playback: LocalPlayback,
    pub local: LocalState,
    pub remote: Option<RemoteSnapshot>,
    remote_polled_at: Instant,
    /// The next poll is due now, whatever the interval.
    remote_poll_wanted: bool,
    /// When Spotify pushed a change that no poll has asked about yet.
    remote_pushed_at: Option<Instant>,
    /// The chosen device once a poll has seen it playing. Only from then on
    /// does another device playing mean that playback moved there.
    selected_played: Option<String>,
    /// The last play sent to another device, until it is answered.
    remote_play: Option<(String, PlayRequest)>,
    /// A play its device could not be found for, waiting for the device list
    /// to say whether that device is gone.
    refused_play: Option<(String, PlayRequest)>,
    /// The song count at which playback was asked over from another device:
    /// until the engine reports a new song, its last one is old news.
    local_transfer_sequence: Option<u64>,
    remote_poll_pending: bool,
    /// When another device last accepted a command or a switch from here.
    remote_command_at: Option<Instant>,
    /// Serial of the newest playback poll sent; older answers are stale.
    remote_poll_seq: u64,
    /// The restorable session (sorts, recents, resume point) changed and
    /// should be written shortly, not only at exit.
    session_dirty: bool,
    last_session_save: Instant,
    /// The saved zoom has been applied to the context once.
    zoom_applied: bool,
    /// Frames left to re-send the Winamp window's always-on-top level after
    /// mapping. Some X11 window managers drop the creation-time level.
    winamp_level_reassert: u8,
    pub devices: Vec<Device>,
    /// Receivers seen on the local network. Spotify lists a receiver only
    /// once it has an account, so these are the ones it cannot see yet.
    pub receivers: Vec<crate::zeroconf::Receiver>,
    /// The receiver currently being handed the account, by name.
    pub activating_receiver: Option<String>,
    pub devices_loading: bool,
    devices_fetched_at: Option<Instant>,
    pub selected_device: Option<String>,
    pub queue: Loadable<Queue>,
    queue_fetched_at: Option<Instant>,

    pub library: Library,
    pub home: HomeData,
    pub search: SearchState,
    pub playlist_pages: HashMap<String, PlaylistPage>,
    load_generation: u64,
    pub album_pages: HashMap<String, AlbumPage>,
    pub artist_pages: HashMap<String, ArtistPage>,
    pub show_pages: HashMap<String, ShowPage>,
    pub track_cache: HashMap<String, Track>,
    track_requests: HashSet<String>,
    /// Installed plugins, refreshed at startup and after every change.
    pub plugins: Vec<crate::plugins::manager::Plugin>,
    /// Plugins disabled for this session after repeated provider failures.
    /// The backend emits the transition; keeping it in App makes the status
    /// available to the page as well as the toast.
    pub disabled_plugins: HashSet<String>,

    pub history: Vec<Page>,
    pub history_index: usize,

    pub saved: HashMap<String, bool>,
    saved_pending: HashSet<String>,
    /// How to put back what was last taken out of a playlist, offered once
    /// Spotify confirms it is gone.
    playlist_undo: Option<(String, Vec<(u32, String)>)>,
    /// The playlist last asked to be private, until Spotify has said whether
    /// it is.
    asked_private: Option<String>,
    pub accents: HashMap<String, Color32>,
    accent_pending: HashSet<String>,

    pub dialog: Option<Dialog>,
    pub show_queue_panel: bool,
    pub show_lyrics_panel: bool,
    /// The full-window now-playing view is up.
    pub stage_open: bool,
    provider_revision: u64,
    /// The track the lyrics below are for.
    pub lyrics_uri: Option<String>,
    /// How many of `LYRICS_RETRIES` this song has used.
    lyrics_retries: usize,
    /// When to ask again for lyrics a busy service didn't answer for.
    lyrics_retry_at: Option<Instant>,
    /// `Loaded(None)` when nobody has transcribed the track.
    pub lyrics: Loadable<Option<crate::lyrics::Lyrics>>,
    /// The per-line translation and romanization of the lyrics, once they are in.
    pub translation: Loadable<Option<crate::translate::Translation>>,
    translation_uri: Option<String>,
    translation_target: Option<String>,
    /// Whether the panel scrolls to the line being sung. Off once the
    /// reader scrolls by hand, on again with the Follow button or a new
    /// track.
    pub lyrics_following: bool,
    /// The line the panel last positioned itself for (`Some(None)` before
    /// the first line), so it moves once per change; `None` until it has
    /// positioned itself at all for this track.
    pub lyrics_line_shown: Option<Option<usize>>,
    pub show_devices: bool,
    pub toasts: Vec<Toast>,
    pub actions: Vec<Action>,
    volume_before_mute: Option<u8>,
    /// What was just asked to play, until Spotify visibly reacts: the keys
    /// (context and track URIs) whose play buttons show a spinner.
    pending_play_keys: Vec<String>,
    pending_play_at: Option<Instant>,
    /// A play request made while the local engine was still connecting; it
    /// starts the moment the engine reports ready.
    queued_play: Option<PlayRequest>,
    /// the full player's audio meter, moving with this computer's sound.
    pub meter: crate::vis::Meter,
    /// The plain list most recently handed to local playback. Librespot can
    /// autoplay from a context URI, but a bare list has no context to follow.
    local_list: Option<Vec<String>>,
    // manual installs keep the exact inspected bytes until the user decides.
    manual_offer: Option<ManualPlugin>,
    dropped_plugins: std::collections::VecDeque<std::path::PathBuf>,
    pending_plugin_install: Option<PendingPluginInstall>,
    /// Metadata shown by the current catalog confirmation dialog. Kept out
    /// of [`Dialog`] so ordinary/demo dialogs need no catalog-only fields.
    pending_catalog_offer: Option<crate::plugins::catalog::CatalogEntry>,
    /// A receiver just activated, waiting for Spotify to list it so playback
    /// can move there.
    pending_transfer_to: Option<(String, Instant)>,
    /// When to take a confirming look at remote playback after a command.
    remote_recheck_at: Option<Instant>,
    pub seek_preview: Option<f32>,
    pub volume_preview: Option<f32>,
    /// Window geometry to restore on next attach, from the session file.
    session_window_size: Option<[f32; 2]>,
    session_window_pos: Option<[f32; 2]>,
    /// Last observed window geometry, updated each frame for saving.
    last_window_size: Option<[f32; 2]>,
    last_window_pos: Option<[f32; 2]>,
    window_maximized: bool,
    last_eviction: Instant,
    pub sign_in_url: Option<String>,
    /// The verified personal Web API application, when acceleration is ready.
    pub web_app: Option<String>,
    pending_remote_position: Option<(u32, Instant)>,
    pending_remote_volume: Option<(u8, Instant)>,
    /// A local volume set here that the engine has not echoed back yet. It
    /// reports `VolumeChanged` asynchronously while position snapshots land
    /// every second, so a snapshot must not undo the change on its way past.
    pending_local_volume: Option<(u16, Instant)>,
    optimistic_playing: Option<(bool, Instant)>,
    /// The track a play just asked for, marked current at once; the
    /// engine's report (or time) hands back to the reported state.
    intent_track: Option<(String, Instant)>,
    /// Shuffle as the listener set it: a mode, not a property of one
    /// context. Every play of a context applies it until turned off.
    shuffle_wanted: bool,
    /// The repeat mode saved by the last run, which local playback follows
    /// until the engine has a song of its own: the engine starts at off.
    repeat_wanted: RepeatMode,
    /// When the listener last set shuffle here, so an echo of that same
    /// change from the engine is not mistaken for another client's toggle.
    shuffle_set_at: Option<Instant>,
    /// When tracks recently came up unavailable, to spot a key-service
    /// cascade and reconnect once instead of skipping through an album.
    unavailable_at: Vec<Instant>,
    last_unavailable_reconnect: Option<Instant>,
    /// The Premium notice has been shown for this sign-in.
    premium_notice_shown: bool,
    /// The context the interface just started, shown as playing until
    /// Spotify's own state says the same thing.
    assumed_context: Option<AssumedContext>,
    last_now_playing_uri: Option<String>,
    pub playlist_busy: bool,
    pub quit_requested: bool,
    /// The axis a scroll gesture settled on, and when it last moved.
    scroll_lock: Option<(ScrollAxis, Instant)>,
    /// Whether the current scroll gesture comes from a trackpad.
    scroll_from_trackpad: bool,
    /// Recent scroll positions, to read the gesture's speed when it ends.
    scroll_history: egui::util::History<egui::Vec2>,
    /// Where the gesture has scrolled to so far, for the history.
    scroll_accum: egui::Vec2,
    /// The speed still carrying the page after the fingers lifted.
    glide: Option<egui::Vec2>,
    /// When the last scroll event arrived, for lifts nobody announces.
    scroll_last_event: Option<Instant>,
    /// How each table is sorted, per page, for as long as the app runs.
    pub table_sorts: HashMap<Page, TableSort>,
    /// User ids resolved to display names; `None` while unknown, so an id
    /// is asked about only once per run.
    pub user_names: HashMap<String, Option<String>>,
    /// Context URIs most recently played, newest first: the sidebar's
    /// order. Kept with the session, so it survives a restart.
    pub recent_contexts: Vec<String>,
    /// What was playing when the app last closed, to resume from cold.
    resume_context: Option<String>,
    resume_track: Option<String>,
    resume_position_ms: u32,
    /// A newer release than this build, once GitHub has said so.
    pub update: Option<crate::updates::Release>,
    last_update_check: Option<Instant>,
    /// A manual or scheduled release request is currently in flight.
    pub update_checking: bool,
    pub updater: crate::updates::install::Updater,
    /// The Winamp window and the skin it wears.
    pub winamp: crate::winamp::WinampState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScrollAxis {
    Horizontal,
    Vertical,
}

/// A trackpad gesture that pauses this long has ended; the next movement
/// picks its axis afresh.
const SCROLL_GESTURE_GAP: Duration = Duration::from_millis(150);

/// How far short Linux trackpad deltas land of what other players scroll.
const TRACKPAD_SCALE: f32 = 1.8;

/// The glide's exponential decay time, in seconds; the speed below which a
/// lift starts no glide; and the speed at which a glide stops, points per
/// second.
const GLIDE_DECAY: f32 = 0.35;
const GLIDE_START: f32 = 120.0;
const GLIDE_STOP: f32 = 40.0;

impl App {
    pub fn new(waker: &Waker, dirs: AppDirs, settings: Settings, options: AppOptions) -> Self {
        let tap = crate::vis::AudioTap::new();
        let eq = crate::eq::shared();
        if let Ok(mut shared) = eq.lock() {
            *shared = eq_settings(&settings);
        }
        let engine_config = engine_config(
            &dirs,
            &settings,
            std::sync::Arc::clone(&tap),
            std::sync::Arc::clone(&eq),
        );
        let backend = Backend::spawn(
            dirs.clone(),
            engine_config,
            settings.web_client_id.clone(),
            waker.clone(),
        );
        let wake = waker.clone();
        let media_controls = options
            .media_controls
            .then(|| MediaService::spawn(move || wake.wake()));
        let wake = waker.clone();
        let tray = options
            .tray
            .then(|| TrayService::spawn(move || wake.wake()))
            .flatten();

        let session = SessionState::load(&dirs.session_file());
        let first_page = session
            .last_page
            .as_deref()
            .and_then(Page::decode)
            .filter(|page| !matches!(page, Page::Settings | Page::Queue | Page::Plugins))
            .unwrap_or(Page::Home);

        let updater = crate::updates::install::Updater::new(&dirs.state, waker.clone());

        let mut app = Self {
            dirs,
            settings,
            settings_dirty: false,
            last_settings_save: Instant::now(),
            backend,
            media_controls,
            media_art: None,
            tray,
            window_hidden: false,
            hide_intent: false,
            wants_show: false,
            switch_intent: false,
            control_commands: None,
            control_now_playing: None,
            control_devices: None,
            control_devices_stale: true,
            offline: false,
            palette: Palette::dark(),
            applied_dark: None,
            auth: AuthStatus::Starting,
            user: None,
            local_device_id: None,
            local_ready: false,
            local_playback: LocalPlayback::Unavailable,
            local: LocalState::default(),
            remote: None,
            remote_polled_at: Instant::now(),
            remote_poll_wanted: true,
            remote_pushed_at: None,
            selected_played: None,
            remote_play: None,
            refused_play: None,
            local_transfer_sequence: None,
            remote_poll_pending: false,
            remote_command_at: None,
            remote_poll_seq: 0,
            session_dirty: false,
            last_session_save: Instant::now(),
            zoom_applied: false,
            winamp_level_reassert: 0,
            devices: Vec::new(),
            receivers: Vec::new(),
            activating_receiver: None,
            devices_loading: false,
            devices_fetched_at: None,
            selected_device: None,
            queue: Loadable::NotLoaded,
            queue_fetched_at: None,
            library: Library::default(),
            home: HomeData::default(),
            search: SearchState::default(),
            playlist_pages: HashMap::new(),
            load_generation: 0,
            album_pages: HashMap::new(),
            artist_pages: HashMap::new(),
            show_pages: HashMap::new(),
            track_cache: HashMap::new(),
            track_requests: HashSet::new(),
            plugins: Vec::new(),
            disabled_plugins: HashSet::new(),
            history: vec![first_page],
            history_index: 0,
            saved: HashMap::new(),
            saved_pending: HashSet::new(),
            playlist_undo: None,
            asked_private: None,
            accents: HashMap::new(),
            accent_pending: HashSet::new(),
            dialog: None,
            show_queue_panel: session.queue_open.unwrap_or(false),
            show_lyrics_panel: false,
            stage_open: false,
            provider_revision: 0,
            lyrics_uri: None,
            lyrics_retries: 0,
            lyrics_retry_at: None,
            lyrics: Loadable::NotLoaded,
            translation: Loadable::NotLoaded,
            translation_uri: None,
            translation_target: None,
            lyrics_following: true,
            lyrics_line_shown: None,
            show_devices: false,
            toasts: Vec::new(),
            actions: Vec::new(),
            volume_before_mute: None,
            pending_play_keys: Vec::new(),
            pending_play_at: None,
            queued_play: None,
            meter: crate::vis::Meter::default(),
            local_list: None,
            manual_offer: None,
            dropped_plugins: Default::default(),
            pending_plugin_install: None,
            pending_catalog_offer: None,
            pending_transfer_to: None,
            remote_recheck_at: None,
            seek_preview: None,
            volume_preview: None,
            session_window_size: session.window_size,
            session_window_pos: session.window_pos,
            last_window_size: None,
            last_window_pos: None,
            window_maximized: session.window_maximized,
            last_eviction: Instant::now(),
            sign_in_url: None,
            web_app: None,
            pending_remote_position: None,
            pending_remote_volume: None,
            pending_local_volume: None,
            optimistic_playing: None,
            intent_track: None,
            shuffle_wanted: session.shuffle_on,
            repeat_wanted: RepeatMode::from_api(&session.repeat),
            shuffle_set_at: None,
            unavailable_at: Vec::new(),
            last_unavailable_reconnect: None,
            premium_notice_shown: false,
            assumed_context: None,
            last_now_playing_uri: None,
            playlist_busy: false,
            quit_requested: false,
            scroll_lock: None,
            scroll_from_trackpad: false,
            scroll_history: egui::util::History::new(2..16, 0.1),
            scroll_accum: egui::Vec2::ZERO,
            glide: None,
            scroll_last_event: None,
            table_sorts: session
                .sorts
                .iter()
                .filter_map(|(page, sort)| Some((Page::decode(page)?, *sort)))
                .collect(),
            user_names: HashMap::new(),
            recent_contexts: session.recent_contexts.clone(),
            resume_context: session.last_context.clone(),
            resume_track: session.last_track.clone(),
            resume_position_ms: session.last_position_ms,
            update: None,
            last_update_check: None,
            update_checking: false,
            updater,
            winamp: crate::winamp::WinampState::new(session.winamp_pos, tap, eq),
        };
        app.local.volume = app.settings.volume;
        app.refresh_plugins();
        app
    }

    /// Watches the queue control clients fill and keeps the snapshots they
    /// read -- now playing, and the device list -- fresh.
    pub fn set_remote_control(&mut self, guard: &crate::single_instance::Guard) {
        self.control_commands = Some(guard.commands());
        self.control_now_playing = Some(guard.now_playing_slot());
        self.control_devices = Some(guard.devices_slot());
    }

    /// Per-window setup: fonts, icons, loaders, theme. Called every time a
    /// window is (re)created around this long-lived application state.
    pub fn attach(&mut self, ctx: &egui::Context) {
        theme::install(ctx);
        ctx.add_bytes_loader(std::sync::Arc::new(self.backend.art().clone()));
        ctx.set_theme(match self.settings.theme {
            ThemeChoice::Dark => egui::ThemePreference::Dark,
            ThemeChoice::Light => egui::ThemePreference::Light,
            ThemeChoice::System => egui::ThemePreference::System,
        });
        self.applied_dark = None;
        self.winamp.forget_textures();
        self.window_hidden = false;
        self.hide_intent = false;
        self.wants_show = false;
        self.switch_intent = false;
        if let Some(tray) = &mut self.tray {
            tray.attach();
        }
        if self.settings.winamp_window {
            // The mini player sizes itself; the big window's geometry
            // waits here for its return.
            if self.settings.winamp_on_top {
                self.winamp_level_reassert = 3;
            }
            return;
        }
        // the frames that follow may all be maximised ones, which say nothing
        // of the size underneath, so it is carried over here.
        self.last_window_size = self.session_window_size.take().or(self.last_window_size);
        self.last_window_pos = self.session_window_pos.take().or(self.last_window_pos);
        // eframe opens the window already maximised, and windows only takes an
        // ordinary size from one that isn't.
        if self.window_maximized {
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(false));
        }
        if let Some(size) = self.last_window_size {
            // Clamp to a sane range so a stale session never creates an
            // unusable window; the OS will further clamp to the monitor.
            if (400.0..=3000.0).contains(&size[0]) && (300.0..=2000.0).contains(&size[1]) {
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
                    size[0], size[1],
                )));
            }
        }
        if let Some(pos) = self.last_window_pos {
            // On Wayland this is a no-op. Validate against a large virtual
            // desktop so a window that was on a now-disconnected monitor
            // doesn't open off-screen.
            if (-1000.0..=5000.0).contains(&pos[0]) && (-1000.0..=5000.0).contains(&pos[1]) {
                ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(
                    pos[0], pos[1],
                )));
            }
        }
        if self.window_maximized {
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
        }
        // egui's consensus wheel speed is 40 points per line, about a third
        // of what every other player scrolls per notch; trackpads report
        // pixels and are unaffected (#32).
        ctx.options_mut(|options| options.input_options.line_scroll_speed = 120.0);
    }

    /// The window is gone but the process stays: audio, the tray, and the
    /// media controls keep running until Show or Quit.
    pub fn window_gone(&mut self) {
        // The Winamp window went with it; it comes back where it was.
        self.winamp.remember_position();
        self.winamp.forget_textures();
        self.window_hidden = true;
        self.hide_intent = false;
        self.wants_show = false;
        if let Some(tray) = &mut self.tray {
            tray.hidden();
        }
    }

    /// Whether closing the window keeps the app in the tray rather than
    /// quitting.
    pub fn hides_to_tray(&self) -> bool {
        self.tray.is_some() && self.settings.keep_playing_in_background
    }

    // ---- derived state -----------------------------------------------------

    pub fn page(&self) -> &Page {
        &self.history[self.history_index]
    }

    pub fn is_connected(&self) -> bool {
        matches!(self.auth, AuthStatus::Connected { .. })
    }

    pub fn user_id(&self) -> Option<&str> {
        self.user.as_ref().map(|user| user.id.as_str())
    }

    pub fn is_saved(&self, uri: &str) -> Option<bool> {
        self.saved.get(uri).copied()
    }

    fn remote_fresh(&self) -> Option<&RemoteSnapshot> {
        self.remote
            .as_ref()
            .filter(|remote| remote.received_at.elapsed() < REMOTE_FRESH)
    }

    /// Where playback commands go: this computer's player or a remote device.
    pub fn target(&self) -> Target {
        if self.local_ready && self.local.is_active() {
            return Target::Local;
        }
        if let Some(selected) = &self.selected_device
            && Some(selected.as_str()) != self.local_device_id.as_deref()
        {
            return Target::Remote(Some(selected.clone()));
        }
        if let Some(remote) = self.remote_fresh() {
            let device = remote.state.device.as_ref();
            let is_local = device
                .and_then(|device| device.id.as_deref())
                .is_some_and(|id| Some(id) == self.local_device_id.as_deref());
            if !is_local && (remote.state.is_playing || remote.state.item.is_some()) {
                return Target::Remote(device.and_then(|device| device.id.clone()));
            }
        }
        if self.local_ready {
            Target::Local
        } else {
            Target::Remote(None)
        }
    }

    /// Whether the player holds `uri`, as the song itself or as the list it
    /// comes from, and if so whether it is sounding.
    pub fn holds(&self, uri: &str) -> Option<bool> {
        let now = self.now_playing()?;
        (now.uri == uri || self.playing_context_uri().as_deref() == Some(uri))
            .then_some(now.playing)
    }

    /// The context playing as the interface should show it: the one just
    /// asked for until Spotify's state confirms it, then Spotify's own.
    pub fn playing_context_uri(&self) -> Option<String> {
        let remote = self
            .remote
            .as_ref()
            .and_then(|remote| remote.state.context.as_ref())
            .map(|context| context.uri.clone());
        if let Some(assumed) = &self.assumed_context {
            let held = assumed.at.elapsed() < ASSUMED_CONTEXT_HOLD;
            // A view of a context plays as plain tracks, so no state will
            // ever name the context: the assumption stands while nothing
            // names another one and something is believed to be playing.
            let contradicted = remote.as_deref().is_some_and(|uri| uri != assumed.uri);
            if held || (!contradicted && self.believed_playing()) {
                return (!assumed.uri.is_empty()).then(|| assumed.uri.clone());
            }
        }
        remote
    }

    /// Whether the playing context shuffles, honouring a shuffle the
    /// interface just asked for ahead of Spotify's state.
    /// The track the interface should mark as current: the one a click
    /// just asked for, until a report names it or the moment passes.
    pub fn current_track_uri(&self) -> Option<String> {
        if let Some((uri, at)) = &self.intent_track
            && at.elapsed() < PLAYBACK_HOLD
        {
            return Some(uri.clone());
        }
        self.now_playing().map(|now| now.uri)
    }

    /// Whether something plays, as the interface should show it: what it
    /// just asked for, before any state reports back.
    pub fn believed_playing(&self) -> bool {
        if let Some((playing, at)) = self.optimistic_playing
            && at.elapsed() < PLAYBACK_HOLD
        {
            return playing;
        }
        self.now_playing().is_some_and(|now| now.playing)
    }

    pub fn playing_context_shuffle(&self) -> bool {
        self.shuffle_wanted
    }

    /// The playing thing as a playable item, for menus that act on it:
    /// the cached full track when known, a minimal one otherwise.
    pub fn now_playing_item(&self) -> Option<PlayableItem> {
        let now = self.now_playing()?;
        if now.is_episode {
            return None;
        }
        if let Some(track) = now.id.as_deref().and_then(|id| self.track_cache.get(id)) {
            return Some(PlayableItem::Track(track.clone()));
        }
        Some(PlayableItem::Track(Track {
            id: now.id.clone(),
            uri: now.uri.clone(),
            name: now.title.clone(),
            artists: now.artists.clone(),
            duration_ms: now.duration_ms,
            ..Track::default()
        }))
    }

    pub fn now_playing(&self) -> Option<NowPlaying> {
        if self.local.is_active() && self.local_transfer_sequence.is_none() {
            let track = self.local.track.as_ref()?;
            let cached = track
                .uri
                .rsplit(':')
                .next()
                .and_then(|id| self.track_cache.get(id));
            let artists = cached
                .map(|cached| cached.artists.clone())
                .unwrap_or_else(|| {
                    track
                        .artists
                        .iter()
                        .map(|name| ArtistRef {
                            id: None,
                            name: name.clone(),
                            uri: None,
                        })
                        .collect()
                });
            let playing = match self.optimistic_playing {
                Some((playing, at)) if at.elapsed() < PLAYBACK_HOLD => playing,
                _ => self.local.playback == Playback::Playing,
            };
            return Some(NowPlaying {
                local: true,
                device_name: None,
                uri: track.uri.clone(),
                id: util::uri_id(&track.uri).map(str::to_string),
                title: track.title.clone(),
                subtitle: track.artist_names(),
                artists,
                album_name: track.album.clone(),
                album_id: cached
                    .and_then(|cached| cached.album.as_ref())
                    .map(|album| album.id.clone()),
                show_id: None,
                art_url: track.art_url.clone(),
                art_small: track
                    .art_small_url
                    .clone()
                    .or_else(|| track.art_url.clone()),
                duration_ms: track.duration_ms,
                position_ms: self.local.position_now(),
                playing,
                loading: self.local.playback == Playback::Loading,
                shuffle: self.shuffle_wanted,
                repeat: self.local_repeat(),
                volume_percent: volume_to_percent(self.local.volume),
                can_control: true,
                is_episode: track.is_episode,
            });
        }
        let remote = self.remote_fresh()?;
        // When the snapshot names this very computer as its device, the
        // local engine is the truth, and it just said it has nothing: a
        // poll from before a stop must not say otherwise.
        if self.local_device_id.is_some()
            && remote
                .state
                .device
                .as_ref()
                .and_then(|device| device.id.as_deref())
                == self.local_device_id.as_deref()
        {
            return None;
        }
        let item = remote.state.item.as_ref()?;
        let device = remote.state.device.as_ref();
        let playing = match self.optimistic_playing {
            Some((playing, at)) if at.elapsed() < PLAYBACK_HOLD => playing,
            _ => remote.state.is_playing,
        };
        let position = match self.pending_remote_position {
            Some((position, at)) if at.elapsed() < OPTIMISTIC_HOLD => position,
            _ => {
                let base = remote.state.progress_ms.unwrap_or(0);
                if remote.state.is_playing {
                    (base as u64 + remote.received_at.elapsed().as_millis() as u64)
                        .min(item.duration_ms() as u64) as u32
                } else {
                    base
                }
            }
        };
        let volume = match self.pending_remote_volume {
            Some((volume, at)) if at.elapsed() < OPTIMISTIC_HOLD => volume,
            _ => device
                .and_then(|device| device.volume_percent)
                .unwrap_or(50),
        };
        let (artists, album_name, album_id, show_id, is_episode) = match item {
            PlayableItem::Track(track) => (
                track.artists.clone(),
                track
                    .album
                    .as_ref()
                    .map(|album| album.name.clone())
                    .unwrap_or_default(),
                track.album.as_ref().map(|album| album.id.clone()),
                None,
                false,
            ),
            PlayableItem::Episode(episode) => (
                Vec::new(),
                episode
                    .show
                    .as_ref()
                    .map(|show| show.name.clone())
                    .unwrap_or_default(),
                None,
                episode.show.as_ref().map(|show| show.id.clone()),
                true,
            ),
        };
        Some(NowPlaying {
            local: false,
            device_name: device.map(|device| device.name.clone()),
            uri: item.uri().to_string(),
            id: item.id().map(str::to_string),
            title: item.name().to_string(),
            subtitle: item.subtitle(),
            artists,
            album_name,
            album_id,
            show_id,
            art_url: item.image(640).map(str::to_string),
            art_small: item.image(64).map(str::to_string),
            duration_ms: item.duration_ms(),
            position_ms: position,
            playing,
            loading: false,
            shuffle: self.shuffle_wanted,
            repeat: RepeatMode::from_api(&remote.state.repeat_state),
            volume_percent: volume,
            can_control: device.is_none_or(|device| !device.is_restricted),
            is_episode,
        })
    }

    /// The play request for `key` (a context or track URI) is still waiting
    /// for Spotify to react.
    pub fn play_pending(&self, key: &str) -> bool {
        self.pending_fresh() && self.pending_play_keys.iter().any(|k| k == key)
    }

    pub fn any_play_pending(&self) -> bool {
        self.pending_fresh() && !self.pending_play_keys.is_empty()
    }

    fn pending_fresh(&self) -> bool {
        // A request queued behind a connecting engine stays pending for as
        // long as the engine may take; an ordinary request times out fast.
        self.queued_play.is_some()
            || self
                .pending_play_at
                .is_some_and(|at| at.elapsed() < Duration::from_secs(8))
    }

    fn set_play_pending(&mut self, keys: Vec<String>) {
        self.pending_play_keys = keys;
        self.pending_play_at = Some(Instant::now());
    }

    fn clear_play_pending(&mut self) {
        self.pending_play_keys.clear();
        self.pending_play_at = None;
    }

    /// The colour of a cover, asked for once and kept. Until it lands the
    /// answer is a grey, which every tone reads as no colour at all.
    pub fn art_hue(&mut self, url: &str) -> Color32 {
        self.tint_for(url).unwrap_or(Color32::from_gray(90))
    }

    /// The colour of what is playing: the player wears it everywhere, and
    /// pages without a colour of their own take a trace of it.
    pub fn playing_hue(&mut self) -> Color32 {
        let Some(now) = self.now_playing() else {
            return theme::SIGNATURE;
        };
        match now.art_url.or(now.art_small) {
            Some(url) => self.art_hue(&url),
            None => theme::field_for(&now.uri),
        }
    }

    fn tint_for(&mut self, url: &str) -> Option<Color32> {
        if let Some(color) = self.accents.get(url) {
            return Some(*color);
        }
        if self.accent_pending.insert(url.to_string()) {
            self.backend.send(Command::Accent {
                url: url.to_string(),
            });
        }
        None
    }

    // ---- frame ---------------------------------------------------------------

    fn handle_events(&mut self) {
        for event in self.backend.poll() {
            // sample data keeps its own state, but its covers' colours are real.
            if self.offline && !matches!(event, Event::Accent { .. }) {
                continue;
            }
            match event {
                Event::Auth(status) => self.handle_auth(status),
                Event::Playback(status) => self.handle_playback(status),
                Event::Receivers(receivers) => self.receivers = receivers,
                Event::ReceiverActivated { name, result } => {
                    self.activating_receiver = None;
                    match result {
                        Ok(()) => {
                            self.toast(format!("{name} is ready"));
                            // It takes a moment to appear in the device list.
                            self.pending_transfer_to = Some((name, Instant::now()));
                            self.devices_fetched_at = None;
                            self.refresh_devices();
                        }
                        Err(error) => self.toast_error(format!("{name}: {error}")),
                    }
                }
                Event::Local(state) => self.handle_local(*state),
                Event::RemoteChanged => {
                    self.remote_pushed_at.get_or_insert_with(Instant::now);
                }
                Event::RemoteVolume { device_id, volume } => {
                    self.handle_remote_volume(&device_id, volume);
                }
                Event::Api(response) => self.handle_api(*response),
                Event::Accent { url, color } => {
                    self.accent_pending.remove(&url);
                    let [r, g, b] = color;
                    self.accents.insert(url, Color32::from_rgb(r, g, b));
                }
                Event::Error(message) => self.toast_error(message),
                Event::ArtistOverview { id, result } => {
                    if let Some(page) = self.artist_pages.get_mut(&id) {
                        match result {
                            Ok(overview) => {
                                let uris: Vec<String> =
                                    overview.top_tracks.iter().map(|t| t.uri.clone()).collect();
                                page.header = overview.header;
                                page.monthly_listeners = overview.monthly_listeners;
                                page.top_tracks = Loadable::Loaded(overview.top_tracks);
                                page.related = Loadable::Loaded(overview.related);
                                self.request_contains(uris);
                            }
                            Err(error) => {
                                // fall back to the Web API, which may still answer.
                                log::warn!("artist overview {id} failed: {error}");
                                page.overview_requested = false;
                                page.top_tracks = Loadable::Failed(error.clone());
                                page.related = Loadable::Failed(error);
                                self.backend
                                    .api(ApiRequest::ArtistTopTracks { id: id.clone() });
                                self.backend.api(ApiRequest::RelatedArtists { id });
                            }
                        }
                    }
                }
                Event::Lyrics {
                    provider_revision,
                    uri,
                    result,
                } => {
                    if provider_revision == self.provider_revision
                        && self.lyrics_uri.as_deref() == Some(uri.as_str())
                    {
                        self.lyrics = match result {
                            Ok(found) => Loadable::Loaded(found),
                            Err(error) => self.lyrics_failed(error, Instant::now()),
                        };
                        if matches!(self.lyrics, Loadable::Loaded(Some(_))) {
                            self.request_translation();
                        }
                    }
                }
                Event::Translate {
                    provider_revision,
                    uri,
                    target,
                    result,
                } => {
                    if provider_revision == self.provider_revision
                        && self.translation_uri.as_deref() == Some(uri.as_str())
                        && self.translation_target.as_deref() == Some(target.as_str())
                    {
                        self.translation = match result {
                            Ok(found) => Loadable::Loaded(found),
                            Err(error) => Loadable::Failed(error),
                        };
                    }
                }
                Event::PluginDisabled { id, failures } => {
                    if self.disabled_plugins.insert(id.clone()) {
                        self.toast_error(format!(
                            "Plugin {id} disabled after {failures} consecutive failures"
                        ));
                    }
                }
                Event::PluginRecovered { id } => {
                    if self.disabled_plugins.remove(&id) {
                        self.toast(format!("Plugin {id} recovered"));
                    }
                }
                Event::PlaylistCache {
                    account_id,
                    id,
                    snapshot,
                    items,
                } => {
                    if self.user_id() != Some(account_id.as_str()) {
                        continue;
                    }
                    if let Some(page) = self.playlist_pages.get_mut(&id) {
                        page.pending_cache = Some((snapshot, items));
                    }
                    self.try_adopt_playlist_cache(&id);
                }
                Event::UserName { id, name } => {
                    self.user_names.insert(id, name);
                }
                Event::WebApp { client_id } => self.web_app = client_id,
                Event::UpdateChecked { manual, result } => {
                    self.update_checking = false;
                    match result {
                        Ok(Some(notice)) => {
                            if manual {
                                self.dialog = Some(Dialog::Update);
                            } else if self.update.as_ref() != Some(&notice) {
                                self.toast(format!("Woofer {} is out", notice.version));
                            }
                            self.update = Some(notice);
                        }
                        Ok(None) => {
                            self.update = None;
                            if manual {
                                self.toast("Woofer is up to date");
                            } else {
                                log::debug!("this is the newest release");
                            }
                        }
                        Err(error) if manual => {
                            self.toast_error(format!("Couldn't check for updates: {error}"));
                        }
                        Err(error) => {
                            log::debug!("could not check for a newer release: {error}");
                        }
                    }
                }
            }
        }
    }

    fn handle_auth(&mut self, status: AuthStatus) {
        match &status {
            AuthStatus::Connected { .. } => {
                self.sign_in_url = None;
                self.reset_data();
                self.load_playlists();
                self.ensure_loaded(self.page().clone());
                self.poll_remote(true);
            }
            AuthStatus::WaitingForBrowser { url } => self.sign_in_url = Some(url.clone()),
            AuthStatus::SignedOut => {
                self.sign_in_url = None;
                self.drop_queued_play();
                self.web_app = None;
                self.user = None;
                self.premium_notice_shown = false;
                self.local = LocalState::default();
                self.local_ready = false;
                self.local_device_id = None;
                self.local_playback = LocalPlayback::Unavailable;
                self.remote = None;
                self.reset_data();
            }
            AuthStatus::Failed(message) => {
                self.sign_in_url = None;
                self.toast_error(message.clone());
            }
            _ => {}
        }
        self.auth = status;
    }

    fn handle_playback(&mut self, status: LocalPlayback) {
        match &status {
            LocalPlayback::Ready { device_id } => {
                self.local_device_id = Some(device_id.clone());
                self.local_ready = true;
                if let Some(request) = self.queued_play.take() {
                    self.play_request(request, false);
                }
            }
            LocalPlayback::Unavailable => {
                self.local_ready = false;
                self.local_device_id = None;
                self.drop_queued_play();
            }
            LocalPlayback::Failed(message) => {
                self.local_ready = false;
                self.drop_queued_play();
                self.toast_error(format!("Can't play on this computer: {message}"));
            }
            LocalPlayback::Authorizing => {
                self.toast(if self.queued_play.is_some() {
                    "Approve playback in your browser and your music starts here"
                } else {
                    "Approve playback in your browser to play on this computer"
                });
            }
            LocalPlayback::Connecting => {}
        }
        self.local_playback = status;
    }

    /// forgets a song that was waiting for this computer's player.
    fn drop_queued_play(&mut self) {
        if self.queued_play.take().is_some() {
            self.clear_play_pending();
        }
    }

    /// Spotify said this account is on the Free plan.
    fn is_free_account(&self) -> bool {
        self.user
            .as_ref()
            .and_then(|user| user.product.as_deref())
            .is_some_and(|product| product != "premium")
    }

    fn reset_data(&mut self) {
        self.remote_play = None;
        self.refused_play = None;
        self.selected_played = None;
        self.local_transfer_sequence = None;
        self.library = Library::default();
        self.home = HomeData::default();
        self.playlist_pages.clear();
        self.album_pages.clear();
        self.artist_pages.clear();
        self.show_pages.clear();
        self.saved.clear();
        self.saved_pending.clear();
        self.queue = Loadable::NotLoaded;
        self.devices.clear();
        self.control_devices_stale = true;
        self.devices_fetched_at = None;
        self.search.results = Loadable::NotLoaded;
        self.search.committed.clear();
    }

    /// A volume turned on the device playing elsewhere, shown without a poll.
    fn handle_remote_volume(&mut self, device_id: &str, volume: u16) {
        if self.remote_poll_pending {
            // the answer on its way may still carry the volume from before.
            self.remote_pushed_at.get_or_insert_with(Instant::now);
        }
        if let Some(device) = self
            .remote
            .as_mut()
            .and_then(|remote| remote.state.device.as_mut())
            // some devices have no id in the Web API; the push names the one
            // that plays, so it is them.
            && device.id.as_deref().is_none_or(|id| id == device_id)
        {
            device.volume_percent = Some(volume_to_percent(volume));
        }
    }

    fn handle_local(&mut self, state: LocalState) {
        if self.local_transfer_sequence != Some(state.track_sequence) {
            self.local_transfer_sequence = None;
        }
        let track_changed = state.track != self.local.track;
        let reconnected = state.connected && !self.local.connected;
        if state.shuffle != self.local.shuffle
            && self
                .shuffle_set_at
                .is_none_or(|at| at.elapsed() > Duration::from_secs(5))
        {
            // Another client toggled it; that is the listener too.
            self.shuffle_wanted = state.shuffle;
        }
        if state.playback != self.local.playback {
            self.optimistic_playing = None;
            if matches!(state.playback, Playback::Playing | Playback::Loading) {
                self.clear_play_pending();
            }
        }
        if state.track != self.local.track {
            self.clear_play_pending();
            if let (Some(track), Some((intent, _))) = (&state.track, &self.intent_track)
                && track.uri == *intent
            {
                // The engine reports the very track that was asked for.
                self.intent_track = None;
            }
        }
        let held_volume = self.held_local_volume(state.volume);
        if held_volume.is_none() && state.volume != self.settings.volume {
            self.settings.volume = state.volume;
            self.settings_dirty = true;
        }
        if state.seek_sequence != self.local.seek_sequence
            && let Some(controls) = &self.media_controls
        {
            controls.seeked(state.position_ms);
        }
        if let Some(error) = &state.error
            && self.local.error.as_deref() != Some(error.as_str())
        {
            self.toast_error(error.clone());
            // One unavailable track is Spotify's catalogue; several in a
            // row is the session's audio-key service gone bad, which
            // leaves librespot feeding the decoder encrypted bytes and
            // skipping through the whole album. A fresh session cures it.
            if error.starts_with("This item isn't available") {
                let now = Instant::now();
                self.unavailable_at
                    .retain(|at| now.duration_since(*at) < Duration::from_secs(20));
                self.unavailable_at.push(now);
                if self.unavailable_at.len() >= 3
                    && self
                        .last_unavailable_reconnect
                        .is_none_or(|at| at.elapsed() > Duration::from_secs(60))
                {
                    self.unavailable_at.clear();
                    self.last_unavailable_reconnect = Some(now);
                    self.backend.send(Command::Reconnect);
                    self.toast("Spotify's audio service faltered; reconnecting local playback");
                }
            }
        }
        if let Some(seed) = autoplay_seed(
            self.local_list.as_deref(),
            self.settings.autoplay,
            &self.local,
            &state,
        ) {
            log::info!("the list ended; starting autoplay after {seed}");
            self.local_list = None;
            self.backend.player(PlayerCommand::Load(LoadSpec {
                context_uri: Some(seed),
                play: true,
                autoplay: true,
                ..LoadSpec::default()
            }));
        }
        self.local = state;
        if let Some(volume) = held_volume {
            self.local.volume = volume;
        }
        if track_changed {
            self.on_now_playing_changed();
        }
        if reconnected {
            if let Some(request) = self.queued_play.take() {
                self.play_request(request, false);
            }
            // Names asked about before the session existed never got an
            // answer and showed as bare ids; ask again now that someone
            // can answer.
            let unresolved: Vec<String> = self
                .user_names
                .iter()
                .filter(|(_, name)| name.is_none())
                .map(|(id, _)| id.clone())
                .collect();
            for id in &unresolved {
                self.user_names.remove(id);
            }
            self.request_user_names(unresolved);
        }
    }

    fn on_now_playing_changed(&mut self) {
        let Some(now) = self.now_playing() else {
            return;
        };
        if self.last_now_playing_uri.as_deref() == Some(now.uri.as_str()) {
            return;
        }
        self.last_now_playing_uri = Some(now.uri.clone());
        // a new track is a new resume point.
        self.session_dirty = true;
        self.resume_context = self.playing_context_uri();
        self.resume_track = Some(now.uri.clone());
        self.resume_position_ms = 0;
        if now.local
            && !now.is_episode
            && let Some(id) = &now.id
            && !self.track_cache.contains_key(id)
            && self.track_requests.insert(id.clone())
        {
            self.backend.api(ApiRequest::Track { id: id.clone() });
        }
        self.request_contains(vec![now.uri.clone()]);
        if matches!(self.page(), Page::Queue)
            || self.show_queue_panel
            || (self.settings.winamp_window && self.settings.playlist_open)
        {
            self.refresh_queue(true);
        }
        if self.show_lyrics_panel || self.stage_open {
            self.request_lyrics();
        }
    }

    /// A lyrics service's outages come in short bursts, so a failure stays
    /// "looking" and is asked again a few times before it is shown.
    fn lyrics_failed(
        &mut self,
        error: String,
        now: Instant,
    ) -> Loadable<Option<crate::lyrics::Lyrics>> {
        let Some(wait) = LYRICS_RETRIES.get(self.lyrics_retries) else {
            return Loadable::Failed(error);
        };
        self.lyrics_retries += 1;
        self.lyrics_retry_at = Some(now + *wait);
        Loadable::Loading
    }

    /// Asks again once the wait is over, if the song is still the one waiting.
    fn retry_lyrics_when_due(&mut self, now: Instant) {
        if self.lyrics_retry_at.is_none_or(|at| now < at) {
            return;
        }
        self.lyrics_retry_at = None;
        let waiting = self.lyrics_uri.as_deref();
        if self
            .now_playing()
            .is_none_or(|playing| Some(playing.uri.as_str()) != waiting)
        {
            return;
        }
        self.lyrics = Loadable::NotLoaded;
        self.request_lyrics();
    }

    /// Asks for the playing track's lyrics unless they are here or on the
    /// way. Podcasts have no lyrics to ask for.
    pub fn request_lyrics(&mut self) {
        let Some(now) = self.now_playing() else {
            return;
        };
        let same_song = self.lyrics_uri.as_deref() == Some(now.uri.as_str());
        if same_song && !matches!(self.lyrics, Loadable::NotLoaded | Loadable::Failed(_)) {
            return;
        }
        if !same_song {
            self.lyrics_retries = 0;
            self.lyrics_retry_at = None;
        } else if matches!(self.lyrics, Loadable::Failed(_)) {
            // a shown failure asked for again is a click: start over.
            self.lyrics_retries = 0;
        }
        self.lyrics_uri = Some(now.uri.clone());
        self.lyrics_following = true;
        self.lyrics_line_shown = None;
        if now.is_episode || self.offline {
            self.lyrics = Loadable::Loaded(None);
            return;
        }
        self.lyrics = Loadable::Loading;
        self.translation = Loadable::NotLoaded;
        self.backend.send(Command::Lyrics(Box::new(LyricsRequest {
            provider_revision: self.provider_revision,
            uri: now.uri,
            query: crate::lyrics::Query {
                artist: now
                    .artists
                    .first()
                    .map(|artist| artist.name.clone())
                    .unwrap_or_default(),
                title: now.title,
                album: now.album_name,
                duration_ms: now.duration_ms,
            },
            chains: self.settings.provider_chains.clone(),
        })));
    }

    /// The translation and romanization for the lyrics being shown, when it is
    /// current: same track and same target language as what was asked for.
    pub fn current_translation(&self) -> Option<&crate::translate::Translation> {
        let uri = self.lyrics_uri.as_deref()?;
        if self.translation_uri.as_deref() != Some(uri) {
            return None;
        }
        if self.translation_target.as_deref() != Some(self.settings.lyrics_language.as_str()) {
            return None;
        }
        match &self.translation {
            Loadable::Loaded(Some(translation)) => Some(translation),
            _ => None,
        }
    }

    /// Asks for the panel's translation and romanization unless they are here
    /// or on the way. One request covers both; the lyrics must be in first.
    pub fn request_translation(&mut self) {
        if !self.settings.lyrics_show_translation && !self.settings.lyrics_romanize {
            return;
        }
        let Some(lyrics) = (match &self.lyrics {
            Loadable::Loaded(Some(lyrics)) if !lyrics.instrumental => Some(lyrics),
            _ => None,
        }) else {
            return;
        };
        let Some(now) = self.now_playing() else {
            return;
        };
        let uri = now.uri.clone();
        let target = self.settings.lyrics_language.clone();
        if self.translation_uri.as_deref() == Some(uri.as_str())
            && self.translation_target.as_deref() == Some(target.as_str())
            && matches!(self.translation, Loadable::Loaded(_) | Loadable::Loading)
        {
            return;
        }
        if now.is_episode || self.offline {
            return;
        }
        self.translation_uri = Some(uri.clone());
        self.translation_target = Some(target.clone());
        self.translation = Loadable::Loading;
        self.backend
            .send(Command::Translate(Box::new(TranslateRequest {
                provider_revision: self.provider_revision,
                uri,
                lines: lyrics.lines.iter().map(|line| line.text.clone()).collect(),
                target,
                chains: self.settings.provider_chains.clone(),
            })));
    }

    /// Asks for the panel's translation again, even when an answer or a
    /// failure is already showing: the buttons in the panel retry through
    /// this, so a moment of bad network does not cost the song its echo.
    pub fn retry_translation(&mut self) {
        self.translation = Loadable::NotLoaded;
        self.translation_uri = None;
        self.translation_target = None;
        self.request_translation();
    }

    /// Hands the panel a translation for the track whose lyrics are showing,
    /// as an answer from the backend would. Demo mode and tests show one
    /// this way without asking the network.
    pub fn adopt_translation(&mut self, translation: crate::translate::Translation) {
        self.translation_uri = self.lyrics_uri.clone();
        self.translation_target = Some(self.settings.lyrics_language.clone());
        self.translation = Loadable::Loaded(Some(translation));
    }

    fn tick(&mut self, ctx: &egui::Context) {
        if self.winamp_level_reassert > 0 {
            self.winamp_level_reassert -= 1;
            self.push_winamp_level(ctx);
            if self.winamp_level_reassert > 0 {
                ctx.request_repaint();
            }
        }
        let now = Instant::now();
        self.retry_lyrics_when_due(now);
        if let Some(at) = self.lyrics_retry_at {
            ctx.request_repaint_after(at.saturating_duration_since(now));
        }
        if !self.zoom_applied {
            self.zoom_applied = true;
            let zoom = self.settings.zoom.clamp(0.5, 2.5);
            if (zoom - 1.0).abs() > 0.001 {
                ctx.set_zoom_factor(zoom);
            }
        } else {
            let zoom = ctx.zoom_factor();
            if (zoom - self.settings.zoom).abs() > 0.001 {
                // Ctrl+plus/minus zoomed; remembered for the next start.
                self.settings.zoom = zoom;
                self.settings_dirty = true;
            }
        }
        self.toasts
            .retain(|toast| toast.created.elapsed().as_secs_f32() < toast.lifetime());

        // the new version is in place and the listener asked for it, so this
        // one makes way. `main` starts the other as this one ends.
        if !self.quit_requested
            && self.updater.stage() == crate::updates::install::Stage::Ready
            && !self.offline
        {
            self.actions.push(Action::Quit);
        }

        if self.settings.check_for_updates
            && !self.offline
            && self
                .last_update_check
                .is_none_or(|at| at.elapsed() >= crate::updates::CHECK_INTERVAL)
        {
            self.check_for_updates(false);
        }

        if self.is_connected() && !self.offline {
            if self.remote_poll_due_in().is_some_and(|due| due.is_zero()) {
                self.poll_remote(false);
            }
            if let Some(due) = self.remote_recheck_at
                && Instant::now() >= due
            {
                self.remote_recheck_at = None;
                self.poll_remote(true);
            }
            if self.show_devices
                && !self.devices_loading
                && self
                    .devices_fetched_at
                    .is_none_or(|at| at.elapsed() > DEVICES_FRESH)
            {
                self.refresh_devices();
            }
            if self.queue_visible()
                && !self.queue.is_loading()
                && self
                    .queue_fetched_at
                    .is_none_or(|at| at.elapsed() > Duration::from_secs(20))
            {
                self.refresh_queue(false);
            }
        }

        if let Some(typed) = self.search.typed_at {
            if typed.elapsed() >= SEARCH_DEBOUNCE {
                self.search.typed_at = None;
                let query = self.search.query.trim().to_string();
                self.run_search(query);
            } else {
                ctx.request_repaint_after(SEARCH_DEBOUNCE - typed.elapsed());
            }
        }

        if self.last_eviction.elapsed() > Duration::from_secs(20) {
            self.last_eviction = now;
            self.backend.art().evict(ctx);
        }
        self.sync_skin(ctx);
        if self.settings_dirty && self.last_settings_save.elapsed() > Duration::from_secs(2) {
            self.save_settings();
        }
        // the resume point moves while music plays, and nothing else marks the
        // session for saving then. Refresh it now and again so a session that
        // ends without a goodbye (a shutdown, a crash) resumes close by.
        if self.now_playing().is_some_and(|now| now.playing)
            && self.last_session_save.elapsed() > SESSION_REFRESH
        {
            self.session_dirty = true;
        }
        if self.session_dirty && self.last_session_save.elapsed() > Duration::from_secs(2) {
            self.save_session();
        }
        self.poll_plugin_install(ctx);
        if self.pending_plugin_install.is_none()
            && self.dialog.is_none()
            && let Some(path) = self.dropped_plugins.pop_front()
        {
            self.inspect_plugin(move || {
                let file = std::fs::File::open(path).map_err(|err| err.to_string())?;
                read_plugin_bytes(file)
            });
        }
    }

    /// Keeps the Winamp window wearing the skin the settings name: starts
    /// reading a newly chosen one, and puts it on once it is read. A skin
    /// that cannot be read is announced and the setting goes back to the
    /// one still on, so nothing is retried forever.
    fn sync_skin(&mut self, ctx: &egui::Context) {
        if self.settings.winamp_window
            && !self.winamp.is_loading()
            && self.winamp.worn != self.settings.skin
        {
            match self.settings.skin.clone() {
                None => self.winamp.wear(None, crate::skin::Skin::builtin()),
                Some(name) => self.winamp.load(name, &self.dirs.skins_dir(), ctx),
            }
        }
        if let Some(loaded) = self.winamp.poll() {
            self.skin_loaded(loaded);
        }
    }

    /// A skin has been read. A dropped file becomes the choice; a chosen
    /// name is already the choice, and if the choice moved on while this
    /// one was read, the next tick reads that one.
    fn skin_loaded(&mut self, loaded: crate::winamp::Loaded) {
        match loaded.result {
            Ok(skin) => {
                self.winamp
                    .wear(Some(loaded.name.clone()), std::sync::Arc::new(skin));
                if loaded.installed {
                    self.toast(format!(
                        "Added the {} skin",
                        crate::winamp::label(&loaded.name)
                    ));
                    self.winamp.list_choices(&self.dirs.skins_dir());
                    self.settings.skin = Some(loaded.name);
                    self.settings_dirty = true;
                }
            }
            Err(error) => {
                self.toast_error(format!("{}: {error}", crate::winamp::label(&loaded.name)));
                if !loaded.installed {
                    self.settings.skin = self.winamp.worn.clone();
                    self.settings_dirty = true;
                }
            }
        }
    }

    /// Hands the equalizer settings to the player's thread and marks them
    /// for saving.
    fn push_eq(&mut self) {
        if let Ok(mut shared) = self.winamp.eq.lock() {
            *shared = eq_settings(&self.settings);
        }
        self.settings_dirty = true;
    }

    /// Note that a setting changed, so the file is saved shortly.
    pub fn mark_settings_dirty(&mut self) {
        self.settings_dirty = true;
    }

    /// Note that the restorable session changed, so it is saved shortly.
    pub fn note_session_change(&mut self) {
        self.session_dirty = true;
    }

    fn save_settings(&mut self) {
        self.settings_dirty = false;
        self.last_settings_save = Instant::now();
        if self.offline {
            // Demo data must never overwrite the person's real preferences.
            return;
        }
        self.settings.save(&self.dirs.settings_file());
    }

    fn apply_theme(&mut self, ctx: &egui::Context) {
        let dark = ctx.theme() == egui::Theme::Dark;
        if self.applied_dark != Some(dark) {
            self.applied_dark = Some(dark);
            theme::apply(ctx, &self.palette);
        }
        let base = if dark {
            Palette::dark()
        } else {
            Palette::light()
        };
        // the sign-in screen keeps the plain palette its poster was drawn for.
        let palette = if self.user.is_none() {
            base
        } else {
            let hue = if self.settings.accent_from_art {
                self.playing_hue()
            } else {
                theme::SIGNATURE
            };
            let hue = theme::ease_color(ctx, egui::Id::new("window-hue"), hue);
            base.toned(hue, theme::Depth::Quiet)
        };
        if palette != self.palette {
            self.palette = palette;
            theme::apply(ctx, &self.palette);
        }
    }

    fn handle_tray(&mut self) {
        let Some(commands) = self.tray.as_ref().map(TrayService::drain_commands) else {
            return;
        };
        for command in commands {
            match command {
                TrayCommand::Show => self.actions.push(Action::ShowWindow),
                TrayCommand::ShowHide => self.actions.push(if self.window_hidden {
                    Action::ShowWindow
                } else {
                    Action::HideWindow
                }),
                TrayCommand::PlayPause => self.actions.push(Action::TogglePlay),
                TrayCommand::Next => self.actions.push(Action::Next),
                TrayCommand::Previous => self.actions.push(Action::Previous),
                TrayCommand::Quit => self.actions.push(Action::Quit),
            }
        }
    }

    fn handle_control_commands(&mut self) {
        let Some(queue) = &self.control_commands else {
            return;
        };
        let commands: Vec<ControlCommand> =
            std::mem::take(&mut *queue.lock().unwrap_or_else(|p| p.into_inner()));
        for command in commands {
            let playing = self.now_playing().is_some_and(|now| now.playing);
            let action = match command {
                ControlCommand::Show => Some(Action::ShowWindow),
                ControlCommand::PlayPause => Some(Action::TogglePlay),
                ControlCommand::Play => (!playing).then_some(Action::TogglePlay),
                ControlCommand::Pause => playing.then_some(Action::TogglePlay),
                ControlCommand::Next => Some(Action::Next),
                ControlCommand::Previous => Some(Action::Previous),
                ControlCommand::SeekBy(offset) => Some(Action::SeekBy(offset)),
                ControlCommand::VolumeBy(delta) => Some(Action::VolumeBy(delta)),
                ControlCommand::SetVolume(volume) => Some(Action::SetVolume(volume.min(100))),
                ControlCommand::ToggleMute => Some(Action::ToggleMute),
                ControlCommand::ToggleShuffle => Some(Action::ToggleShuffle),
                ControlCommand::CycleRepeat => Some(Action::CycleRepeat),
                ControlCommand::SetShuffle(shuffle) => Some(Action::SetShuffle(shuffle)),
                ControlCommand::SetRepeat(mode) => Some(Action::SetRepeat(mode)),
                ControlCommand::SeekTo(position) => Some(Action::Seek(position)),
                // Nothing playing is nothing to save, so the verb is a
                // no-op rather than an error the client has to handle.
                ControlCommand::ToggleSaved => {
                    self.now_playing().map(|now| Action::ToggleSaved(now.uri))
                }
                ControlCommand::PlayUri(uri) => Some(Action::PlayContext {
                    uri,
                    offset_uri: None,
                    offset_index: None,
                }),
                ControlCommand::Transfer(device_id) => Some(Action::Transfer(device_id)),
                ControlCommand::RefreshDevices => Some(Action::RefreshDevices),
                // The `url` verb only ever carries a link single_instance
                // has already shaped; the action parses it for itself.
                ControlCommand::OpenUrl(url) => Some(Action::ResolvePluginLink(url)),
            };
            if let Some(action) = action {
                self.actions.push(action);
            }
        }
    }

    fn handle_media_commands(&mut self) {
        let Some(commands) = self
            .media_controls
            .as_ref()
            .map(MediaService::drain_commands)
        else {
            return;
        };
        for command in commands {
            let playing = self.now_playing().is_some_and(|now| now.playing);
            let action = match command {
                MediaCommand::Play => (!playing).then_some(Action::TogglePlay),
                MediaCommand::Pause | MediaCommand::Stop => playing.then_some(Action::TogglePlay),
                MediaCommand::PlayPause => Some(Action::TogglePlay),
                MediaCommand::Next => Some(Action::Next),
                MediaCommand::Previous => Some(Action::Previous),
                MediaCommand::SeekBy(offset) => Some(Action::SeekBy(offset)),
                MediaCommand::SetPosition {
                    track_uri,
                    position_ms,
                } => self
                    .now_playing()
                    .filter(|now| now.uri == track_uri)
                    .map(|_| Action::Seek(position_ms)),
                MediaCommand::SetVolume(volume) => Some(Action::SetVolume(
                    (volume.clamp(0.0, 1.0) * 100.0).round() as u8,
                )),
                MediaCommand::SetShuffle(shuffle) => Some(Action::SetShuffle(shuffle)),
                MediaCommand::SetRepeat(mode) => Some(Action::SetRepeat(mode)),
                MediaCommand::OpenUri(uri) => Some(Action::PlayContext {
                    uri,
                    offset_uri: None,
                    offset_index: None,
                }),
                MediaCommand::Raise => Some(Action::ShowWindow),
                MediaCommand::Quit => Some(Action::Quit),
            };
            if let Some(action) = action {
                self.actions.push(action);
            }
        }
    }

    /// Returns the downloaded file for `url`, once the art cache has it.
    fn media_art_file(&mut self, url: &str) -> Option<PathBuf> {
        if let Some((known, file)) = &self.media_art
            && known == url
        {
            return Some(file.clone());
        }
        let file = self.backend.art().cached_file(url)?;
        self.media_art = Some((url.to_owned(), file.clone()));
        Some(file)
    }

    fn sync_media_controls(&mut self) {
        let art_file = self
            .now_playing()
            .and_then(|now| now.art_url)
            .and_then(|url| self.media_art_file(&url));
        let state = match self.now_playing() {
            Some(now) => MediaState {
                playback: if now.playing {
                    Playback::Playing
                } else if now.loading {
                    Playback::Loading
                } else {
                    Playback::Paused
                },
                track: Some(MediaTrack {
                    uri: now.uri.clone(),
                    title: now.title.clone(),
                    artists: now
                        .artists
                        .iter()
                        .map(|artist| artist.name.clone())
                        .collect(),
                    album: now.album_name.clone(),
                    art_url: now.art_url.clone(),
                    art_file,
                    duration_ms: now.duration_ms,
                }),
                position_ms: now.position_ms,
                volume: f64::from(now.volume_percent) / 100.0,
                shuffle: now.shuffle,
                repeat: now.repeat,
            },
            None => MediaState::default(),
        };
        if let Some(controls) = &mut self.media_controls {
            controls.update(state);
        }
        let playing = self.now_playing().is_some_and(|now| now.playing);
        if let Some(tray) = &mut self.tray {
            tray.set_playing(playing);
        }
        if let Some(slot) = &self.control_now_playing {
            let snapshot = self.control_snapshot();
            *slot.lock().unwrap_or_else(|p| p.into_inner()) = snapshot;
        }
        if self.control_devices_stale
            && let Some(slot) = self.control_devices.clone()
        {
            let snapshot = self.control_devices_snapshot();
            *slot.lock().unwrap_or_else(|p| p.into_inner()) = snapshot;
            self.control_devices_stale = false;
        }
    }

    /// One line for the control channel's `nowplaying` verb: tab-separated
    /// `state, title, artists, album, position_ms, duration_ms, volume,
    /// shuffle, repeat, art_url, saved, device`, or
    /// [`crate::single_instance::NOTHING_PLAYING`].
    ///
    /// The last three are what a Stream Deck key needs and a media key does
    /// not: something to draw, whether the heart is filled, and where the
    /// sound is coming out. They are appended rather than woven in, so a
    /// script written against the older nine fields still reads correctly.
    fn control_snapshot(&self) -> String {
        let Some(now) = self.now_playing() else {
            return crate::single_instance::NOTHING_PLAYING.to_owned();
        };
        let state = if now.playing { "playing" } else { "paused" };
        // Not every track has been looked up yet; say so rather than
        // claiming an unsaved track the client would draw as a hollow heart
        // and then watch fill in a moment later.
        let saved = match self.is_saved(&now.uri) {
            Some(true) => "yes",
            Some(false) => "no",
            None => "unknown",
        };
        // Local playback is this computer, which Spotify has not named in
        // the snapshot because it is not a remote device.
        let device = match (&now.device_name, now.local) {
            (Some(name), _) => name.as_str(),
            (None, true) => self.settings.device_name.as_str(),
            (None, false) => "",
        };
        // Tabs separate the fields, so a tab inside one would shift the rest.
        // This runs every frame, and titles almost never contain one, so the
        // usual answer borrows rather than allocating a copy per field.
        fn clean(text: &str) -> std::borrow::Cow<'_, str> {
            match text.contains('\t') {
                true => std::borrow::Cow::Owned(text.replace('\t', " ")),
                false => std::borrow::Cow::Borrowed(text),
            }
        }
        format!(
            "{state}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{saved}\t{}",
            clean(&now.title),
            clean(&now.subtitle),
            clean(&now.album_name),
            now.position_ms,
            now.duration_ms,
            now.volume_percent,
            if now.shuffle { "on" } else { "off" },
            now.repeat.api_name(),
            clean(now.art_url.as_deref().unwrap_or_default()),
            clean(device),
        )
    }

    /// One line for the control channel's `devices` verb: the Spotify
    /// Connect devices the app last saw, as JSON.
    ///
    /// JSON rather than the tab-separated shape `nowplaying` uses because
    /// there are several of them and a device carries a name its owner
    /// chose, which is exactly the kind of free text a hand-rolled
    /// separator gets wrong.
    fn control_devices_snapshot(&self) -> String {
        let devices: Vec<_> = self
            .devices
            .iter()
            .filter_map(|device| {
                Some(serde_json::json!({
                    "id": device.id.as_deref()?,
                    "name": device.name,
                    "kind": device.kind,
                    "active": device.is_active,
                }))
            })
            .collect();
        serde_json::to_string(&devices)
            .unwrap_or_else(|_| crate::single_instance::NO_DEVICES.to_owned())
    }

    // ---- loading ---------------------------------------------------------------

    fn load_playlists(&mut self) {
        if self.library.playlists.is_loading() {
            return;
        }
        self.library.playlists = Loadable::Loading;
        self.library.playlists_asked = Some(0);
        self.backend.api(ApiRequest::MyPlaylists { offset: 0 });
    }

    pub fn ensure_loaded(&mut self, page: Page) {
        if !self.is_connected() {
            return;
        }
        match page {
            Page::Home => self.load_home(false),
            Page::TopSongs => self.load_top_songs(false),
            // the playlists come with the account.
            Page::Search | Page::Library => {}
            Page::LikedSongs => {
                if !self.library.liked.loaded_once {
                    self.load_more(Page::LikedSongs);
                }
            }
            Page::Albums => {
                if !self.library.albums.loaded_once {
                    self.load_more(Page::Albums);
                }
            }
            Page::Artists => {
                if !self.library.artists.loaded_once {
                    self.load_more(Page::Artists);
                }
            }
            Page::Podcasts => {
                if !self.library.shows.loaded_once {
                    self.load_more(Page::Podcasts);
                }
            }
            Page::Episodes => {
                if !self.library.episodes.loaded_once {
                    self.load_more(Page::Episodes);
                }
            }
            Page::Playlist(id) => {
                let needs_generation = self
                    .playlist_pages
                    .get(&id)
                    .is_none_or(|page| page.generation == 0);
                if needs_generation {
                    self.load_generation += 1;
                    self.playlist_pages
                        .entry(id.clone())
                        .or_default()
                        .generation = self.load_generation;
                }
                let page = self.playlist_pages.entry(id.clone()).or_default();
                let generation = page.generation;
                if page.playlist.needs_load() {
                    page.playlist = Loadable::Loading;
                    self.backend.api(ApiRequest::Playlist {
                        id: id.clone(),
                        generation,
                    });
                }
                if !page.items.loaded_once && page.items.can_load_more() {
                    page.items.loading = true;
                    self.backend.api(ApiRequest::PlaylistItems {
                        id: id.clone(),
                        offset: 0,
                        generation,
                    });
                    // The disk may hold the whole list already; it is
                    // adopted only if Spotify's snapshot still matches.
                    self.backend
                        .send(Command::LoadPlaylistCache { id: id.clone() });
                }
                self.request_contains(vec![format!("spotify:playlist:{id}")]);
            }
            Page::Album(id) => {
                let page = self.album_pages.entry(id.clone()).or_default();
                if page.album.needs_load() {
                    page.album = Loadable::Loading;
                    self.backend.api(ApiRequest::Album { id: id.clone() });
                }
                self.request_contains(vec![format!("spotify:album:{id}")]);
            }
            Page::Artist(id) => {
                let page = self.artist_pages.entry(id.clone()).or_default();
                if page.artist.needs_load() {
                    page.artist = Loadable::Loading;
                    self.backend.api(ApiRequest::Artist { id: id.clone() });
                }
                let filter = page.filter;
                self.load_artist_albums(&id, filter);
                // popular songs, related artists, and the banner come from
                // the session's overview; the Web API refuses the first two.
                if let Some(page) = self.artist_pages.get_mut(&id)
                    && !page.overview_requested
                {
                    page.overview_requested = true;
                    page.top_tracks = Loadable::Loading;
                    page.related = Loadable::Loading;
                    self.backend
                        .send(crate::backend::Command::ArtistOverview(id.clone()));
                }
                self.request_contains(vec![format!("spotify:artist:{id}")]);
            }
            Page::Show(id) => {
                let page = self.show_pages.entry(id.clone()).or_default();
                if page.show.needs_load() {
                    page.show = Loadable::Loading;
                    self.backend.api(ApiRequest::Show { id: id.clone() });
                }
                self.request_contains(vec![format!("spotify:show:{id}")]);
            }
            Page::Queue => self.refresh_queue(true),
            Page::Settings => {}
            Page::Plugins => {}
        }
    }

    fn load_artist_albums(&mut self, id: &str, filter: DiscographyFilter) {
        let Some(page) = self.artist_pages.get_mut(id) else {
            return;
        };
        let list = page.albums.entry(filter.groups().to_string()).or_default();
        if !list.loaded_once && list.can_load_more() {
            list.loading = true;
            self.backend.api(ApiRequest::ArtistAlbums {
                id: id.to_string(),
                groups: filter.groups().to_string(),
                offset: 0,
            });
        }
    }

    fn load_home(&mut self, force: bool) {
        if !force
            && self
                .home
                .loaded_at
                .is_some_and(|at| at.elapsed() < Duration::from_secs(600))
        {
            return;
        }
        self.home.loaded_at = Some(Instant::now());
        self.home.generation += 1;
        let generation = self.home.generation;
        if self.home.recently_played.get().is_none() {
            self.home.recently_played = Loadable::Loading;
        }
        if self.home.top_artists.get().is_none() {
            self.home.top_artists = Loadable::Loading;
        }
        if self.home.top_tracks.get().is_none() {
            self.home.top_tracks = Loadable::Loading;
        }
        self.backend.api(ApiRequest::RecentlyPlayed { generation });
        self.backend.api(ApiRequest::TopArtists { generation });
        self.backend.api(ApiRequest::TopTracks {
            offset: 0,
            full: false,
            generation,
        });
        self.home.discover_pending.clear();
        for term in DISCOVER_TERMS {
            self.home
                .discover_pending
                .insert((*term).to_string(), Loadable::Loading);
            if !self.home.discover.contains_key(*term) {
                self.home
                    .discover
                    .insert((*term).to_string(), Loadable::Loading);
            }
            self.backend.api(ApiRequest::Discover {
                term: (*term).to_string(),
                generation,
            });
        }
    }

    fn load_top_songs(&mut self, force: bool) {
        if self.home.top_songs_loading || (!force && self.home.top_songs_complete) {
            return;
        }
        self.home.top_songs = Loadable::Loading;
        self.home.top_songs_loading = true;
        self.home.top_songs_complete = false;
        self.home.top_songs_generation += 1;
        self.backend.api(ApiRequest::TopTracks {
            offset: 0,
            full: true,
            generation: self.home.top_songs_generation,
        });
    }

    pub fn load_more(&mut self, page: Page) {
        match page {
            Page::LikedSongs => {
                let list = &mut self.library.liked;
                if let Some(offset) = list.next_offset.filter(|_| list.can_load_more()) {
                    list.loading = true;
                    self.backend.api(ApiRequest::SavedTracks { offset });
                }
            }
            Page::Albums => {
                let list = &mut self.library.albums;
                if let Some(offset) = list.next_offset.filter(|_| list.can_load_more()) {
                    list.loading = true;
                    self.backend.api(ApiRequest::SavedAlbums { offset });
                }
            }
            Page::Artists => {
                let list = &mut self.library.artists;
                if list.can_load_more() {
                    list.loading = true;
                    self.backend.api(ApiRequest::FollowedArtists {
                        after: list.after.clone(),
                    });
                }
            }
            Page::Podcasts => {
                let list = &mut self.library.shows;
                if let Some(offset) = list.next_offset.filter(|_| list.can_load_more()) {
                    list.loading = true;
                    self.backend.api(ApiRequest::SavedShows { offset });
                }
            }
            Page::Episodes => {
                let list = &mut self.library.episodes;
                if let Some(offset) = list.next_offset.filter(|_| list.can_load_more()) {
                    list.loading = true;
                    self.backend.api(ApiRequest::SavedEpisodes { offset });
                }
            }
            Page::Playlist(id) => {
                if let Some(page) = self.playlist_pages.get_mut(&id) {
                    let list = &mut page.items;
                    if let Some(offset) = list.next_offset.filter(|_| list.can_load_more()) {
                        list.loading = true;
                        self.backend.api(ApiRequest::PlaylistItems {
                            id,
                            offset,
                            generation: page.generation,
                        });
                    }
                }
            }
            Page::Album(id) => {
                if let Some(page) = self.album_pages.get_mut(&id) {
                    let list = &mut page.tracks;
                    if let Some(offset) = list.next_offset.filter(|_| list.can_load_more()) {
                        list.loading = true;
                        self.backend.api(ApiRequest::AlbumTracks { id, offset });
                    }
                }
            }
            Page::Show(id) => {
                if let Some(page) = self.show_pages.get_mut(&id) {
                    let list = &mut page.episodes;
                    if let Some(offset) = list.next_offset.filter(|_| list.can_load_more()) {
                        list.loading = true;
                        self.backend.api(ApiRequest::ShowEpisodes { id, offset });
                    }
                }
            }
            _ => {}
        }
    }

    fn reload(&mut self, page: Page) {
        match &page {
            Page::Home => self.load_home(true),
            Page::TopSongs => self.load_top_songs(true),
            Page::LikedSongs => self.library.liked.reset(),
            Page::Albums => self.library.albums.reset(),
            Page::Artists => self.library.artists.reset(),
            Page::Podcasts => self.library.shows.reset(),
            Page::Episodes => self.library.episodes.reset(),
            Page::Playlist(id) => {
                if let Some(playlist) = self.playlist_pages.get_mut(id) {
                    self.load_generation += 1;
                    playlist.generation = self.load_generation;
                    playlist.items.loading = true;
                    playlist.cache_complete = false;
                    playlist.pending_cache = None;
                    self.backend.api(ApiRequest::Playlist {
                        id: id.clone(),
                        generation: playlist.generation,
                    });
                    self.backend.api(ApiRequest::PlaylistItems {
                        id: id.clone(),
                        offset: 0,
                        generation: playlist.generation,
                    });
                    return;
                }
            }
            Page::Album(id) => {
                self.album_pages.remove(id);
            }
            Page::Artist(id) => {
                self.artist_pages.remove(id);
            }
            Page::Show(id) => {
                self.show_pages.remove(id);
            }
            Page::Queue => self.queue = Loadable::NotLoaded,
            _ => {}
        }
        self.ensure_loaded(page);
    }

    fn poll_remote(&mut self, _immediate: bool) {
        if !self.is_connected() {
            return;
        }
        self.remote_poll_pending = true;
        self.remote_poll_wanted = false;
        // this read covers every push up to now.
        self.remote_pushed_at = None;
        self.remote_polled_at = Instant::now();
        self.remote_poll_seq += 1;
        self.backend.api(ApiRequest::PlaybackState {
            seq: self.remote_poll_seq,
        });
    }

    fn refresh_devices(&mut self) {
        if !self.is_connected() || self.devices_loading {
            return;
        }
        self.devices_loading = true;
        self.backend.api(ApiRequest::Devices);
    }

    fn refresh_queue(&mut self, force: bool) {
        if !self.is_connected() {
            return;
        }
        if self.queue.is_loading() && !force {
            return;
        }
        if !matches!(self.queue, Loadable::Loaded(_)) {
            self.queue = Loadable::Loading;
        }
        self.queue_fetched_at = Some(Instant::now());
        self.backend.api(ApiRequest::Queue);
    }

    fn run_search(&mut self, query: String) {
        if query.is_empty() {
            self.search.results = Loadable::NotLoaded;
            self.search.committed.clear();
            return;
        }
        if query == self.search.committed && !self.search.results.needs_load() {
            return;
        }
        self.search.serial += 1;
        self.search.committed = query.clone();
        if self.search.results.get().is_none() {
            self.search.results = Loadable::Loading;
        }
        self.backend.api(ApiRequest::Search {
            query,
            serial: self.search.serial,
        });
    }

    /// Asks Spotify whether these items are in the library, in batches.
    /// Resolve adder ids that have no known name yet.
    pub fn request_user_names(&mut self, ids: Vec<String>) {
        let unknown: Vec<String> = ids
            .into_iter()
            .filter(|id| !self.user_names.contains_key(id))
            .collect();
        if unknown.is_empty() {
            return;
        }
        for id in &unknown {
            self.user_names.insert(id.clone(), None);
        }
        self.backend.send(Command::UserNames(unknown));
    }

    pub fn request_contains(&mut self, uris: Vec<String>) {
        let mut batch = Vec::new();
        for uri in uris {
            if uri.is_empty()
                || self.saved.contains_key(&uri)
                || self.saved_pending.contains(&uri)
                || uri.starts_with("spotify:local")
            {
                continue;
            }
            self.saved_pending.insert(uri.clone());
            batch.push(uri);
            if batch.len() == CONTAINS_BATCH {
                self.backend.api(ApiRequest::Contains {
                    uris: std::mem::take(&mut batch),
                });
            }
        }
        if !batch.is_empty() {
            self.backend.api(ApiRequest::Contains { uris: batch });
        }
    }

    // ---- api responses -------------------------------------------------------

    fn handle_api(&mut self, response: ApiResponse) {
        match response {
            ApiResponse::Me(result) => match result {
                Ok(user) => {
                    // Spotify only takes playback commands from Premium
                    // accounts, here or on any device, so a Free account
                    // is told once rather than left pressing play.
                    self.user = Some(user);
                    if self.is_free_account() && !self.premium_notice_shown {
                        self.premium_notice_shown = true;
                        self.dialog = Some(Dialog::PremiumNeeded);
                    }
                    let page = self.page().clone();
                    self.ensure_loaded(page);
                    if let Some(now) = self.now_playing() {
                        self.request_contains(vec![now.uri]);
                    }
                }
                Err(error) => {
                    if matches!(error, crate::api::ApiError::SignInExpired { .. }) {
                        self.auth = AuthStatus::Failed(
                            "Your Spotify sign-in expired. Please sign in again.".into(),
                        );
                    } else {
                        self.toast_error(format!("Couldn't load your profile: {error}"));
                    }
                }
            },
            ApiResponse::Devices(result) => {
                self.devices_loading = false;
                self.devices_fetched_at = Some(Instant::now());
                match result {
                    Ok(devices) => {
                        self.devices = devices;
                        self.control_devices_stale = true;
                        if let Some((name, since)) = self.pending_transfer_to.clone() {
                            let matching = self
                                .devices
                                .iter()
                                .find(|device| device.name == name)
                                .and_then(|device| device.id.clone());
                            if let Some(id) = matching {
                                self.pending_transfer_to = None;
                                self.transfer(id);
                            } else if since.elapsed() > Duration::from_secs(20) {
                                self.pending_transfer_to = None;
                            } else {
                                self.devices_fetched_at = None;
                            }
                        }
                        if let Some(selected) = &self.selected_device
                            && !self
                                .devices
                                .iter()
                                .any(|device| device.id.as_deref() == Some(selected.as_str()))
                        {
                            self.selected_device = None;
                        }
                        if let Some((device_id, request)) = self.refused_play.take() {
                            self.optimistic_playing = None;
                            self.clear_play_pending();
                            let listed = self
                                .devices
                                .iter()
                                .any(|device| device.id.as_deref() == Some(device_id.as_str()));
                            if listed {
                                self.toast_error(
                                    "That device isn't answering. Try again, or pick another one",
                                );
                            } else {
                                // the last poll may still name it as playing.
                                self.remote = None;
                                self.toast("That device left Spotify, so this plays here");
                                self.play_request(request, false);
                            }
                        }
                    }
                    Err(error) => {
                        if self.refused_play.take().is_some() {
                            self.optimistic_playing = None;
                            self.clear_play_pending();
                        }
                        self.toast_error(format!("Couldn't list devices: {error}"));
                    }
                }
            }
            ApiResponse::PlaybackState { seq, result } => {
                if seq != self.remote_poll_seq {
                    // An older poll finishing late describes the past.
                    return;
                }
                self.remote_poll_pending = false;
                match result {
                    Ok(state) => {
                        let previous_uri = self.remote.as_ref().and_then(|remote| {
                            remote
                                .state
                                .item
                                .as_ref()
                                .map(|item| item.uri().to_string())
                        });
                        let previous_shuffle = self
                            .remote
                            .as_ref()
                            .map(|remote| remote.state.shuffle_state);
                        self.remote = state.map(|state| RemoteSnapshot {
                            state,
                            received_at: Instant::now(),
                        });
                        self.follow_takeover();
                        if let (Some(previous), Some(current)) = (
                            previous_shuffle,
                            self.remote
                                .as_ref()
                                .map(|remote| remote.state.shuffle_state),
                        ) && previous != current
                            && self
                                .shuffle_set_at
                                .is_none_or(|at| at.elapsed() > Duration::from_secs(5))
                        {
                            // Toggled on another device; that is the
                            // listener's setting too.
                            self.shuffle_wanted = current;
                        }
                        if let Some(context) = self
                            .remote
                            .as_ref()
                            .and_then(|remote| remote.state.context.as_ref())
                            .map(|context| context.uri.clone())
                        {
                            // Mid-takeover the cluster still names the old
                            // context; noting that would dance the sidebar
                            // back and forth.
                            let stale = self.assumed_context.as_ref().is_some_and(|assumed| {
                                assumed.at.elapsed() < ASSUMED_CONTEXT_HOLD
                                    && assumed.uri != context
                            });
                            if !stale {
                                self.note_recent_context(&context);
                            }
                        }
                        let uri = self.remote.as_ref().and_then(|remote| {
                            remote
                                .state
                                .item
                                .as_ref()
                                .map(|item| item.uri().to_string())
                        });
                        if let Some(remote) = &self.remote
                            && let Some(device) = &remote.state.device
                            && device.id.is_some()
                            && let Some(known) =
                                self.devices.iter_mut().find(|known| known.id == device.id)
                        {
                            known.is_active = true;
                            known.volume_percent = device.volume_percent;
                        }
                        if let Some((wanted, _)) = self.optimistic_playing
                            && self
                                .remote
                                .as_ref()
                                .is_some_and(|remote| remote.state.is_playing == wanted)
                        {
                            self.optimistic_playing = None;
                        }
                        if uri != previous_uri {
                            self.on_now_playing_changed();
                        }
                    }
                    Err(error) => log::debug!("playback state unavailable: {error}"),
                }
            }
            ApiResponse::Queue(result) => {
                self.queue = Loadable::from_result(result);
                if let Some(queue) = self.queue.get() {
                    let uris: Vec<String> = queue
                        .queue
                        .iter()
                        .map(|item| item.uri().to_string())
                        .collect();
                    self.request_contains(uris);
                }
            }
            ApiResponse::RecentlyPlayed { generation, result } => {
                if generation != self.home.generation {
                    return;
                }
                if let Ok(history) = &result {
                    // Oldest first, so the newest ends up at the front.
                    let contexts: Vec<String> = history
                        .iter()
                        .rev()
                        .filter_map(|play| play.context.as_ref().map(|context| context.uri.clone()))
                        .collect();
                    for context in contexts {
                        self.note_recent_context(&context);
                    }
                }
                self.home.recently_played.refresh(result);
            }
            ApiResponse::TopTracks {
                offset,
                full,
                generation,
                result,
            } => {
                if full {
                    if generation != self.home.top_songs_generation {
                        return;
                    }
                    match result {
                        Ok(page) => {
                            let received = page.items.len() as u32;
                            let tracks = page.items;
                            let uris: Vec<String> =
                                tracks.iter().map(|track| track.uri.clone()).collect();
                            self.request_contains(uris);
                            if offset == 0 {
                                self.home.top_songs = Loadable::Loaded(tracks);
                            } else if let Some(current) = self.home.top_songs.get_mut() {
                                current.extend(tracks);
                            }
                            if page.next.is_some() && received > 0 && offset + received < 100 {
                                self.backend.api(ApiRequest::TopTracks {
                                    offset: offset + received,
                                    full: true,
                                    generation,
                                });
                            } else {
                                self.home.top_songs_loading = false;
                                self.home.top_songs_complete = true;
                            }
                        }
                        Err(error) => {
                            self.home.top_songs.refresh(Err::<Vec<Track>, _>(error));
                            self.home.top_songs_loading = false;
                        }
                    }
                } else if generation == self.home.generation
                    && let Ok(page) = result
                {
                    let tracks = page.items;
                    let seeds: Vec<String> = tracks
                        .iter()
                        .filter_map(|track| track.id.clone())
                        .take(5)
                        .collect();
                    if seeds.is_empty() {
                        // no top tracks means there is nothing to ask the
                        // optional recommendations endpoint about.
                        self.home.recommendations = Loadable::Loaded(Vec::new());
                    } else {
                        if self.home.recommendations.get().is_none() {
                            self.home.recommendations = Loadable::Loading;
                        }
                        self.backend.api(ApiRequest::Recommendations {
                            seed_tracks: seeds,
                            seed_artists: Vec::new(),
                            generation,
                        });
                    }
                    let uris: Vec<String> = tracks.iter().map(|track| track.uri.clone()).collect();
                    self.request_contains(uris);
                    self.home.top_tracks = Loadable::Loaded(tracks);
                } else if generation == self.home.generation
                    && offset == 0
                    && let Err(error) = result
                    && self.home.top_tracks.get().is_none()
                {
                    self.home.top_tracks = Loadable::Failed(error.to_string());
                }
            }
            ApiResponse::TopArtists { generation, result } => {
                if generation != self.home.generation {
                    return;
                }
                self.home.top_artists.refresh(result);
            }
            ApiResponse::Recommendations { generation, result } => {
                if generation != self.home.generation {
                    return;
                }
                if let Ok(tracks) = &result {
                    let uris: Vec<String> = tracks.iter().map(|track| track.uri.clone()).collect();
                    self.request_contains(uris);
                }
                self.home.recommendations.refresh(result);
            }
            ApiResponse::Discover {
                term,
                generation,
                result,
            } => {
                if generation != self.home.generation {
                    return;
                }
                let filtered = result.map(|playlists| {
                    let mut seen = std::collections::HashSet::new();
                    let mut matching: Vec<Playlist> = playlists
                        .into_iter()
                        .filter(|playlist| {
                            let owner = playlist.owner.id.as_deref().unwrap_or("");
                            is_made_for_you(&playlist.name, &term)
                                && (owner == "spotify" || playlist.owner_name() == "Spotify")
                                && seen.insert(playlist.name.to_lowercase())
                        })
                        .collect();
                    matching.truncate(6);
                    matching
                });
                self.home
                    .discover_pending
                    .insert(term, Loadable::from_result(filtered));
                let complete = DISCOVER_TERMS.iter().all(|term| {
                    self.home
                        .discover_pending
                        .get(*term)
                        .is_some_and(|result| !result.is_loading())
                });
                if complete {
                    self.home.discover = std::mem::take(&mut self.home.discover_pending);
                }
            }
            // a page an earlier load asked for no longer continues this list;
            // taking it repeated playlists or replaced the whole list.
            ApiResponse::MyPlaylists { offset, .. }
                if self.library.playlists_asked != Some(offset) => {}
            ApiResponse::MyPlaylists { offset, result } => match result {
                Ok(page) => {
                    let next_offset = page.next_offset();
                    self.library.playlists_asked = next_offset;
                    match &mut self.library.playlists {
                        Loadable::Loaded(existing) if offset > 0 => existing.extend(page.items),
                        slot => *slot = Loadable::Loaded(page.items),
                    }
                    if let Some(offset) = next_offset {
                        self.backend.api(ApiRequest::MyPlaylists { offset });
                    }
                    if let Some(playlists) = self.library.playlists.get() {
                        for playlist in playlists {
                            self.saved.insert(playlist.uri.clone(), true);
                        }
                    }
                }
                Err(error) => {
                    self.library.playlists_asked = None;
                    if offset == 0 {
                        self.library.playlists = Loadable::Failed(error.to_string());
                    } else {
                        self.toast_error(format!("Couldn't load more playlists: {error}"));
                    }
                }
            },
            ApiResponse::Playlist {
                id,
                generation,
                result,
            } => {
                if self
                    .playlist_pages
                    .get(&id)
                    .is_none_or(|page| page.generation != generation)
                {
                    return;
                }
                if let Some(page) = self.playlist_pages.get_mut(&id) {
                    page.playlist.refresh(result);
                    // spotify can accept the request and keep it public.
                    if let Some(playlist) = page.playlist.get()
                        && self.asked_private.take_if(|asked| *asked == id).is_some()
                        && playlist.public == Some(true)
                    {
                        let name = playlist.name.clone();
                        self.toast_error(format!(
                            "Spotify kept {name} public. You can make it private in Spotify's own app."
                        ));
                    }
                }
                self.try_adopt_playlist_cache(&id);
            }
            ApiResponse::PlaylistItems {
                id,
                offset,
                generation,
                result,
            } => {
                if self
                    .playlist_pages
                    .get(&id)
                    .is_none_or(|page| page.generation != generation)
                {
                    return;
                }
                let mut uris = Vec::new();
                let mut adders: Vec<String> = Vec::new();
                if let Some(page) = self.playlist_pages.get_mut(&id) {
                    match result {
                        Ok(_) if page.cache_complete => {
                            // A page in flight from before the cache
                            // adopted; the list is already whole.
                        }
                        Ok(items) => {
                            uris = items
                                .items
                                .iter()
                                .filter_map(|item| item.playable())
                                .map(|item| item.uri().to_string())
                                .collect();
                            adders = items
                                .items
                                .iter()
                                .filter_map(|item| item.added_by.as_ref()?.id.clone())
                                .filter(|id| !id.is_empty())
                                .collect();
                            page.contributors.extend(adders.iter().cloned());
                            page.items.absorb(offset, items);
                            // The rows load from the top, and songs a friend
                            // added often sit at the end; look there once.
                            if !page.tail_checked {
                                page.tail_checked = true;
                                let loaded = page.items.items.len() as u32;
                                if let Some(total) =
                                    page.items.total.filter(|total| *total > loaded)
                                {
                                    self.backend.api(ApiRequest::PlaylistSample {
                                        id: id.clone(),
                                        offset: total.saturating_sub(PLAYLIST_PAGE_SIZE),
                                        generation,
                                    });
                                }
                            }
                        }
                        Err(error) => page.items.fail(friendly_page_error(&error)),
                    }
                }
                self.request_contains(uris);
                self.request_user_names(adders);
                // The whole list is here; remember it under its snapshot.
                if let Some(page) = self.playlist_pages.get(&id)
                    && page.items.is_complete()
                    && !page.cache_complete
                    && let Some(snapshot) = page
                        .playlist
                        .get()
                        .and_then(|playlist| playlist.snapshot_id.clone())
                {
                    self.backend.send(Command::StorePlaylistCache {
                        id: id.clone(),
                        snapshot,
                        items: page.items.items.clone(),
                    });
                }
                // A sorted table means the whole list, not the loaded part.
                if self.table_sorts.contains_key(&Page::Playlist(id.clone())) {
                    self.load_more(Page::Playlist(id));
                }
            }
            ApiResponse::PlaylistSample {
                id,
                generation,
                result,
            } => {
                if self
                    .playlist_pages
                    .get(&id)
                    .is_none_or(|page| page.generation != generation)
                {
                    return;
                }
                let mut adders: Vec<String> = Vec::new();
                if let Ok(items) = result
                    && let Some(page) = self.playlist_pages.get_mut(&id)
                {
                    adders = items
                        .items
                        .iter()
                        .filter_map(|item| item.added_by.as_ref()?.id.clone())
                        .filter(|id| !id.is_empty())
                        .collect();
                    page.contributors.extend(adders.iter().cloned());
                }
                self.request_user_names(adders);
            }
            ApiResponse::PlaylistCreated(result) => {
                self.playlist_busy = false;
                match result {
                    Ok(mut playlist) => {
                        self.toast(format!("Created {}", playlist.name));
                        // spotify leaves out the name of who just made it.
                        if playlist.owner.display_name.is_none()
                            && let Some(user) = &self.user
                        {
                            playlist.owner.display_name = Some(user.name().to_string());
                        }
                        if let Some(playlists) = self.library.playlists.get_mut() {
                            playlists.insert(0, playlist.clone());
                        }
                        self.saved.insert(playlist.uri.clone(), true);
                        if let Some(Dialog::CreatePlaylist {
                            add_uris, public, ..
                        }) = self.dialog.take()
                        {
                            if !public {
                                self.asked_private = Some(playlist.id.clone());
                            }
                            if !add_uris.is_empty() {
                                self.backend.api(ApiRequest::AddToPlaylist {
                                    playlist_id: playlist.id.clone(),
                                    playlist_name: playlist.name.clone(),
                                    uris: add_uris,
                                });
                            }
                        }
                        self.open(Page::Playlist(playlist.id));
                    }
                    Err(error) => {
                        self.toast_error(format!("Couldn't create the playlist: {error}"))
                    }
                }
            }
            ApiResponse::PlaylistUpdated { id, result } => {
                self.playlist_busy = false;
                match result {
                    Ok(()) => {
                        self.toast("Playlist updated");
                        self.playlist_pages.remove(&id);
                        self.load_playlists();
                        if matches!(self.page(), Page::Playlist(current) if *current == id) {
                            self.ensure_loaded(Page::Playlist(id));
                        }
                    }
                    Err(error) => {
                        self.toast_error(format!("Couldn't update the playlist: {error}"))
                    }
                }
            }
            ApiResponse::PlaylistItemsChanged {
                id,
                message,
                result,
            } => {
                self.playlist_busy = false;
                match result {
                    Ok(snapshot) => {
                        let undo = self.playlist_undo.take_if(|(playlist, _)| {
                            *playlist == id && message.starts_with("Removed")
                        });
                        if let Some((playlist_id, entries)) = undo {
                            self.toast_undo(
                                message,
                                Action::RestoreToPlaylist {
                                    playlist_id,
                                    entries,
                                },
                            );
                        } else if !message.is_empty() {
                            self.toast(message);
                        }
                        if let Some(page) = self.playlist_pages.get_mut(&id) {
                            if let Some(playlist) = page.playlist.get_mut()
                                && snapshot.is_some()
                            {
                                playlist.snapshot_id = snapshot;
                            }
                            page.items.reset();
                            page.contributors.clear();
                            page.tail_checked = false;
                            page.cache_complete = false;
                            page.pending_cache = None;
                        }
                        if matches!(self.page(), Page::Playlist(current) if *current == id) {
                            self.ensure_loaded(Page::Playlist(id.clone()));
                        }
                        self.load_playlists();
                    }
                    Err(error) => {
                        self.toast_error(format!("Playlist change failed: {error}"));
                        if let Some(page) = self.playlist_pages.get_mut(&id) {
                            page.items.reset();
                            page.contributors.clear();
                            page.tail_checked = false;
                            page.cache_complete = false;
                            page.pending_cache = None;
                        }
                        self.ensure_loaded(Page::Playlist(id));
                    }
                }
            }
            ApiResponse::PlaylistFollowChanged {
                id,
                followed,
                result,
            } => match result {
                Ok(()) => {
                    self.saved
                        .insert(format!("spotify:playlist:{id}"), followed);
                    if followed {
                        self.toast("Added to Your Library");
                    } else {
                        let uri = format!("spotify:playlist:{id}");
                        self.toast_undo("Removed from Your Library", Action::SetSaved(uri, true));
                    }
                    self.load_playlists();
                    if !followed && matches!(self.page(), Page::Playlist(current) if *current == id)
                    {
                        self.open(Page::Home);
                    }
                }
                Err(error) => {
                    self.saved
                        .insert(format!("spotify:playlist:{id}"), !followed);
                    self.toast_error(format!("Couldn't update the playlist: {error}"));
                }
            },
            ApiResponse::SavedTracks { offset, result } => {
                match result {
                    Ok(page) => {
                        for item in &page.items {
                            self.saved.insert(item.track.uri.clone(), true);
                        }
                        self.library.liked.absorb(offset, page);
                    }
                    Err(error) => self.library.liked.fail(error.to_string()),
                }
                // A sorted table means the whole list, not the loaded part.
                if self.table_sorts.contains_key(&Page::LikedSongs) {
                    self.load_more(Page::LikedSongs);
                }
            }
            ApiResponse::SavedAlbums { offset, result } => match result {
                Ok(page) => {
                    for item in &page.items {
                        self.saved.insert(item.album.uri.clone(), true);
                    }
                    self.library.albums.absorb(offset, page);
                }
                Err(error) => self.library.albums.fail(error.to_string()),
            },
            ApiResponse::FollowedArtists { after, result } => {
                let list = &mut self.library.artists;
                list.loading = false;
                list.loaded_once = true;
                match result {
                    Ok(page) => {
                        if after.is_none() {
                            list.items.clear();
                        }
                        let received = page.items.len();
                        for artist in &page.items {
                            self.saved.insert(artist.uri.clone(), true);
                        }
                        list.items.extend(page.items);
                        let next = page.cursors.and_then(|cursors| cursors.after);
                        list.complete = next.is_none() || received == 0;
                        list.after = next;
                        list.error = None;
                    }
                    Err(error) => list.error = Some(error.to_string()),
                }
            }
            ApiResponse::SavedShows { offset, result } => match result {
                Ok(page) => {
                    for item in &page.items {
                        self.saved.insert(item.show.uri.clone(), true);
                    }
                    self.library.shows.absorb(offset, page);
                }
                Err(error) => self.library.shows.fail(error.to_string()),
            },
            ApiResponse::SavedEpisodes { offset, result } => match result {
                Ok(page) => {
                    for item in &page.items {
                        self.saved.insert(item.episode.uri.clone(), true);
                    }
                    self.library.episodes.absorb(offset, page);
                }
                Err(error) => self.library.episodes.fail(error.to_string()),
            },
            ApiResponse::SavedChanged {
                uris,
                saved,
                result,
            } => match result {
                Ok(()) => {
                    for uri in &uris {
                        self.saved.insert(uri.clone(), saved);
                        match util::uri_kind(uri) {
                            Some("track") => {
                                if self.library.liked.loaded_once {
                                    if saved {
                                        let total = self
                                            .library
                                            .liked
                                            .total
                                            .map(|total| total.saturating_add(1));
                                        self.library.liked.reset();
                                        self.library.liked.total = total;
                                        if matches!(self.page(), Page::LikedSongs) {
                                            self.load_more(Page::LikedSongs);
                                        }
                                    } else {
                                        self.library
                                            .liked
                                            .items
                                            .retain(|item| item.track.uri != *uri);
                                        if let Some(total) = self.library.liked.total.as_mut() {
                                            *total = total.saturating_sub(1);
                                        }
                                    }
                                }
                            }
                            Some("album") => self.library.albums.reset(),
                            Some("artist") => self.library.artists.reset(),
                            Some("show") => self.library.shows.reset(),
                            Some("episode") => self.library.episodes.reset(),
                            _ => {}
                        }
                    }
                    let message = match (uris.first().and_then(|uri| util::uri_kind(uri)), saved) {
                        (Some("track"), true) => "Added to Liked Songs",
                        (Some("track"), false) => "Removed from Liked Songs",
                        (Some("artist"), true) => "Following artist",
                        (Some("artist"), false) => "Unfollowed artist",
                        (_, true) => "Saved to Your Library",
                        (_, false) => "Removed from Your Library",
                    };
                    match uris.as_slice() {
                        [uri] if !saved => {
                            self.toast_undo(message, Action::SetSaved(uri.clone(), true))
                        }
                        _ => self.toast(message),
                    }
                }
                Err(error) => {
                    for uri in &uris {
                        self.saved.insert(uri.clone(), !saved);
                    }
                    self.toast_error(format!("Couldn't update your library: {error}"));
                }
            },
            ApiResponse::Contains { uris, result } => {
                for uri in &uris {
                    self.saved_pending.remove(uri);
                }
                if let Ok(flags) = result {
                    for (uri, flag) in uris.into_iter().zip(flags) {
                        self.saved.insert(uri, flag);
                    }
                }
            }
            ApiResponse::Search {
                query,
                serial,
                result,
            } => {
                if serial != self.search.serial || query != self.search.committed {
                    return;
                }
                if let Ok(results) = &result {
                    let uris: Vec<String> = results
                        .tracks
                        .iter()
                        .flat_map(|page| page.items.iter())
                        .map(|track| track.uri.clone())
                        .collect();
                    self.request_contains(uris);
                    self.settings.remember_search(&query);
                    self.settings_dirty = true;
                }
                self.search.results.refresh(result);
            }
            ApiResponse::Artist { id, result } => {
                if let Some(page) = self.artist_pages.get_mut(&id) {
                    page.artist = Loadable::from_result(result);
                }
            }
            ApiResponse::ArtistTopTracks { id, result } => {
                if let Ok(tracks) = &result {
                    let uris: Vec<String> = tracks.iter().map(|track| track.uri.clone()).collect();
                    self.request_contains(uris);
                }
                if let Some(page) = self.artist_pages.get_mut(&id) {
                    page.top_tracks = Loadable::from_result(result);
                }
            }
            ApiResponse::ArtistAlbums {
                id,
                groups,
                offset,
                result,
            } => {
                if let Some(page) = self.artist_pages.get_mut(&id) {
                    let list = page.albums.entry(groups).or_default();
                    match result {
                        Ok(albums) => list.absorb(offset, albums),
                        Err(error) => list.fail(error.to_string()),
                    }
                }
            }
            ApiResponse::RelatedArtists { id, result } => {
                if let Some(page) = self.artist_pages.get_mut(&id) {
                    page.related = Loadable::from_result(result);
                }
            }
            ApiResponse::Album { id, result } => {
                let mut uris = Vec::new();
                if let Some(page) = self.album_pages.get_mut(&id) {
                    match result {
                        Ok(mut album) => {
                            if let Some(tracks) = album.tracks.take() {
                                uris = tracks.items.iter().map(|track| track.uri.clone()).collect();
                                page.tracks.absorb(0, tracks);
                            }
                            page.album = Loadable::Loaded(album);
                            if !page.tracks.loaded_once {
                                page.tracks.loading = true;
                                self.backend.api(ApiRequest::AlbumTracks { id, offset: 0 });
                            }
                        }
                        Err(error) => page.album = Loadable::Failed(error.to_string()),
                    }
                }
                self.request_contains(uris);
            }
            ApiResponse::AlbumTracks { id, offset, result } => {
                let mut uris = Vec::new();
                if let Some(page) = self.album_pages.get_mut(&id) {
                    match result {
                        Ok(tracks) => {
                            uris = tracks.items.iter().map(|track| track.uri.clone()).collect();
                            page.tracks.absorb(offset, tracks);
                        }
                        Err(error) => page.tracks.fail(error.to_string()),
                    }
                }
                self.request_contains(uris);
                // A sorted table means the whole list, not the loaded part.
                if self.table_sorts.contains_key(&Page::Album(id.clone())) {
                    self.load_more(Page::Album(id));
                }
            }
            ApiResponse::Show { id, result } => {
                if let Some(page) = self.show_pages.get_mut(&id) {
                    match result {
                        Ok(mut show) => {
                            if let Some(episodes) = show.episodes.take() {
                                page.episodes.absorb(0, episodes);
                            }
                            page.show = Loadable::Loaded(show);
                            if !page.episodes.loaded_once {
                                page.episodes.loading = true;
                                self.backend.api(ApiRequest::ShowEpisodes { id, offset: 0 });
                            }
                        }
                        Err(error) => page.show = Loadable::Failed(error.to_string()),
                    }
                }
            }
            ApiResponse::ShowEpisodes { id, offset, result } => {
                if let Some(page) = self.show_pages.get_mut(&id) {
                    match result {
                        Ok(episodes) => page.episodes.absorb(offset, episodes),
                        Err(error) => page.episodes.fail(error.to_string()),
                    }
                }
            }
            ApiResponse::Track { id, result } => {
                self.track_requests.remove(&id);
                if let Ok(track) = result {
                    self.track_cache.insert(id, track);
                }
            }
            ApiResponse::Remote { action, result } => {
                let refused = (action == RemoteAction::Play)
                    .then(|| self.remote_play.take())
                    .flatten();
                if let (Err(error), Some(play)) = (&result, refused)
                    && error.status() == Some(404)
                {
                    // the device may have left Spotify since it was chosen;
                    // its list says, and then the song belongs here.
                    self.refused_play = Some(play);
                    self.refresh_devices();
                    return;
                }
                if matches!(action, RemoteAction::Play | RemoteAction::Pause) {
                    self.clear_play_pending();
                }
                match result {
                    Ok(()) => {
                        self.remote_recheck_at = Some(Instant::now() + REMOTE_RECHECK);
                        self.remote_command_at = Some(Instant::now());
                    }
                    Err(error) => {
                        self.optimistic_playing = None;
                        self.pending_remote_position = None;
                        self.pending_remote_volume = None;
                        let hint = if error.status() == Some(404) {
                            " Choose a device from the devices menu first."
                        } else {
                            ""
                        };
                        self.toast_error(format!(
                            "{}: {error}.{hint}",
                            remote_action_label(action)
                        ));
                    }
                }
                self.poll_remote_soon();
            }
            ApiResponse::Transferred { device_id, result } => match result {
                Ok(()) => {
                    self.selected_device = Some(device_id);
                    self.show_devices = false;
                    self.remote_command_at = Some(Instant::now());
                    self.poll_remote_soon();
                    self.refresh_devices();
                }
                Err(error) => self.toast_error(format!("Couldn't switch device: {error}")),
            },
            ApiResponse::QueueAdded { label, result } => match result {
                Ok(()) => {
                    self.toast(format!("Added {label} to queue"));
                    self.refresh_queue(true);
                }
                Err(error) => self.toast_error(format!("Couldn't add to queue: {error}")),
            },
        }
    }

    /// The regular gap between playback polls: never shorter than
    /// `REMOTE_POLL_MIN`, or `REMOTE_POLL_PUSHED` while the playback session
    /// pushes other devices' changes, except within `REMOTE_COMMAND_WINDOW` of
    /// a command or a switch to another device.
    fn remote_poll_interval(&self) -> Duration {
        let base = match self.target() {
            Target::Local if self.local.is_active() => REMOTE_POLL_IDLE,
            _ => REMOTE_POLL_ACTIVE,
        };
        let floor = if self
            .remote_command_at
            .is_some_and(|at| at.elapsed() < REMOTE_COMMAND_WINDOW)
        {
            Duration::ZERO
        } else if self.local.connected {
            REMOTE_POLL_PUSHED
        } else {
            REMOTE_POLL_MIN
        };
        base.max(floor)
    }

    /// How long until playback should be polled; `None` while an answer is
    /// still out, which wakes the app itself when it lands.
    fn remote_poll_due_in(&self) -> Option<Duration> {
        if !self.is_connected() || self.offline || self.remote_poll_pending {
            return None;
        }
        if self.remote_poll_wanted {
            return Some(Duration::ZERO);
        }
        let since = self.remote_polled_at.elapsed();
        let regular = self.remote_poll_interval().saturating_sub(since);
        Some(match self.remote_pushed_at {
            Some(_) => regular.min(REMOTE_PUSH_SPACING.saturating_sub(since)),
            None => regular,
        })
    }

    fn poll_remote_soon(&mut self) {
        self.remote_poll_wanted = true;
    }

    /// Moves the controls along when playback leaves the chosen device for
    /// another one, as it does when someone switches on their phone.
    fn follow_takeover(&mut self) {
        let Some(playing) = self
            .remote
            .as_ref()
            .filter(|remote| remote.state.is_playing)
            .and_then(|remote| remote.state.device.as_ref()?.id.clone())
        else {
            return;
        };
        if self.selected_device.is_none() || self.local_device_id.as_ref() == Some(&playing) {
            return;
        }
        if self.selected_device == self.selected_played {
            self.selected_device = Some(playing.clone());
        }
        if self.selected_device.as_ref() == Some(&playing) {
            self.selected_played = Some(playing);
        }
    }

    /// Asks for the next pass that playback, a pending play or a poll needs.
    /// eframe skips drawing a hidden or minimised window but still runs its
    /// logic, so this belongs to the logic or such a window falls asleep.
    fn schedule_next_pass(&self, ctx: &egui::Context) {
        if let Some(due) = self.next_pass() {
            ctx.request_repaint_after(due);
        }
    }

    /// The soonest anything needs the logic to run again without an event to
    /// wake it.
    fn next_pass(&self) -> Option<Duration> {
        let when = |needed: bool, after: Duration| needed.then_some(after);
        let recheck = self
            .remote_recheck_at
            .filter(|_| self.is_connected() && !self.offline)
            .map(|at| at.saturating_duration_since(Instant::now()));
        [
            when(
                self.now_playing().is_some_and(|now| now.playing),
                Duration::from_millis(250),
            ),
            when(self.any_play_pending(), Duration::from_millis(120)),
            // open lists refresh on their own clock.
            when(
                self.is_connected() && (self.show_devices || self.queue_visible()),
                REMOTE_POLL_ACTIVE,
            ),
            when(self.settings_dirty || self.session_dirty, HEADLESS_SLEEP),
            self.remote_poll_due_in(),
            recheck,
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// How long the app may sleep in the tray. The timers in `tick` that have
    /// no pass of their own still get one every `HEADLESS_SLEEP`.
    pub fn headless_wait(&self) -> Duration {
        self.next_pass()
            .unwrap_or(HEADLESS_SLEEP)
            .clamp(HEADLESS_TICK, HEADLESS_SLEEP)
    }

    /// Whether the queue is on screen somewhere.
    fn queue_visible(&self) -> bool {
        self.show_queue_panel
            || matches!(self.page(), Page::Queue)
            || (self.settings.winamp_window && self.settings.playlist_open)
    }

    fn check_for_updates(&mut self, manual: bool) {
        if self.update_checking || self.offline || self.updater.busy() {
            return;
        }
        self.update_checking = true;
        self.last_update_check = Some(Instant::now());
        self.backend.send(Command::CheckForUpdates { manual });
    }

    // ---- plugins ---------------------------------------------------------------

    /// Rereads the plugin list from disk; called at startup and after
    /// every change. Metadata loading never instantiates wasm on the UI
    /// thread; the selected module is validated on its worker before a run.
    fn refresh_plugins(&mut self) {
        self.plugins = crate::plugins::manager::list_metadata_cached(&self.dirs);
    }

    /// Adds an installed provider to the back of every kind it serves and
    /// refreshes the visible list. This is the one UI-thread step after a
    /// worker has finished its potentially blocking install.
    fn adopt_installed_plugin(&mut self, installed: crate::plugins::manager::Plugin) {
        // A successful reinstall is an explicit recovery action. Clear the
        // backend's session-local failure state for this exact module before
        // it can be selected from the refreshed provider chain again.
        self.backend.send(Command::ResetPluginHealth {
            id: installed.id.clone(),
            sha256: installed.sha256.clone(),
        });
        self.disabled_plugins.remove(&installed.id);
        if let Some(old) = self
            .plugins
            .iter()
            .find(|p| p.id == installed.id && p.sha256 != installed.sha256)
        {
            self.settings.provider_chains.options.remove(&old.sha256);
        }
        let kinds = installed.provider_kinds();
        let chains = &mut self.settings.provider_chains;
        for kind in ["lyrics", "translate", "romanize"] {
            let chain = chains.for_kind_mut(kind);
            if !kinds.contains(&kind) {
                chain.retain(|id| id != &installed.id);
            } else if !chain.contains(&installed.id) {
                chain.push(installed.id.clone());
            }
        }
        self.refresh_plugins();
        self.providers_changed();
    }

    pub fn remove_plugin(&mut self, id: &str) {
        crate::plugins::manager::remove(&self.dirs, id);
        if let Some(old) = self.plugins.iter().find(|p| p.id == id) {
            self.settings.provider_chains.options.remove(&old.sha256);
        }
        self.settings.provider_chains.drop_id(id);
        self.disabled_plugins.remove(id);
        self.refresh_plugins();
        self.providers_changed();
    }

    // a late answer from the previous chain must not overwrite the new one.
    pub fn providers_changed(&mut self) {
        self.mark_settings_dirty();
        self.provider_revision += 1;
        self.lyrics_uri = None;
        self.translation_uri = None;
        self.lyrics = Loadable::NotLoaded;
        self.translation = Loadable::NotLoaded;
        if self.show_lyrics_panel || self.stage_open {
            self.request_lyrics();
        }
    }

    /// Validates and publishes a wasm on a worker. The receiver is kept
    /// separate for catalog offers, whose dialog has its own state machine.
    fn spawn_plugin_install(
        dirs: AppDirs,
        wasm: Vec<u8>,
        expected: Option<crate::plugins::catalog::CatalogEntry>,
    ) -> std::sync::mpsc::Receiver<Result<crate::plugins::manager::Plugin, String>> {
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let result = (|| {
                if let Some(entry) = expected.as_ref() {
                    let manifest = crate::plugins::host::validate(&wasm)?;
                    crate::plugins::catalog::manifest_matches(entry, &manifest)?;
                }
                crate::plugins::manager::install_blocking(&dirs, &wasm)
            })();
            let _ = sender.send(result);
        });
        receiver
    }

    fn inspect_plugin(&mut self, read: impl FnOnce() -> Result<Vec<u8>, String> + Send + 'static) {
        if self.pending_plugin_install.is_some() || self.dialog.is_some() {
            self.toast("Finish the current dialog before installing another plugin");
            return;
        }
        self.toast("Checking plugin…");
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let result = read().and_then(|bytes| {
                let manifest = crate::plugins::host::validate(&bytes)?;
                let digest = crate::plugins::manager::sha256(&bytes);
                Ok(ManualPlugin {
                    manifest,
                    bytes,
                    digest,
                })
            });
            let _ = sender.send(result);
        });
        self.pending_plugin_install = Some(PendingPluginInstall::Inspecting { receiver });
    }

    pub fn plugin_offer_details(&self) -> Option<(&str, &[String], bool)> {
        if let Some(manual) = &self.manual_offer {
            Some((&manual.manifest.id, &manual.manifest.capabilities, false))
        } else {
            self.pending_catalog_offer
                .as_ref()
                .map(|entry| (entry.id.as_str(), entry.capabilities.as_slice(), true))
        }
    }

    /// Whether the plugin offer's Install button is waiting on the wasm
    /// download. The dialog reads this to trade its buttons for a spinner.
    pub fn plugin_offer_downloading(&self) -> bool {
        matches!(
            self.pending_plugin_install,
            Some(
                PendingPluginInstall::Downloading { .. } | PendingPluginInstall::Installing { .. }
            )
        )
    }

    /// A `woofer://install?…` link, from a launch argv or forwarded by a
    /// second launch over the control socket. The slug is parsed and
    /// looked up in the catalog on a worker thread; the offer appears
    /// when it answers. Starting one is announced with a toast, because
    /// a slow catalog otherwise looks like a link that did nothing.
    fn begin_deep_link_install(&mut self, url: String) {
        // Keep the receiver for the first link: replacing an in-flight state
        // would orphan its worker and let it publish without a visible
        // install to follow. A second launch can try again after this one
        // resolves, downloads, or installs.
        if self.pending_plugin_install.is_some()
            || matches!(self.dialog, Some(Dialog::ConfirmInstall { .. }))
        {
            self.toast("A plugin install is already in progress");
            return;
        }
        log::info!("resolving {url}");
        self.toast("Resolving plugin…");
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let result = crate::plugins::catalog::parse_install_url(&url).and_then(|slug| {
                crate::plugins::catalog::resolve(
                    &slug,
                    crate::plugins::catalog::DEFAULT_CATALOG_URL,
                )
            });
            let _ = sender.send(result);
        });
        self.pending_plugin_install = Some(PendingPluginInstall::Resolving { receiver });
    }

    /// The offer on the table is agreed to: the wasm downloads on a
    /// worker thread while the dialog stays up and busy.
    fn confirm_plugin_install(&mut self) {
        // A second click while the download runs changes nothing.
        if matches!(
            self.pending_plugin_install,
            Some(
                PendingPluginInstall::Downloading { .. } | PendingPluginInstall::Installing { .. }
            )
        ) {
            return;
        }
        let Some(offer) = self.dialog.clone() else {
            return;
        };
        let Dialog::ConfirmInstall { name, wasm_url, .. } = &offer else {
            return;
        };
        if let Some(manual) = &mut self.manual_offer {
            let bytes = std::mem::take(&mut manual.bytes);
            self.finish_plugin_offer(offer, None, bytes);
            return;
        }
        if self.pending_catalog_offer.is_none() {
            return;
        }
        self.toast(format!("Downloading {name}…"));
        let wasm_url = wasm_url.clone();
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let result = fetch_plugin_wasm(&wasm_url);
            let _ = sender.send(result);
        });
        self.pending_plugin_install = Some(PendingPluginInstall::Downloading {
            offer,
            expected: self.pending_catalog_offer.clone().map(Box::new),
            receiver,
        });
    }

    /// The deep-link install's worker thread, if one is out. A missing
    /// answer just asks for another frame; a finished lookup puts the
    /// offer on the table, and a finished download is verified against
    /// the catalog's hash before anything is written.
    fn poll_plugin_install(&mut self, ctx: &egui::Context) {
        let Some(state) = self.pending_plugin_install.take() else {
            return;
        };
        match state {
            PendingPluginInstall::Inspecting { receiver } => match receiver.try_recv() {
                Ok(Ok(manual)) => {
                    let manifest = &manual.manifest;
                    self.dialog = Some(Dialog::ConfirmInstall {
                        name: manifest.name.clone(),
                        publisher: manifest.publisher.clone(),
                        version: manifest.version.clone(),
                        domains: manifest.domains.clone(),
                        wasm_url: String::new(),
                        sha256: manual.digest.clone(),
                    });
                    self.manual_offer = Some(manual);
                }
                Ok(Err(error)) => self.toast_error(format!("Couldn't open plugin: {error}")),
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    self.pending_plugin_install =
                        Some(PendingPluginInstall::Inspecting { receiver });
                    ctx.request_repaint_after(Duration::from_millis(120));
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.toast_error("Plugin validation stopped")
                }
            },
            PendingPluginInstall::Resolving { receiver } => match receiver.try_recv() {
                Ok(Ok(entry)) => {
                    // The offer replaces whatever dialog was open: a link
                    // the OS handed over is the thing being waited on.
                    self.dialog = Some(Dialog::ConfirmInstall {
                        name: entry.name.clone(),
                        publisher: entry.publisher.clone(),
                        version: entry.version.clone(),
                        domains: entry.domains.clone(),
                        wasm_url: entry.wasm.clone(),
                        sha256: entry.sha256.clone(),
                    });
                    self.pending_catalog_offer = Some(entry);
                }
                Ok(Err(error)) => {
                    self.pending_catalog_offer = None;
                    self.toast_error(format!("Couldn't resolve the plugin: {error}"));
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    self.pending_plugin_install =
                        Some(PendingPluginInstall::Resolving { receiver });
                    ctx.request_repaint_after(Duration::from_millis(120));
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.pending_catalog_offer = None;
                    self.toast_error("The plugin lookup died before answering");
                }
            },
            PendingPluginInstall::Downloading {
                offer,
                expected,
                receiver,
            } => match receiver.try_recv() {
                Ok(Ok(bytes)) => {
                    self.finish_plugin_offer(offer, expected.map(|entry| *entry), bytes)
                }
                Ok(Err(error)) => {
                    self.pending_catalog_offer = None;
                    self.toast_error(format!("Couldn't download the plugin: {error}"));
                    self.dialog = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    self.pending_plugin_install = Some(PendingPluginInstall::Downloading {
                        offer,
                        expected,
                        receiver,
                    });
                    ctx.request_repaint_after(Duration::from_millis(120));
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.pending_catalog_offer = None;
                    self.toast_error("The plugin download died before answering");
                    self.dialog = None;
                }
            },
            PendingPluginInstall::Installing { receiver } => {
                match receiver.try_recv() {
                    Ok(Ok(installed)) => {
                        let name = installed.name.clone();
                        self.adopt_installed_plugin(installed);
                        self.toast(format!("Installed {name}"));
                    }
                    Ok(Err(error)) => {
                        self.toast_error(format!("Couldn't install the plugin: {error}"))
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        self.pending_plugin_install =
                            Some(PendingPluginInstall::Installing { receiver });
                        ctx.request_repaint_after(Duration::from_millis(120));
                        return;
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        self.toast_error("The plugin install worker stopped before answering");
                    }
                }
                self.pending_catalog_offer = None;
                self.manual_offer = None;
                self.dialog = None;
            }
        }
    }

    /// The download for a confirmed offer is back: the bytes must hash to
    /// what the catalog published before they are written anywhere. The
    /// offer's name is what the user agreed to, so that is what the
    /// toasts say.
    fn finish_plugin_offer(
        &mut self,
        offer: Dialog,
        expected: Option<crate::plugins::catalog::CatalogEntry>,
        bytes: Vec<u8>,
    ) {
        let Dialog::ConfirmInstall { name, sha256, .. } = &offer else {
            return;
        };
        if !crate::plugins::catalog::matches_sha256(&bytes, sha256) {
            self.pending_catalog_offer = None;
            self.manual_offer = None;
            self.toast_error(format!(
                "“{name}” does not match the hash the catalog published; not installing it"
            ));
            self.dialog = None;
            return;
        }
        let receiver = Self::spawn_plugin_install(self.dirs.clone(), bytes, expected);
        self.pending_plugin_install = Some(PendingPluginInstall::Installing { receiver });
        self.toast(format!("Installing {name}…"));
    }

    // review dropped modules one at a time so an offer cannot displace another.
    fn accept_dropped_plugins(&mut self, ctx: &egui::Context) {
        ctx.input_mut(|input| {
            // leave skins in the event for the player window.
            input.raw.dropped_files.retain(|file| {
                let path = file.path();
                if path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("wasm"))
                {
                    self.dropped_plugins.push_back(path.to_path_buf());
                    false
                } else {
                    true
                }
            });
        });
        if self.pending_plugin_install.is_none()
            && self.dialog.is_none()
            && !self.dropped_plugins.is_empty()
        {
            ctx.request_repaint();
        }
    }

    // ---- navigation ------------------------------------------------------------

    pub fn open(&mut self, page: Page) {
        if *self.page() == page {
            self.ensure_loaded(page);
            return;
        }
        self.history.truncate(self.history_index + 1);
        self.history.push(page.clone());
        if self.history.len() > 60 {
            self.history.remove(0);
        }
        self.history_index = self.history.len() - 1;
        self.show_devices = false;
        self.ensure_loaded(page);
    }

    pub fn can_go_back(&self) -> bool {
        self.history_index > 0
    }

    pub fn can_go_forward(&self) -> bool {
        self.history_index + 1 < self.history.len()
    }

    // ---- playback --------------------------------------------------------------

    fn remote(&mut self, action: RemoteAction, device_id: Option<String>) {
        if device_id.is_none() && self.remote_fresh().is_none() {
            // Spotify would only answer "no active device found".
            self.clear_play_pending();
            self.toast("Nothing is playing. Pick something first");
            return;
        }
        self.backend.api(ApiRequest::Remote {
            action,
            device_id,
            play: None,
            position_ms: 0,
            percent: 0,
            flag: false,
            repeat: String::new(),
        });
    }

    /// Remembers `uri` as the most recently played context, for the
    /// sidebar's order.
    fn note_recent_context(&mut self, uri: &str) {
        self.session_dirty = true;
        if !uri.contains(":playlist:") && !uri.contains(":album:") && !uri.contains(":collection") {
            return;
        }
        self.recent_contexts.retain(|held| held != uri);
        self.recent_contexts.insert(0, uri.to_string());
        self.recent_contexts.truncate(60);
    }

    /// A random playable track of a context the app has rows for: the
    /// start of a shuffle play. `None` when no rows are at hand.
    fn random_track_in(&self, context_uri: &str) -> Option<String> {
        let uris: Vec<&str> = if let Some(id) = context_uri.strip_prefix("spotify:playlist:") {
            self.playlist_pages
                .get(id)?
                .items
                .items
                .iter()
                .filter_map(|item| item.playable())
                .map(|item| item.uri())
                .collect()
        } else if let Some(id) = context_uri.strip_prefix("spotify:album:") {
            self.album_pages
                .get(id)?
                .tracks
                .items
                .iter()
                .map(|track| track.uri.as_str())
                .collect()
        } else if context_uri.ends_with(":collection") {
            self.library
                .liked
                .items
                .iter()
                .map(|item| item.track.uri.as_str())
                .collect()
        } else {
            return None;
        };
        if uris.is_empty() {
            return None;
        }
        Some(uris[rand::random_range(0..uris.len())].to_string())
    }

    /// How many songs Spotify last said a context holds, from the library
    /// alone. This lets a remote shuffle begin at a random position before
    /// the context's rows have been fetched.
    fn context_len(&self, context_uri: &str) -> Option<u32> {
        if context_uri.ends_with(":collection") {
            return self.library.liked.total;
        }
        match util::uri_kind(context_uri)? {
            "playlist" => self
                .library
                .playlists
                .get()?
                .iter()
                .find(|playlist| playlist.uri == context_uri)
                .map(Playlist::track_total),
            "album" => {
                self.library
                    .albums
                    .items
                    .iter()
                    .find(|saved| saved.album.uri == context_uri)?
                    .album
                    .total_tracks
            }
            "show" => {
                self.library
                    .shows
                    .items
                    .iter()
                    .find(|saved| saved.show.uri == context_uri)?
                    .show
                    .total_episodes
            }
            _ => None,
        }
    }

    /// Pick the random starting row Spotify would otherwise miss when it
    /// starts a context at track one. Loaded rows are preferred; a remote
    /// device can use the library's total as a position when none are loaded.
    fn shuffle_start(&self, context_uri: &str) -> (Option<String>, Option<u32>) {
        if let Some(uri) = self.random_track_in(context_uri) {
            return (Some(uri), None);
        }
        if matches!(self.target(), Target::Remote(Some(_)))
            && let Some(len) = self.context_len(context_uri)
            && len > 0
        {
            return (None, Some(rand::random_range(0..len)));
        }
        (None, None)
    }

    // spotify receives a plain list, so remember which page it came from.
    fn play_view(&mut self, uri: String, uris: Vec<String>, index: u32, shuffle: bool) {
        if uris.is_empty() {
            return;
        }
        let (uris, mut index) = cap_uris(uris, index);
        if shuffle {
            index = rand::random_range(0..uris.len() as u32);
        }
        self.play_request(PlayRequest::tracks(uris).starting_at_index(index), shuffle);
        self.note_recent_context(&uri);
        self.assumed_context = Some(AssumedContext {
            uri,
            at: Instant::now(),
        });
    }

    /// With `shuffle_first`, shuffle is turned on before playback starts,
    /// in one ordered exchange: two independent requests race, and shuffle
    /// sometimes lost.
    fn play_request(&mut self, request: PlayRequest, shuffle_first: bool) {
        // Shuffle is a mode the listener sets, not a property of one
        // context: once on, every play shuffles until it is turned off,
        // whichever playlist it starts. A chosen row still starts the
        // play; without one, a random song does.
        let mut request = request;
        if shuffle_first {
            self.shuffle_wanted = true;
            self.shuffle_set_at = Some(Instant::now());
        }
        let shuffle = shuffle_first || self.shuffle_wanted;
        if shuffle
            && request.offset_uri.is_none()
            && request.offset_position.is_none()
            && request.uris.is_empty()
            && let Some(context) = request.context_uri.clone()
        {
            (request.offset_uri, request.offset_position) = self.shuffle_start(&context);
        }
        let mut keys: Vec<String> = Vec::new();
        if let Some(context) = &request.context_uri {
            keys.push(context.clone());
        }
        if let Some(offset) = &request.offset_uri {
            keys.push(offset.clone());
        }
        match request.offset_position {
            // The play starts at a chosen row; only that row is starting.
            Some(position) => {
                if let Some(uri) = request.uris.get(position as usize) {
                    keys.push(uri.clone());
                }
            }
            // No chosen row: the list starts at its first song.
            None if request.offset_uri.is_none() => {
                if let Some(first) = request.uris.first() {
                    keys.push(first.clone());
                }
            }
            None => {}
        }
        self.intent_track = keys
            .iter()
            .find(|key| key.contains(":track:"))
            .cloned()
            .map(|uri| (uri, Instant::now()));
        self.set_play_pending(keys);
        if let Some(context) = request.context_uri.clone() {
            self.note_recent_context(&context);
        }
        // Light the page and sidebar up at once, or clear the previous
        // context for a plain track list. Spotify's own state takes a poll or
        // two to say the same thing.
        self.assumed_context = Some(AssumedContext {
            uri: request.context_uri.clone().unwrap_or_default(),
            at: Instant::now(),
        });
        let target = match self.target() {
            // the device playing elsewhere has no address to send this to.
            Target::Remote(None) if self.local_ready => Target::Local,
            target => target,
        };
        match target {
            Target::Local if !self.local.connected => {
                // The engine's session dropped (a sleep, a network change)
                // and is reconnecting on its own; hold the request and play
                // the moment it is back. The spinner keeps spinning.
                self.queued_play = Some(request);
            }
            Target::Local => {
                self.queued_play = None;
                let mut load = local_load(&request, shuffle);
                load.repeat = Some(self.local_repeat());
                self.local_list = load.context_uri.is_none().then(|| load.uris.clone());
                self.backend.player(PlayerCommand::Load(load));
                self.optimistic_playing = Some((true, Instant::now()));
            }
            Target::Remote(Some(device_id)) => {
                self.queued_play = None;
                self.refused_play = None;
                self.remote_play = Some((device_id.clone(), request.clone()));
                if shuffle {
                    // a list starts unshuffled for a moment; a poll landing
                    // then is not the listener turning shuffle off.
                    self.shuffle_set_at = Some(Instant::now());
                    self.backend.api(ApiRequest::ShufflePlay {
                        device_id: Some(device_id),
                        play: request,
                    });
                } else {
                    self.backend.api(ApiRequest::Remote {
                        action: RemoteAction::Play,
                        device_id: Some(device_id),
                        play: Some(request),
                        position_ms: 0,
                        percent: 0,
                        flag: false,
                        repeat: String::new(),
                    });
                }
                self.optimistic_playing = Some((true, Instant::now()));
            }
            Target::Remote(None) => {
                // No remote device is active, so the song belongs here. This
                // computer's player is not ready: hold the song, get the
                // player going, and play the moment it is up.
                if self.is_free_account() {
                    self.drop_queued_play();
                    self.clear_play_pending();
                    self.toast_error("Playing music needs Spotify Premium");
                } else {
                    self.queued_play = Some(request);
                    if self.local_playback != LocalPlayback::Connecting {
                        self.backend.send(Command::StartPlayback);
                    }
                }
            }
        }
    }

    /// Adopt a playlist's disk cache once both it and the live playlist
    /// are here and Spotify's snapshot still matches; a stale cache is
    /// discarded, never shown.
    fn try_adopt_playlist_cache(&mut self, id: &str) {
        let mut uris = Vec::new();
        let mut adders: Vec<String> = Vec::new();
        if let Some(page) = self.playlist_pages.get_mut(id) {
            let Some((snapshot_now, count_now)) = page.playlist.get().and_then(|playlist| {
                let count = playlist.track_count();
                playlist.snapshot_id.clone().map(|held| (held, count))
            }) else {
                return;
            };
            // a matching snapshot is not enough: rows saved while an edit was
            // on its way can carry it too, and then the count disagrees.
            match &page.pending_cache {
                Some((held, items))
                    if *held == snapshot_now
                        && count_now.is_none_or(|count| count as usize == items.len()) => {}
                Some(_) => {
                    // The playlist changed since; the cache is history.
                    page.pending_cache = None;
                    return;
                }
                None => return,
            }
            if page.items.is_complete() || page.cache_complete {
                page.pending_cache = None;
                return;
            }
            let Some((_, items)) = page.pending_cache.take() else {
                return;
            };
            uris = items
                .iter()
                .filter_map(|item| item.playable())
                .map(|item| item.uri().to_string())
                .collect();
            adders = items
                .iter()
                .filter_map(|item| item.added_by.as_ref()?.id.clone())
                .filter(|id| !id.is_empty())
                .collect();
            page.contributors.extend(adders.iter().cloned());
            page.items.total = Some(items.len() as u32);
            page.items.items = items;
            page.items.next_offset = None;
            page.items.loading = false;
            page.items.loaded_once = true;
            page.items.error = None;
            page.cache_complete = true;
        }
        self.request_contains(uris);
        self.request_user_names(adders);
    }

    /// Play what was playing when the app last closed. `false` when
    /// nothing is known to resume.
    fn resume_last(&mut self) -> bool {
        let Some(track) = self.resume_track.clone() else {
            return false;
        };
        let mut request = match self.resume_context.clone() {
            Some(context) => PlayRequest::context(context).starting_at_uri(track),
            None => PlayRequest::tracks(vec![track]),
        };
        request.position_ms = self.resume_position_ms;
        self.play_request(request, false);
        true
    }

    fn toggle_play(&mut self) {
        let playing = self.now_playing().map(|now| now.playing);
        match self.target() {
            Target::Local => {
                if self.local.is_active() {
                    self.backend.player(PlayerCommand::Toggle);
                } else if let Some(remote) = self.remote_fresh() {
                    // Nothing is playing locally: resume on this computer.
                    let uri = remote
                        .state
                        .item
                        .as_ref()
                        .map(|item| item.uri().to_string());
                    let position = remote.state.progress_ms.unwrap_or(0);
                    if let Some(uri) = uri {
                        let mut request = match &remote.state.context {
                            Some(context) if !context.uri.is_empty() => {
                                PlayRequest::context(context.uri.clone()).starting_at_uri(uri)
                            }
                            _ => PlayRequest::tracks(vec![uri]),
                        };
                        request.position_ms = position;
                        self.play_request(request, false);
                        return;
                    }
                    if !self.resume_last() {
                        self.toast("Pick something to play");
                    }
                    return;
                } else {
                    if !self.resume_last() {
                        self.toast("Pick something to play");
                    }
                    return;
                }
            }
            Target::Remote(device_id) => {
                if device_id.is_none() && self.remote_fresh().is_none() {
                    // Nothing is known to be playing anywhere, which is how
                    // a fresh start looks before the local engine is ready:
                    // pick up where the last run left off, the way the
                    // local branch does. The engine plays it once it is up.
                    if !self.resume_last() {
                        self.toast("Pick a song, album, or playlist");
                    }
                    return;
                }
                self.set_play_pending(vec!["::toggle".into()]);
                if playing == Some(true) {
                    self.remote(RemoteAction::Pause, device_id);
                } else {
                    self.remote(RemoteAction::Play, device_id);
                }
            }
        }
        if let Some(playing) = playing {
            self.optimistic_playing = Some((!playing, Instant::now()));
        }
    }

    fn seek(&mut self, position_ms: u32) {
        match self.target() {
            Target::Local => self.backend.player(PlayerCommand::Seek(position_ms)),
            Target::Remote(device_id) => {
                self.pending_remote_position = Some((position_ms, Instant::now()));
                self.backend.api(ApiRequest::Remote {
                    action: RemoteAction::Seek,
                    device_id,
                    play: None,
                    position_ms,
                    percent: 0,
                    flag: false,
                    repeat: String::new(),
                });
            }
        }
    }

    /// The volume this side set that the engine has yet to confirm, if the
    /// hold is still good. Clears itself once the engine agrees or it expires.
    fn held_local_volume(&mut self, reported: u16) -> Option<u16> {
        match self.pending_local_volume {
            Some((volume, at)) if volume != reported && at.elapsed() < OPTIMISTIC_HOLD => {
                Some(volume)
            }
            _ => {
                self.pending_local_volume = None;
                None
            }
        }
    }

    /// `settle` is false while the slider is still moving: the level is heard
    /// at once, and Spotify is told where it ended up on release.
    fn set_volume(&mut self, percent: u8, settle: bool) {
        let percent = percent.min(100);
        match self.target() {
            Target::Local => {
                let volume = percent_to_volume(percent);
                self.local.volume = volume;
                self.pending_local_volume = Some((volume, Instant::now()));
                // The engine echoes `VolumeChanged` only while this device
                // holds the Connect session, so the snapshot that would
                // otherwise persist this may never arrive.
                if self.settings.volume != volume {
                    self.settings.volume = volume;
                    self.settings_dirty = true;
                }
                self.backend.player(if settle {
                    PlayerCommand::Volume(volume)
                } else {
                    PlayerCommand::VolumePreview(volume)
                });
            }
            Target::Remote(_) if !settle => {}
            Target::Remote(device_id) => {
                self.pending_remote_volume = Some((percent, Instant::now()));
                self.backend.api(ApiRequest::Remote {
                    action: RemoteAction::Volume,
                    device_id,
                    play: None,
                    position_ms: 0,
                    percent,
                    flag: false,
                    repeat: String::new(),
                });
            }
        }
    }

    fn set_shuffle(&mut self, shuffle: bool) {
        self.shuffle_wanted = shuffle;
        self.shuffle_set_at = Some(Instant::now());
        self.session_dirty = true;
        match self.target() {
            Target::Local => {
                self.local.shuffle = shuffle;
                self.backend.player(PlayerCommand::Shuffle(shuffle));
            }
            Target::Remote(device_id) => {
                if let Some(remote) = self.remote.as_mut() {
                    remote.state.shuffle_state = shuffle;
                }
                self.backend.api(ApiRequest::Remote {
                    action: RemoteAction::Shuffle,
                    device_id,
                    play: None,
                    position_ms: 0,
                    percent: 0,
                    flag: shuffle,
                    repeat: String::new(),
                });
            }
        }
    }

    /// The repeat mode local playback follows: the engine's once it has a
    /// song, until then the one the last run saved.
    fn local_repeat(&self) -> RepeatMode {
        if self.local.track.is_some() {
            self.local.repeat
        } else {
            self.repeat_wanted
        }
    }

    /// Whether `action` is the listener choosing another song: Next, a
    /// Previous that steps back rather than restarting, or starting
    /// something to play.
    fn changes_song_by_hand(&self, action: &Action) -> bool {
        match action {
            Action::Next
            | Action::PlayContext { .. }
            | Action::PlayUris { .. }
            | Action::PlayFromRow { .. }
            | Action::ShufflePlay { .. } => true,
            Action::Previous => {
                let position = self.now_playing().map_or(0, |now| now.position_ms);
                position <= RESTART_BEFORE_PREVIOUS
            }
            _ => false,
        }
    }

    /// Choosing another song ends Repeat One and keeps repeating the rest,
    /// as Spotify's own clients do. Repeat All and Off stay as they are.
    fn leave_repeat_one(&mut self) {
        let mode = match self.now_playing() {
            Some(now) => now.repeat,
            None if self.target() == Target::Local => self.local_repeat(),
            None => return,
        };
        if mode == RepeatMode::Track {
            self.set_repeat(RepeatMode::Context);
        }
    }

    fn set_repeat(&mut self, mode: RepeatMode) {
        match self.target() {
            Target::Local => {
                self.local.repeat = mode;
                self.repeat_wanted = mode;
                self.session_dirty = true;
                self.backend.player(PlayerCommand::Repeat(mode));
            }
            Target::Remote(device_id) => {
                if let Some(remote) = self.remote.as_mut() {
                    remote.state.repeat_state = mode.api_name().to_string();
                }
                self.backend.api(ApiRequest::Remote {
                    action: RemoteAction::Repeat,
                    device_id,
                    play: None,
                    position_ms: 0,
                    percent: 0,
                    flag: false,
                    repeat: mode.api_name().to_string(),
                });
            }
        }
    }

    fn transfer(&mut self, device_id: String) {
        if Some(device_id.as_str()) == self.local_device_id.as_deref() {
            self.selected_device = None;
            self.show_devices = false;
            if !self.local.is_active() {
                // Connect hands over the whole session. Rebuilding it from the
                // last poll lost the queue and could start an older song.
                self.local_transfer_sequence = Some(self.local.track_sequence);
                self.local_list = None;
                self.queued_play = None;
                self.intent_track = None;
                self.assumed_context = None;
                self.optimistic_playing = None;
                self.clear_play_pending();
                self.backend.player(PlayerCommand::Transfer);
            }
            self.poll_remote_soon();
            return;
        }
        let play = self.now_playing().is_some_and(|now| now.playing);
        self.selected_device = Some(device_id.clone());
        self.selected_played = None;
        // a song waiting for this computer goes to the chosen device instead.
        if !self.local_ready
            && let Some(request) = self.queued_play.take()
        {
            self.show_devices = false;
            self.play_request(request, false);
            return;
        }
        self.backend.api(ApiRequest::Transfer { device_id, play });
    }

    fn add_to_queue(&mut self, uri: String, label: String) {
        let device_id = match self.target() {
            Target::Local => self.local_device_id.clone(),
            Target::Remote(device_id) => device_id,
        };
        self.backend.api(ApiRequest::AddToQueue {
            uri,
            device_id,
            label,
        });
    }

    fn set_saved(&mut self, uri: String, saved: bool) {
        self.saved.insert(uri.clone(), saved);
        if uri.starts_with("spotify:playlist:") {
            let id = util::uri_id(&uri).unwrap_or_default().to_string();
            self.backend
                .api(ApiRequest::FollowPlaylist { id, follow: saved });
            return;
        }
        self.backend.api(ApiRequest::SetSaved {
            uris: vec![uri],
            saved,
        });
    }

    // ---- actions -----------------------------------------------------------------

    fn apply_actions(&mut self, ctx: &egui::Context) {
        let mut actions = std::mem::take(&mut self.actions);
        while !actions.is_empty() {
            for action in actions.drain(..) {
                self.apply(action, ctx);
            }
            actions = std::mem::take(&mut self.actions);
        }
    }

    fn apply(&mut self, action: Action, ctx: &egui::Context) {
        if self.changes_song_by_hand(&action) {
            self.leave_repeat_one();
        }
        match action {
            Action::Open(page) => {
                // the full player would hide the page it was asked for.
                self.stage_open = false;
                self.open(page);
            }
            Action::Back => {
                if self.can_go_back() {
                    self.history_index -= 1;
                    let page = self.page().clone();
                    self.ensure_loaded(page);
                }
            }
            Action::Forward => {
                if self.can_go_forward() {
                    self.history_index += 1;
                    let page = self.page().clone();
                    self.ensure_loaded(page);
                }
            }
            Action::PlayContext {
                uri,
                offset_uri,
                offset_index,
            } => {
                let mut request = PlayRequest::context(uri);
                request.offset_uri = offset_uri;
                request.offset_position = offset_index;
                self.play_request(request, false);
            }
            Action::PlayUris { uris, index } => {
                if uris.is_empty() {
                    return;
                }
                let (uris, index) = cap_uris(uris, index);
                let request = PlayRequest::tracks(uris).starting_at_index(index);
                self.play_request(request, false);
            }
            Action::PlayFromRow {
                context,
                uri,
                index,
            } => match context {
                RowContext::Context {
                    uri: context_uri, ..
                } => {
                    let request = PlayRequest::context(context_uri).starting_at_uri(uri);
                    self.play_request(request, false);
                }
                RowContext::Uris(uris) => {
                    let (uris, index) = cap_uris(uris, index);
                    let request = PlayRequest::tracks(uris).starting_at_index(index);
                    self.play_request(request, false);
                }
                RowContext::View {
                    uris, context_uri, ..
                } => self.play_view(context_uri, uris, index, false),
            },
            Action::ShufflePlay { uri, view } => match view {
                Some(uris) => self.play_view(uri, uris, 0, true),
                None => self.play_request(PlayRequest::context(uri), true),
            },
            Action::TogglePlay => self.toggle_play(),
            Action::Next => match self.target() {
                Target::Local => self.backend.player(PlayerCommand::Next),
                Target::Remote(device_id) => self.remote(RemoteAction::Next, device_id),
            },
            Action::Previous => match self.target() {
                Target::Local => self.backend.player(PlayerCommand::Previous),
                Target::Remote(device_id) => self.remote(RemoteAction::Previous, device_id),
            },
            Action::Seek(position_ms) => self.seek(position_ms),
            Action::SeekBy(offset) => {
                if let Some(now) = self.now_playing() {
                    let target = (i64::from(now.position_ms) + offset)
                        .clamp(0, i64::from(now.duration_ms))
                        as u32;
                    self.seek(target);
                }
            }
            Action::SetVolume(percent) => {
                self.volume_before_mute = None;
                self.set_volume(percent, true);
            }
            Action::PreviewVolume(percent) => self.set_volume(percent, false),
            Action::VolumeBy(delta) => {
                if let Some(now) = self.now_playing() {
                    let next =
                        (i16::from(now.volume_percent) + i16::from(delta)).clamp(0, 100) as u8;
                    self.volume_before_mute = None;
                    self.set_volume(next, true);
                } else if self.is_connected() {
                    let current = volume_to_percent(self.local.volume);
                    let next = (i16::from(current) + i16::from(delta)).clamp(0, 100) as u8;
                    self.set_volume(next, true);
                }
            }
            Action::ToggleMute => {
                let current = self
                    .now_playing()
                    .map(|now| now.volume_percent)
                    .unwrap_or_else(|| volume_to_percent(self.local.volume));
                if current == 0 {
                    let restore = self.volume_before_mute.take().unwrap_or(50).max(5);
                    self.set_volume(restore, true);
                } else {
                    self.volume_before_mute = Some(current);
                    self.set_volume(0, true);
                }
            }
            Action::ToggleShuffle => {
                let shuffle = self.now_playing().is_some_and(|now| now.shuffle);
                self.set_shuffle(!shuffle);
            }
            Action::SetShuffle(shuffle) => self.set_shuffle(shuffle),
            Action::CycleRepeat => {
                let mode = self.now_playing().map(|now| now.repeat).unwrap_or_default();
                self.set_repeat(mode.next());
            }
            Action::SetRepeat(mode) => self.set_repeat(mode),
            Action::AddToQueue { uri, label } => self.add_to_queue(uri, label),
            Action::ToggleSaved(uri) => {
                let saved = self.saved.get(&uri).copied().unwrap_or(false);
                self.set_saved(uri, !saved);
            }
            Action::SetSaved(uri, saved) => self.set_saved(uri, saved),
            Action::ClearSearchHistory => {
                self.settings.search_history.clear();
                self.settings_dirty = true;
            }
            Action::AddToPlaylist {
                playlist_id,
                playlist_name,
                uris,
            } => {
                self.playlist_busy = true;
                self.backend.api(ApiRequest::AddToPlaylist {
                    playlist_id,
                    playlist_name,
                    uris,
                });
            }
            Action::RemoveFromPlaylist { playlist_id, uris } => {
                let snapshot_id = self
                    .playlist_pages
                    .get(&playlist_id)
                    .and_then(|page| page.playlist.get())
                    .and_then(|playlist| playlist.snapshot_id.clone());
                if let Some(page) = self.playlist_pages.get_mut(&playlist_id) {
                    // Spotify takes every copy of a song out at once.
                    let entries: Vec<(u32, String)> = page
                        .items
                        .items
                        .iter()
                        .enumerate()
                        .filter_map(|(index, item)| {
                            let uri = item.playable()?.uri();
                            uris.iter()
                                .any(|gone| gone == uri)
                                .then(|| (index as u32, uri.to_string()))
                        })
                        .collect();
                    self.playlist_undo =
                        (!entries.is_empty()).then(|| (playlist_id.clone(), entries));
                    page.items.items.retain(|item| {
                        item.playable()
                            .is_none_or(|playable| !uris.iter().any(|uri| uri == playable.uri()))
                    });
                }
                self.playlist_busy = true;
                self.backend.api(ApiRequest::RemoveFromPlaylist {
                    playlist_id,
                    uris,
                    snapshot_id,
                });
            }
            Action::RestoreToPlaylist {
                playlist_id,
                entries,
            } => {
                self.playlist_busy = true;
                self.backend.api(ApiRequest::RestoreToPlaylist {
                    playlist_id,
                    entries,
                });
            }
            Action::MoveInPlaylist {
                playlist_id,
                from,
                to,
            } => {
                let snapshot_id = self
                    .playlist_pages
                    .get(&playlist_id)
                    .and_then(|page| page.playlist.get())
                    .and_then(|playlist| playlist.snapshot_id.clone());
                let (mut from, mut to) = (from, to);
                if let Some(page) = self.playlist_pages.get_mut(&playlist_id) {
                    let items = &mut page.items.items;
                    // songs Spotify no longer has keep their place in the
                    // playlist but have no row, so rows are counted past them.
                    let place = |row: u32| {
                        items
                            .iter()
                            .enumerate()
                            .filter(|(_, item)| item.playable().is_some())
                            .nth(row as usize)
                            .map_or(items.len() as u32, |(index, _)| index as u32)
                    };
                    (from, to) = (place(from), place(to));
                    if (from as usize) < items.len() && (to as usize) <= items.len() {
                        let item = items.remove(from as usize);
                        let insert_at = if to > from { to - 1 } else { to } as usize;
                        items.insert(insert_at.min(items.len()), item);
                    }
                }
                self.playlist_busy = true;
                self.backend.api(ApiRequest::ReorderPlaylist {
                    playlist_id,
                    range_start: from,
                    insert_before: to,
                    snapshot_id,
                });
            }
            Action::ShowDialog(dialog) => self.dialog = Some(dialog),
            Action::CloseDialog => {
                // Once the worker has begun publishing the pair, keep its
                // receiver until it reports. Dropping it here would let the
                // worker finish a write the UI no longer tracks.
                if matches!(
                    self.pending_plugin_install,
                    Some(PendingPluginInstall::Installing { .. })
                ) {
                    return;
                }
                self.dialog = None;
                // Closing the offer cancels it. A lookup still running on
                // its own keeps going and toasts its answer.
                if matches!(
                    self.pending_plugin_install,
                    Some(PendingPluginInstall::Downloading { .. })
                ) {
                    self.pending_plugin_install = None;
                }
                self.pending_catalog_offer = None;
                self.manual_offer = None;
            }
            Action::CreatePlaylist {
                name,
                public,
                add_uris,
            } => {
                self.playlist_busy = true;
                self.dialog = Some(Dialog::CreatePlaylist {
                    name: name.clone(),
                    public,
                    add_uris,
                });
                self.backend.api(ApiRequest::CreatePlaylist {
                    name,
                    public,
                    description: String::new(),
                });
            }
            Action::UpdatePlaylist {
                id,
                name,
                description,
                public,
            } => {
                self.dialog = None;
                self.playlist_busy = true;
                self.asked_private = (!public).then(|| id.clone());
                self.backend.api(ApiRequest::UpdatePlaylist {
                    id,
                    name: Some(name),
                    description: Some(description),
                    public: Some(public),
                });
            }
            Action::DeletePlaylist(id) => {
                self.dialog = None;
                self.saved.insert(format!("spotify:playlist:{id}"), false);
                if let Some(playlists) = self.library.playlists.get_mut() {
                    playlists.retain(|playlist| playlist.id != id);
                }
                self.backend
                    .api(ApiRequest::FollowPlaylist { id, follow: false });
            }
            Action::Transfer(device_id) => self.transfer(device_id),
            Action::ActivateReceiver(receiver) => {
                if self.activating_receiver.is_none() {
                    self.activating_receiver = Some(receiver.name.clone());
                    self.backend.send(Command::ActivateReceiver(receiver));
                }
            }
            Action::RefreshDevices => {
                self.devices_fetched_at = None;
                self.refresh_devices();
                self.backend.send(Command::DiscoverReceivers);
            }
            Action::RefreshQueue => self.refresh_queue(true),
            Action::CopyLink(uri) => {
                if let Some(url) = util::open_spotify_url(&uri) {
                    ctx.copy_text(url);
                    self.toast("Link copied");
                }
            }
            Action::OpenInSpotify(uri) => {
                if let Some(url) = util::open_spotify_url(&uri) {
                    std::thread::spawn(move || {
                        if let Err(error) = crate::opener::open(&url) {
                            log::warn!("unable to open {url}: {error}");
                        }
                    });
                }
            }
            Action::Search(query) => {
                self.search.query = query.clone();
                self.search.typed_at = None;
                self.open(Page::Search);
                self.run_search(query.trim().to_string());
            }
            Action::SetSearchFilter(filter) => self.search.filter = filter,
            Action::FocusSearch => {
                self.search.focus_requested = true;
                if !matches!(self.page(), Page::Search) {
                    self.open(Page::Search);
                }
            }
            Action::LoadMore(page) => self.load_more(page),
            Action::LoadMoreArtistAlbums(id) => {
                let Some(page) = self.artist_pages.get_mut(&id) else {
                    return;
                };
                let groups = page.filter.groups().to_string();
                let list = page.albums.entry(groups.clone()).or_default();
                if let Some(offset) = list.next_offset.filter(|_| list.can_load_more()) {
                    list.loading = true;
                    self.backend
                        .api(ApiRequest::ArtistAlbums { id, groups, offset });
                }
            }
            Action::SetDiscographyFilter { artist_id, filter } => {
                if let Some(page) = self.artist_pages.get_mut(&artist_id) {
                    page.filter = filter;
                }
                self.load_artist_albums(&artist_id, filter);
            }
            Action::ToggleShowAllTop(id) => {
                if let Some(page) = self.artist_pages.get_mut(&id) {
                    page.show_all_top = !page.show_all_top;
                }
            }
            Action::Reload(page) => self.reload(page),
            Action::SignIn => self.backend.send(Command::SignIn),
            Action::CancelSignIn => {
                self.backend.send(Command::CancelSignIn);
                self.sign_in_url = None;
                self.auth = AuthStatus::SignedOut;
            }
            Action::ConfigurePersonalWebApp => {
                self.save_settings();
                self.backend.send(Command::ConfigurePersonalWebApp(
                    self.settings.web_client_id.clone(),
                ));
            }
            Action::SignOut => {
                self.backend.send(Command::SignOut);
                self.history = vec![Page::Home];
                self.history_index = 0;
            }
            Action::ToggleSidebar => {
                self.settings.sidebar_visible = !self.settings.sidebar_visible;
                self.settings_dirty = true;
            }
            Action::ToggleQueuePanel => {
                // from the full player it always means show me: the sheet
                // would open unseen behind it.
                self.show_queue_panel = self.stage_open || !self.show_queue_panel;
                self.stage_open = false;
                if self.show_queue_panel {
                    self.show_lyrics_panel = false;
                    self.refresh_queue(true);
                }
            }
            Action::ToggleLyricsPanel => {
                self.show_lyrics_panel = !self.show_lyrics_panel;
                if self.show_lyrics_panel {
                    self.show_queue_panel = false;
                    self.lyrics_following = true;
                    self.request_lyrics();
                    self.request_translation();
                }
            }
            Action::ToggleStage => {
                self.stage_open = !self.stage_open;
                // the words find their place again on whichever shows them.
                self.lyrics_line_shown = None;
                if self.stage_open {
                    self.lyrics_following = true;
                    self.request_lyrics();
                    self.request_translation();
                }
            }
            Action::ToggleDevicesPopup => {
                self.show_devices = !self.show_devices;
                if self.show_devices {
                    self.refresh_devices();
                    // Receivers waiting on the network are invisible to the
                    // Web API, so look for them ourselves.
                    self.backend.send(Command::DiscoverReceivers);
                }
            }
            Action::CheckForUpdates => self.check_for_updates(true),
            Action::InstallUpdate => {
                if let Some(release) = self.update.clone().filter(|_| !self.offline) {
                    self.updater.start(release);
                }
            }
            Action::CancelUpdate => self.updater.cancel(),
            Action::SettingsChanged => {
                self.settings_dirty = true;
                ctx.set_theme(match self.settings.theme {
                    ThemeChoice::Dark => egui::ThemePreference::Dark,
                    ThemeChoice::Light => egui::ThemePreference::Light,
                    ThemeChoice::System => egui::ThemePreference::System,
                });
            }
            Action::RestartEngine => {
                self.save_settings();
                let config = engine_config(
                    &self.dirs,
                    &self.settings,
                    std::sync::Arc::clone(&self.winamp.tap),
                    std::sync::Arc::clone(&self.winamp.eq),
                );
                self.backend.send(Command::RestartEngine(config));
                if self.local_ready {
                    self.toast("Restarting local playback");
                }
            }
            Action::ShowWindow => {
                if self.window_hidden {
                    // No window exists; the outer loop creates one.
                    self.wants_show = true;
                } else {
                    // a minimised window takes no focus until it is back up.
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
            }
            Action::HideWindow => {
                if self.tray.is_some() {
                    self.hide_intent = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
            Action::EnablePlayback => {
                if self.is_free_account() {
                    self.toast_error("Playing music needs Spotify Premium");
                } else if !self.local_ready
                    && !matches!(
                        self.local_playback,
                        LocalPlayback::Authorizing | LocalPlayback::Connecting
                    )
                {
                    self.settings.playback_authorized = true;
                    self.settings_dirty = true;
                    self.backend.send(Command::AuthorizePlayback);
                }
            }
            Action::OpenUrl(url) => {
                // Keep every external link on the same platform-aware path as
                // sign-in, and off the interface thread while the launcher
                // starts or waits for the user's browser.
                std::thread::spawn(move || {
                    if let Err(error) = crate::opener::open(&url) {
                        log::warn!("unable to open {url}: {error}");
                    }
                });
            }
            Action::InstallPluginUrl(url) => self.inspect_plugin(move || fetch_plugin_wasm(&url)),
            Action::ResolvePluginLink(url) => self.begin_deep_link_install(url),
            Action::ConfirmPluginInstall => self.confirm_plugin_install(),
            Action::CancelPluginInstall => {
                if matches!(
                    self.pending_plugin_install,
                    Some(PendingPluginInstall::Installing { .. })
                ) {
                    return;
                }
                // The offer comes down with the dialog; a download already
                // running is abandoned with it.
                self.dialog = None;
                self.pending_plugin_install = None;
                self.pending_catalog_offer = None;
                self.manual_offer = None;
            }
            Action::ClearArtCache => match self.backend.art().clear_disk_cache() {
                Ok(bytes) => {
                    ctx.forget_all_images();
                    // Do not retain a path into the cache that was just
                    // removed; the next frame can rediscover a fresh file.
                    self.media_art = None;
                    self.toast(format!(
                        "Cleared {:.1} MB of artwork",
                        bytes as f64 / 1_048_576.0
                    ));
                }
                Err(error) => self.toast_error(format!("Couldn't clear artwork: {error}")),
            },
            Action::ToggleWinampWindow => {
                // One window at a time: this one closes and the loop in
                // `main` opens the other kind where each was last.
                if self.settings.winamp_window {
                    self.winamp.remember_position();
                }
                self.session_window_size = self.last_window_size.or(self.session_window_size);
                self.session_window_pos = self.last_window_pos.or(self.session_window_pos);
                self.settings.winamp_window = !self.settings.winamp_window;
                self.settings_dirty = true;
                self.switch_intent = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Action::SetSkin(name) => {
                self.settings.skin = name;
                self.settings_dirty = true;
            }
            Action::InstallSkin(path) => {
                self.winamp.install(path, &self.dirs.skins_dir(), ctx);
            }
            Action::SetSkinScale(scale) => {
                self.settings.skin_scale = Some(scale);
                self.settings_dirty = true;
            }
            Action::ToggleWinampOnTop => {
                self.settings.winamp_on_top = !self.settings.winamp_on_top;
                self.settings_dirty = true;
                self.push_winamp_level(ctx);
            }
            Action::ToggleWinampPlaylist => {
                self.settings.playlist_open = !self.settings.playlist_open;
                self.settings_dirty = true;
                if self.settings.playlist_open {
                    self.refresh_queue(false);
                }
            }
            Action::SetPlaylistHeight(height) => {
                self.settings.playlist_height = height.clamp(
                    crate::skin::layout::PLAYLIST_MIN_HEIGHT,
                    crate::skin::layout::PLAYLIST_MAX_HEIGHT,
                );
                self.settings_dirty = true;
            }
            Action::ToggleWinampEq => {
                self.settings.eq_open = !self.settings.eq_open;
                self.settings_dirty = true;
            }
            Action::ToggleEq => {
                self.settings.eq_on = !self.settings.eq_on;
                self.push_eq();
            }
            Action::SetEqBand(band, gain_db) => {
                if let Some(slot) = self.settings.eq_bands_db.get_mut(band) {
                    *slot = gain_db.clamp(-crate::eq::RANGE_DB, crate::eq::RANGE_DB);
                    self.push_eq();
                }
            }
            Action::SetEqPreamp(gain_db) => {
                self.settings.eq_preamp_db =
                    gain_db.clamp(-crate::eq::RANGE_DB, crate::eq::RANGE_DB);
                self.push_eq();
            }
            Action::ApplyEqPreset(index) => {
                if let Some(preset) = crate::eq::PRESETS.get(index) {
                    self.settings.eq_bands_db = preset.bands_db;
                    self.settings.eq_on = true;
                    self.push_eq();
                }
            }
            Action::SetBalance(balance) => {
                self.settings.balance = balance.clamp(-1.0, 1.0);
                self.push_eq();
            }
            Action::ToggleMono => {
                self.settings.mono = !self.settings.mono;
                self.push_eq();
            }
            Action::ToggleWinampShade => {
                self.settings.winamp_shaded = !self.settings.winamp_shaded;
                self.settings_dirty = true;
            }
            Action::ToggleWinampPlaylistShade => {
                self.settings.playlist_shaded = !self.settings.playlist_shaded;
                self.settings_dirty = true;
            }
            Action::ToggleWinampEqShade => {
                self.settings.eq_shaded = !self.settings.eq_shaded;
                self.settings_dirty = true;
            }
            Action::CycleVisualiser => {
                self.settings.vis = self.settings.vis.next();
                self.settings_dirty = true;
                self.winamp.analyser.reset();
            }
            Action::CloseWindow => {
                // A keyboard close request does not always produce another
                // frame before eframe destroys the viewport. Record the
                // outcome now so the outer loop can keep the app in the tray
                // just like a native window close.
                if self.hides_to_tray() {
                    self.hide_intent = true;
                } else {
                    self.quit_requested = true;
                }
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Action::OpenSkinsFolder => {
                let folder = self.dirs.skins_dir();
                let opened =
                    std::fs::create_dir_all(&folder).and_then(|()| crate::opener::open(&folder));
                if let Err(error) = opened {
                    self.toast_error(format!("Couldn't open {}: {error}", folder.display()));
                }
            }
            Action::Quit => {
                self.quit_requested = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    pub fn toast(&mut self, message: impl Into<String>) {
        self.toasts.push(Toast {
            message: message.into(),
            kind: ToastKind::Info,
            created: Instant::now(),
            undo: None,
        });
        self.trim_toasts();
    }

    /// A toast that can take back what it reports.
    fn toast_undo(&mut self, message: impl Into<String>, undo: Action) {
        self.toast(message);
        if let Some(toast) = self.toasts.last_mut() {
            toast.undo = Some(undo);
        }
    }

    /// Keeps the newest few.
    fn trim_toasts(&mut self) {
        let old = self.toasts.len().saturating_sub(4);
        self.toasts.drain(..old);
    }

    pub fn toast_error(&mut self, message: impl Into<String>) {
        let message = message.into();
        log::warn!("{message}");
        self.toasts.push(Toast {
            message,
            kind: ToastKind::Error,
            created: Instant::now(),
            undo: None,
        });
        self.trim_toasts();
    }

    /// Playlists the signed-in user can add to.
    pub fn editable_playlists(&self) -> Vec<(String, String)> {
        let Some(user_id) = self.user_id() else {
            return Vec::new();
        };
        self.library
            .playlists
            .get()
            .map(|playlists| {
                playlists
                    .iter()
                    .filter(|playlist| playlist.owned_by(user_id) || playlist.collaborative)
                    .map(|playlist| (playlist.id.clone(), playlist.name.clone()))
                    .collect()
            })
            .unwrap_or_default()
    }
}

impl App {
    /// Everything that must keep happening whether or not a window exists:
    /// backend events, MPRIS, the tray, polling, and pending actions. The
    /// headless loop in `main` drives this with a windowless context while
    /// the app lives in the tray.
    pub fn background_frame(&mut self, ctx: &egui::Context) {
        self.handle_control_commands();
        self.handle_events();
        self.handle_media_commands();
        self.handle_tray();
        self.tick(ctx);
        self.apply_actions(ctx);
        self.sync_media_controls();
        self.schedule_next_pass(ctx);
    }

    pub fn frame_ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let ctx = &ctx;
        self.apply_theme(ctx);
        self.lock_scroll_axis(ctx);
        self.accept_dropped_plugins(ctx);
        // The mini player has no sign-in screen; someone who needs one gets
        // the big window.
        let needs_sign_in = !(self.is_connected() && self.user.is_some())
            && !matches!(self.auth, AuthStatus::Connecting | AuthStatus::Starting)
            && !(self.is_connected() && self.user.is_none());
        if self.settings.winamp_window && needs_sign_in && !self.switch_intent {
            self.actions.push(Action::ToggleWinampWindow);
        }
        if self.settings.winamp_window {
            crate::ui::winamp::show(self, ui);
        } else {
            crate::ui::show(self, ui);
        }
        self.apply_actions(ctx);
        self.sync_media_controls();
        match self.updater.settle() {
            Some(crate::updates::install::Outcome::Updated(version)) => {
                self.toast(format!("Updated to Woofer {version}"));
            }
            Some(crate::updates::install::Outcome::Reverted(why)) => self.toast_error(why),
            None => {}
        }

        if !self.settings.winamp_window && !self.switch_intent {
            self.note_window(ctx);
        }

        if !self.toasts.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(120));
        }
        // what was just clicked may need a pass sooner than the logic knew.
        self.schedule_next_pass(ctx);
        if ctx.input(|input| input.viewport().close_requested())
            && !self.quit_requested
            && !self.switch_intent
            && self.hides_to_tray()
        {
            // The window genuinely closes; the process stays in the tray and
            // the outer loop recreates a window on demand. No compositor
            // tricks: this works the same on every desktop.
            self.hide_intent = true;
        }
    }

    /// Remembers where the window stands, for the next one. A maximised or
    /// minimised window keeps the size and position it will go back to.
    fn note_window(&mut self, ctx: &egui::Context) {
        let window = ctx.input(|input| input.viewport().clone());
        if window.minimized == Some(true) || window.fullscreen == Some(true) {
            return;
        }
        self.window_maximized = window.maximized == Some(true);
        if self.window_maximized {
            return;
        }
        // earlier versions saved a maximised window as an ordinary one of
        // that size, hanging over the edges of the screen.
        if cfg!(windows)
            && let (Some(inner), Some(screen)) = (window.inner_rect, window.monitor_size)
            && inner.width() >= screen.x
            && inner.height() >= screen.y * 0.9
        {
            let size = egui::vec2(1240.0, 800.0).min(screen * 0.8);
            let at = inner.center() - size / 2.0;
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(at));
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
            self.last_window_size = Some(size.into());
            self.last_window_pos = Some(at.into());
            return;
        }
        if let Some(rect) = window.inner_rect {
            self.last_window_size = Some([rect.width(), rect.height()]);
        }
        if let Some(rect) = window.outer_rect {
            self.last_window_pos = Some([rect.min.x, rect.min.y]);
        }
    }

    /// Reassert the mini-player's requested z-order after a native window
    /// recreation. Some compositors apply the initial level before the
    /// transparent window is ready and silently drop it.
    fn push_winamp_level(&self, ctx: &egui::Context) {
        if let Some(level) =
            winamp_on_top_level(self.settings.winamp_window, self.settings.winamp_on_top)
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(level));
        }
    }

    /// Keeps a scroll gesture on one axis.
    ///
    /// A trackpad reports a little of the other axis during a one-axis
    /// gesture, so a page whose rows scroll sideways drifted diagonally. The
    /// axis is chosen from the first movement of a gesture and held until it
    /// pauses, the way the platforms' own scrolling behaves.
    fn lock_scroll_axis(&mut self, ctx: &egui::Context) {
        let (raw, from_trackpad, ended) = ctx.input(|input| {
            let mut sum = egui::Vec2::ZERO;
            let mut pointish = false;
            let mut ended = false;
            for event in &input.events {
                if let egui::Event::MouseWheel {
                    unit, delta, phase, ..
                } = event
                {
                    sum += *delta;
                    pointish |= *unit == egui::MouseWheelUnit::Point;
                    ended |= matches!(phase, egui::TouchPhase::End | egui::TouchPhase::Cancel);
                }
            }
            (sum, pointish, ended)
        });
        let now = Instant::now();
        if raw != egui::Vec2::ZERO {
            self.scroll_from_trackpad = from_trackpad;
        }
        // Linux compositors hand touchpad deltas through unscaled and they
        // land well short of what other players scroll; wheels arrive as
        // lines and are scaled already. macOS feels right as delivered.
        let trackpad_here = cfg!(target_os = "linux") && self.scroll_from_trackpad;
        if trackpad_here {
            ctx.input_mut(|input| input.smooth_scroll_delta *= TRACKPAD_SCALE);
        }
        // macOS glides after the fingers lift; Linux hands over raw deltas
        // that stop dead. While the fingers move, remember where the gesture
        // has been; the frame it ends, carry its speed of the last tenth of
        // a second on, decaying, the way native scroll views here feel.
        if trackpad_here && raw != egui::Vec2::ZERO {
            self.glide = None;
            self.scroll_accum += raw * TRACKPAD_SCALE;
            self.scroll_history
                .add(ctx.input(|input| input.time), self.scroll_accum);
            self.scroll_last_event = Some(now);
            // Wayland announces the lift; where nothing does, the quiet-gap
            // check below needs a frame to run in.
            ctx.request_repaint_after(Duration::from_millis(60));
        } else if raw != egui::Vec2::ZERO || ctx.input(|input| input.pointer.any_down()) {
            // A wheel takes over, or a press catches the page.
            self.glide = None;
            self.scroll_history.clear();
            self.scroll_last_event = None;
        }
        let quiet = self
            .scroll_last_event
            .is_some_and(|at| now.duration_since(at).as_secs_f32() > 0.15);
        if ended || quiet {
            let mut velocity = self.scroll_history.velocity().unwrap_or(egui::Vec2::ZERO);
            if let Some((axis, _)) = self.scroll_lock {
                match axis {
                    ScrollAxis::Horizontal => velocity.y = 0.0,
                    ScrollAxis::Vertical => velocity.x = 0.0,
                }
            }
            self.glide = (velocity.length() > GLIDE_START).then_some(velocity);
            self.scroll_history.clear();
            self.scroll_accum = egui::Vec2::ZERO;
            self.scroll_last_event = None;
        }
        if let Some(velocity) = self.glide {
            if raw == egui::Vec2::ZERO {
                let dt = ctx.input(|input| input.stable_dt).clamp(0.001, 0.05);
                ctx.input_mut(|input| input.smooth_scroll_delta += velocity * dt);
                let slower = velocity * (-dt / GLIDE_DECAY).exp();
                self.glide = (slower.length() > GLIDE_STOP).then_some(slower);
            }
            ctx.request_repaint();
        }
        let held = self
            .scroll_lock
            .filter(|(_, at)| now.duration_since(*at) < SCROLL_GESTURE_GAP)
            .map(|(axis, _)| axis);
        let moved = raw != egui::Vec2::ZERO;
        let axis = match held {
            Some(axis) => axis,
            None if moved && raw.x.abs() > raw.y.abs() * 1.2 => ScrollAxis::Horizontal,
            None if moved => ScrollAxis::Vertical,
            None => {
                self.scroll_lock = None;
                return;
            }
        };
        if moved {
            self.scroll_lock = Some((axis, now));
        }
        ctx.input_mut(|input| match axis {
            ScrollAxis::Horizontal => input.smooth_scroll_delta.y = 0.0,
            ScrollAxis::Vertical => input.smooth_scroll_delta.x = 0.0,
        });
    }

    /// Persist state when a window closes (to the tray or for good).
    pub fn save_state(&mut self) {
        self.save_settings();
        self.save_session();
    }

    /// Write the restorable session: page, recents, resume point, sorts.
    fn save_session(&mut self) {
        self.session_dirty = false;
        self.last_session_save = Instant::now();
        if let Some(now) = self.now_playing() {
            self.resume_context = self.playing_context_uri();
            self.resume_track = Some(now.uri.clone());
            self.resume_position_ms = now.position_ms;
        }
        if !self.offline {
            SessionState {
                last_page: Some(self.page().encode()),
                recent_contexts: self.recent_contexts.clone(),
                last_context: self.resume_context.clone(),
                last_track: self.resume_track.clone(),
                last_position_ms: self.resume_position_ms,
                shuffle_on: self.shuffle_wanted,
                repeat: self.local_repeat().api_name().into(),
                sorts: self
                    .table_sorts
                    .iter()
                    .map(|(page, sort)| (page.encode(), *sort))
                    .collect(),
                window_size: self.last_window_size.or(self.session_window_size),
                window_pos: self.last_window_pos.or(self.session_window_pos),
                window_maximized: self.window_maximized,
                queue_open: Some(self.show_queue_panel),
                winamp_pos: self.winamp.last_pos.or(self.winamp.restore_pos),
            }
            .save(&self.dirs.session_file());
        }
    }

    /// Final teardown at real quit.
    pub fn shutdown(&mut self) {
        self.save_state();
        self.backend.shutdown();
    }
}

pub fn engine_config(
    dirs: &AppDirs,
    settings: &Settings,
    tap: std::sync::Arc<crate::vis::AudioTap>,
    eq: crate::eq::SharedEq,
) -> EngineConfig {
    EngineConfig {
        tap,
        eq,
        device_name: settings.device_name.trim().to_string(),
        bitrate_kbps: settings.bitrate,
        normalisation: settings.normalisation,
        autoplay: settings.autoplay,
        gapless: settings.gapless,
        backend: settings.platform_backend(),
        buffer_ms: settings.audio_buffer_ms,
        audio_device: settings
            .audio_device
            .clone()
            .filter(|device| !device.trim().is_empty()),
        initial_volume: settings.volume,
        credentials_dir: dirs.credentials_dir(),
        volume_dir: dirs.volume_dir(),
        audio_cache_dir: settings.audio_cache.then(|| dirs.audio_cache_dir()),
        audio_cache_limit: Some(settings.audio_cache_mb.max(64) * 1024 * 1024),
    }
}

/// The equalizer as the settings describe it.
pub fn eq_settings(settings: &Settings) -> crate::eq::EqSettings {
    crate::eq::EqSettings {
        on: settings.eq_on,
        preamp_db: settings.eq_preamp_db,
        bands_db: settings.eq_bands_db,
        balance: settings.balance,
        mono: settings.mono,
    }
    .clamped()
}

pub fn volume_to_percent(volume: u16) -> u8 {
    ((u32::from(volume) * 100 + u32::from(u16::MAX) / 2) / u32::from(u16::MAX)) as u8
}

pub fn percent_to_volume(percent: u8) -> u16 {
    ((u32::from(percent.min(100)) * u32::from(u16::MAX)) / 100) as u16
}

/// Map the mini-player preference to egui's native window-level setting.
pub fn on_top_window_level(on_top: bool) -> egui::WindowLevel {
    if on_top {
        egui::WindowLevel::AlwaysOnTop
    } else {
        egui::WindowLevel::Normal
    }
}

fn winamp_on_top_level(winamp_window: bool, on_top: bool) -> Option<egui::WindowLevel> {
    winamp_window.then(|| on_top_window_level(on_top))
}

fn remote_action_label(action: RemoteAction) -> &'static str {
    match action {
        RemoteAction::Play => "Couldn't start playback",
        RemoteAction::Pause => "Couldn't pause",
        RemoteAction::Next => "Couldn't skip",
        RemoteAction::Previous => "Couldn't go back",
        RemoteAction::Seek => "Couldn't seek",
        RemoteAction::Volume => "Couldn't change the volume",
        RemoteAction::Shuffle => "Couldn't change shuffle",
        RemoteAction::Repeat => "Couldn't change repeat",
    }
}

fn friendly_page_error(error: &crate::api::ApiError) -> String {
    match error.status() {
        Some(403) | Some(404) => {
            "Spotify doesn't make this playlist's songs available to third-party apps.".to_string()
        }
        _ => error.to_string(),
    }
}

/// Whether a Spotify-owned playlist is the personal shelf named by `term`.
/// Artist mixes and radio playlists can contain the same words, so a broad
/// substring match puts unrelated auto-generated lists on Made for you.
fn is_made_for_you(name: &str, term: &str) -> bool {
    let name = name.trim().to_lowercase();
    let term = term.to_lowercase();
    if name == term {
        return true;
    }
    term == "daily mix"
        && name
            .strip_prefix("daily mix ")
            .is_some_and(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()))
}

/// Turn a one-track request into a track context so local autoplay can follow
/// it. A multi-track request stays a plain list and is resumed explicitly
/// when its final track ends.
fn local_load(request: &PlayRequest, shuffle: bool) -> LoadSpec {
    let single_song = request.context_uri.is_none()
        && request.uris.len() == 1
        && request.uris[0].contains(":track:");
    if single_song {
        return LoadSpec {
            context_uri: Some(request.uris[0].clone()),
            position_ms: request.position_ms,
            play: true,
            autoplay: false,
            ..LoadSpec::default()
        };
    }
    LoadSpec {
        context_uri: request.context_uri.clone(),
        uris: request.uris.clone(),
        offset_uri: request.offset_uri.clone(),
        offset_index: request.offset_position,
        position_ms: request.position_ms,
        play: true,
        shuffle: shuffle.then_some(true),
        repeat: None,
        autoplay: false,
    }
}

/// The seed for Spotify's autoplay station when a plain local list reaches
/// its final song. Manual stops, mid-list transitions, and disconnected
/// sessions must not turn into an unexpected new play request.
fn autoplay_seed(
    list: Option<&[String]>,
    autoplay: bool,
    before: &LocalState,
    after: &LocalState,
) -> Option<String> {
    if !autoplay
        || !after.connected
        || after.playback != Playback::Stopped
        || before.playback != Playback::Playing
    {
        return None;
    }
    let track = before.track.as_ref()?;
    if list?.last() != Some(&track.uri) || track.duration_ms == 0 {
        return None;
    }
    let near_end = before.position_now().saturating_add(3_000) >= track.duration_ms;
    near_end.then(|| track.uri.clone())
}

/// The bytes of a plugin's wasm, fetched on a worker thread so the
/// interface never waits on the network. The app keeps no blocking
/// client of its own; an install is rare enough to build one for.
fn fetch_plugin_wasm(url: &str) -> Result<Vec<u8>, String> {
    use crate::plugins::host::MAX_WASM;
    let parsed =
        reqwest::Url::parse(url).map_err(|error| format!("invalid plugin URL: {error}"))?;
    if parsed.scheme() != "https" || parsed.username() != "" || parsed.password().is_some() {
        return Err("plugin downloads must use an HTTPS URL without credentials".to_string());
    }
    // use the canonical catalog host directly. arbitrary redirects stay disabled.
    let mut parsed = parsed;
    if parsed.host_str() == Some("usewoofer.com") && parsed.port().is_none() {
        parsed
            .set_host(Some("www.usewoofer.com"))
            .map_err(|error| error.to_string())?;
    }
    let client = reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(60))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|error| error.to_string())?;
    let response = client
        .get(parsed)
        .send()
        .and_then(|response| response.error_for_status())
        .map_err(|error| error.to_string())?;
    if !response.status().is_success() {
        return Err(format!(
            "expected a direct module URL, got HTTP {}",
            response.status()
        ));
    }
    if response
        .content_length()
        .is_some_and(|length| length > MAX_WASM as u64)
    {
        return Err(format!("plugin download exceeds the {MAX_WASM}-byte limit"));
    }
    read_plugin_bytes(response)
}

fn read_plugin_bytes(reader: impl Read) -> Result<Vec<u8>, String> {
    use crate::plugins::host::MAX_WASM;
    let mut bytes = Vec::new();
    reader
        .take((MAX_WASM + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() > MAX_WASM {
        return Err(format!("plugin download exceeds the {MAX_WASM}-byte limit"));
    }
    Ok(bytes)
}

/// Spotify balks at gigantic track lists, so a play that starts deep in
/// one keeps the five hundred songs from its start onward.
fn cap_uris(uris: Vec<String>, index: u32) -> (Vec<String>, u32) {
    const MAX: usize = 500;
    if uris.len() <= MAX {
        return (uris, index);
    }
    let start = (index as usize).min(uris.len() - 1);
    let end = (start + MAX).min(uris.len());
    (uris[start..end].to_vec(), 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_conversions_round_trip() {
        assert_eq!(volume_to_percent(u16::MAX), 100);
        assert_eq!(volume_to_percent(0), 0);
        assert_eq!(volume_to_percent(percent_to_volume(70)), 70);
        assert_eq!(percent_to_volume(200), u16::MAX);
    }

    #[test]
    fn winamp_window_level_follows_the_on_top_setting() {
        assert_eq!(
            winamp_on_top_level(true, true),
            Some(egui::WindowLevel::AlwaysOnTop)
        );
        assert_eq!(
            winamp_on_top_level(true, false),
            Some(egui::WindowLevel::Normal)
        );
        assert_eq!(winamp_on_top_level(false, true), None);
    }

    /// A song started outside a playlist must turn off the playlist's
    /// sidebar light at once, even while Spotify still reports the old
    /// context from before the click.
    #[test]
    fn a_plain_song_clears_the_sidebar_context() {
        let ctx = egui::Context::default();
        let mut app = headless_app();
        app.assumed_context = Some(AssumedContext {
            uri: "spotify:playlist:sidebar".into(),
            at: Instant::now(),
        });
        app.remote = Some(RemoteSnapshot {
            state: PlaybackState {
                context: Some(crate::api::models::Context {
                    uri: "spotify:playlist:sidebar".into(),
                }),
                is_playing: true,
                ..Default::default()
            },
            received_at: Instant::now(),
        });

        app.apply(
            Action::PlayUris {
                uris: vec!["spotify:track:standalone".into()],
                index: 0,
            },
            &ctx,
        );

        assert_eq!(app.playing_context_uri(), None);
    }

    /// Quitting while maximised must not turn the maximised size into the
    /// window's ordinary one.
    #[test]
    fn a_maximised_window_keeps_the_size_it_goes_back_to() {
        let mut app = headless_app();
        app.last_window_size = Some([1024.0, 768.0]);
        app.last_window_pos = Some([100.0, 150.0]);
        let full = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1920.0, 1032.0));
        let mut input = egui::RawInput::default();
        let window = input.viewports.entry(egui::ViewportId::ROOT).or_default();
        window.maximized = Some(true);
        window.inner_rect = Some(full);
        window.outer_rect = Some(full);

        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(input, |ui| app.note_window(ui.ctx()));
        output.textures_delta.clear();
        assert!(app.window_maximized);
        assert_eq!(app.last_window_size, Some([1024.0, 768.0]));

        let mut output = ctx.run_ui(Default::default(), |ui| app.attach(ui.ctx()));
        output.textures_delta.clear();
        let commands = &output.viewport_output[&egui::ViewportId::ROOT].commands;
        let at = |wanted: egui::ViewportCommand| commands.iter().position(|c| *c == wanted);
        let size = at(egui::ViewportCommand::InnerSize(egui::vec2(1024.0, 768.0)));
        assert!(at(egui::ViewportCommand::Maximized(false)).is_some());
        assert!(at(egui::ViewportCommand::Maximized(false)) < size);
        assert!(size < at(egui::ViewportCommand::Maximized(true)));
    }

    #[test]
    fn a_close_request_without_a_tray_quits_the_process() {
        let ctx = egui::Context::default();
        let mut app = headless_app();

        app.apply(Action::CloseWindow, &ctx);

        assert!(app.quit_requested);
        assert!(!app.hide_intent);
    }

    /// Switching from Winamp back to the main window preserves the main
    /// window's size and position across the closing mini-window frame.
    #[test]
    fn closing_winamp_frame_does_not_overwrite_main_window_geometry() {
        let mut app = headless_app();
        app.last_window_size = Some([1024.0, 768.0]);
        app.last_window_pos = Some([100.0, 150.0]);

        let ctx = egui::Context::default();
        app.actions.push(Action::ToggleWinampWindow);
        app.apply_actions(&ctx);

        assert!(app.settings.winamp_window);
        assert!(app.switch_intent);
        assert_eq!(app.session_window_size, Some([1024.0, 768.0]));
        assert_eq!(app.session_window_pos, Some([100.0, 150.0]));

        app.attach(&ctx);
        assert!(!app.switch_intent);

        app.actions.push(Action::ToggleWinampWindow);
        let mut raw_input = egui::RawInput::default();
        let mini_rect = egui::Rect::from_min_size(egui::pos2(50.0, 50.0), egui::vec2(275.0, 116.0));
        let viewport = raw_input
            .viewports
            .entry(egui::ViewportId::ROOT)
            .or_default();
        viewport.inner_rect = Some(mini_rect);
        viewport.outer_rect = Some(mini_rect);
        let mut output = ctx.run_ui(raw_input, |ui| app.frame_ui(ui));
        output.textures_delta.clear();

        assert!(!app.settings.winamp_window);
        assert!(app.switch_intent);
        assert_eq!(app.last_window_size, Some([1024.0, 768.0]));
        assert_eq!(app.last_window_pos, Some([100.0, 150.0]));
        assert_eq!(app.session_window_size, Some([1024.0, 768.0]));
        assert_eq!(app.session_window_pos, Some([100.0, 150.0]));

        let main_ctx = egui::Context::default();
        let mut output = main_ctx.run_ui(Default::default(), |_ui| {
            app.attach(&main_ctx);
        });
        output.textures_delta.clear();
        let commands = &output
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .expect("the root viewport")
            .commands;
        assert!(commands.contains(&egui::ViewportCommand::InnerSize(egui::vec2(1024.0, 768.0))));
        assert!(
            commands.contains(&egui::ViewportCommand::OuterPosition(egui::pos2(
                100.0, 150.0
            )))
        );
    }

    #[test]
    fn cancelling_a_manual_review_discards_the_bytes_without_installing() {
        let mut app = headless_app();
        let ctx = egui::Context::default();
        let (sender, receiver) = std::sync::mpsc::channel();
        let manifest = crate::plugins::PluginManifest {
            id: "review".into(),
            capabilities: vec!["provider:lyrics".into()],
            ..Default::default()
        };
        sender
            .send(Ok(ManualPlugin {
                manifest,
                bytes: vec![1],
                digest: "a".repeat(64),
            }))
            .unwrap();
        app.pending_plugin_install = Some(PendingPluginInstall::Inspecting { receiver });
        app.poll_plugin_install(&ctx);
        let (id, _, catalog) = app.plugin_offer_details().unwrap();
        assert_eq!(id, "review");
        assert!(!catalog);
        app.apply(Action::CancelPluginInstall, &ctx);
        assert!(app.dialog.is_none() && app.manual_offer.is_none());
        app.confirm_plugin_install();
        assert!(app.pending_plugin_install.is_none());
    }

    #[test]
    #[ignore = "downloads the public catalog modules without installing them"]
    fn catalog_downloads_match_the_offered_manifests() {
        use crate::plugins::{catalog, host};
        for slug in ["translate", "romanize"] {
            let entry = catalog::resolve(slug, catalog::DEFAULT_CATALOG_URL).unwrap();
            let bytes = fetch_plugin_wasm(&entry.wasm).unwrap();
            assert!(catalog::matches_sha256(&bytes, &entry.sha256));
            let manifest = host::validate(&bytes).unwrap();
            catalog::manifest_matches(&entry, &manifest).unwrap();
        }
    }

    fn headless_app() -> App {
        let root = std::env::temp_dir().join(format!("woofer-volume-test-{}", std::process::id()));
        let dirs = AppDirs {
            config: root.join("config"),
            state: root.join("state"),
            cache: root.join("cache"),
        };
        let mut app = App::new(
            &Waker::default(),
            dirs,
            Settings::default(),
            AppOptions {
                media_controls: false,
                tray: false,
            },
        );
        app.local_ready = true;
        app
    }

    fn playlist_page(ids: &[&str], offset: u32, more: bool) -> crate::api::models::Page<Playlist> {
        crate::api::models::Page {
            items: ids
                .iter()
                .map(|id| Playlist {
                    id: (*id).into(),
                    uri: format!("spotify:playlist:{id}"),
                    ..Playlist::default()
                })
                .collect(),
            total: 3,
            limit: 2,
            offset,
            next: more.then(|| "more".to_string()),
        }
    }

    /// following or editing a playlist reads the library again from the top.
    /// a page the earlier load asked for must not land in the new list.
    #[test]
    fn a_playlist_page_from_before_a_reload_is_not_taken() {
        let mut app = headless_app();
        let answer = |app: &mut App, ids: &[&str], offset, more| {
            app.handle_api(ApiResponse::MyPlaylists {
                offset,
                result: Ok(playlist_page(ids, offset, more)),
            });
        };
        app.load_playlists();
        answer(&mut app, &["a", "b"], 0, true);
        app.load_playlists();
        answer(&mut app, &["c"], 2, false);
        assert!(app.library.playlists.is_loading(), "the old page is late");
        answer(&mut app, &["n", "a"], 0, true);
        answer(&mut app, &["b"], 2, false);
        answer(&mut app, &["b"], 2, false);
        let ids: Vec<&str> = app
            .library
            .playlists
            .get()
            .expect("loaded")
            .iter()
            .map(|playlist| playlist.id.as_str())
            .collect();
        assert_eq!(ids, ["n", "a", "b"]);
    }

    /// rows saved under the right snapshot but short of the live count are
    /// not the playlist.
    #[test]
    fn a_cached_playlist_must_match_the_live_song_count() {
        for (total, adopted) in [(1, false), (0, true)] {
            let mut app = headless_app();
            let page = app.playlist_pages.entry("p".into()).or_default();
            page.playlist = Loadable::Loaded(Playlist {
                id: "p".into(),
                snapshot_id: Some("now".into()),
                items_count: Some(crate::api::models::TrackCount { total }),
                ..Playlist::default()
            });
            page.pending_cache = Some(("now".into(), Vec::new()));
            app.try_adopt_playlist_cache("p");
            assert_eq!(app.playlist_pages["p"].cache_complete, adopted);
            assert!(app.playlist_pages["p"].pending_cache.is_none());
        }
    }

    /// with nothing playing elsewhere a song belongs to this computer, even
    /// before its player is up: it waits instead of asking for a device.
    #[test]
    fn a_song_waits_for_this_computer_instead_of_asking_for_a_device() {
        let mut app = headless_app();
        app.local_ready = false;
        let song = || PlayRequest::tracks(vec!["spotify:track:a".into()]);

        app.play_request(song(), false);
        assert!(app.queued_play.is_some());
        assert!(app.play_pending("spotify:track:a"));
        assert!(!app.show_devices);

        app.handle_playback(LocalPlayback::Failed("no".into()));
        assert!(app.queued_play.is_none(), "a failure lets the song go");
        assert!(!app.any_play_pending());

        app.play_request(song(), false);
        app.local.connected = true;
        app.handle_playback(LocalPlayback::Ready {
            device_id: "here".into(),
        });
        assert!(app.queued_play.is_none(), "ready plays what was waiting");
        assert!(app.optimistic_playing.is_some());
    }

    /// picking a device while a song waits sends the song there, and a device
    /// that was picked is never overruled by this computer.
    #[test]
    fn a_chosen_device_takes_the_waiting_song() {
        let mut app = headless_app();
        app.local_ready = false;
        app.play_request(PlayRequest::tracks(vec!["spotify:track:a".into()]), false);
        app.transfer("kitchen".into());
        assert!(app.queued_play.is_none());
        app.local_ready = true;
        assert_eq!(app.target(), Target::Remote(Some("kitchen".into())));
    }

    #[test]
    fn a_free_account_is_told_why_nothing_plays() {
        let mut app = headless_app();
        app.local_ready = false;
        app.user = Some(crate::api::models::User {
            product: Some("free".into()),
            ..Default::default()
        });
        app.play_request(PlayRequest::tracks(vec!["spotify:track:a".into()]), false);
        assert!(app.queued_play.is_none());
        assert!(!app.any_play_pending());
    }

    #[test]
    fn made_for_you_keeps_named_shelves_and_drops_artist_mixes() {
        assert!(is_made_for_you("Discover Weekly", "Discover Weekly"));
        assert!(is_made_for_you("release radar", "Release Radar"));
        assert!(is_made_for_you("Daily Mix 3", "Daily Mix"));
        assert!(is_made_for_you("Daily Mix", "Daily Mix"));
        assert!(!is_made_for_you("Discover Weekly Mix", "Discover Weekly"));
        assert!(!is_made_for_you(
            "This Is Discover Weekly",
            "Discover Weekly"
        ));
        assert!(!is_made_for_you("Daily Mix Radio", "Daily Mix"));
        assert!(!is_made_for_you("Daily Mix 3", "Discover Weekly"));
    }

    #[test]
    fn local_single_tracks_get_a_context_for_autoplay() {
        let one = local_load(&PlayRequest::tracks(vec!["spotify:track:a".into()]), false);
        assert_eq!(one.context_uri.as_deref(), Some("spotify:track:a"));
        assert!(one.uris.is_empty());
        assert!(!one.autoplay);

        let two = local_load(
            &PlayRequest::tracks(vec!["spotify:track:a".into(), "spotify:track:b".into()])
                .starting_at_index(1),
            true,
        );
        assert_eq!(two.context_uri, None);
        assert_eq!(two.uris.len(), 2);
        assert_eq!(two.offset_index, Some(1));
        assert_eq!(two.shuffle, Some(true));

        let episode = local_load(
            &PlayRequest::tracks(vec!["spotify:episode:e".into()]),
            false,
        );
        assert_eq!(episode.context_uri, None);
        assert_eq!(episode.uris.len(), 1);
    }

    #[test]
    fn local_list_autoplay_only_follows_a_near_end_stop() {
        let track = |uri: &str| {
            Some(crate::player::LocalTrack {
                uri: uri.into(),
                duration_ms: 200_000,
                ..Default::default()
            })
        };
        let playing = LocalState {
            playback: Playback::Playing,
            track: track("spotify:track:last"),
            position_ms: 198_500,
            connected: true,
            ..LocalState::default()
        };
        let stopped = LocalState {
            playback: Playback::Stopped,
            track: track("spotify:track:last"),
            connected: true,
            ..LocalState::default()
        };
        let list = vec![
            "spotify:track:first".to_string(),
            "spotify:track:last".to_string(),
        ];

        assert_eq!(
            autoplay_seed(Some(&list), true, &playing, &stopped).as_deref(),
            Some("spotify:track:last")
        );
        assert_eq!(autoplay_seed(Some(&list), false, &playing, &stopped), None);
        assert_eq!(autoplay_seed(None, true, &playing, &stopped), None);

        let mid_song = LocalState {
            position_ms: 60_000,
            ..playing.clone()
        };
        assert_eq!(autoplay_seed(Some(&list), true, &mid_song, &stopped), None);

        let dropped = LocalState {
            connected: false,
            ..stopped
        };
        assert_eq!(autoplay_seed(Some(&list), true, &playing, &dropped), None);
    }

    /// A Free account is told once per sign-in that nothing will play;
    /// a Premium one is not bothered.
    #[test]
    fn a_free_account_is_told_once_that_it_cannot_play() {
        let me = |product: &str| {
            ApiResponse::Me(Ok(crate::api::models::User {
                id: "someone".into(),
                product: Some(product.into()),
                ..Default::default()
            }))
        };
        let mut app = headless_app();
        app.handle_api(me("free"));
        assert!(matches!(app.dialog, Some(Dialog::PremiumNeeded)));
        app.dialog = None;
        app.handle_api(me("free"));
        assert!(app.dialog.is_none(), "the notice is shown once");

        let mut app = headless_app();
        app.handle_api(me("premium"));
        assert!(app.dialog.is_none());
    }

    fn snapshot_at(percent: u8) -> LocalState {
        LocalState {
            volume: percent_to_volume(percent),
            ..LocalState::default()
        }
    }

    /// Taking a song out of a playlist takes every copy, so putting it back
    /// has to remember where each one stood.
    #[test]
    fn a_removed_song_can_be_put_back_where_it_was() {
        let mut app = headless_app();
        crate::demo::populate(&mut app);
        let ctx = egui::Context::default();
        let playlist_id = "pl1".to_string();
        let items = &mut app.playlist_pages.get_mut("pl1").unwrap().items.items;
        let copy = items[1].clone();
        items.insert(4, copy);
        let uri = items[1].playable().unwrap().uri().to_string();

        app.apply(
            Action::RemoveFromPlaylist {
                playlist_id: playlist_id.clone(),
                uris: vec![uri.clone()],
            },
            &ctx,
        );
        app.handle_api(ApiResponse::PlaylistItemsChanged {
            id: playlist_id,
            message: "Removed from playlist".into(),
            result: Ok(None),
        });
        let undo = app.toasts.last().and_then(|toast| toast.undo.clone());
        let Some(Action::RestoreToPlaylist { entries, .. }) = undo else {
            panic!("the toast offers no undo")
        };
        assert_eq!(entries, [(1, uri.clone()), (4, uri)]);
        app.backend.shutdown();
    }

    #[test]
    fn only_an_unlike_offers_to_be_undone() {
        let mut app = headless_app();
        for (saved, undoable) in [(true, false), (false, true)] {
            app.handle_api(ApiResponse::SavedChanged {
                uris: vec!["spotify:track:trk1".into()],
                saved,
                result: Ok(()),
            });
            let undo = app.toasts.last().and_then(|toast| toast.undo.clone());
            assert_eq!(undo.is_some(), undoable);
        }
        app.backend.shutdown();
    }

    /// A sleeve offers to pause what it is playing, whether it stands for
    /// the song or for the list the song comes from.
    #[test]
    fn the_player_knows_the_song_and_the_list_it_holds() {
        let mut app = headless_app();
        assert_eq!(app.holds("spotify:track:t1"), None);

        app.handle_local(LocalState {
            playback: Playback::Playing,
            track: Some(crate::player::LocalTrack {
                uri: "spotify:track:t1".to_owned(),
                ..Default::default()
            }),
            ..LocalState::default()
        });
        app.assumed_context = Some(AssumedContext {
            uri: "spotify:album:a1".to_owned(),
            at: Instant::now(),
        });
        assert_eq!(app.holds("spotify:track:t1"), Some(true));
        assert_eq!(app.holds("spotify:album:a1"), Some(true));
        assert_eq!(app.holds("spotify:album:a2"), None);
    }

    /// Spotify can accept "private" and leave the playlist public. Whoever
    /// asked has to hear about it, once.
    #[test]
    fn a_playlist_that_stays_public_says_so() {
        let mut app = headless_app();
        crate::demo::populate(&mut app);
        app.toasts.clear();
        let list = app.library.playlists.get_mut().expect("the playlists");
        let mut playlist = list.remove(0);
        playlist.owner.display_name = None;
        playlist.public = Some(true);
        let id = playlist.id.clone();
        app.dialog = Some(Dialog::CreatePlaylist {
            name: playlist.name.clone(),
            public: false,
            add_uris: Vec::new(),
        });
        app.handle_api(ApiResponse::PlaylistCreated(Ok(playlist.clone())));
        let owner = app.user.as_ref().expect("the listener").name().to_string();
        let list = app.library.playlists.get().expect("the playlists");
        assert_eq!(list[0].owner_name(), owner);

        let warnings = |app: &App| {
            let errors = app.toasts.iter().filter(|t| t.kind == ToastKind::Error);
            errors.count()
        };
        for _ in 0..2 {
            let generation = app.playlist_pages.entry(id.clone()).or_default().generation;
            app.handle_api(ApiResponse::Playlist {
                id: id.clone(),
                generation,
                result: Ok(playlist.clone()),
            });
            assert_eq!(warnings(&app), 1);
        }
    }

    #[test]
    fn a_volume_set_here_is_saved_immediately() {
        let mut app = headless_app();
        app.set_volume(80, true);
        assert_eq!(volume_to_percent(app.settings.volume), 80);
        assert!(app.settings_dirty);
    }

    #[test]
    fn a_stale_engine_snapshot_does_not_pull_the_volume_back() {
        let mut app = headless_app();
        app.set_volume(80, true);

        // The engine reports `VolumeChanged` asynchronously, so its next
        // snapshot still carries the volume from before the change.
        app.handle_local(snapshot_at(20));
        assert_eq!(volume_to_percent(app.local.volume), 80);
        assert_eq!(volume_to_percent(app.settings.volume), 80);

        // Once it has caught up, its snapshots are trusted again.
        app.handle_local(snapshot_at(80));
        assert_eq!(volume_to_percent(app.local.volume), 80);
    }

    #[test]
    fn a_volume_changed_outside_the_app_is_adopted() {
        let mut app = headless_app();
        app.handle_local(snapshot_at(35));
        assert_eq!(volume_to_percent(app.local.volume), 35);
        assert_eq!(volume_to_percent(app.settings.volume), 35);
    }

    /// What a Raycast script sends becomes the same action a menu pick or a
    /// media key would produce.
    #[test]
    fn a_control_command_becomes_the_action_it_names() {
        // #given
        let mut app = headless_app();
        let queue: std::sync::Arc<std::sync::Mutex<Vec<ControlCommand>>> = Default::default();
        app.control_commands = Some(std::sync::Arc::clone(&queue));

        // #when
        queue.lock().expect("the queue").extend([
            ControlCommand::Next,
            ControlCommand::Previous,
            ControlCommand::SeekBy(-15_000),
            ControlCommand::VolumeBy(10),
            ControlCommand::SetVolume(240),
            ControlCommand::ToggleShuffle,
            ControlCommand::Show,
        ]);
        app.handle_control_commands();

        // #then
        assert!(
            matches!(
                app.actions.as_slice(),
                [
                    Action::Next,
                    Action::Previous,
                    Action::SeekBy(-15_000),
                    Action::VolumeBy(10),
                    // A percentage above the scale is clamped, not wrapped.
                    Action::SetVolume(100),
                    Action::ToggleShuffle,
                    Action::ShowWindow,
                ]
            ),
            "{:?}",
            app.actions
        );
        assert!(queue.lock().expect("the queue").is_empty());
    }

    /// The verbs a Stream Deck key needs and a media key never asked for:
    /// a state said outright rather than toggled, an absolute position, a
    /// URI, and moving the sound to another device.
    #[test]
    fn a_key_can_ask_for_a_state_rather_than_a_toggle() {
        // #given
        let mut app = headless_app();
        let queue: std::sync::Arc<std::sync::Mutex<Vec<ControlCommand>>> = Default::default();
        app.control_commands = Some(std::sync::Arc::clone(&queue));

        // #when
        queue.lock().expect("the queue").extend([
            ControlCommand::SetShuffle(true),
            ControlCommand::SetRepeat(RepeatMode::Track),
            ControlCommand::SeekTo(90_000),
            ControlCommand::PlayUri("spotify:playlist:pl1".to_owned()),
            ControlCommand::Transfer("abc123".to_owned()),
            ControlCommand::RefreshDevices,
            // Nothing is playing in a headless app, so there is no track to
            // save and this one falls away rather than erroring.
            ControlCommand::ToggleSaved,
        ]);
        app.handle_control_commands();

        // #then
        assert!(
            matches!(
                app.actions.as_slice(),
                [
                    Action::SetShuffle(true),
                    Action::SetRepeat(RepeatMode::Track),
                    Action::Seek(90_000),
                    Action::PlayContext {
                        offset_uri: None,
                        offset_index: None,
                        ..
                    },
                    Action::Transfer(_),
                    Action::RefreshDevices,
                ]
            ),
            "{:?}",
            app.actions
        );
        assert!(queue.lock().expect("the queue").is_empty());
    }

    /// The snapshot a client polls keeps its first nine fields where they
    /// were, so a script written against the older shape still reads them,
    /// and says "unknown" rather than guessing at a saved flag nobody has
    /// told it yet.
    #[test]
    fn the_snapshot_appends_what_a_key_needs_without_moving_what_was_there() {
        // #given
        let mut app = headless_app();
        app.handle_local(LocalState {
            playback: Playback::Playing,
            track: Some(crate::player::LocalTrack {
                uri: "spotify:track:t1".to_owned(),
                title: "Go".to_owned(),
                artists: vec!["The Band".to_owned()],
                album: "First".to_owned(),
                art_url: Some("https://i.scdn.co/image/abc".to_owned()),
                duration_ms: 200_000,
                ..Default::default()
            }),
            position_ms: 20_000,
            volume: percent_to_volume(35),
            shuffle: true,
            repeat: RepeatMode::Track,
            ..LocalState::default()
        });

        // #when
        let snapshot = app.control_snapshot();
        let fields: Vec<&str> = snapshot.split('\t').collect();

        // #then
        assert_eq!(
            fields,
            [
                // The nine a media key or a Raycast script already read.
                "playing",
                "Go",
                "The Band",
                "First",
                "20000",
                "200000",
                "35",
                "on",
                "track",
                // The three a Stream Deck key needs, appended.
                "https://i.scdn.co/image/abc",
                // Not signed in, so nobody has said whether this is saved.
                "unknown",
                // Local playback is this computer, which Spotify has not
                // named because it is not a remote device.
                "Woofer",
            ]
        );
        // No devices seen yet is an empty array, not an empty string, so a
        // client never special-cases the answer.
        assert_eq!(
            app.control_devices_snapshot(),
            crate::single_instance::NO_DEVICES
        );
    }

    /// The device slot is written when Spotify answers rather than every
    /// frame, so the thing to check is that an answer still reaches it.
    #[test]
    fn a_device_list_reaches_the_slot_when_spotify_answers() {
        // #given
        let mut app = headless_app();
        let slot = std::sync::Arc::new(std::sync::Mutex::new(
            crate::single_instance::NO_DEVICES.to_owned(),
        ));
        app.control_devices = Some(std::sync::Arc::clone(&slot));
        app.control_devices_stale = false;

        // #when
        app.handle_api(ApiResponse::Devices(Ok(vec![Device {
            id: Some("abc123".to_owned()),
            name: "Kitchen\tspeaker".to_owned(),
            kind: "Speaker".to_owned(),
            is_active: true,
            ..Device::default()
        }])));
        app.sync_media_controls();

        // #then
        let written = slot.lock().expect("the slot").clone();
        assert_eq!(
            written,
            r#"[{"active":true,"id":"abc123","kind":"Speaker","name":"Kitchen\tspeaker"}]"#,
            "a name is carried whole, tab and all, because JSON escapes it \
             where the tab-separated snapshot could not"
        );
        // Written once and not again until the next answer.
        assert!(!app.control_devices_stale);
    }

    /// `play` and `pause` say what state to end in, so the one that would
    /// undo the current state does nothing.
    #[test]
    fn play_and_pause_do_not_toggle_the_wrong_way() {
        let mut app = headless_app();
        let queue: std::sync::Arc<std::sync::Mutex<Vec<ControlCommand>>> = Default::default();
        app.control_commands = Some(std::sync::Arc::clone(&queue));

        // Nothing is playing in a headless app, so `pause` has nothing to do
        // and `play` asks for the toggle.
        queue
            .lock()
            .expect("the queue")
            .extend([ControlCommand::Pause, ControlCommand::Play]);
        app.handle_control_commands();

        assert!(
            matches!(app.actions.as_slice(), [Action::TogglePlay]),
            "{:?}",
            app.actions
        );
    }

    /// changing songs by hand ends Repeat One and keeps repeating the
    /// context, as Spotify does; restarting the song, or Repeat All, keeps
    /// the mode.
    #[test]
    fn changing_songs_by_hand_ends_repeat_one() {
        let ctx = egui::Context::default();
        let playing = |repeat, position_ms| {
            let mut app = headless_app();
            app.local.track = Some(crate::player::LocalTrack {
                uri: "spotify:track:one".into(),
                duration_ms: 200_000,
                ..Default::default()
            });
            app.local.playback = Playback::Paused;
            app.local.position_ms = position_ms;
            app.local.repeat = repeat;
            app
        };
        let changes = [
            Action::Next,
            Action::Previous,
            Action::PlayUris {
                uris: vec!["spotify:track:two".into()],
                index: 0,
            },
            Action::PlayFromRow {
                context: RowContext::Uris(vec!["spotify:track:two".to_string()]),
                uri: "spotify:track:two".into(),
                index: 0,
            },
            Action::PlayContext {
                uri: "spotify:playlist:pl1".into(),
                offset_uri: None,
                offset_index: None,
            },
            Action::ShufflePlay {
                uri: "spotify:playlist:pl1".into(),
                view: None,
            },
        ];
        for action in changes {
            let label = format!("{action:?}");
            let mut app = playing(RepeatMode::Track, 1_000);
            app.apply(action, &ctx);
            assert_eq!(app.local.repeat, RepeatMode::Context, "{label}");
            assert_eq!(app.repeat_wanted, RepeatMode::Context, "{label}");
            app.backend.shutdown();
        }

        let mut app = playing(RepeatMode::Track, 10_000);
        app.apply(Action::Previous, &ctx);
        assert_eq!(
            app.local.repeat,
            RepeatMode::Track,
            "Previous that restarts the song keeps repeating it"
        );
        app.apply(Action::Seek(0), &ctx);
        assert_eq!(app.local.repeat, RepeatMode::Track, "seeking is no change");
        app.backend.shutdown();

        for repeat in [RepeatMode::Off, RepeatMode::Context] {
            let mut app = playing(repeat, 1_000);
            app.apply(Action::Next, &ctx);
            assert_eq!(app.local.repeat, repeat, "only Repeat One ends");
            app.backend.shutdown();
        }
    }

    /// a restored repeat mode drives local playback until the engine has a
    /// song of its own.
    #[test]
    fn repeat_survives_a_restart_until_the_engine_has_a_song() {
        let mut app = headless_app();
        app.repeat_wanted = RepeatMode::from_api(RepeatMode::Track.api_name());
        assert_eq!(
            app.local_repeat(),
            RepeatMode::Track,
            "the first load after a restart repeats the song"
        );
        app.local.track = Some(crate::player::LocalTrack::default());
        app.local.repeat = RepeatMode::Off;
        assert_eq!(
            app.local_repeat(),
            RepeatMode::Off,
            "once playing, the engine's mode is the one saved"
        );
        app.backend.shutdown();
    }

    /// playing music keeps the saved resume point fresh on its own, and a
    /// new track is a new resume point, so a session that ends without a
    /// goodbye resumes close to where it was.
    #[test]
    fn playing_music_saves_the_resume_point_now_and_again() {
        let mut app = headless_app();
        app.local.track = Some(crate::player::LocalTrack {
            uri: "spotify:track:a".into(),
            ..Default::default()
        });
        app.local.playback = Playback::Playing;
        let ctx = egui::Context::default();
        app.on_now_playing_changed();
        assert!(app.session_dirty, "a new track marks the session");
        app.last_session_save = Instant::now() - Duration::from_secs(3);
        app.tick(&ctx);
        let saved = app.last_session_save;
        assert!(!app.session_dirty);

        app.tick(&ctx);
        assert_eq!(app.last_session_save, saved, "no save while it is fresh");

        app.last_session_save = Instant::now() - SESSION_REFRESH - Duration::from_secs(1);
        app.tick(&ctx);
        assert!(
            app.last_session_save.elapsed() < SESSION_REFRESH,
            "saved again"
        );
        app.backend.shutdown();
    }

    /// playback polls keep to the slow pace, except just after a command
    /// or a switch to another device.
    #[test]
    fn playback_polls_are_at_most_every_fifteen_seconds() {
        let mut app = headless_app();
        assert!(app.remote_poll_interval() >= REMOTE_POLL_MIN);
        app.remote_command_at = Some(Instant::now());
        assert_eq!(app.remote_poll_interval(), REMOTE_POLL_ACTIVE);
        app.remote_command_at =
            Some(Instant::now() - REMOTE_COMMAND_WINDOW - Duration::from_secs(1));
        assert!(app.remote_poll_interval() >= REMOTE_POLL_MIN);
        app.remote_command_at = None;
        app.local.connected = true;
        assert_eq!(app.remote_poll_interval(), REMOTE_POLL_PUSHED);
        assert!(REMOTE_FRESH > REMOTE_POLL_PUSHED);
        app.backend.shutdown();
    }

    fn signed_in_app() -> App {
        let mut app = headless_app();
        app.auth = AuthStatus::Connected {
            username: "alice".into(),
        };
        app
    }

    fn playing_on(device: &str, playing: bool) -> PlaybackState {
        PlaybackState {
            device: Some(crate::api::models::Device {
                id: Some(device.into()),
                ..Default::default()
            }),
            is_playing: playing,
            ..Default::default()
        }
    }

    /// a push polls at once, a burst folds into one more poll a second later,
    /// and nothing spins while an answer is out.
    #[test]
    fn a_pushed_change_polls_at_once_and_a_burst_waits_its_turn() {
        let mut app = signed_in_app();
        app.poll_remote(true);
        app.remote_pushed_at = Some(Instant::now());
        assert_eq!(app.remote_poll_due_in(), None, "wait for the answer");
        app.remote_poll_pending = false;
        let wait = app.remote_poll_due_in().unwrap();
        assert!(!wait.is_zero() && wait <= REMOTE_PUSH_SPACING, "{wait:?}");
        app.remote_polled_at = Instant::now() - REMOTE_PUSH_SPACING;
        assert_eq!(app.remote_poll_due_in(), Some(Duration::ZERO));
        app.poll_remote(true);
        assert!(app.remote_pushed_at.is_none(), "the poll covers the push");
        app.backend.shutdown();
    }

    /// the logic alone keeps a hidden window awake, and with nothing playing
    /// it sleeps until the next poll rather than ticking.
    #[test]
    fn the_logic_wakes_for_what_is_due_and_no_sooner() {
        let mut app = signed_in_app();
        app.settings_dirty = false;
        app.session_dirty = false;
        app.local.connected = true;
        app.poll_remote(true);
        app.remote_poll_pending = false;
        assert!(app.next_pass().unwrap() > Duration::from_secs(50));
        assert_eq!(app.headless_wait(), HEADLESS_SLEEP);
        app.local.track = Some(crate::player::LocalTrack::default());
        app.local.playback = Playback::Playing;
        assert_eq!(app.next_pass(), Some(Duration::from_millis(250)));
        app.poll_remote_soon();
        assert_eq!(app.headless_wait(), HEADLESS_TICK);
        app.backend.shutdown();
    }

    /// a switch made on a phone takes the controls along, but a report from
    /// before our own choice never undoes it.
    #[test]
    fn controls_follow_the_device_that_took_over() {
        let mut app = signed_in_app();
        let report = |app: &mut App, device: &str, playing| {
            app.handle_api(ApiResponse::PlaybackState {
                seq: app.remote_poll_seq,
                result: Ok(Some(playing_on(device, playing))),
            });
        };
        app.transfer("speaker".into());
        report(&mut app, "phone", true);
        assert_eq!(app.selected_device.as_deref(), Some("speaker"));
        report(&mut app, "speaker", true);
        report(&mut app, "phone", false);
        assert_eq!(app.selected_device.as_deref(), Some("speaker"));
        report(&mut app, "phone", true);
        assert_eq!(app.target(), Target::Remote(Some("phone".into())));
        app.backend.shutdown();
    }

    #[test]
    fn a_play_for_a_device_that_left_starts_here() {
        for still_listed in [false, true] {
            let mut app = signed_in_app();
            app.local.connected = true;
            app.selected_device = Some("speaker".into());
            let songs = vec!["spotify:track:a".into(), "spotify:track:b".into()];
            app.play_request(PlayRequest::tracks(songs), false);
            app.handle_api(ApiResponse::Remote {
                action: RemoteAction::Play,
                result: Err(crate::api::ApiError::Status {
                    status: 404,
                    message: "Device not found".into(),
                }),
            });
            assert!(app.refused_play.is_some());
            let devices = if still_listed {
                vec!["speaker"]
            } else {
                vec![]
            };
            app.handle_api(ApiResponse::Devices(Ok(devices
                .into_iter()
                .map(|id| crate::api::models::Device {
                    id: Some(id.into()),
                    ..Default::default()
                })
                .collect())));
            assert!(app.refused_play.is_none());
            assert_eq!(app.selected_device.is_some(), still_listed);
            assert_eq!(app.local_list.is_some(), !still_listed, "played here");
            app.backend.shutdown();
        }
    }

    /// until the handed-over song reports, the engine's last one stays hidden.
    #[test]
    fn taking_playback_back_does_not_flash_the_last_local_song() {
        let mut app = signed_in_app();
        app.local_device_id = Some("here".into());
        app.local.track = Some(crate::player::LocalTrack {
            uri: "spotify:track:old".into(),
            ..Default::default()
        });
        app.transfer("here".into());
        let mut state = app.local.clone();
        state.playback = Playback::Loading;
        app.handle_local(state.clone());
        assert!(app.now_playing().is_none());
        state.track_sequence += 1;
        app.handle_local(state);
        assert!(app.now_playing().is_some());
        app.backend.shutdown();
    }

    #[test]
    fn a_busy_lyrics_service_is_asked_again_before_the_failure_shows() {
        let mut app = headless_app();
        app.local.track = Some(crate::player::LocalTrack {
            uri: "spotify:track:a".into(),
            ..Default::default()
        });
        app.local.playback = Playback::Playing;
        app.request_lyrics();
        let mut now = Instant::now();
        for wait in LYRICS_RETRIES {
            app.lyrics = app.lyrics_failed("503".into(), now);
            assert!(matches!(app.lyrics, Loadable::Loading));
            app.retry_lyrics_when_due(now + wait - Duration::from_millis(1));
            assert!(app.lyrics_retry_at.is_some(), "not before its time");
            now += wait;
            app.retry_lyrics_when_due(now);
            assert!(app.lyrics_retry_at.is_none());
            assert!(matches!(app.lyrics, Loadable::Loading));
        }
        app.lyrics = app.lyrics_failed("503".into(), now);
        assert!(matches!(app.lyrics, Loadable::Failed(_)));
        assert!(app.lyrics_retry_at.is_none());
        app.request_lyrics();
        assert_eq!(app.lyrics_retries, 0, "a click starts over");
        app.lyrics = app.lyrics_failed("503".into(), now);
        assert!(app.lyrics_retry_at.is_some());
        app.local.track = Some(crate::player::LocalTrack {
            uri: "spotify:track:b".into(),
            ..Default::default()
        });
        app.request_lyrics();
        assert!(app.lyrics_retry_at.is_none(), "the next song starts clean");
        assert_eq!(app.lyrics_retries, 0);
    }

    #[test]
    fn a_new_track_is_translated_again_without_retoggling() {
        let mut app = headless_app();
        app.settings.lyrics_show_translation = true;
        app.settings.lyrics_romanize = true;
        app.show_lyrics_panel = true;
        app.local.playback = Playback::Playing;

        // One song is playing, its words and their translation are in.
        app.local.track = Some(crate::player::LocalTrack {
            uri: "spotify:track:a".into(),
            ..Default::default()
        });
        app.lyrics_uri = Some("spotify:track:a".into());
        app.lyrics = Loadable::Loaded(Some(crate::lyrics::Lyrics {
            lines: vec![crate::lyrics::Line {
                at_ms: Some(0),
                text: "a".into(),
            }],
            synced: true,
            instrumental: false,
        }));
        app.translation_uri = Some("spotify:track:a".into());
        app.translation_target = Some("en".into());
        app.translation = Loadable::Loaded(Some(crate::translate::Translation::default()));

        // The next song begins and its words arrive. Asking for the panel's
        // translation must reach for the new track, not rest on the old one.
        app.local.track = Some(crate::player::LocalTrack {
            uri: "spotify:track:b".into(),
            ..Default::default()
        });
        app.lyrics_uri = Some("spotify:track:b".into());
        app.lyrics = Loadable::Loaded(Some(crate::lyrics::Lyrics {
            lines: vec![crate::lyrics::Line {
                at_ms: Some(0),
                text: String::new(),
            }],
            synced: true,
            instrumental: false,
        }));
        app.request_translation();
        assert_eq!(app.translation_uri.as_deref(), Some("spotify:track:b"));
        assert!(matches!(app.translation, Loadable::Loading));

        // A failure does not stick either: trying again asks once more.
        app.translation = Loadable::Failed("no answer".into());
        app.retry_translation();
        assert!(matches!(app.translation, Loadable::Loading));
    }

    /// A skin with a bitmap in it, for pretending one was read.
    fn some_skin(name: &str) -> crate::skin::Skin {
        let image = image::RgbImage::from_pixel(275, 116, image::Rgb([9, 9, 9]));
        let mut png = std::io::Cursor::new(Vec::new());
        image.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let archive = crate::skin::zip::write(&[("main.bmp", png.get_ref(), false)]);
        crate::skin::Skin::from_archive(name, &archive).unwrap()
    }

    #[test]
    fn a_skin_read_late_does_not_override_a_newer_choice() {
        let mut app = headless_app();
        app.settings.winamp_window = true;
        app.settings.skin = Some("B.wsz".into());
        app.skin_loaded(crate::winamp::Loaded {
            name: "A.wsz".into(),
            result: Ok(some_skin("A")),
            installed: false,
        });
        assert_eq!(app.winamp.worn.as_deref(), Some("A.wsz"));
        assert_eq!(app.settings.skin.as_deref(), Some("B.wsz"));
    }

    #[test]
    fn a_dropped_skin_becomes_the_choice_and_a_failed_one_is_forgotten() {
        let mut app = headless_app();
        app.settings.winamp_window = true;
        app.skin_loaded(crate::winamp::Loaded {
            name: "Dropped.wsz".into(),
            result: Ok(some_skin("Dropped")),
            installed: true,
        });
        assert_eq!(app.settings.skin.as_deref(), Some("Dropped.wsz"));
        assert_eq!(app.winamp.worn.as_deref(), Some("Dropped.wsz"));
        assert!(
            app.toasts
                .iter()
                .any(|toast| toast.message == "Added the Dropped skin")
        );

        app.settings.skin = Some("Gone.wsz".into());
        app.skin_loaded(crate::winamp::Loaded {
            name: "Gone.wsz".into(),
            result: Err(crate::skin::SkinError::Empty),
            installed: false,
        });
        assert_eq!(app.settings.skin.as_deref(), Some("Dropped.wsz"));
        assert_eq!(app.winamp.worn.as_deref(), Some("Dropped.wsz"));
        assert!(
            app.toasts
                .iter()
                .any(|toast| toast.message.starts_with("Gone: "))
        );
    }

    /// A link a second launch forwarded over the socket becomes the same
    /// action a launch that owned the socket would carry out.
    #[test]
    fn a_forwarded_url_becomes_the_resolve_action() {
        // #given
        let mut app = headless_app();
        let queue: std::sync::Arc<std::sync::Mutex<Vec<ControlCommand>>> = Default::default();
        app.control_commands = Some(std::sync::Arc::clone(&queue));

        // #when
        queue
            .lock()
            .expect("the queue")
            .extend([ControlCommand::OpenUrl(
                "woofer://install?plugin=translate".to_owned(),
            )]);
        app.handle_control_commands();

        // #then
        assert!(
            matches!(
                app.actions.as_slice(),
                [Action::ResolvePluginLink(url)]
                    if url == "woofer://install?plugin=translate"
            ),
            "{:?}",
            app.actions
        );
    }

    /// The catalog answered: the offer on the table carries exactly the
    /// facts the catalog published, and nothing is downloaded until it is
    /// confirmed.
    #[test]
    fn a_resolved_link_puts_the_offer_on_the_table() {
        // #given
        let mut app = headless_app();
        let entry = crate::plugins::catalog::CatalogEntry {
            id: "translate".into(),
            name: "Translate".into(),
            publisher: "kreatzzz".into(),
            version: "1.0.0".into(),
            capabilities: vec!["provider:translate".into()],
            domains: vec!["clients5.google.com".into()],
            wasm: "https://usewoofer.com/plugins/translate.wasm".into(),
            sha256: "a".repeat(64),
        };
        let (sender, receiver) = std::sync::mpsc::channel();
        let _ = sender.send(Ok(entry));
        app.pending_plugin_install = Some(PendingPluginInstall::Resolving { receiver });

        // #when
        app.poll_plugin_install(&egui::Context::default());

        // #then
        assert!(app.pending_plugin_install.is_none());
        let Some(Dialog::ConfirmInstall {
            name,
            publisher,
            version,
            domains,
            wasm_url,
            sha256,
        }) = app.dialog
        else {
            panic!("the offer is not on the table: {:?}", app.dialog);
        };
        assert_eq!(name, "Translate");
        assert_eq!(publisher, "kreatzzz");
        assert_eq!(version, "1.0.0");
        assert_eq!(domains, vec!["clients5.google.com"]);
        assert_eq!(wasm_url, "https://usewoofer.com/plugins/translate.wasm");
        assert_eq!(sha256, "a".repeat(64));
    }

    #[test]
    fn a_second_deep_link_does_not_displace_an_install_in_progress() {
        let mut app = headless_app();
        let (_sender, receiver) = std::sync::mpsc::channel();
        app.pending_plugin_install = Some(PendingPluginInstall::Downloading {
            offer: Dialog::ConfirmInstall {
                name: "Translate".into(),
                publisher: "kreatzzz".into(),
                version: "1.0.0".into(),
                domains: vec!["clients5.google.com".into()],
                wasm_url: "https://usewoofer.com/plugins/translate/plugin.wasm".into(),
                sha256: "a".repeat(64),
            },
            expected: None,
            receiver,
        });

        app.begin_deep_link_install("woofer://install?plugin=romanize".into());

        assert!(matches!(
            app.pending_plugin_install,
            Some(PendingPluginInstall::Downloading { .. })
        ));
        assert!(
            app.toasts
                .iter()
                .any(|toast| toast.message == "A plugin install is already in progress")
        );
    }

    /// The trust contract is enforced, not displayed: bytes that do not
    /// hash to what the catalog published are never written anywhere.
    #[test]
    fn a_download_that_does_not_match_the_catalog_hash_is_refused() {
        // #given
        let mut app = headless_app();
        let (sender, receiver) = std::sync::mpsc::channel();
        let _ = sender.send(Ok(b"not the plugin".to_vec()));
        app.pending_plugin_install = Some(PendingPluginInstall::Downloading {
            offer: Dialog::ConfirmInstall {
                name: "Translate".into(),
                publisher: "kreatzzz".into(),
                version: "1.0.0".into(),
                domains: vec!["clients5.google.com".into()],
                wasm_url: "https://usewoofer.com/plugins/translate.wasm".into(),
                sha256: "a".repeat(64),
            },
            expected: None,
            receiver,
        });

        // #when
        app.poll_plugin_install(&egui::Context::default());

        // #then
        assert!(app.pending_plugin_install.is_none());
        assert!(
            app.dialog.is_none(),
            "the offer comes down with the refusal"
        );
        assert!(
            app.toasts
                .iter()
                .any(|toast| toast.message.contains("does not match the hash"))
        );
    }

    /// A verified download that the manager still refuses is reported,
    /// not swallowed: the digest matches, and the module inside does not.
    #[test]
    fn a_verified_download_the_manager_refuses_is_reported() {
        // #given: bytes whose hash is honored, but that no loader would
        // take, so the refusal is the manager's.
        use sha2::{Digest, Sha256};
        let wasm = b"not a wasm module".as_slice();
        let sha256: String = Sha256::digest(wasm)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let mut app = headless_app();
        let (sender, receiver) = std::sync::mpsc::channel();
        let _ = sender.send(Ok(wasm.to_vec()));
        app.pending_plugin_install = Some(PendingPluginInstall::Downloading {
            offer: Dialog::ConfirmInstall {
                name: "Translate".into(),
                publisher: "kreatzzz".into(),
                version: "1.0.0".into(),
                domains: vec!["clients5.google.com".into()],
                wasm_url: "https://usewoofer.com/plugins/translate/plugin.wasm".into(),
                sha256,
            },
            expected: None,
            receiver,
        });

        // #when
        app.poll_plugin_install(&egui::Context::default());
        for _ in 0..100 {
            if app.pending_plugin_install.is_none() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
            app.poll_plugin_install(&egui::Context::default());
        }

        // #then
        assert!(app.dialog.is_none());
        assert!(
            app.toasts
                .iter()
                .any(|toast| toast.message.starts_with("Couldn't install the plugin")),
            "{:?}",
            app.toasts
        );
    }

    #[test]
    fn a_catalog_offer_rejects_a_module_manifest_mismatch() {
        let Some(wasm) = std::fs::read(
            "plugins/translate/target/wasm32-unknown-unknown/release/woofer_plugin_translate.wasm",
        )
        .ok() else {
            return;
        };
        let declared = crate::plugins::host::validate(&wasm).expect("the built plugin loads");
        let digest = crate::plugins::manager::sha256(&wasm);
        let expected = crate::plugins::catalog::CatalogEntry {
            id: declared.id.clone(),
            name: declared.name.clone(),
            // The catalog's publisher is deliberately different from the
            // module, so the worker must refuse before any pair is written.
            publisher: "someone-else".into(),
            version: declared.version.clone(),
            capabilities: declared.capabilities.clone(),
            domains: declared.domains.clone(),
            wasm: "https://usewoofer.com/plugins/translate/plugin.wasm".into(),
            sha256: digest,
        };
        let mut app = headless_app();
        let (sender, receiver) = std::sync::mpsc::channel();
        let _ = sender.send(Ok(wasm));
        app.pending_plugin_install = Some(PendingPluginInstall::Downloading {
            offer: Dialog::ConfirmInstall {
                name: declared.name,
                publisher: expected.publisher.clone(),
                version: expected.version.clone(),
                domains: expected.domains.clone(),
                wasm_url: expected.wasm.clone(),
                sha256: expected.sha256.clone(),
            },
            expected: Some(Box::new(expected)),
            receiver,
        });
        app.poll_plugin_install(&egui::Context::default());
        for _ in 0..100 {
            if app.pending_plugin_install.is_none() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
            app.poll_plugin_install(&egui::Context::default());
        }
        assert!(app.dialog.is_none());
        assert!(
            app.toasts.iter().any(|toast| toast
                .message
                .contains("manifest disagrees with the catalog publisher")),
            "{:?}",
            app.toasts
        );
    }
}
