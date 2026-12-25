//! User preferences, stored as one readable JSON file.

use std::path::Path;

use serde::{Deserialize, Serialize};

/// Local Library identity only. Never sent to Spotify as a context URI.
pub const LIKED_SONGS_KEY: &str = "spotifast:liked-songs";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LibraryShelf {
    #[default]
    Playlists,
    Albums,
    Artists,
    Podcasts,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LibrarySort {
    Library,
    RecentlyPlayed,
    Name,
    RecentlyAdded,
    Local,
    Spotify,
}

impl LibrarySort {
    pub fn supports(self, shelf: LibraryShelf) -> bool {
        match self {
            Self::RecentlyPlayed | Self::Name | Self::Library => true,
            Self::RecentlyAdded => matches!(shelf, LibraryShelf::Albums | LibraryShelf::Podcasts),
            Self::Local | Self::Spotify => shelf == LibraryShelf::Playlists,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeChoice {
    Dark,
    Light,
    #[default]
    System,
}

/// How the tray icon is drawn on Linux and Windows: in colour, or white or
/// black to match the panel. The macOS menu bar always gets the template
/// image, which it draws black or white to match itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TrayIcon {
    #[default]
    Colour,
    White,
    Black,
}

/// Whether a Home shelf is drawn. Hidden shelves still refresh normally.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HomeShelfSettings {
    pub visible: bool,
}

impl Default for HomeShelfSettings {
    fn default() -> Self {
        Self { visible: true }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HomeSettings {
    pub made_for_you: HomeShelfSettings,
    pub recommendations: HomeShelfSettings,
}

/// What moves behind the player bar's controls.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlayerBarVis {
    #[default]
    Off,
    Spectrum,
    Waveform,
}

impl PlayerBarVis {
    /// The mode a click on the player bar moves to: spectrum, waveform,
    /// then off, as Winamp's visualizer cycles.
    pub fn next(self) -> Self {
        match self {
            Self::Off => Self::Spectrum,
            Self::Spectrum => Self::Waveform,
            Self::Waveform => Self::Off,
        }
    }
}

/// Mini-player visualizer mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VisMode {
    #[default]
    Bars,
    Scope,
    Off,
}

impl VisMode {
    /// Next mode in the display's click cycle.
    pub fn next(self) -> Self {
        match self {
            Self::Bars => Self::Scope,
            Self::Scope => Self::Off,
            Self::Off => Self::Bars,
        }
    }
}

/// The interface language: the operating system's, or one chosen in Settings.
///
/// Stored as `"system"` or a locale tag such as `"es"` or `"pt-BR"`. A file
/// without the field follows the system; a tag this version does not carry
/// also follows the system, rather than making the whole file unreadable.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LanguageChoice {
    #[default]
    System,
    Locale(crate::i18n::Locale),
}

impl LanguageChoice {
    /// The locale the interface is drawn in.
    pub fn resolve(self) -> crate::i18n::Locale {
        match self {
            Self::System => crate::i18n::Locale::from_system(),
            Self::Locale(locale) => locale,
        }
    }
}

impl Serialize for LanguageChoice {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(match self {
            Self::System => "system",
            Self::Locale(locale) => locale.tag(),
        })
    }
}

impl<'de> Deserialize<'de> for LanguageChoice {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = serde_json::Value::deserialize(deserializer)?;
        Ok(value
            .as_str()
            .and_then(crate::i18n::Locale::from_tag)
            .map_or(Self::System, Self::Locale))
    }
}

impl ThemeChoice {
    pub const ALL: [ThemeChoice; 3] = [Self::System, Self::Light, Self::Dark];

    pub fn label(self, locale: crate::i18n::Locale) -> std::borrow::Cow<'static, str> {
        use crate::i18n::{gettext, pgettext};
        match self {
            Self::Dark => pgettext(locale, "theme", "Dark"),
            Self::Light => pgettext(locale, "theme", "Light"),
            Self::System => gettext(locale, "Follow system"),
        }
    }
}

/// How outbound HTTP traffic reaches the network.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProxyMode {
    /// No proxy, ignoring environment and OS proxy settings.
    Off,
    /// Environment variables and, on macOS and Windows, the OS proxy.
    #[default]
    System,
    /// A configured HTTP proxy.
    Http,
    /// A configured SOCKS5 proxy.
    Socks,
}

impl ProxyMode {
    pub const ALL: [ProxyMode; 4] = [Self::Off, Self::System, Self::Http, Self::Socks];

    pub fn label(self, locale: crate::i18n::Locale) -> std::borrow::Cow<'static, str> {
        use crate::i18n::pgettext;
        match self {
            Self::Off => pgettext(locale, "proxy", "Off"),
            Self::System => pgettext(locale, "proxy", "System"),
            Self::Http => "HTTP".into(),
            Self::Socks => "SOCKS5".into(),
        }
    }

    pub fn is_manual(self) -> bool {
        matches!(self, Self::Http | Self::Socks)
    }
}

/// Only confirmed proxy preferences are written with other settings. The
/// password stays in memory and the protected store, never in this snapshot.
#[derive(Clone, PartialEq, Eq)]
pub struct ProxyPreferences {
    mode: ProxyMode,
    host: String,
    port: String,
    username: String,
}

impl ProxyPreferences {
    pub fn apply_to(&self, settings: &mut Settings) {
        settings.proxy_mode = self.mode;
        settings.proxy_host.clone_from(&self.host);
        settings.proxy_port.clone_from(&self.port);
        settings.proxy_username.clone_from(&self.username);
    }
}

/// An equalizer preset saved by name: the preamp and the ten bands, so a
/// headphone correction curve keeps the headroom it needs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UserEqPreset {
    pub name: String,
    #[serde(default)]
    pub preamp_db: f32,
    pub bands_db: [f32; 10],
}

fn proxy_mode_is_system(mode: &ProxyMode) -> bool {
    *mode == ProxyMode::System
}

/// How often the banner suggesting a personal app has appeared. It shows at
/// most once a day, and never again after the listener closed it
/// [`SlowAppBanner::MAX_DISMISSALS`] times.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SlowAppBanner {
    /// When it last appeared, as an RFC 3339 timestamp.
    pub shown_at: Option<String>,
    /// How many times the listener closed it.
    pub dismissals: u8,
}

