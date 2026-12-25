//! User preferences, stored as one readable JSON file.

use std::path::Path;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeChoice {
    #[default]
    Dark,
    Light,
    System,
}

/// What the mini player's display shows of the sound.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VisMode {
    #[default]
    Bars,
    Scope,
    Off,
}

impl VisMode {
    /// The next mode round, the order a click on the display goes through.
    pub fn next(self) -> Self {
        match self {
            Self::Bars => Self::Scope,
            Self::Scope => Self::Off,
            Self::Off => Self::Bars,
        }
    }
}

impl ThemeChoice {
    pub const ALL: [ThemeChoice; 3] = [Self::Dark, Self::Light, Self::System];

    pub fn label(self) -> &'static str {
        match self {
            Self::Dark => "Dark",
            Self::Light => "Light",
            Self::System => "Follow system",
        }
    }
}

/// The provider plugins each kind asks, in the order it asks them. A kind
/// with an empty chain runs on the built-in engines alone. Installing a
/// provider appends it to the end — the user drags it up if they want it
/// earlier.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProviderChains {
    pub lyrics: Vec<String>,
    pub translate: Vec<String>,
    pub romanize: Vec<String>,
    // bind settings to reviewed bytes so a replacement cannot inherit secrets.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub options: std::collections::BTreeMap<String, crate::plugins::Options>,
}

impl ProviderChains {
    /// The ids of one kind, by its name.
    pub fn for_kind(&self, kind: &str) -> &Vec<String> {
        match kind {
            "lyrics" => &self.lyrics,
            "romanize" => &self.romanize,
            _ => &self.translate,
        }
    }

    /// The ids of one kind, mutable, by its name.
    pub fn for_kind_mut(&mut self, kind: &str) -> &mut Vec<String> {
        match kind {
            "lyrics" => &mut self.lyrics,
            "romanize" => &mut self.romanize,
            _ => &mut self.translate,
        }
    }