impl SlowAppBanner {
    pub const MAX_DISMISSALS: u8 = 3;
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Run the optional, separately downloaded Spotify Soloist player.
    pub soloist_enabled: bool,
    /// Soloist's audio quality: `None` leaves Spotify's default, or 2 to 5
    /// for Normal, High, Very high or Lossless.
    pub soloist_quality: Option<u8>,
    /// Let Soloist normalize the volume of each song.
    pub soloist_normalize: bool,
    /// The Spotify Connect name other devices see.
    pub device_name: String,
    /// 96, 160, or 320 kbps.
    pub bitrate: u16,
    pub normalisation: bool,
    pub autoplay: bool,
    pub gapless: bool,
    /// The output local playback uses: the id of a device
    /// `fastframe_audio::output_devices` lists, or `None` for the system
    /// default. Files from 0.13.3 and earlier may hold a device's name instead; see
    /// `crate::sink::Saved`. The `audio_backend` they may also hold is
    /// ignored: fastframe-audio is the only output.
    pub audio_device: Option<String>,
    /// Windows output buffer in milliseconds. Smaller values may click under
    /// load; larger values delay playback controls.
    /// See [`crate::sink::DEFAULT_BUFFER_MS`].
    #[serde(default = "default_buffer_ms")]
    pub audio_buffer_ms: u32,
    pub audio_cache: bool,
    pub audio_cache_mb: u64,
    /// The folder, searched with its subfolders, that a playlist's
    /// `spotify:local:` songs play from; `None` plays none.
    pub local_files_folder: Option<String>,
    pub theme: ThemeChoice,
    /// The interface language; older files without it follow the system.
    pub language: LanguageChoice,
    /// Filename selected from the local themes directory.
    pub custom_theme: Option<String>,
    /// Last accepted appearance, retained if its source file becomes unavailable.
    #[serde(
        default,
        deserialize_with = "fastframe_theme::read_cached_theme",
        skip_serializing_if = "Option::is_none"
    )]
    pub custom_theme_cache: Option<crate::theme::CustomTheme>,
    /// Last detected system palette, so following Omarchy survives a restart.
    #[serde(
        default,
        deserialize_with = "fastframe_theme::read_cached_theme",
        skip_serializing_if = "Option::is_none"
    )]
    pub system_theme_cache: Option<crate::theme::CustomTheme>,
    /// The palettes Follow system shows in light and in dark mode, each with
    /// its last accepted colours; empty slots are Spotifast's own Light and
    /// Dark, as before this setting existed.
    #[serde(skip_serializing_if = "fastframe_theme::Pair::is_default")]
    pub theme_pair: crate::theme::ThemePair,
    pub home: HomeSettings,
    /// Tint the interface with the colour of the playing album's art.
    pub accent_from_art: bool,
    /// A spectrum or waveform of the playing song behind the player bar.
    pub player_bar_vis: PlayerBarVis,
    /// Allow clicks on the player bar background to cycle visualizer modes.
    pub player_bar_vis_click: bool,
    /// How many frames a second the player bar's visualizer and the mini
    /// player's analyser draw; 0 is uncapped. MilkDrop has its own.
    pub visualizer_fps: u32,
    /// Whether the library sidebar is visible.
    pub sidebar_visible: bool,
    /// Use compact single-line rows without cover art in the sidebar.
    pub sidebar_compact: bool,
    /// Show the Library as responsive cover cards instead of rows.
    pub sidebar_grid: bool,
    /// Use compact single-line rows without cover art in track lists.
    pub tracklist_compact: bool,
    /// Linux: middle-click a list to autoscroll it. Off by default, because
    /// Linux desktops usually paste the primary selection on middle click.
    /// Windows always autoscrolls and macOS never does.
    pub middle_click_autoscroll: bool,
    pub show_shortcut_hints: bool,
    /// An optional personal Spotify Web API application id. The shared
    /// application remains active for coverage when this is present.
    pub web_client_id: Option<String>,
    /// Legacy reminder time, retained for older Spotifast versions.
    pub personal_app_nudge_at: Option<String>,
    /// The listener has dismissed or followed the personal-app introduction.
    pub personal_app_intro_seen: bool,
    /// Local playback has been authorized at least once on this machine, so
    /// the app can resume it silently instead of prompting.
    pub playback_authorized: bool,
    /// Closing the window hides to the tray and keeps the music playing.
    pub keep_playing_in_background: bool,
    /// Linux and Windows: the tray icon in colour, white or black (#128).
    pub tray_icon: TrayIcon,
    /// Show the interactive Now Playing widget when hovering over the MacBook notch.
    pub mac_notch_widget: bool,
    /// macOS: keep Spotifast in the Dock and Cmd-Tab. Off makes it a
    /// menu-bar app, whose menu-bar icon is the way back (#837).
    pub mac_show_in_dock: bool,
    /// Ask GitHub once a day whether a newer release exists.
    pub check_for_updates: bool,
    /// A newer release on the same major version downloads in the
    /// background and installs at the next start (fastframe-update's
    /// `policy`). Replaces `download_updates_automatically`, which only
    /// downloaded and was off by default; that key is no longer read, so
    /// every copy starts with this on.
    pub update_automatically: bool,
    /// The newest version that ran on this computer, so a person who went
    /// back to an older one is not updated past it on its own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub newest_run: Option<String>,
    /// Context URIs and the local Liked Songs key, in pin order.
    pub pinned_contexts: Vec<String>,
    /// Older settings keep Liked Songs first until it is moved or unpinned.
    pub liked_songs_pinned: bool,
    /// The sidebar's own playlist order, set by dragging rows. Kept while
    /// another sort is selected; empty means no saved local arrangement.
    pub sidebar_order: Vec<String>,
    /// Explicit order per Library shelf. Missing shelves keep their previous
    /// behaviour; selecting another order never deletes the local arrangement.
    pub library_sort: std::collections::BTreeMap<LibraryShelf, LibrarySort>,
    /// Show only playlists owned by the signed-in account in the playlist shelf.
    pub library_by_you: bool,
    /// Interface zoom, egui's zoom factor; Ctrl+plus/minus changes it.
    pub zoom: f32,
    /// The Winamp window is open.
    pub winamp_window: bool,
    /// Windows and X11: keep a taskbar button while the Winamp window is visible.
    pub winamp_show_taskbar: bool,
    /// Windows and Linux: draw Spotifast's own title bar and window buttons
    /// instead of the desktop frame.
    pub custom_titlebar: bool,
    /// Skin file or folder name. `None` selects the built-in skin.
    pub skin: Option<String>,
    /// Pick a different skin each time the mini player opens; `skin` holds
    /// the one picked.
    pub random_skin: bool,
    /// Screen pixels per skin pixel; `None` picks double size for the
    /// display.
    pub skin_scale: Option<u8>,
    /// The Winamp window stays above other windows.
    pub winamp_on_top: bool,
    /// The mini player's visualiser: bars, scope, or off.
    pub vis: VisMode,
    /// The playlist window is open under the mini player.
    pub playlist_open: bool,
    /// How tall the playlist window is, in skin pixels.
    pub playlist_height: u32,
    /// The equalizer window is open under the mini player.
    pub eq_open: bool,
    /// The equalizer shapes local playback.
    pub eq_on: bool,
    /// The preamp, in decibels, never above zero.
    pub eq_preamp_db: f32,
    /// The ten bands, in decibels, 60 Hz to 16 kHz.
    pub eq_bands_db: [f32; 10],
    /// Equalizer presets saved here, listed after the built-in ones (#702).
    pub eq_user_presets: Vec<UserEqPreset>,
    /// The balance, -1 all left to 1 all right.
    pub balance: f32,
    /// Play both channels the same.
    pub mono: bool,
    /// The playlist window is rolled up to its title bar.
    pub playlist_shaded: bool,
    /// The equalizer window is rolled up to its title bar.
    pub eq_shaded: bool,
    /// The main window is rolled up to its title bar.
    pub winamp_shaded: bool,
    /// The MilkDrop window is open (its own window, not part of the skin).
    pub milkdrop_open: bool,
    /// How long each preset plays before the next, in seconds.
    pub milkdrop_seconds: u32,
    /// How many frames a second the MilkDrop window draws; 0 is uncapped.
    pub milkdrop_fps: u32,
    /// Last reported MilkDrop screen refresh rate. The first value sets the
    /// default frame rate; this field is not directly configurable.
    pub milkdrop_screen_hz: u32,
    /// The picture's inner resolution: 1 full, 2 half, 4 quarter.
    pub milkdrop_scale: u32,
    /// The MilkDrop window fills the screen.
    pub milkdrop_fullscreen: bool,
    /// The MilkDrop panel's height in the mini player, in skin pixels.
    pub milkdrop_panel_height: u32,
    /// MilkDrop rather than the cover's art behind full screen lyrics.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub lyrics_milkdrop: bool,
    /// The MilkDrop window's size in logical points, when not full-screen.
    pub milkdrop_size: [f32; 2],
    /// Which proxy to use. Older files without this field stay on `system`.
    #[serde(default, skip_serializing_if = "proxy_mode_is_system")]
    pub proxy_mode: ProxyMode,
    /// Combined address from older settings files. Split into host and port
    /// on load; not written again.
    #[serde(default, skip_serializing)]
    pub proxy: String,
    /// Host of a manual HTTP or SOCKS5 proxy. Ignored when the mode is Off
    /// or System.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub proxy_host: String,
    /// Port of a manual HTTP or SOCKS5 proxy.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub proxy_port: String,
    /// Optional proxy login for Web requests.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub proxy_username: String,
    /// Optional proxy password, in memory and the platform credential store.
    /// Legacy JSON copies remain until protected migration succeeds.
    #[serde(default, skip_serializing)]
    pub proxy_password: String,
    /// Legacy settings and their password must survive until protected migration
    /// succeeds. This flag is only in memory and is never persisted.
    #[serde(skip)]
    pub proxy_password_legacy: bool,
}

impl std::fmt::Debug for Settings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Serialization already omits the password and old combined URL.
        // Keep the proxy username out of diagnostics as well.
        let mut preferences = serde_json::to_value(self).map_err(|_| std::fmt::Error)?;
        if let Some(fields) = preferences.as_object_mut() {
            fields.remove("proxy_username");
        }
        f.debug_struct("Settings")
            .field("preferences", &preferences)
            .finish()
    }
}

impl Default for Settings {
    /// Supply the initial preferences and defaults for fields absent from older
    /// settings files, including an inactive playlist ownership filter.
    fn default() -> Self {
        Self {
            soloist_enabled: false,
            soloist_quality: None,
            soloist_normalize: true,
            device_name: "Spotifast".to_string(),
            bitrate: 320,
            normalisation: false,
            autoplay: true,
            gapless: true,
            audio_device: None,
            local_files_folder: None,
            audio_buffer_ms: default_buffer_ms(),
            audio_cache: true,
            audio_cache_mb: 1024,
            theme: ThemeChoice::System,
            language: LanguageChoice::System,
            custom_theme: None,
            custom_theme_cache: None,
            system_theme_cache: None,
            theme_pair: crate::theme::ThemePair::default(),
            home: HomeSettings::default(),
            accent_from_art: true,
            player_bar_vis: PlayerBarVis::Off,
            player_bar_vis_click: true,
            visualizer_fps: crate::milkdrop::DEFAULT_FPS,
            sidebar_visible: true,
            sidebar_compact: false,
            sidebar_grid: false,
            tracklist_compact: false,
            middle_click_autoscroll: false,
            show_shortcut_hints: true,
            web_client_id: None,
            personal_app_nudge_at: None,
            personal_app_intro_seen: false,
            playback_authorized: false,
            keep_playing_in_background: true,
            tray_icon: TrayIcon::Colour,
            mac_notch_widget: false,
            mac_show_in_dock: true,
            check_for_updates: true,
            update_automatically: true,
            newest_run: None,
            pinned_contexts: Vec::new(),
            liked_songs_pinned: true,
            sidebar_order: Vec::new(),
            library_sort: std::collections::BTreeMap::new(),
            library_by_you: false,
            zoom: 1.0,
            winamp_window: false,
            winamp_show_taskbar: true,
            custom_titlebar: false,
            // New installs open the mini player in our own wide skin; a file
            // that says null keeps the classic one it chose.
            skin: Some(crate::skin::WIDE.into()),
            random_skin: false,
            skin_scale: None,
            winamp_on_top: false,
            vis: VisMode::default(),
            playlist_open: false,
            playlist_height: 174,
            eq_open: false,
            eq_on: false,
            eq_preamp_db: 0.0,
            eq_bands_db: [0.0; 10],
            eq_user_presets: Vec::new(),
            balance: 0.0,
            mono: false,
            playlist_shaded: false,
            eq_shaded: false,
            winamp_shaded: false,
            milkdrop_open: false,
            milkdrop_seconds: crate::milkdrop::DEFAULT_SECONDS,
            milkdrop_fps: crate::milkdrop::DEFAULT_FPS,
            milkdrop_screen_hz: 0,
            milkdrop_scale: 1,
            milkdrop_fullscreen: false,
            milkdrop_panel_height: 232,
            lyrics_milkdrop: false,
            milkdrop_size: crate::milkdrop::DEFAULT_SIZE,
            proxy_mode: ProxyMode::System,
            proxy: String::new(),
            proxy_host: String::new(),
            proxy_port: String::new(),
            proxy_username: String::new(),
            proxy_password: String::new(),
            proxy_password_legacy: false,
        }
    }
}

fn default_buffer_ms() -> u32 {
    crate::sink::DEFAULT_BUFFER_MS
}

impl Settings {
    /// The local files folder, when one is set.
    pub fn local_files_folder(&self) -> Option<std::path::PathBuf> {
        self.local_files_folder
            .as_deref()
            .filter(|folder| !folder.trim().is_empty())
            .map(std::path::PathBuf::from)
    }

    /// The one palette shown whatever the system's appearance: a chosen
    /// palette file, or Omarchy's while Follow system follows it.
    pub(crate) fn fixed_palette(&self) -> Option<crate::theme::Palette> {
        let theme = if self.custom_theme.is_some() {
            self.custom_theme_cache.as_ref()
        } else if self.theme == ThemeChoice::System {
            self.system_theme_cache.as_ref()
        } else {
            None
        };
        theme.map(|theme| theme.palette)
    }