    /// Drops an id from every chain, so an uninstall leaves no ghost.
    pub fn drop_id(&mut self, id: &str) {
        for chain in [&mut self.lyrics, &mut self.translate, &mut self.romanize] {
            chain.retain(|held| held != id);
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// The Spotify Connect name other devices see.
    pub device_name: String,
    /// 96, 160, or 320 kbps.
    pub bitrate: u16,
    pub normalisation: bool,
    pub autoplay: bool,
    pub gapless: bool,
    /// librespot backend name; `None` picks the platform default.
    pub audio_backend: Option<String>,
    pub audio_device: Option<String>,
    /// Requested Windows output buffer length in milliseconds. Smaller values
    /// respond sooner; larger values give a busy machine more room to avoid
    /// underruns. Other platforms keep the driver's native buffer.
    #[serde(default = "default_buffer_ms")]
    pub audio_buffer_ms: u32,
    pub audio_cache: bool,
    pub audio_cache_mb: u64,
    pub theme: ThemeChoice,
    /// Tint the window and its controls with the playing cover's colour.
    /// Saved under a new name: the old switch, off by default, asked about
    /// a different design.
    #[serde(rename = "colour_from_art")]
    pub accent_from_art: bool,
    /// Last local volume, 0..=65535.
    pub volume: u16,
    /// Whether the library stands open beside the page. It has a page of its
    /// own now, so it starts closed, whatever the old sidebar was set to.
    #[serde(rename = "library_open")]
    pub sidebar_visible: bool,
    /// Use compact single-line rows without cover art in the sidebar.
    pub sidebar_compact: bool,
    pub sidebar_width: f32,
    pub lyrics_width: f32,
    pub queue_width: f32,
    /// Use compact single-line rows without cover art in track lists.
    pub tracklist_compact: bool,
    pub search_history: Vec<String>,
    /// An optional personal Spotify Web API application id. The shared
    /// application remains active for coverage when this is present.
    pub web_client_id: Option<String>,
    /// Local playback has been authorized at least once on this machine, so
    /// the app can resume it silently instead of prompting.
    pub playback_authorized: bool,
    /// Closing the window hides to the tray and keeps the music playing.
    pub keep_playing_in_background: bool,
    /// Ask GitHub once a day whether a newer release exists.
    pub check_for_updates: bool,
    /// Context URIs pinned to the top of the sidebar, in pin order.
    pub pinned_contexts: Vec<String>,
    /// The Google language code the lyrics panel translates into.
    pub lyrics_language: String,
    /// Show a line under each lyric line, in the reader's language.
    pub lyrics_show_translation: bool,
    /// Rewrite lyric lines in Latin letters, to sing along.
    pub lyrics_romanize: bool,
    /// The provider plugins each kind asks, in the order it asks them:
    /// lyrics, translation, and romanization, each falling through its own
    /// chain to the built-in engines behind it.
    pub provider_chains: ProviderChains,
    /// The sidebar's own playlist order, set by dragging rows. Empty means
    /// the automatic order: the pinned block first, then recently played.
    pub sidebar_order: Vec<String>,
    /// Interface zoom, egui's zoom factor; Ctrl+plus/minus changes it.
    pub zoom: f32,
    /// The Winamp window is open.
    pub winamp_window: bool,
    /// The skin the Winamp window wears: a file or folder name in the skins
    /// folder. `None` is the built-in skin.
    pub skin: Option<String>,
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
    /// The preamp, in decibels, from -12 to +12.
    pub eq_preamp_db: f32,
    /// The ten bands, in decibels, 60 Hz to 16 kHz.
    pub eq_bands_db: [f32; 10],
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
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            device_name: "Woofer".to_string(),
            bitrate: 320,
            normalisation: false,
            autoplay: true,
            gapless: true,
            audio_backend: None,
            audio_device: None,
            audio_buffer_ms: default_buffer_ms(),
            audio_cache: true,
            audio_cache_mb: 1024,
            theme: ThemeChoice::Dark,
            accent_from_art: true,
            volume: (u16::MAX as u32 * 70 / 100) as u16,
            sidebar_visible: false,
            sidebar_compact: false,
            sidebar_width: 296.0,
            lyrics_width: 360.0,
            queue_width: 360.0,
            tracklist_compact: false,
            search_history: Vec::new(),
            web_client_id: None,
            playback_authorized: false,
            keep_playing_in_background: true,
            check_for_updates: true,
            pinned_contexts: Vec::new(),
            lyrics_language: "en".to_string(),
            lyrics_show_translation: false,
            lyrics_romanize: false,
            provider_chains: ProviderChains::default(),
            sidebar_order: Vec::new(),
            zoom: 1.0,
            winamp_window: false,
            skin: None,
            skin_scale: None,
            winamp_on_top: false,
            vis: VisMode::default(),
            playlist_open: false,
            playlist_height: 174,
            eq_open: false,
            eq_on: false,
            eq_preamp_db: 0.0,
            eq_bands_db: [0.0; 10],
            balance: 0.0,
            mono: false,
            playlist_shaded: false,
            eq_shaded: false,
            winamp_shaded: false,
        }
    }
}

fn default_buffer_ms() -> u32 {
    crate::sink::DEFAULT_BUFFER_MS
}

impl Settings {
    pub fn load(path: &Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(text.strip_prefix('\u{feff}').unwrap_or(&text))
                .unwrap_or_else(|error| {
                    log::warn!("settings at {} are unreadable: {error}", path.display());
                    Self::default()
                }),
            Err(_) => Self::default(),
        }
    }

    pub fn save(&self, path: &Path) {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let text = match serde_json::to_string_pretty(self) {
            Ok(text) => text,
            Err(error) => {
                log::warn!("unable to encode settings: {error}");
                return;
            }
        };
        let temporary = path.with_extension("json.tmp");
        let written =
            std::fs::write(&temporary, text).and_then(|()| std::fs::rename(&temporary, path));
        if let Err(error) = written {
            log::warn!("unable to save settings to {}: {error}", path.display());
        }
    }

    pub fn platform_backend(&self) -> Option<String> {
        self.audio_backend.clone().or_else(|| {
            if cfg!(target_os = "linux") {
                Some("pulseaudio".to_string())
            } else {
                None
            }
        })
    }

    pub fn remember_search(&mut self, query: &str) {
        let query = query.trim();
        if query.is_empty() {
            return;
        }
        self.search_history.retain(|entry| entry != query);
        self.search_history.insert(0, query.to_string());
        self.search_history.truncate(12);
    }
}