    /// The palette to show while the system is `dark` or light: the fixed
    /// one, else Follow system's choice for that appearance. `None` leaves
    /// Spotifast's own Light or Dark.
    pub(crate) fn cached_palette(&self, dark: bool) -> Option<crate::theme::Palette> {
        if let Some(palette) = self.fixed_palette() {
            return Some(palette);
        }
        let base = fastframe_theme::Base::from_dark(dark);
        (self.theme == ThemeChoice::System && self.theme_pair.slot(base).is_some())
            .then(|| self.theme_pair.palette(base))
    }

    pub(crate) fn proxy_password_record(
        &self,
    ) -> Result<Option<crate::credentials::ProxyPassword>, String> {
        if self.proxy_password.is_empty() {
            return Ok(None);
        }
        let manual = ManualProxy::parse(
            ManualKind::Http,
            &self.proxy_host,
            &self.proxy_port,
            &self.proxy_username,
            &self.proxy_password,
        )?;
        Ok(manual.password_record())
    }

    pub(crate) fn restore_proxy_password(
        &mut self,
        saved: &crate::credentials::ProxyPassword,
    ) -> bool {
        let Ok(mut manual) = ManualProxy::parse(
            ManualKind::Http,
            &self.proxy_host,
            &self.proxy_port,
            &self.proxy_username,
            "",
        ) else {
            return false;
        };
        if !manual.restore_password(saved) {
            return false;
        }
        self.proxy_password = manual.password;
        true
    }

    pub fn proxy_preferences(&self) -> ProxyPreferences {
        ProxyPreferences {
            mode: self.proxy_mode,
            host: self.proxy_host.clone(),
            port: self.proxy_port.clone(),
            username: self.proxy_username.clone(),
        }
    }

    pub fn library_pins(&self) -> Vec<String> {
        let mut pins = self.pinned_contexts.clone();
        if !self.liked_songs_pinned {
            pins.retain(|key| key != LIKED_SONGS_KEY);
        } else if !pins.iter().any(|key| key == LIKED_SONGS_KEY) {
            pins.insert(0, LIKED_SONGS_KEY.into());
        }
        pins
    }

    pub fn load(path: &Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(text) => {
                // A file edited in Notepad or Windows PowerShell can start with
                // a byte order mark, which JSON does not allow.
                let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
                let mut settings = serde_json::from_str(text).unwrap_or_else(|error| {
                    log::warn!("settings at {} are unreadable: {error}", path.display());
                    Self::default()
                });
                settings.migrate_proxy(text);
                settings.forget_unusable_screen_rate();
                settings.proxy_password_legacy = !settings.proxy_password.is_empty();
                settings
            }
            Err(_) => Self::default(),
        }
    }

    /// The settings as their file holds them.
    pub fn encode(&self) -> Option<String> {
        serde_json::to_string_pretty(self)
            .map_err(|error| log::warn!("unable to encode settings: {error}"))
            .ok()
    }

    /// Encodes settings while keeping migrated remembered-state keys until
    /// `session.json` is durably written.
    pub(crate) fn encode_with_legacy(
        &self,
        legacy: &serde_json::Map<String, serde_json::Value>,
    ) -> Option<String> {
        if legacy.is_empty() {
            return self.encode();
        }
        let mut value = serde_json::to_value(self)
            .map_err(|error| log::warn!("unable to encode settings: {error}"))
            .ok()?;
        if let Some(object) = value.as_object_mut() {
            for (key, entry) in legacy {
                if !object.contains_key(key) {
                    object.insert(key.clone(), entry.clone());
                }
            }
        }
        serde_json::to_string_pretty(&value)
            .map_err(|error| log::warn!("unable to encode settings: {error}"))
            .ok()
    }

    /// Writes the settings and waits for the disk. The app saves through
    /// its [`fastframe_file::Writer`] instead.
    pub fn save(&self, path: &Path) {
        let Some(text) = self.encode() else { return };
        if let Err(error) = fastframe_file::write(path, text) {
            log::warn!("unable to save settings to {}: {error}", path.display());
        }
    }

    /// Forgets the frame rate an earlier version set from Windows's 1 Hz
    /// "hardware default", taken then as MilkDrop's first screen rate, and
    /// that screen rate with it, so MilkDrop's next real report is learned
    /// as the first. A frame rate chosen since, or learned from a real
    /// screen before, stays, and so does the 1 Hz beside it, which no dial
    /// shows and the next real report replaces.
    pub(crate) fn forget_unusable_screen_rate(&mut self) {
        let hz = self.milkdrop_screen_hz;
        if hz == 0 || crate::milkdrop::is_screen_rate(hz) || self.milkdrop_fps != hz {
            return;
        }
        self.milkdrop_fps = crate::milkdrop::DEFAULT_FPS;
        self.milkdrop_screen_hz = 0;
    }

    pub(crate) fn migrate_proxy(&mut self, text: &str) {
        if !text.contains("\"proxy_mode\"") {
            self.proxy_mode = infer_legacy_proxy_mode(&self.proxy);
        }
        if self.proxy_host.is_empty() && !self.proxy.trim().is_empty() {
            let (host, port) = split_legacy_address(&self.proxy);
            self.proxy_host = host;
            if self.proxy_port.is_empty() {
                self.proxy_port = port;
            }
        }
    }

    /// The proxy the HTTP client should use. Off and System always succeed.
    /// HTTP and SOCKS5 need a host and port.
    pub fn proxy_config(&self) -> Result<ProxyConfig, String> {
        match self.proxy_mode {
            ProxyMode::Off => Ok(ProxyConfig::Off),
            ProxyMode::System => Ok(ProxyConfig::System),
            ProxyMode::Http => Ok(ProxyConfig::Http(ManualProxy::parse(
                ManualKind::Http,
                &self.proxy_host,
                &self.proxy_port,
                &self.proxy_username,
                &self.proxy_password,
            )?)),
            ProxyMode::Socks => Ok(ProxyConfig::Socks(ManualProxy::parse(
                ManualKind::Socks,
                &self.proxy_host,
                &self.proxy_port,
                &self.proxy_username,
                &self.proxy_password,
            )?)),
        }
    }
}

fn infer_legacy_proxy_mode(proxy: &str) -> ProxyMode {
    let raw = proxy.trim();
    if raw.is_empty() {
        return ProxyMode::System;
    }
    let scheme = raw.split("://").next().unwrap_or("").to_ascii_lowercase();
    match scheme.as_str() {
        "socks" | "socks5" | "socks5h" => ProxyMode::Socks,
        _ => ProxyMode::Http,
    }
}

fn validate_host(host: &str) -> Result<String, String> {
    let host = host.trim();
    if host.is_empty() {
        return Err("enter a host".into());
    }
    let host = host
        .split_once("://")
        .map_or(host, |(_, rest)| rest)
        .trim_start_matches('[')
        .trim_end_matches(']');
    if host.is_empty() {
        return Err("enter a host".into());
    }
    if host.parse::<std::net::IpAddr>().is_ok() {
        return Ok(host.to_string());
    }
    if is_hostname(host) {
        return Ok(host.to_string());
    }
    Err("the host must be a hostname or IP address".into())
}

fn is_hostname(host: &str) -> bool {
    if host.len() > 253 || host.starts_with('.') || host.ends_with('.') {
        return false;
    }
    host.split('.').all(|label| {
        (1..=63).contains(&label.len())
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    })
}

fn validate_port(port: &str) -> Result<u16, String> {
    let port = port.trim();
    if port.is_empty() {
        return Err("enter a port".into());
    }
    if !port.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err("the port must be a number between 1 and 65535".into());
    }
    match port.parse::<u16>() {
        Ok(port) if port > 0 => Ok(port),
        _ => Err("the port must be a number between 1 and 65535".into()),
    }
}

fn split_legacy_address(raw: &str) -> (String, String) {
    let raw = raw.trim();
    let rest = raw.split_once("://").map_or(raw, |(_, rest)| rest);
    let rest = rest.rsplit_once('@').map_or(rest, |(_, rest)| rest);
    if let Some(inner) = rest.strip_prefix('[')
        && let Some((host, port)) = inner.split_once("]:")
    {
        return (host.to_string(), port.trim().to_string());
    }
    if let Some((host, port)) = rest.rsplit_once(':')
        && !host.contains(':')
    {
        return (host.to_string(), port.trim().to_string());
    }
    (rest.to_string(), String::new())
}

/// The resolved proxy policy used by the HTTP client and local playback.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ProxyConfig {
    /// Invalid saved settings block requests until corrected in the interface.
    Invalid(String),
    Off,
    #[default]
    System,
    Http(ManualProxy),
    Socks(ManualProxy),
}

impl ProxyConfig {
    pub(crate) fn password_record(&self) -> Option<crate::credentials::ProxyPassword> {
        match self {
            Self::Http(manual) | Self::Socks(manual) => manual.password_record(),
            _ => None,
        }
    }

    pub(crate) fn restore_password(&mut self, saved: &crate::credentials::ProxyPassword) -> bool {
        match self {
            Self::Http(manual) | Self::Socks(manual) => manual.restore_password(saved),
            _ => false,
        }
    }

    /// Librespot's CONNECT client only understands unauthenticated,
    /// plaintext HTTP proxies. Never give it a credential-bearing URL: the
    /// upstream client logs that URL at info level and does not send proxy
    /// authentication in either of its HTTP paths.
    pub fn librespot_url(&self) -> Option<reqwest::Url> {
        match self {
            Self::Http(manual) => manual.librespot_url(),
            Self::System => system_http_proxy(),
            Self::Invalid(_) | Self::Off | Self::Socks(_) => None,
        }
    }
}

/// The HTTP proxy System mode would hand librespot, if it can resolve one.
/// SOCKS system proxies are ignored: the engine cannot use them.
fn system_http_proxy() -> Option<reqwest::Url> {
    let matcher = hyper_util::client::proxy::matcher::Matcher::from_system();
    let dest = http::Uri::from_static("https://apresolve.spotify.com");
    let intercept = matcher.intercept(&dest)?;
    librespot_system_proxy(&intercept)
}

fn librespot_system_proxy(
    intercept: &hyper_util::client::proxy::matcher::Intercept,
) -> Option<reqwest::Url> {
    if intercept.basic_auth().is_some() || intercept.raw_auth().is_some() {
        return None;
    }
    http_proxy_from_uri(intercept.uri())
}

fn http_proxy_from_uri(uri: &http::Uri) -> Option<reqwest::Url> {
    match uri.scheme_str() {
        Some("http") => reqwest::Url::parse(&uri.to_string()).ok(),
        _ => None,
    }
}

#[derive(Clone, Copy)]
enum ManualKind {
    Http,
    Socks,
}

/// A configured HTTP or SOCKS5 endpoint.
#[derive(Clone, PartialEq, Eq)]
pub struct ManualProxy {
    endpoint: reqwest::Url,
    username: String,
    password: String,
}

impl std::fmt::Debug for ManualProxy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ManualProxy")
            .field("url", &self.redacted())
            .finish()
    }
}

impl ManualProxy {
    fn password_record(&self) -> Option<crate::credentials::ProxyPassword> {
        if self.password.is_empty() {
            return None;
        }
        Some(crate::credentials::ProxyPassword {
            host: self.endpoint.host_str()?.to_string(),
            port: self.endpoint.port()?,
            username: self.username.clone(),
            password: self.password.clone(),
        })
    }

    fn restore_password(&mut self, saved: &crate::credentials::ProxyPassword) -> bool {
        if self.endpoint.host_str() != Some(saved.host.as_str())
            || self.endpoint.port() != Some(saved.port)
            || self.username != saved.username
        {
            return false;
        }
        self.password.clone_from(&saved.password);
        true
    }

    fn parse(
        kind: ManualKind,
        host: &str,
        port: &str,
        username: &str,
        password: &str,
    ) -> Result<Self, String> {
        let host = validate_host(host)?;
        let port = validate_port(port)?;
        let host = if host.contains(':') {
            format!("[{host}]")
        } else {
            host
        };
        let scheme = match kind {
            ManualKind::Http => "http",
            // Resolve Spotify hostnames at the proxy, so SOCKS mode does not
            // leak DNS queries or fail behind a proxy-only network.
            ManualKind::Socks => "socks5h",
        };
        let endpoint = reqwest::Url::parse(&format!("{scheme}://{host}:{port}"))
            .map_err(|error| format!("not a proxy address: {error}"))?;
        Ok(Self {
            endpoint,
            username: username.to_string(),
            password: password.to_string(),
        })
    }

    /// A reqwest proxy with credentials applied separately so build errors
    /// cannot echo a password.
    pub fn reqwest_proxy(&self) -> Result<reqwest::Proxy, reqwest::Error> {
        let mut proxy = reqwest::Proxy::all(self.endpoint.clone())?;
        if !self.username.is_empty() || !self.password.is_empty() {
            proxy = proxy.basic_auth(&self.username, &self.password);
        }
        Ok(proxy)
    }

    fn librespot_url(&self) -> Option<reqwest::Url> {
        (self.username.is_empty() && self.password.is_empty()).then(|| self.endpoint.clone())
    }