/// Languages the lyrics panel can translate into: Google code, English name.
pub const LANGUAGES: &[(&str, &str)] = &[
    ("ar", "Arabic"),
    ("bn", "Bengali"),
    ("zh-CN", "Chinese (Simplified)"),
    ("zh-TW", "Chinese (Traditional)"),
    ("cs", "Czech"),
    ("da", "Danish"),
    ("nl", "Dutch"),
    ("en", "English"),
    ("fil", "Filipino"),
    ("fi", "Finnish"),
    ("fr", "French"),
    ("de", "German"),
    ("el", "Greek"),
    ("he", "Hebrew"),
    ("hi", "Hindi"),
    ("id", "Indonesian"),
    ("it", "Italian"),
    ("ja", "Japanese"),
    ("ko", "Korean"),
    ("ms", "Malay"),
    ("ml", "Malayalam"),
    ("mr", "Marathi"),
    ("ne", "Nepali"),
    ("no", "Norwegian"),
    ("fa", "Persian"),
    ("pl", "Polish"),
    ("pt", "Portuguese"),
    ("pa", "Punjabi"),
    ("ro", "Romanian"),
    ("ru", "Russian"),
    ("si", "Sinhala"),
    ("es", "Spanish"),
    ("sv", "Swedish"),
    ("ta", "Tamil"),
    ("te", "Telugu"),
    ("th", "Thai"),
    ("tr", "Turkish"),
    ("uk", "Ukrainian"),
    ("ur", "Urdu"),
    ("vi", "Vietnamese"),
];

/// The name shown for a language code, or the code itself when unknown.
pub fn language_label(code: &str) -> &str {
    LANGUAGES
        .iter()
        .find(|(known, _)| *known == code)
        .map_or(code, |(_, name)| *name)
}

#[cfg(test)]
mod tests {
    use super::{SessionState, Settings};