    /// The credential-free endpoint, for logs and the debugger.
    pub fn redacted(&self) -> reqwest::Url {
        self.endpoint.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::{SessionState, Settings};

    #[test]
    fn new_profiles_follow_the_system_and_saved_choices_are_preserved() {
        use super::ThemeChoice;
        assert_eq!(Settings::default().theme, ThemeChoice::System);
        assert_eq!(ThemeChoice::default(), ThemeChoice::System);
        let empty: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(empty.theme, ThemeChoice::System);
        for (json, choice) in [("dark", ThemeChoice::Dark), ("light", ThemeChoice::Light)] {
            let settings: Settings =
                serde_json::from_value(serde_json::json!({"theme": json, "audio_buffer_ms": 37}))
                    .unwrap();
            assert_eq!(settings.theme, choice);
            assert_eq!(settings.audio_buffer_ms, 37);
        }
        let settings: Settings = serde_json::from_value(serde_json::json!({
            "theme": "dark", "system_theme_cache": {"broken": true}, "audio_buffer_ms": 37
        }))
        .unwrap();
        assert!(settings.system_theme_cache.is_none());
        assert_eq!(settings.theme, ThemeChoice::Dark);
        assert_eq!(settings.audio_buffer_ms, 37);
    }

    /// Files from before fastframe-audio was the only output name a
    /// librespot backend. It is read and ignored, the rest of the file still
    /// loads, and the key is not written back, which older builds read as
    /// their own default.
    #[test]
    fn an_old_audio_backend_is_read_and_ignored() {
        for backend in ["pulseaudio", "rodio", "alsa", "no-such-backend"] {
            let settings: Settings = serde_json::from_value(serde_json::json!({
                "audio_backend": backend,
                "audio_device": "PipeWire Sound Server",
                "audio_buffer_ms": 37,
            }))
            .unwrap();
            assert_eq!(settings.audio_buffer_ms, 37);
            assert_eq!(
                settings.audio_device.as_deref(),
                Some("PipeWire Sound Server")
            );
            let saved: serde_json::Value =
                serde_json::from_str(&settings.encode().unwrap()).unwrap();
            assert!(saved.get("audio_backend").is_none());
            assert_eq!(saved["audio_device"], "PipeWire Sound Server");
        }
    }

    #[test]
    fn language_follows_the_system_unless_a_known_locale_was_chosen() {
        use super::LanguageChoice;
        use crate::i18n::Locale;
        assert_eq!(Settings::default().language, LanguageChoice::System);
        let older: Settings =
            serde_json::from_value(serde_json::json!({"audio_buffer_ms": 37})).unwrap();
        assert_eq!(older.language, LanguageChoice::System);
        assert_eq!(older.audio_buffer_ms, 37);
        for (json, choice) in [
            (serde_json::json!("system"), LanguageChoice::System),
            (
                serde_json::json!("es"),
                LanguageChoice::Locale(Locale::Spanish),
            ),
            (
                serde_json::json!("pt-BR"),
                LanguageChoice::Locale(Locale::PortugueseBrazil),
            ),
            (
                serde_json::json!("zh-Hant"),
                LanguageChoice::Locale(Locale::ChineseTraditional),
            ),
            (
                serde_json::json!("de"),
                LanguageChoice::Locale(Locale::German),
            ),
            // A language a later version added, or a hand-edited typo, keeps
            // the rest of the file and follows the system.
            (serde_json::json!("tlh"), LanguageChoice::System),
            (serde_json::json!(7), LanguageChoice::System),
            (serde_json::Value::Null, LanguageChoice::System),
        ] {
            let settings: Settings = serde_json::from_value(
                serde_json::json!({"language": json, "audio_buffer_ms": 37}),
            )
            .unwrap();
            assert_eq!(settings.language, choice, "{json}");
            assert_eq!(settings.audio_buffer_ms, 37);
        }
        for &locale in crate::i18n::LOCALES {
            let settings = Settings {
                language: LanguageChoice::Locale(locale),
                ..Default::default()
            };
            let text = serde_json::to_string(&settings).unwrap();
            assert!(text.contains(&format!("\"language\":\"{}\"", locale.tag())));
            let saved: Settings = serde_json::from_str(&text).unwrap();
            assert_eq!(saved.language, settings.language);
        }
        let text = serde_json::to_string(&Settings::default()).unwrap();
        assert!(text.contains("\"language\":\"system\""));
        assert_eq!(
            LanguageChoice::System.resolve(),
            Locale::English,
            "tests pin English"
        );
    }

    #[test]
    fn queue_width_round_trips_through_saved_session() {
        let session = SessionState {
            queue_width: Some(300.0),
            ..Default::default()
        };
        let text = serde_json::to_string(&session).unwrap();
        let restored: SessionState = serde_json::from_str(&text).unwrap();
        assert_eq!(restored.queue_width, Some(300.0));
    }

    /// Older files keep the Dock icon; hiding it survives a save (#837).
    #[test]
    fn the_dock_icon_stays_unless_hidden_and_round_trips() {
        let empty: Settings = serde_json::from_str("{}").unwrap();
        assert!(empty.mac_show_in_dock);
        let hidden: Settings = serde_json::from_str(r#"{"mac_show_in_dock": false}"#).unwrap();
        assert!(!hidden.mac_show_in_dock);
        let encoded = serde_json::to_string(&hidden).unwrap();
        let decoded: Settings = serde_json::from_str(&encoded).unwrap();
        assert!(!decoded.mac_show_in_dock);
    }

    #[test]
    fn mac_notch_widget_defaults_to_false_when_absent_and_round_trips_true() {
        let empty: Settings = serde_json::from_str("{}").unwrap();
        assert!(!empty.mac_notch_widget);
        let enabled: Settings = serde_json::from_str(r#"{"mac_notch_widget": true}"#).unwrap();
        assert!(enabled.mac_notch_widget);
        let encoded = serde_json::to_string(&enabled).unwrap();
        let decoded: Settings = serde_json::from_str(&encoded).unwrap();
        assert!(decoded.mac_notch_widget);
    }

    #[test]
    fn custom_theme_cache_round_trips_and_a_bad_cache_keeps_other_settings() {
        let mut settings: Settings = serde_json::from_str("{}").unwrap();
        assert!(settings.custom_theme.is_none() && settings.custom_theme_cache.is_none());
        settings.custom_theme = Some("gruvbox.json".into());
        let mut palette = crate::theme::Palette::light();
        palette.shadow = egui::Color32::from_rgba_unmultiplied(37, 128, 249, 117);
        settings.custom_theme_cache = Some(crate::theme::CustomTheme {
            filename: "gruvbox.json".into(),
            palette,
        });
        let encoded = serde_json::to_string(&settings).unwrap();
        assert_eq!(
            serde_json::from_str::<Settings>(&encoded).unwrap(),
            settings
        );
        let mut damaged = serde_json::to_value(&settings).unwrap();
        damaged["custom_theme_cache"] = serde_json::json!({"palette": "broken"});
        damaged["audio_cache_mb"] = 777.into();
        let recovered: Settings = serde_json::from_value(damaged).unwrap();
        assert_eq!(recovered.custom_theme.as_deref(), Some("gruvbox.json"));
        assert_eq!(recovered.audio_cache_mb, 777);
        assert!(recovered.custom_theme_cache.is_none());
    }

    /// Settings from before the light and dark pair keep their look, and
    /// write no pair until one is chosen (#619).
    #[test]
    fn follow_system_pairs_load_old_settings_unchanged_and_round_trip() {
        use super::ThemeChoice;
        use crate::theme::{CustomTheme, Palette};
        use fastframe_theme::Base;
        let mut nord = Palette::dark();
        nord.accent = egui::Color32::from_rgb(0x88, 0xc0, 0xd0);
        let cache = serde_json::to_value(CustomTheme {
            filename: "Nord.json".into(),
            palette: nord,
        })
        .unwrap();
        // One custom palette, with Follow system underneath: still Nord in
        // light and dark mode alike.
        let single: Settings = serde_json::from_value(serde_json::json!({
            "theme": "system", "custom_theme": "Nord.json", "custom_theme_cache": cache,
        }))
        .unwrap();
        assert!(single.theme_pair.is_default());
        assert_eq!(single.cached_palette(false), Some(nord));
        assert_eq!(single.cached_palette(true), Some(nord));
        // Plain Follow system: Spotifast's own Light and Dark.
        let follow: Settings = serde_json::from_str(r#"{"theme":"system"}"#).unwrap();
        assert_eq!(follow.cached_palette(false), None);
        assert_eq!(follow.cached_palette(true), None);
        let encoded = serde_json::to_value(&follow).unwrap();
        assert!(encoded.get("theme_pair").is_none(), "no pair, no field");

        let mut latte = Palette::light();
        latte.window = egui::Color32::from_rgb(0xef, 0xf1, 0xf5);
        let mut paired = follow.clone();
        assert!(paired.theme_pair.set(
            Base::Light,
            Some(&CustomTheme {
                filename: "Catppuccin Latte.json".into(),
                palette: latte,
            })
        ));
        assert_eq!(paired.cached_palette(false), Some(latte));
        assert_eq!(paired.cached_palette(true), None, "dark stays Spotifast's");
        let encoded = serde_json::to_string(&paired).unwrap();
        let decoded: Settings = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, paired);

        // A pair waits behind a fixed choice and comes back with Follow system.
        let mut fixed = paired.clone();
        fixed.theme = ThemeChoice::Dark;
        assert_eq!(fixed.cached_palette(false), None);
        fixed.theme = ThemeChoice::System;
        assert_eq!(fixed.cached_palette(false), Some(latte));

        // A damaged cache keeps the choice and the other settings.
        let mut damaged = serde_json::to_value(&paired).unwrap();
        damaged["theme_pair"]["light"]["palette"] = "broken".into();
        damaged["audio_cache_mb"] = 777.into();
        let recovered: Settings = serde_json::from_value(damaged).unwrap();
        assert_eq!(
            recovered.theme_pair.filename(Base::Light),
            Some("Catppuccin Latte.json")
        );
        assert_eq!(recovered.cached_palette(false), Some(Palette::light()));
        assert_eq!(recovered.audio_cache_mb, 777);
    }

    #[test]
    fn partial_home_preferences_keep_defaults_and_survive_a_settings_round_trip() {
        for (home, made_for_you, recommendations) in [
            ("{}", true, true),
            (r#"{"made_for_you":{"visible":false}}"#, false, true),
            (r#"{"recommendations":{"visible":false}}"#, true, false),
            (
                r#"{"made_for_you":{"visible":false},"recommendations":{"visible":false}}"#,
                false,
                false,
            ),
        ] {
            let settings: Settings =
                serde_json::from_str(&format!(r#"{{"audio_buffer_ms":12345,"home":{home}}}"#))
                    .unwrap();
            assert_eq!(settings.home.made_for_you.visible, made_for_you);
            assert_eq!(settings.home.recommendations.visible, recommendations);
            assert_eq!(settings.audio_buffer_ms, 12345);
            let restored: Settings =
                serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
            assert_eq!(restored, settings);
        }
        let old: Settings = serde_json::from_str(r#"{"audio_buffer_ms":12345}"#).unwrap();
        assert!(old.home.made_for_you.visible);
        assert!(old.home.recommendations.visible);
        assert_eq!(old.audio_buffer_ms, 12345);
    }

    /// Notepad and Windows PowerShell can save UTF-8 with a byte order mark.
    /// A file edited that way, as the Home shelves guide asks, is still read
    /// rather than dropped as unreadable and replaced with the defaults.
    #[test]
    fn a_settings_file_saved_with_a_byte_order_mark_keeps_its_preferences() {
        let dir = std::env::temp_dir().join(format!("spotifast-bom-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("settings.json");
        std::fs::write(
            &path,
            "\u{feff}{\"audio_buffer_ms\":12345,\"home\":{\"made_for_you\":{\"visible\":false}}}",
        )
        .unwrap();
        let settings = Settings::load(&path);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(settings.audio_buffer_ms, 12345);
        assert!(!settings.home.made_for_you.visible);
    }

    /// Earlier versions kept Windows's 1 Hz "hardware default" as MilkDrop's
    /// screen rate and, the first time, as its frame rate. Loading forgets
    /// both, and leaves a frame rate chosen since, and a real rate, alone.
    #[test]
    fn a_saved_hardware_default_screen_rate_is_forgotten() {
        let dir =
            std::env::temp_dir().join(format!("spotifast-screen-default-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("settings.json");
        let load = |text: &str| {
            std::fs::write(&path, text).unwrap();
            let settings = Settings::load(&path);
            (settings.milkdrop_screen_hz, settings.milkdrop_fps)
        };
        let learned = load(r#"{"milkdrop_screen_hz":1,"milkdrop_fps":1}"#);
        let chosen = load(r#"{"milkdrop_screen_hz":1,"milkdrop_fps":30}"#);
        let sixty = load(r#"{"milkdrop_screen_hz":1,"milkdrop_fps":60}"#);
        let real = load(r#"{"milkdrop_screen_hz":144,"milkdrop_fps":144}"#);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(learned, (0, crate::milkdrop::DEFAULT_FPS));
        assert_eq!(chosen, (1, 30), "their rate stands");
        assert_eq!(
            sixty,
            (1, 60),
            "a chosen 60 is not taken for the default, which a real report would replace"
        );
        assert_eq!(real, (144, 144), "a real rate stays");
    }

    #[test]
    fn older_settings_keep_the_sidebar_visible() {
        let settings: Settings = serde_json::from_str("{}").unwrap();
        assert!(settings.sidebar_visible);
    }

    #[test]
    fn older_library_settings_keep_liked_songs_ahead_of_existing_pins() {
        let settings: Settings = serde_json::from_str(
            r#"{"pinned_contexts":["spotify:playlist:one"],"sidebar_order":["spotify:playlist:two"]}"#,
        ).unwrap();
        assert!(settings.liked_songs_pinned);
        assert_eq!(
            settings.library_pins(),
            [super::LIKED_SONGS_KEY, "spotify:playlist:one"]
        );
        assert_eq!(settings.sidebar_order, ["spotify:playlist:two"]);
    }

    /// Saved equalizer presets read back as written; files from before them
    /// have none, and a preset without a preamp keeps it at zero (#702).
    #[test]
    fn saved_equalizer_presets_round_trip_and_default_to_none() {
        let settings: Settings = serde_json::from_str(r#"{"zoom": 1.2}"#).unwrap();
        assert!(settings.eq_user_presets.is_empty());
        let settings: Settings = serde_json::from_str(
            r#"{"eq_user_presets":[{"name":"AirPods","preamp_db":-3.0,"bands_db":[1.2,0,-1.9,-2,0,1.6,1.6,2.6,0,-4.4]},{"name":"Old","bands_db":[0,0,0,0,0,0,0,0,0,1]}]}"#,
        )
        .unwrap();
        assert_eq!(settings.eq_user_presets[0].preamp_db, -3.0);
        assert_eq!(settings.eq_user_presets[1].preamp_db, 0.0);
        let again: Settings =
            serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
        assert_eq!(again.eq_user_presets, settings.eq_user_presets);
    }

    #[test]
    fn older_settings_keep_the_winamp_window_closed_and_get_our_wide_skin() {
        let settings: Settings = serde_json::from_str(r#"{"zoom": 1.2}"#).unwrap();
        assert!(!settings.winamp_window);
        assert!(settings.winamp_show_taskbar);
        assert_eq!(settings.skin.as_deref(), Some(crate::skin::WIDE));
        let chose_classic: Settings = serde_json::from_str(r#"{"skin": null}"#).unwrap();
        assert_eq!(
            chose_classic.skin, None,
            "a saved choice of the classic skin stays"
        );
        assert_eq!(settings.skin_scale, None);
        assert!(!settings.winamp_on_top);
        assert_eq!(settings.vis, super::VisMode::Bars);
        assert!(!settings.playlist_open);
        assert_eq!(settings.playlist_height, 174);
        assert!(!settings.eq_on);
        assert_eq!(settings.eq_bands_db, [0.0; 10]);
        assert_eq!(settings.balance, 0.0);
        assert!(!settings.mono);
        assert!(!settings.playlist_shaded);
        assert!(!settings.eq_shaded);
        assert!(!settings.winamp_shaded);
    }

    #[test]
    fn the_visualiser_cycles_bars_scope_off() {
        use super::VisMode;
        assert_eq!(VisMode::Bars.next(), VisMode::Scope);
        assert_eq!(VisMode::Scope.next(), VisMode::Off);
        assert_eq!(VisMode::Off.next(), VisMode::Bars);
        let settings: Settings = serde_json::from_str(r#"{"vis": "scope"}"#).unwrap();
        assert_eq!(settings.vis, VisMode::Scope);
    }

    #[test]
    fn a_chosen_skin_round_trips() {
        let settings = Settings {
            winamp_window: true,
            skin: Some("Zaxon.wsz".into()),
            skin_scale: Some(3),
            ..Settings::default()
        };
        let json = serde_json::to_string(&settings).unwrap();
        let restored: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(restored, settings);
    }

    #[test]
    fn hidden_sidebar_round_trips() {
        let settings = Settings {
            sidebar_visible: false,
            ..Settings::default()
        };
        let json = serde_json::to_string(&settings).unwrap();
        let restored: Settings = serde_json::from_str(&json).unwrap();
        assert!(!restored.sidebar_visible);
    }

    #[test]
    fn older_settings_default_to_standard_sidebar() {
        let settings: Settings = serde_json::from_str("{}").unwrap();
        assert!(!settings.sidebar_compact);
    }

    #[test]
    fn compact_sidebar_round_trips() {
        let settings = Settings {
            sidebar_compact: true,
            ..Settings::default()
        };
        let json = serde_json::to_string(&settings).unwrap();
        let restored: Settings = serde_json::from_str(&json).unwrap();
        assert!(restored.sidebar_compact);
    }

    #[test]
    fn library_grid_round_trips_and_older_settings_keep_the_list() {
        let old: Settings = serde_json::from_str("{}").unwrap();
        assert!(!old.sidebar_grid);

        let settings = Settings {
            sidebar_grid: true,
            ..Settings::default()
        };
        let json = serde_json::to_string(&settings).unwrap();
        let restored: Settings = serde_json::from_str(&json).unwrap();
        assert!(restored.sidebar_grid);
    }

    #[test]
    fn older_settings_default_to_standard_tracklist() {
        let settings: Settings = serde_json::from_str("{}").unwrap();
        assert!(!settings.tracklist_compact);
    }

    #[test]
    fn compact_tracklist_round_trips() {
        let settings = Settings {
            tracklist_compact: true,
            ..Settings::default()
        };
        let json = serde_json::to_string(&settings).unwrap();
        let restored: Settings = serde_json::from_str(&json).unwrap();
        assert!(restored.tracklist_compact);
    }

    /// The main window's visualizers draw 60 frames a second until the user
    /// picks another rate, and the rate they pick, uncapped included, is
    /// the rate they get back, without touching MilkDrop's.
    #[test]
    fn the_visualizer_frame_rate_defaults_to_60_and_round_trips() {
        let settings: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(settings.visualizer_fps, 60);
        assert_eq!(Settings::default().visualizer_fps, 60);
        for rate in [30, 144, 0] {
            let chosen = Settings {
                visualizer_fps: rate,
                ..Settings::default()
            };
            let json = serde_json::to_string(&chosen).unwrap();
            let restored: Settings = serde_json::from_str(&json).unwrap();
            assert_eq!(restored.visualizer_fps, rate);
            assert_eq!(restored.milkdrop_fps, Settings::default().milkdrop_fps);
        }
        let milkdrop_only: Settings =
            serde_json::from_value(serde_json::json!({"milkdrop_fps": 30})).unwrap();
        assert_eq!(
            milkdrop_only.visualizer_fps, 60,
            "MilkDrop's rate is its own"
        );
    }

    /// Older files keep today's colour icon, and the choice round-trips as
    /// a lowercase word (#128).
    #[test]
    fn the_tray_icon_stays_in_colour_unless_chosen_and_round_trips() {
        use super::TrayIcon;
        let settings: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(settings.tray_icon, TrayIcon::Colour);
        for (choice, word) in [
            (TrayIcon::Colour, "colour"),
            (TrayIcon::White, "white"),
            (TrayIcon::Black, "black"),
        ] {
            let json = serde_json::to_value(Settings {
                tray_icon: choice,
                ..Settings::default()
            })
            .unwrap();
            assert_eq!(json["tray_icon"], word);
            let restored: Settings = serde_json::from_value(json).unwrap();
            assert_eq!(restored.tray_icon, choice);
        }
    }

    #[test]
    fn the_player_bar_visualizer_is_opt_in_and_round_trips() {
        use super::PlayerBarVis;
        let settings: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(settings.player_bar_vis, PlayerBarVis::Off);
        assert!(settings.player_bar_vis_click);
        let disabled = Settings {
            player_bar_vis_click: false,
            ..Settings::default()
        };
        let json = serde_json::to_string(&disabled).unwrap();
        let restored: Settings = serde_json::from_str(&json).unwrap();
        assert!(!restored.player_bar_vis_click);
        for mode in [PlayerBarVis::Spectrum, PlayerBarVis::Waveform] {
            let settings = Settings {
                player_bar_vis: mode,
                ..Settings::default()
            };
            let json = serde_json::to_string(&settings).unwrap();
            let restored: Settings = serde_json::from_str(&json).unwrap();
            assert_eq!(restored.player_bar_vis, mode);
        }
        let spectrum: Settings = serde_json::from_str(r#"{"player_bar_vis":"spectrum"}"#).unwrap();
        assert_eq!(spectrum.player_bar_vis, PlayerBarVis::Spectrum);
        assert_eq!(PlayerBarVis::Off.next(), PlayerBarVis::Spectrum);
        assert_eq!(PlayerBarVis::Spectrum.next(), PlayerBarVis::Waveform);
        assert_eq!(PlayerBarVis::Waveform.next(), PlayerBarVis::Off);
    }

    #[test]
    fn older_settings_keep_the_chosen_skin() {
        let settings: Settings = serde_json::from_str(r#"{"skin":"A.wsz"}"#).unwrap();
        assert!(!settings.random_skin);
        assert_eq!(settings.skin.as_deref(), Some("A.wsz"));
    }

    #[test]
    fn middle_click_autoscroll_is_opt_in_and_round_trips() {
        let settings: Settings = serde_json::from_str("{}").unwrap();
        assert!(!settings.middle_click_autoscroll);
        let settings = Settings {
            middle_click_autoscroll: true,
            ..Settings::default()
        };
        let json = serde_json::to_string(&settings).unwrap();
        let restored: Settings = serde_json::from_str(&json).unwrap();
        assert!(restored.middle_click_autoscroll);
    }

    #[test]
    fn older_settings_use_the_system_proxy() {
        let settings: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(settings.proxy_mode, super::ProxyMode::System);
        assert!(settings.proxy_host.is_empty());
        assert!(settings.proxy_port.is_empty());
        assert!(settings.proxy_username.is_empty());
        assert!(settings.proxy_password.is_empty());
        assert_eq!(settings.proxy_config().unwrap(), super::ProxyConfig::System);
    }

    #[test]
    fn a_proxy_round_trips_through_settings() {
        let settings = Settings {
            proxy_mode: super::ProxyMode::Socks,
            proxy_host: "127.0.0.1".into(),
            proxy_port: "1080".into(),
            proxy_username: "alice".into(),
            proxy_password: "secret".into(),
            ..Settings::default()
        };
        let json = serde_json::to_string(&settings).unwrap();
        let restored: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.proxy_mode, settings.proxy_mode);
        assert_eq!(restored.proxy_host, settings.proxy_host);
        assert_eq!(restored.proxy_port, settings.proxy_port);
        assert_eq!(restored.proxy_username, settings.proxy_username);
        assert!(restored.proxy_password.is_empty());
        assert!(json.contains("socks"));
        assert!(json.contains("127.0.0.1"));
        assert!(json.contains("1080"));
        assert!(json.contains("alice"));
        assert!(!json.contains("secret"));
        assert!(!json.contains("proxy_password"));
        assert!(!json.contains("\"proxy\":"));
    }

    #[test]
    fn settings_debug_keeps_proxy_credentials_private() {
        let settings = Settings {
            proxy_username: "private-proxy-user".into(),
            proxy_password: "private-proxy-password".into(),
            ..Default::default()
        };
        let debug = format!("{settings:?}");
        assert!(!debug.contains("private-proxy-user"));
        assert!(!debug.contains("private-proxy-password"));
    }

    #[test]
    fn a_saved_proxy_password_is_bound_to_its_endpoint_and_username() {
        let original = Settings {
            proxy_mode: super::ProxyMode::Http,
            proxy_host: "127.0.0.1".into(),
            proxy_port: "8080".into(),
            proxy_username: "dummy-user".into(),
            proxy_password: " dummy-private-password\n".into(),
            ..Default::default()
        };
        let password = original.proxy_password_record().unwrap().unwrap();
        let mut restored = original.clone();
        restored.proxy_password.clear();
        assert!(restored.restore_proxy_password(&password));
        assert_eq!(restored.proxy_password, original.proxy_password);
        for (host, port, username) in [
            ("other.invalid", "8080", "dummy-user"),
            ("127.0.0.1", "8081", "dummy-user"),
            ("127.0.0.1", "8080", "other-user"),
        ] {
            let mut changed = Settings {
                proxy_host: host.into(),
                proxy_port: port.into(),
                proxy_username: username.into(),
                ..restored.clone()
            };
            changed.proxy_password.clear();
            assert!(!changed.restore_proxy_password(&password));
            assert!(changed.proxy_password.is_empty());
        }
        assert!(
            !serde_json::to_string(&restored)
                .unwrap()
                .contains("dummy-private-password")
        );
    }

    #[test]
    fn an_empty_proxy_is_omitted_from_the_file() {
        let json = serde_json::to_string(&Settings::default()).unwrap();
        assert!(!json.contains("proxy"));
    }

    #[test]
    fn off_is_written_and_round_trips() {
        let settings = Settings {
            proxy_mode: super::ProxyMode::Off,
            ..Settings::default()
        };
        let json = serde_json::to_string(&settings).unwrap();
        assert!(json.contains("\"off\""));
        let restored: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.proxy_mode, super::ProxyMode::Off);
        assert_eq!(restored.proxy_config().unwrap(), super::ProxyConfig::Off);
    }

    #[test]
    fn a_legacy_socks_url_becomes_socks_mode() {
        let dir = std::env::temp_dir().join(format!("spotifast-proxy-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("settings.json");
        std::fs::write(
            &path,
            r#"{"proxy":"socks5://127.0.0.1:1080","proxy_username":"alice"}"#,
        )
        .unwrap();
        let settings = Settings::load(&path);
        assert_eq!(settings.proxy_mode, super::ProxyMode::Socks);
        assert_eq!(settings.proxy_host, "127.0.0.1");
        assert_eq!(settings.proxy_port, "1080");
        let super::ProxyConfig::Socks(manual) = settings.proxy_config().unwrap() else {
            panic!("expected a SOCKS proxy");
        };
        assert_eq!(manual.redacted().scheme(), "socks5h");
        assert_eq!(manual.redacted().host_str(), Some("127.0.0.1"));
        assert_eq!(manual.redacted().port(), Some(1080));
        assert!(manual.redacted().username().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn http_and_socks_parse_a_host_and_port() {
        let http = super::ManualProxy::parse(super::ManualKind::Http, "127.0.0.1", "7890", "", "")
            .unwrap();
        assert_eq!(http.redacted().as_str(), "http://127.0.0.1:7890/");
        assert!(
            super::ProxyConfig::Http(http.clone())
                .librespot_url()
                .is_some()
        );

        let socks =
            super::ManualProxy::parse(super::ManualKind::Socks, "127.0.0.1", "1080", "", "")
                .unwrap();
        assert_eq!(socks.redacted().scheme(), "socks5h");
        assert_eq!(socks.redacted().port(), Some(1080));
        assert_eq!(super::ProxyConfig::Socks(socks).librespot_url(), None);
    }

    #[test]
    fn engine_only_accepts_plain_http_proxy_urls() {
        assert_eq!(super::ProxyConfig::Off.librespot_url(), None);
        let http_uri: http::Uri = "http://127.0.0.1:8080".parse().unwrap();
        let https_uri: http::Uri = "https://127.0.0.1:8080".parse().unwrap();
        let socks_uri: http::Uri = "socks5://127.0.0.1:1080".parse().unwrap();
        assert!(super::http_proxy_from_uri(&http_uri).is_some());
        assert!(super::http_proxy_from_uri(&https_uri).is_none());
        assert!(super::http_proxy_from_uri(&socks_uri).is_none());
    }

    #[test]
    fn proxy_credentials_stay_opaque_and_out_of_urls() {
        let proxy = super::ManualProxy::parse(
            super::ManualKind::Http,
            "127.0.0.1",
            "7890",
            "alice/name",
            " secret/with spaces ",
        )
        .unwrap();
        let redacted = proxy.redacted();
        assert!(redacted.username().is_empty());
        assert_eq!(redacted.password(), None);
        assert_eq!(proxy.username, "alice/name");
        assert_eq!(proxy.password, " secret/with spaces ");
        assert_eq!(
            super::ProxyConfig::Http(proxy.clone()).librespot_url(),
            None
        );
        let debug = format!("{proxy:?}");
        assert!(!debug.contains("alice"));
        assert!(!debug.contains("secret"));
    }

    #[test]
    fn system_proxy_authentication_and_tls_endpoints_stay_out_of_librespot() {
        let authenticated = hyper_util::client::proxy::matcher::Matcher::builder()
            .all("http://alice:secret@127.0.0.1:8080")
            .build();
        let destination = http::Uri::from_static("https://apresolve.spotify.com");
        let intercept = authenticated.intercept(&destination).unwrap();
        assert!(super::librespot_system_proxy(&intercept).is_none());

        let tls = hyper_util::client::proxy::matcher::Matcher::builder()
            .all("https://127.0.0.1:8080")
            .build();
        let intercept = tls.intercept(&destination).unwrap();
        assert!(super::librespot_system_proxy(&intercept).is_none());
    }

    #[test]
    fn proxy_parse_rejects_a_missing_host_or_port() {
        assert!(
            super::ManualProxy::parse(super::ManualKind::Http, "", "8080", "", "")
                .unwrap_err()
                .contains("host")
        );
        assert!(
            super::ManualProxy::parse(super::ManualKind::Http, "127.0.0.1", "", "", "")
                .unwrap_err()
                .contains("port")
        );
        assert!(
            super::ManualProxy::parse(super::ManualKind::Http, "127.0.0.1", "abc", "", "")
                .unwrap_err()
                .contains("number")
        );
        assert!(
            super::ManualProxy::parse(super::ManualKind::Http, "not a host", "1080", "", "")
                .unwrap_err()
                .contains("hostname")
        );
        assert!(
            super::ManualProxy::parse(super::ManualKind::Http, "127.0.0.1", "0", "", "")
                .unwrap_err()
                .contains("65535")
        );
        assert!(
            super::ManualProxy::parse(super::ManualKind::Http, "127.0.0.1", "65536", "", "")
                .unwrap_err()
                .contains("65535")
        );
        super::ManualProxy::parse(super::ManualKind::Http, "localhost", "8080", "", "").unwrap();
        super::ManualProxy::parse(super::ManualKind::Http, "::1", "8080", "", "").unwrap();
    }

    #[test]
    fn personal_app_nudge_time_is_backward_compatible_and_round_trips() {
        let older: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(older.personal_app_nudge_at, None);
        assert!(!older.personal_app_intro_seen);

        let settings = Settings {
            personal_app_nudge_at: Some("2026-09-03T15:00:00Z".into()),
            personal_app_intro_seen: true,
            ..Settings::default()
        };
        let json = serde_json::to_string(&settings).unwrap();
        let restored: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(
            restored.personal_app_nudge_at,
            settings.personal_app_nudge_at
        );
        assert!(restored.personal_app_intro_seen);
    }

    #[test]
    fn slow_app_banner_state_is_backward_compatible_and_round_trips() {
        let older: SessionState =
            serde_json::from_str(r#"{"personal_app_intro_seen":true}"#).unwrap();
        assert_eq!(older.slow_app_banner, None);
        assert_eq!(older.slow_app_banner.unwrap_or_default().dismissals, 0);
        let partial: SessionState =
            serde_json::from_str(r#"{"slow_app_banner":{"dismissals":2}}"#).unwrap();
        assert_eq!(
            partial.slow_app_banner,
            Some(super::SlowAppBanner {
                shown_at: None,
                dismissals: 2,
            })
        );

        let session = SessionState {
            slow_app_banner: Some(super::SlowAppBanner {
                shown_at: Some("2026-10-21T09:00:00Z".into()),
                dismissals: 1,
            }),
            ..SessionState::default()
        };
        let json = serde_json::to_string(&session).unwrap();
        let restored: SessionState = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.slow_app_banner, session.slow_app_banner);
    }
}

/// The last playlist tree received for one account.
///
/// Only folder order is cached. Edit grants must always come from the live
/// session because they can be revoked.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CachedRootlist {
    pub account_id: String,
    pub entries: Vec<crate::player::RootlistEntry>,
}

/// Restorable UI session: what was open when the app last closed.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionState {
    /// One-time player setup, including for installations upgraded from before Soloist.
    pub soloist_onboarding: SoloistOnboarding,
    /// Separate Mac output fader. Absent in older sessions means unity gain.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub soloist_output_volume: Option<u8>,
    /// The level Soloist's player was left at; it forgets it between launches.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub soloist_volume: Option<u8>,
    /// Recent explicit output choices, scoped to the verified Spotify account.
    pub device_history: crate::device_history::DeviceHistory,
    pub last_page: Option<String>,
    /// Context URIs most recently played, newest first.
    pub recent_contexts: Vec<String>,
    /// What was playing when the app closed, to resume from a cold start.
    pub last_context: Option<String>,
    pub last_track: Option<String>,
    pub last_position_ms: u32,
    /// Manually queued songs to restore with the remembered track.
    ///
    /// Context rows are excluded to prevent duplicates. This replaced the old
    /// `last_queue` field, so sessions using that field restore no added rows.
    pub last_added_queue: Vec<String>,
    /// Queue rows displayed on the next start. Playback restores manual rows
    /// from `last_added_queue`; it does not enqueue this list.
    pub last_queue_rows: Vec<crate::api::models::PlayableItem>,
    /// Sidebar folders rolled up, by their rootlist ids.
    pub collapsed_folders: Vec<String>,
    /// Last good playlist tree, scoped to the account that supplied it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rootlist: Option<CachedRootlist>,
    /// Shuffle mode saved across contexts and restarts.
    pub shuffle_on: bool,
    /// Local repeat mode ("off", "context" or "track") saved across
    /// restarts. Sessions saved before it existed read as off.
    pub repeat: String,
    /// Each table's chosen sort, by encoded page, restored at start.
    pub sorts: Vec<(String, crate::model::TableSort)>,
    /// Last window inner size, to restore on next launch. Logical pixels
    /// (points at zoom 1) since fastframe-shell's `Geometry`; earlier
    /// versions saved points at the interface zoom, the same at zoom 1.
    pub window_size: Option<[f32; 2]>,
    /// Last window position, to restore on next launch: the outer frame's
    /// corner, the content's on macOS.
    pub window_pos: Option<[f32; 2]>,
    /// Whether the window was maximized; `window_size` and `window_pos`
    /// stay those of the normal window behind it.
    pub window_maximized: bool,
    /// Whether the queue panel was open.
    pub queue_open: Option<bool>,
    /// Which tab the queue panel showed: `queue` or `recents`.
    pub queue_tab: Option<String>,
    /// Last outer position of the Winamp window.
    pub winamp_pos: Option<[f32; 2]>,
    /// Last outer position of the MilkDrop window.
    pub milkdrop_pos: Option<[f32; 2]>,
    /// The window mode fullscreen lyrics left, when the app closed while
    /// showing them. eframe restores the window full screen, so the next
    /// start returns it to this mode instead.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lyrics_fullscreen_from: Option<WindowMode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sidebar_width: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lyrics_width: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub queue_width: Option<f32>,
    /// Last local volume, 0..=65535.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volume: Option<u16>,
    /// The playing album's art docked large at the sidebar's bottom.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub art_expanded: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub search_history: Option<Vec<String>>,
    /// When the "Spotify is being slow" banner last appeared and how often
    /// the listener closed it. Kept by the app, not chosen in Settings.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slow_app_banner: Option<SlowAppBanner>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SoloistOnboarding {
    #[default]
    Welcome,
    Setup,
    Complete,
}

impl SoloistOnboarding {
    /// Existing Soloist listeners have already chosen. An interrupted setup
    /// resumes even if its download enabled the player before the app closed.
    pub fn restore(self, enabled: bool) -> Self {
        if enabled && self == Self::Welcome {
            Self::Complete
        } else {
            self
        }
    }
}

/// Whether a window was full screen, and whether it was maximized.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowMode {
    pub fullscreen: bool,
    pub maximized: bool,
}

impl SessionState {
    pub const DEFAULT_SIDEBAR_WIDTH: f32 = 250.0;
    pub const DEFAULT_LYRICS_WIDTH: f32 = 360.0;
    pub const DEFAULT_QUEUE_WIDTH: f32 = 360.0;

    pub const DEFAULT_VOLUME: u16 = (u16::MAX as u32 * 70 / 100) as u16;

    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    /// Carries remembered state once from an older `settings.json` into any
    /// fields `session.json` has not recorded yet. Returns the raw entries
    /// that were migrated so they can stay in `settings.json` until
    /// `session.json` is written.
    pub fn migrate_from_settings(
        &mut self,
        settings_path: &Path,
    ) -> serde_json::Map<String, serde_json::Value> {
        let Ok(text) = std::fs::read_to_string(settings_path) else {
            return serde_json::Map::new();
        };
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
        let Ok(serde_json::Value::Object(map)) = serde_json::from_str(text) else {
            return serde_json::Map::new();
        };
        fn carry<T: serde::de::DeserializeOwned>(
            slot: &mut Option<T>,
            map: &serde_json::Map<String, serde_json::Value>,
            key: &str,
            migrated: &mut serde_json::Map<String, serde_json::Value>,
        ) {
            if slot.is_some() {
                return;
            }
            if let Some(value) = map.get(key)
                && let Ok(parsed) = serde_json::from_value(value.clone())
            {
                *slot = Some(parsed);
                migrated.insert(key.to_string(), value.clone());
            }
        }
        let mut migrated = serde_json::Map::new();
        carry(&mut self.volume, &map, "volume", &mut migrated);
        carry(&mut self.art_expanded, &map, "art_expanded", &mut migrated);
        carry(
            &mut self.sidebar_width,
            &map,
            "sidebar_width",
            &mut migrated,
        );
        carry(&mut self.lyrics_width, &map, "lyrics_width", &mut migrated);
        carry(&mut self.queue_width, &map, "queue_width", &mut migrated);
        carry(
            &mut self.search_history,
            &map,
            "search_history",
            &mut migrated,
        );
        carry(
            &mut self.slow_app_banner,
            &map,
            "slow_app_banner",
            &mut migrated,
        );
        migrated
    }

    /// The session as its file holds it.
    pub fn encode(&self) -> Option<String> {
        serde_json::to_string(self)
            .map_err(|error| log::warn!("unable to encode session: {error}"))
            .ok()
    }

    /// Writes the session and waits for the disk. The app saves through
    /// its [`fastframe_file::Writer`] instead.
    pub fn save(&self, path: &Path) {
        let Some(text) = self.encode() else { return };
        if let Err(error) = fastframe_file::write(path, text) {
            log::warn!("unable to save session to {}: {error}", path.display());
        }
    }
}

#[cfg(test)]
mod session_tests {
    use super::{CachedRootlist, SessionState, SoloistOnboarding};
    use crate::player::RootlistEntry;

    #[test]
    fn soloist_output_volume_restores_without_changing_old_sessions() {
        let old: SessionState = serde_json::from_str("{}").unwrap();
        assert_eq!(old.soloist_output_volume, None);
        for volume in [0, 25, 100] {
            let session = SessionState {
                soloist_output_volume: Some(volume),
                ..old.clone()
            };
            let saved: SessionState = serde_json::from_str(&session.encode().unwrap()).unwrap();
            assert_eq!(saved.soloist_output_volume, Some(volume));
            let session = SessionState {
                soloist_volume: Some(volume),
                ..old.clone()
            };
            let saved: SessionState = serde_json::from_str(&session.encode().unwrap()).unwrap();
            assert_eq!(saved.soloist_volume, Some(volume));
        }
    }

    #[test]
    fn player_setup_migrates_old_sessions_and_resumes_an_interrupted_setup() {
        let old: SessionState = serde_json::from_str(r#"{"last_page":"home"}"#).unwrap();
        assert_eq!(
            old.soloist_onboarding.restore(false),
            SoloistOnboarding::Welcome
        );
        assert_eq!(
            old.soloist_onboarding.restore(true),
            SoloistOnboarding::Complete
        );
        for state in [SoloistOnboarding::Setup, SoloistOnboarding::Complete] {
            let session = SessionState {
                soloist_onboarding: state,
                ..old.clone()
            };
            let saved: SessionState = serde_json::from_str(&session.encode().unwrap()).unwrap();
            assert_eq!(saved.soloist_onboarding.restore(true), state);
            assert_eq!(saved.soloist_onboarding.restore(false), state);
        }
    }

    /// A session saved before the maximized state was remembered keeps its
    /// window size and positions, and reads as an ordinary window.
    #[test]
    fn old_sessions_keep_their_window_geometry() {
        let state: SessionState = serde_json::from_str(
            r#"{"window_size":[1100.0,700.0],"window_pos":[100.0,150.0],"winamp_pos":[300.0,200.0]}"#,
        )
        .unwrap();
        assert_eq!(state.window_size, Some([1100.0, 700.0]));
        assert_eq!(state.window_pos, Some([100.0, 150.0]));
        assert!(!state.window_maximized);
        assert_eq!(state.winamp_pos, Some([300.0, 200.0]));
    }

    #[test]
    fn old_sessions_without_a_playlist_tree_remain_readable() {
        let state: SessionState = serde_json::from_str(r#"{"last_page":"home"}"#).unwrap();
        assert_eq!(state.last_page.as_deref(), Some("home"));
        assert_eq!(state.rootlist, None);
        assert_eq!(
            crate::player::RepeatMode::from_api(&state.repeat),
            crate::player::RepeatMode::Off,
            "no saved repeat mode is off"
        );
    }

    #[test]
    fn the_repeat_mode_round_trips() {
        let state = SessionState {
            repeat: crate::player::RepeatMode::Track.api_name().into(),
            ..SessionState::default()
        };
        let json = serde_json::to_string(&state).unwrap();
        let read = serde_json::from_str::<SessionState>(&json).unwrap();
        assert_eq!(
            crate::player::RepeatMode::from_api(&read.repeat),
            crate::player::RepeatMode::Track
        );
    }

    #[test]
    fn the_playlist_tree_round_trips_with_its_account() {
        let state = SessionState {
            rootlist: Some(CachedRootlist {
                account_id: "listener".into(),
                entries: vec![
                    RootlistEntry::FolderStart {
                        id: "folder".into(),
                        name: "Favorites".into(),
                    },
                    RootlistEntry::Playlist("spotify:playlist:one".into()),
                    RootlistEntry::FolderEnd,
                ],
            }),
            ..SessionState::default()
        };

        let json = serde_json::to_string(&state).unwrap();
        assert_eq!(serde_json::from_str::<SessionState>(&json).unwrap(), state);
    }

    #[test]
    fn a_new_session_atomically_replaces_the_previous_one() {
        let root = std::env::temp_dir().join(format!(
            "spotifast-session-test-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let path = root.join("session.json");
        let state = |page: &str| SessionState {
            last_page: Some(page.into()),
            ..SessionState::default()
        };

        state("home").save(&path);
        state("liked").save(&path);

        assert_eq!(
            SessionState::load(&path).last_page.as_deref(),
            Some("liked")
        );
        assert!(crate::util::temporary_files(path.parent().unwrap()).is_empty());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn legacy_remembered_state_migrates_from_settings_file() {
        let root = std::env::temp_dir().join(format!(
            "spotifast-session-migrate-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::create_dir_all(&root);
        let path = root.join("settings.json");
        std::fs::write(
            &path,
            "\u{feff}{\"volume\":12345,\"art_expanded\":true,\"sidebar_width\":280.0,\"lyrics_width\":410.0,\"queue_width\":390.0,\"search_history\":[\"rock\",\"jazz\"],\"slow_app_banner\":{\"dismissals\":2}}",
        )
        .unwrap();

        let mut session = SessionState::default();
        let migrated = session.migrate_from_settings(&path);
        let _ = std::fs::remove_dir_all(root);

        assert_eq!(migrated.len(), 7);
        for key in [
            "volume",
            "art_expanded",
            "sidebar_width",
            "lyrics_width",
            "queue_width",
            "search_history",
            "slow_app_banner",
        ] {
            assert!(migrated.contains_key(key), "expected migrated key {key}");
        }
        assert_eq!(session.volume, Some(12345));
        assert_eq!(session.art_expanded, Some(true));
        assert_eq!(session.sidebar_width, Some(280.0));
        assert_eq!(session.lyrics_width, Some(410.0));
        assert_eq!(session.queue_width, Some(390.0));
        assert_eq!(
            session.search_history,
            Some(vec!["rock".to_string(), "jazz".to_string()])
        );
        assert_eq!(
            session.slow_app_banner,
            Some(super::SlowAppBanner {
                shown_at: None,
                dismissals: 2,
            })
        );
    }

    #[test]
    fn existing_session_values_are_not_overwritten_by_legacy_settings() {
        let root = std::env::temp_dir().join(format!(
            "spotifast-session-no-overwrite-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::create_dir_all(&root);
        let path = root.join("settings.json");
        std::fs::write(
            &path,
            r#"{"volume":11111,"art_expanded":true,"sidebar_width":300.0,"lyrics_width":400.0,"queue_width":420.0,"search_history":["old"],"slow_app_banner":{"shown_at":"2026-01-01T00:00:00Z","dismissals":3}}"#,
        )
        .unwrap();

        let original = SessionState {
            volume: Some(22222),
            art_expanded: Some(false),
            sidebar_width: Some(260.0),
            lyrics_width: Some(370.0),
            queue_width: Some(380.0),
            search_history: Some(Vec::new()),
            slow_app_banner: Some(super::SlowAppBanner {
                shown_at: Some("2026-10-21T09:00:00Z".into()),
                dismissals: 1,
            }),
            ..SessionState::default()
        };
        let mut session = original.clone();
        let migrated = session.migrate_from_settings(&path);
        let _ = std::fs::remove_dir_all(root);

        assert!(migrated.is_empty());
        assert_eq!(session, original);
    }

    #[test]
    fn settings_encode_with_legacy_preserves_legacy_keys_without_overwriting() {
        let settings = super::Settings {
            theme: super::ThemeChoice::Light,
            ..Default::default()
        };
        let empty = serde_json::Map::new();
        assert_eq!(settings.encode_with_legacy(&empty), settings.encode());

        let mut legacy = serde_json::Map::new();
        legacy.insert("volume".into(), serde_json::json!(12345));
        legacy.insert("search_history".into(), serde_json::json!(["rock"]));
        legacy.insert("theme".into(), serde_json::json!("dark"));

        let encoded: serde_json::Value =
            serde_json::from_str(&settings.encode_with_legacy(&legacy).unwrap()).unwrap();
        assert_eq!(encoded["theme"], "light");
        assert_eq!(encoded["volume"], 12345);
        assert_eq!(encoded["search_history"], serde_json::json!(["rock"]));
    }

    #[test]
    fn settings_save_omits_moved_remembered_state_keys() {
        let saved: serde_json::Value =
            serde_json::from_str(&super::Settings::default().encode().unwrap()).unwrap();
        let object = saved.as_object().unwrap();
        for key in [
            "volume",
            "art_expanded",
            "sidebar_width",
            "lyrics_width",
            "queue_width",
            "search_history",
            "slow_app_banner",
        ] {
            assert!(!object.contains_key(key), "settings.json should omit {key}");
        }
    }
}