    #[test]
    fn the_repeat_mode_round_trips_and_defaults_to_off() {
        use crate::player::RepeatMode;
        let state = SessionState {
            repeat: RepeatMode::Track.api_name().into(),
            ..SessionState::default()
        };
        let json = serde_json::to_string(&state).unwrap();
        let read = serde_json::from_str::<SessionState>(&json).unwrap();
        assert_eq!(RepeatMode::from_api(&read.repeat), RepeatMode::Track);
        let old: SessionState = serde_json::from_str(r#"{"last_page":"home"}"#).unwrap();
        assert_eq!(RepeatMode::from_api(&old.repeat), RepeatMode::Off);
    }

    #[test]
    fn settings_saved_with_a_byte_order_mark_keep_their_preferences() {
        let path = std::env::temp_dir().join(format!("woofer-bom-{}.json", std::process::id()));
        std::fs::write(&path, "\u{feff}{\"volume\":12345,\"library_open\":true}").unwrap();
        let settings = Settings::load(&path);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(settings.volume, 12345);
        assert!(settings.sidebar_visible);
    }

    #[test]
    fn older_settings_start_with_the_library_closed() {
        let settings: Settings = serde_json::from_str(r#"{"sidebar_visible": true}"#).unwrap();
        assert!(!settings.sidebar_visible);
    }

    #[test]
    fn older_settings_keep_the_winamp_window_closed_and_the_built_in_skin() {
        let settings: Settings = serde_json::from_str(r#"{"zoom": 1.2}"#).unwrap();
        assert!(!settings.winamp_window);
        assert_eq!(settings.skin, None);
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
    fn an_open_library_round_trips() {
        let settings = Settings {
            sidebar_visible: true,
            ..Settings::default()
        };
        let json = serde_json::to_string(&settings).unwrap();
        let restored: Settings = serde_json::from_str(&json).unwrap();
        assert!(restored.sidebar_visible);
    }

    #[test]
    fn compact_layout_settings_default_and_round_trip() {
        let older: Settings = serde_json::from_str("{}").unwrap();
        assert!(!older.sidebar_compact);
        assert!(!older.tracklist_compact);

        let settings = Settings {
            sidebar_compact: true,
            tracklist_compact: true,
            ..Settings::default()
        };
        let json = serde_json::to_string(&settings).unwrap();
        let restored: Settings = serde_json::from_str(&json).unwrap();
        assert!(restored.sidebar_compact);
        assert!(restored.tracklist_compact);
    }

    #[test]
    fn provider_chains_round_trip_with_their_order_kept() {
        let settings = Settings {
            provider_chains: super::ProviderChains {
                lyrics: vec!["acme-lyrics".into()],
                translate: vec!["deepl".into(), "translate".into()],
                romanize: Vec::new(),
                ..Default::default()
            },
            ..Settings::default()
        };
        let json = serde_json::to_string(&settings).unwrap();
        let restored: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.provider_chains, settings.provider_chains);
    }

    #[test]
    fn settings_from_before_the_chains_still_load_without_them() {
        // Old files carried opt-outs, not opt-ins; the chains simply start
        // empty and the built-ins stand in.
        let settings: Settings =
            serde_json::from_str(r#"{"disabled_plugins": ["deepl"], "zoom": 1.2}"#).unwrap();
        assert_eq!(settings.provider_chains, super::ProviderChains::default());
        assert_eq!(settings.zoom, 1.2);
    }

    #[test]
    fn fresh_settings_keep_every_plugin_opt_in() {
        let settings = Settings::default();
        assert_eq!(settings.provider_chains, super::ProviderChains::default());
        assert!(!settings.lyrics_show_translation);
        assert!(!settings.lyrics_romanize);
    }
}

/// Restorable UI session: what was open when the app last closed.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionState {
    pub last_page: Option<String>,
    /// Context URIs most recently played, newest first.
    pub recent_contexts: Vec<String>,
    /// What was playing when the app closed, to resume from a cold start.
    pub last_context: Option<String>,
    pub last_track: Option<String>,
    pub last_position_ms: u32,
    /// Whether the listener had shuffle on, a mode that outlives contexts.
    pub shuffle_on: bool,
    /// Local repeat mode ("off", "context" or "track") saved across
    /// restarts. Sessions saved before it existed read as off.
    pub repeat: String,
    /// Each table's chosen sort, by encoded page, restored at start.
    pub sorts: Vec<(String, crate::model::TableSort)>,
    /// Last window inner size, to restore on next launch.
    pub window_size: Option<[f32; 2]>,
    /// Last window outer position, to restore on next launch.
    pub window_pos: Option<[f32; 2]>,
    /// Whether the window was maximised; the size and position above are
    /// the ones it goes back to.
    pub window_maximized: bool,
    /// Whether the queue panel was open.
    pub queue_open: Option<bool>,
    /// Last outer position of the Winamp window.
    pub winamp_pos: Option<[f32; 2]>,
}

impl SessionState {
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(text) = serde_json::to_string(self) {
            // written aside and moved into place, so a crash mid-write cannot
            // leave half a file and lose the recent searches and resume point.
            let temporary = path.with_extension("json.tmp");
            let written =
                std::fs::write(&temporary, text).and_then(|()| std::fs::rename(&temporary, path));
            if let Err(error) = written {
                log::warn!("unable to save the session to {}: {error}", path.display());
            }
        }
    }
}
