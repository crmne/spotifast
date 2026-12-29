//! Local Spotify Connect playback through librespot.
//!
//! The engine owns one librespot session, player, mixer, and Spirc (the
//! Connect state machine). Player events are folded into a [`LocalState`]
//! snapshot that is pushed to the interface whenever something changed;
//! commands from the interface go straight to Spirc, which keeps Spotify's
//! cluster state in sync so phones and other clients see what this device
//! is doing.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use librespot_connect::{
    ConnectConfig, LoadContextOptions, LoadRequest, LoadRequestOptions, Options, PlayingTrack,
    Spirc,
};
use librespot_core::{
    FileId, SpotifyUri,
    authentication::Credentials,
    cache::Cache,
    config::{DeviceType, SessionConfig},
    dealer::{manager::BoxedStreamResult, protocol::Message},
    error::ErrorKind,
    session::Session,
    spotify_id::SpotifyId,
};
use librespot_metadata::{
    Metadata, Track as MetadataTrack,
    audio::{AudioItem, UniqueFields},
};
use librespot_playback::{
    audio_backend::Sink,
    config::{Bitrate, NormalisationType, PlayerConfig, VolumeCtrl},
    mixer::{self, Mixer, MixerConfig, NoOpVolume, VolumeGetter},
    player::{Player, PlayerEvent},
};
use librespot_protocol::connect::{Cluster, ClusterUpdate};
use librespot_protocol::player::{PlayerState, ProvidedTrack};
use sha1::{Digest, Sha1};

use crate::api::client::PlayRequest;
use crate::api::models::ArtistRef;
use crate::sink::{AudioControl, DeviceHook, ErrorHook, RodioSink};
use crate::vis::{AudioTap, Tapped};

#[derive(Clone, Debug)]
pub struct EngineConfig {
    pub device_name: String,
    pub bitrate_kbps: u16,
    pub normalisation: bool,
    pub autoplay: bool,
    pub gapless: bool,
    /// The saved output, an id or an older build's name (`crate::sink::Saved`).
    pub audio_device: Option<String>,
    pub initial_volume: u16,
    pub volume_dir: PathBuf,
    pub audio_cache_dir: Option<PathBuf>,
    pub audio_cache_limit: Option<u64>,
    /// Output buffer length in milliseconds.
    pub buffer_ms: u32,
    pub tap: Arc<AudioTap>,
    /// The equalizer's settings, shared with the window that sets them.
    pub eq: crate::eq::SharedEq,
    /// Proxy used by the Web API client. Librespot only uses the HTTP form.
    pub proxy: crate::settings::ProxyConfig,
    /// The folder a playlist's `spotify:local:` songs play from.
    pub local_files: Option<PathBuf>,
}

impl EngineConfig {
    /// A stable Connect device id derived from the name, so Spotify keeps
    /// recognising this computer across restarts.
    pub fn device_id(&self) -> String {
        hex(&Sha1::digest(self.device_name.as_bytes()))
    }

    pub fn open_cache(&self) -> Result<Cache> {
        Cache::new(
            None,
            Some(self.volume_dir.as_path()),
            self.audio_cache_dir.as_deref(),
            self.audio_cache_limit,
        )
        .map(Cache::with_memory_credentials)
        .context("unable to open the playback cache")
    }

    fn bitrate(&self) -> Bitrate {
        match self.bitrate_kbps {
            96 => Bitrate::Bitrate96,
            160 => Bitrate::Bitrate160,
            _ => Bitrate::Bitrate320,
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Playback {
    #[default]
    Stopped,
    Loading,
    Playing,
    Paused,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RepeatMode {
    #[default]
    Off,
    Context,
    Track,
}

impl RepeatMode {
    pub fn next(self) -> Self {
        match self {
            Self::Off => Self::Context,
            Self::Context => Self::Track,
            Self::Track => Self::Off,
        }
    }

    pub fn api_name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Context => "context",
            Self::Track => "track",
        }
    }

    pub fn from_api(name: &str) -> Self {
        match name {
            "context" => Self::Context,
            "track" => Self::Track,
            _ => Self::Off,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LocalTrack {
    pub uri: String,
    pub title: String,
    pub artists: Vec<ArtistRef>,
    pub album: String,
    pub art_url: Option<String>,
    pub art_small_url: Option<String>,
    pub duration_ms: u32,
    pub is_episode: bool,
}

impl LocalTrack {
    pub fn artist_names(&self) -> String {
        crate::api::models::join_names(self.artists.iter().map(|artist| artist.name.as_str()))
    }
}

/// The engine error for a song whose decryption key Spotify refused. The app
/// answers it with a banner explaining what still works, rather than the
/// text itself.
pub const AUDIO_KEY_REFUSED: &str = "Spotify refused the audio key. Try again later";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LocalState {
    pub playback: Playback,
    pub track: Option<LocalTrack>,
    pub position_ms: u32,
    /// When `position_ms` was observed; `None` while not advancing.
    pub position_at: Option<Instant>,
    pub volume: u16,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    /// The librespot engine's Spotify session is alive. Connect device
    /// activity is separate: Spotify may make this device inactive while the
    /// session remains ready to be activated by the next load.
    pub connected: bool,
    pub username: String,
    pub active_client: String,
    pub error: Option<String>,
    pub seek_sequence: u64,
    /// The engine is fetching a track right now, even when the previous
    /// track's `playback` still reads `Playing` so its controls stay visible
    /// through the swap.
    pub loading: bool,
    /// The song the engine is loading, which `track` names only once it
    /// starts. A song chosen here stays shown while it loads, however long
    /// Spotify keeps it waiting (#1438).
    pub loading_uri: Option<String>,
    /// A newly loaded track, including another play of the same URI.
    pub track_sequence: u64,
    /// Another play of the same track started, and its start position has
    /// not arrived yet. The track looks unchanged, so the `Playing` or
    /// `Paused` that brings the position counts as a seek for media
    /// controls, which would otherwise count on past the end (#587).
    pub replay_pending: bool,
}

/// What local playback was doing when its session ended, so the engine
/// can pick it up again after reconnecting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Interrupted {
    pub uri: String,
    pub position_ms: u32,
    /// Playing or loading, as opposed to paused.
    pub playing: bool,
}

impl LocalState {
    /// The track and position to come back to, if something was on.
    pub fn interrupted(&self) -> Option<Interrupted> {
        let track = self.track.as_ref()?;
        if self.playback == Playback::Stopped {
            return None;
        }
        Some(Interrupted {
            uri: track.uri.clone(),
            position_ms: self.position_now(),
            playing: matches!(self.playback, Playback::Playing | Playback::Loading),
        })
    }

    /// The position now, interpolated from the last report while playing.
    pub fn position_now(&self) -> u32 {
        match (self.playback, self.position_at) {
            (Playback::Playing, Some(at)) => {
                let elapsed = at.elapsed().as_millis() as u32;
                let limit = self
                    .track
                    .as_ref()
                    .map_or(u32::MAX, |track| track.duration_ms.max(self.position_ms));
                self.position_ms.saturating_add(elapsed).min(limit)
            }
            _ => self.position_ms,
        }
    }

    pub fn is_active(&self) -> bool {
        self.track.is_some() && self.playback != Playback::Stopped
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LoadSpec {
    pub context_uri: Option<String>,
    pub uris: Vec<String>,
    pub offset_uri: Option<String>,
    pub offset_index: Option<u32>,
    pub position_ms: u32,
    pub play: bool,
    pub shuffle: Option<bool>,
    /// Explicit repeat preference for a new load. Otherwise retain the
    /// engine's current preference instead of librespot's default (off).
    pub repeat: Option<RepeatMode>,
    /// Play what Spotify would follow `context_uri` with, its autoplay
    /// station, rather than the context itself.
    pub autoplay: bool,
}

/// A dropped Connect session retains its complete playback state. Live
/// replacement for an audio-settings change still uses a track pickup.
#[derive(Clone, Debug)]
pub enum PlaybackResume {
    Session(Arc<librespot_connect::PlaybackSnapshot>),
    Track(LoadSpec),
}

impl LoadSpec {
    fn context_options(&self, current_repeat: RepeatMode) -> LoadContextOptions {
        if self.autoplay {
            LoadContextOptions::Autoplay
        } else {
            let repeat = self.repeat.unwrap_or(current_repeat);
            LoadContextOptions::Options(Options {
                shuffle: self.shuffle.unwrap_or(false),
                repeat: repeat == RepeatMode::Context,
                repeat_track: repeat == RepeatMode::Track,
            })
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum PlayerCommand {
    Toggle,
    Next,
    Previous,
    /// Remove manually queued tracks and keep context tracks.
    ClearQueue,
    /// Queue a track, episode or local file after the ones already queued.
    AddToQueue(String),
    /// Take one upcoming row out of the engine's own queue without playing
    /// it. `index` counts the rows shown under Playing next and Next up;
    /// the engine ignores the command when the row there is another song.
    RemoveNextTrack {
        index: usize,
        uri: String,
    },
    Seek(u32),
    /// The volume to keep: applied at once and told to Spotify Connect.
    Volume(u16),
    /// The slider mid-drag: applied at once, nothing sent. Every Connect
    /// update costs a round trip to Spotify, and librespot makes them one
    /// after another, so dragging through fifty values lagged by seconds.
    VolumePreview(u16),
    Shuffle(bool),
    Repeat(RepeatMode),
    Load(LoadSpec),
    /// Take over the active Connect session, including its queue and position.
    Transfer,
}

#[allow(clippy::large_enum_variant)]
pub enum EngineEvent {
    State(LocalState),
    SessionEnded,
    /// The song stopped arriving: the player went quiet while it played or
    /// loaded (#999, #763). The session's connection is taken for dead and
    /// replaced, and the song is loaded again where it got to.
    Stalled,
    /// The output opened on the device an older build saved by `name`;
    /// the setting holds its `id` from now on.
    AudioDevice {
        name: String,
        id: String,
    },
    /// Spotify pushed a change to playback on another device: a switch,
    /// play or pause, a seek, another song or collection, shuffle or repeat.
    RemoteChanged,
    RemoteTakeover {
        from: String,
        device: String,
    },
    LocalHistory(LocalHistory),
    /// Spotify pushed a new volume for the device playing elsewhere, and
    /// nothing else changed. It carries the value, so no poll is needed.
    RemoteVolume {
        device_id: String,
        volume: u16,
    },
}

/// The songs immediately behind the one playing on this computer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LocalHistory {
    pub track: String,
    pub previous: Vec<String>,
}

const PREVIOUS_KEPT: usize = 20;

/// Stop at an unknown row, but cross a context boundary as Previous does.
fn previous_tracks(state: &PlayerState) -> Vec<String> {
    let mut previous = Vec::new();
    let mut crossed_delimiter = false;
    for track in state.prev_tracks.iter().rev() {
        if track.uri == "spotify:delimiter" && !crossed_delimiter {
            crossed_delimiter = true;
            continue;
        }
        if !track.uri.starts_with("spotify:track:") {
            break;
        }
        previous.push(track.uri.clone());
        if previous.len() == PREVIOUS_KEPT {
            break;
        }
        crossed_delimiter = false;
    }
    previous.reverse();
    previous
}

async fn watch_local_history(
    mut states: tokio::sync::watch::Receiver<Option<PlayerState>>,
    notify: Notify,
) {
    let mut shown = None;
    states.mark_changed();
    while states.changed().await.is_ok() {
        let state = states.borrow_and_update();
        let history = state
            .as_ref()
            .map_or_else(LocalHistory::default, |state| LocalHistory {
                track: state.track.uri.clone(),
                previous: previous_tracks(state),
            });
        if shown.as_ref() != Some(&history) {
            shown = Some(history.clone());
            notify(EngineEvent::LocalHistory(history));
        }
    }
}

#[derive(Default)]
struct RemoteList {
    device: String,
    state: Option<PlayerState>,
}

impl RemoteList {
    fn update(&mut self, cluster: Cluster) {
        self.device = cluster.active_device_id;
        self.state = cluster.player_state.into_option().filter(unnamed_list);
    }

    fn for_device(&self, source: &str, now_ms: i64) -> Option<Carried> {
        if self.device != source {
            return None;
        }
        Carried::for_soloist(self.state.as_ref()?, now_ms)
    }
}

// Soloist tries to open these as playlist links. A list made through the
// Web API can come back from a Sonos with just a dash for its address.
fn unnamed_list(state: &PlayerState) -> bool {
    let uri = state.context_uri.as_str();
    (matches!(uri, "-" | "") || uri.starts_with("spotify:webapi:"))
        && !state
            .context_url
            .starts_with("hm://lexicon-session-provider/")
        && state.context_url != crate::made_for_you::UNSUPPORTED_DJ_URI
}

fn listed_song(row: &ProvidedTrack) -> bool {
    !row.uid.starts_with("delimiter")
        && row.provider != "unavailable"
        && row
            .metadata
            .get("hidden")
            .is_none_or(|value| value != "true")
        && matches!(crate::util::uri_kind(&row.uri), Some("track" | "episode"))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Carried {
    pub play: PlayRequest,
    /// The songs queued by hand, in play order.
    pub queued: Vec<String>,
    pub paused: bool,
    pub shuffle: bool,
    pub repeat_context: bool,
    pub repeat_track: bool,
}

impl Carried {
    /// An explicit resume takes precedence over a paused snapshot.
    pub(crate) fn with_play(mut self, play: bool) -> Self {
        self.paused &= !play;
        self
    }

    fn for_soloist(state: &PlayerState, now_ms: i64) -> Option<Self> {
        let playing = state.track.as_ref()?;
        // A manual song has no position in the list to start at.
        if !unnamed_list(state) || playing.provider == "queue" || !listed_song(playing) {
            return None;
        }
        let options = &state.options;
        let mut uris = Vec::new();
        // A shuffled list is shuffled again. Leave played songs behind.
        if !options.shuffling_context {
            let start = state
                .prev_tracks
                .iter()
                .rposition(|row| options.repeating_context && row.uri == "spotify:delimiter")
                .map_or(0, |at| at + 1);
            for row in &state.prev_tracks[start..] {
                if listed_song(row) {
                    uris.push(row.uri.clone());
                }
            }
        }
        let at = uris.len() as u32;
        uris.push(playing.uri.clone());
        let mut queued = Vec::new();
        for row in &state.next_tracks {
            if options.repeating_context && row.uri == "spotify:delimiter" {
                break;
            }
            if listed_song(row) {
                if row.provider == "queue" {
                    queued.push(row.uri.clone());
                } else {
                    uris.push(row.uri.clone());
                }
            }
        }
        let mut play = PlayRequest::tracks(uris).starting_at_index(at);
        play.position_ms = position_elsewhere(state, now_ms);
        Some(Self {
            play,
            queued,
            paused: state.is_paused || !state.is_playing,
            shuffle: options.shuffling_context,
            repeat_context: options.repeating_context,
            repeat_track: options.repeating_track,
        })
    }
}

fn playback_rate(state: &PlayerState) -> f64 {
    if !state.is_playing || state.is_paused {
        0.0
    } else if state.playback_speed > 0.0 {
        state.playback_speed
    } else {
        // A device that names no speed plays at the usual one.
        1.0
    }
}

/// Where a device playing elsewhere has got to in its song, `now_ms` by
/// Spotify's clock: it tells its position as of a moment, not as it plays.
fn position_elsewhere(state: &PlayerState, now_ms: i64) -> u32 {
    let elapsed = now_ms.saturating_sub(state.timestamp).max(0);
    let advance = (elapsed as f64 * playback_rate(state)) as i64;
    let mut position = state
        .position_as_of_timestamp
        .max(0)
        .saturating_add(advance);
    if state.duration > 0 {
        position = position.min(state.duration);
    }
    u32::try_from(position).unwrap_or(0)
}

/// The parts of a Connect cluster push that the interface shows for
/// another device. Spotify pushes the whole cluster on every change
/// anywhere, including position heartbeats and this device's own updates,
/// so only a difference here, or a seek ([`ClusterPosition`]), is worth
/// asking the Web API about.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct ClusterView {
    active_device: String,
    context: String,
    track: String,
    playing: bool,
    shuffle: bool,
    repeat_context: bool,
    repeat_track: bool,
    volume: Option<u32>,
}

impl ClusterView {
    fn of(cluster: &Cluster) -> Self {
        let state = &cluster.player_state;
        Self {
            active_device: cluster.active_device_id.clone(),
            context: state.context_uri.clone(),
            track: state.track.uri.clone(),
            playing: state.is_playing && !state.is_paused,
            shuffle: state.options.shuffling_context,
            repeat_context: state.options.repeating_context,
            repeat_track: state.options.repeating_track,
            volume: cluster
                .device
                .get(&cluster.active_device_id)
                .map(|device| device.volume),
        }
    }

    /// Whether going from `self` to `next` changed what the interface shows
    /// for another device. While this device plays before and after, the
    /// engine's own events already carry every change.
    fn changed_elsewhere(&self, next: &Self, own_device: &str) -> bool {
        let ours = self.active_device == own_device && next.active_device == own_device;
        self != next && !ours
    }

    /// The new volume, when it is all that changed on the same device.
    fn volume_only(&self, next: &Self) -> Option<u16> {
        let volume = next.volume?;
        let same_otherwise = Self {
            volume: next.volume,
            ..self.clone()
        } == *next;
        same_otherwise.then(|| volume.min(u32::from(u16::MAX)) as u16)
    }
}

/// How far another device's song may be from where the push before put it
/// before that counts as a seek. A seek lands further off than this; a
/// device that reports whole seconds, or a short stall, does not.
const SEEK_TOLERANCE_MS: f64 = 2_000.0;

/// Where the song in a Connect cluster push is, and how fast it moves.
/// Spotify pushes a new position as a song plays on, so a position alone
/// says nothing: a seek shows only as a position away from where the push
/// before put the song by then.
#[derive(Clone, Copy, Debug)]
struct ClusterPosition {
    /// Spotify's clock when the position was read, in milliseconds.
    at_ms: f64,
    position_ms: f64,
    /// Song milliseconds per clock millisecond: none while paused.
    rate: f64,
}

impl ClusterPosition {
    /// Reads where a push has the song and how fast it moves: at its
    /// playback speed while it plays, not at all while it is paused.
    fn of(cluster: &Cluster) -> Self {
        let state = &cluster.player_state;
        Self {
            at_ms: state.timestamp as f64,
            position_ms: state.position_as_of_timestamp as f64,
            rate: playback_rate(state),
        }
    }

    /// Whether `next` has the song somewhere other than where it would have
    /// played on to, or stayed, since `self`.
    fn jumped_to(&self, next: &Self) -> bool {
        let expected = self.position_ms + (next.at_ms - self.at_ms) * self.rate;
        (next.position_ms - expected).abs() > SEEK_TOLERANCE_MS
    }
}

/// Forwards cluster pushes that change another device's playback, so the
/// interface shows them at once instead of on its next poll: a new volume
/// as it is, a seek or anything else as a reason to poll. Spotify pushes no
/// cluster back for this device's own announcement, so the first push often
/// is the next change on another device, and it counts as one: at most one
/// extra poll per connect.
async fn watch_cluster(
    mut updates: BoxedStreamResult<ClusterUpdate>,
    own_device: String,
    notify: Notify,
    remote: Arc<Mutex<RemoteList>>,
) {
    use futures_util::StreamExt as _;
    let mut shown = ClusterView::default();
    // Where a takeover counts from: the device last pushed as playing, or
    // the first one pushed. Another app often moves playback with the new
    // device paused first, so the push before is not enough.
    let mut origin = String::new();
    // Nothing to measure a seek from until a push has said where the song is.
    let mut position: Option<ClusterPosition> = None;
    while let Some(update) = updates.next().await {
        let Some(cluster) = update.ok().and_then(|update| update.cluster.into_option()) else {
            continue;
        };
        let view = ClusterView::of(&cluster);
        let now = ClusterPosition::of(&cluster);
        // This device's own seek comes with the engine's events.
        // Keep only the state needed for an unnamed list. A new push,
        // including one without a player, replaces the old one.
        lock(&remote).update(cluster);
        let sought = view.active_device != own_device
            && position.is_some_and(|before| before.jumped_to(&now));
        if shown.changed_elsewhere(&view, &own_device) || sought {
            notify(match shown.volume_only(&view) {
                Some(volume) if !sought => EngineEvent::RemoteVolume {
                    device_id: view.active_device.clone(),
                    volume,
                },
                _ if view.playing
                    && !origin.is_empty()
                    && !view.active_device.is_empty()
                    && origin != view.active_device
                    && view.active_device != own_device =>
                {
                    EngineEvent::RemoteTakeover {
                        from: origin.clone(),
                        device: view.active_device.clone(),
                    }
                }
                _ => EngineEvent::RemoteChanged,
            });
        }
        if view.playing || origin.is_empty() {
            origin.clone_from(&view.active_device);
        }
        shown = view;
        position = Some(now);
    }
}

pub type Notify = Arc<dyn Fn(EngineEvent) + Send + Sync>;

/// The parts of an engine that outlive its session (#268). librespot's
/// player keeps playing what it has already fetched when the session drops;
/// handed to the next engine, the song carries on through the reconnect
/// instead of stopping until the new session has loaded it again.
#[derive(Clone)]
pub struct KeptPlayer {
    player: Arc<Player>,
    mixer: Arc<dyn Mixer>,
    state: Arc<Mutex<LocalState>>,
    audio: Arc<AudioControl>,
    watch: Arc<Mutex<Watch>>,
}

impl KeptPlayer {
    /// Stops the song, when nothing is going to pick it up.
    pub fn stop(&self) {
        self.player.stop();
    }

    /// Pauses the song or plays it again, while there is no session to ask.
    /// False when it has no song left to pause or play.
    pub fn toggle(&self) -> bool {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if state.track.is_none() {
            return false;
        }
        // Shown at once, and a second toggle before the player answers
        // undoes the first instead of repeating it.
        match state.playback {
            Playback::Playing => {
                state.position_ms = state.position_now();
                state.position_at = None;
                state.playback = Playback::Paused;
                self.player.pause();
            }
            Playback::Paused => {
                // A song held for the next session stays where it is.
                state.position_at = (!lock(&self.watch).stalled).then(Instant::now);
                state.playback = Playback::Playing;
                self.player.play();
            }
            Playback::Stopped | Playback::Loading => return false,
        }
        true
    }

    /// Whether the player still has a song, playing or paused.
    pub fn has_song(&self) -> bool {
        self.now().is_some()
    }

    /// Where the song is now and whether it plays, or `None` once the
    /// player has nothing left.
    fn now(&self) -> Option<Interrupted> {
        let state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        lock(&self.watch).pickup(&state)
    }
}

pub struct Engine {
    player: Arc<Player>,
    spirc: Arc<Spirc>,
    session: Session,
    mixer: Arc<dyn Mixer>,
    device_id: String,
    state: Arc<Mutex<LocalState>>,
    remote_list: Arc<Mutex<RemoteList>>,
    /// What was playing when the session ended on its own.
    interrupted: Arc<Mutex<Option<Interrupted>>>,
    shutting_down: Arc<std::sync::atomic::AtomicBool>,
    /// The session is being ended while its player plays on.
    closing: Arc<std::sync::atomic::AtomicBool>,
    audio: Arc<AudioControl>,
    /// The player came from a dropped session and still plays what that
    /// session left it, until something is loaded through this one.
    carrying: std::sync::atomic::AtomicBool,
    watch: Arc<Mutex<Watch>>,
    notify: Notify,
    /// When a bulk playlist read last timed out on this session.
    bulk_stalled_at: Mutex<Option<Instant>>,
}

/// How long bulk playlist reads leave a session alone after one timed out.
const BULK_STALL_PAUSE: Duration = Duration::from_secs(5 * 60);

/// Whether a bulk read that timed out `stalled_at` still keeps bulk reads
/// off the session `now`.
fn bulk_paused(stalled_at: Option<Instant>, now: Instant) -> bool {
    stalled_at.is_some_and(|at| now.saturating_duration_since(at) < BULK_STALL_PAUSE)
}

impl Engine {
    /// Whether bulk playlist reads should skip this session: one timed out
    /// within the last five minutes. A new session starts clear.
    pub(crate) fn bulk_reads_paused(&self) -> bool {
        bulk_paused(*lock(&self.bulk_stalled_at), Instant::now())
    }

    /// Keeps bulk playlist reads off this session for a while, after one
    /// timed out, so the pages that follow ask the Web API at once.
    pub(crate) fn pause_bulk_reads(&self) {
        *lock(&self.bulk_stalled_at) = Some(Instant::now());
    }

    pub(crate) fn credentials(&self) -> Option<Credentials> {
        self.session.cache().and_then(|cache| cache.credentials())
    }
    /// Connects to Spotify and announces this device on Spotify Connect.
    /// A player `kept` from an engine whose session dropped plays on, and
    /// this engine takes it over, instead of starting a player of its own.
    pub async fn connect(
        config: &EngineConfig,
        proxy: Option<reqwest::Url>,
        credentials: Credentials,
        cache: Cache,
        notify: Notify,
        kept: Option<KeptPlayer>,
    ) -> Result<Self> {
        let session_config = SessionConfig {
            device_id: config.device_id(),
            autoplay: Some(config.autoplay),
            proxy,
            ..SessionConfig::default()
        };
        let session = Session::new(session_config, Some(cache));
        let carrying = kept.is_some();
        let KeptPlayer {
            player,
            mixer,
            state,
            audio,
            watch,
        } = match kept {
            Some(kept) => kept,
            None => Self::start_player(config, &session, &notify)?,
        };

        let connect_config = ConnectConfig {
            name: config.device_name.clone(),
            device_type: DeviceType::Computer,
            initial_volume: config.initial_volume,
            disable_volume: false,
            volume_steps: 64,
            ..ConnectConfig::default()
        };
        let (spirc, spirc_task) = Spirc::new(
            connect_config,
            session.clone(),
            credentials,
            Arc::clone(&player),
            Arc::clone(&mixer),
        )
        .await
        .context("unable to connect to Spotify")?;
        if carrying {
            // Before Spirc's task runs, so everything it loads comes through
            // the new session. The song already playing keeps fetching the
            // rest of its file as it did.
            player.set_session(session.clone());
        }

        tokio::spawn(watch_local_history(
            spirc.watch_player_state(),
            Arc::clone(&notify),
        ));

        let remote_list = Arc::default();
        // Subscribed before the Spirc task starts the dealer, while its
        // builder still takes subscriptions. Without it the interface still
        // polls; it only learns of other devices' changes later.
        match session
            .dealer()
            .listen_for("hm://connect-state/v1/cluster", Message::from_raw)
        {
            Ok(updates) => {
                tokio::spawn(watch_cluster(
                    updates,
                    config.device_id(),
                    Arc::clone(&notify),
                    Arc::clone(&remote_list),
                ));
            }
            Err(error) => log::warn!("cluster updates unavailable: {error}"),
        }

        {
            let mut current = state.lock().unwrap_or_else(|p| p.into_inner());
            current.connected = true;
            current.username = session.username();
            notify(EngineEvent::State(current.clone()));
        }

        // The back-off of this session's audio keys is a wait, not a stall.
        lock(&watch).session = Some(session.clone());

        let shutting_down = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let closing = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let interrupted: Arc<Mutex<Option<Interrupted>>> = Arc::default();
        let ended_flag = Arc::clone(&shutting_down);
        let ended_closing = Arc::clone(&closing);
        let ended_notify = Arc::clone(&notify);
        let held_notify = Arc::clone(&notify);
        let ended_state = Arc::clone(&state);
        let ended_interrupted = Arc::clone(&interrupted);
        let ended_watch = Arc::clone(&watch);
        tokio::spawn(async move {
            spirc_task.await;
            let shut_down = ended_flag.load(std::sync::atomic::Ordering::SeqCst);
            if ended_closing.load(std::sync::atomic::Ordering::SeqCst) {
                // The player and its state went on to another engine, which
                // owns them now: this session's end is no news to them.
                return;
            }
            {
                let mut current = ended_state.lock().unwrap_or_else(|p| p.into_inner());
                // Kept before the state is marked stopped, so a reconnect
                // knows what to pick up.
                let watch = lock(&ended_watch);
                *ended_interrupted.lock().unwrap_or_else(|p| p.into_inner()) =
                    watch.pickup(&current);
                session_ended(&mut current, shut_down, watch.loading.is_some());
                drop(watch);
                ended_notify(EngineEvent::State(current.clone()));
            }
            if !shut_down {
                ended_notify(EngineEvent::SessionEnded);
            }
        });

        let device_id = config.device_id();
        Ok(Self {
            player,
            spirc: Arc::new(spirc),
            session,
            mixer,
            device_id,
            state,
            interrupted,
            remote_list,
            shutting_down,
            closing,
            audio,
            carrying: std::sync::atomic::AtomicBool::new(carrying),
            watch,
            notify: held_notify,
            bulk_stalled_at: Mutex::new(None),
        })
    }

    /// A new player, with the mixer, output and state it plays through.
    fn start_player(
        config: &EngineConfig,
        session: &Session,
        notify: &Notify,
    ) -> Result<KeptPlayer> {
        let normalisation_factor = Arc::new(std::sync::atomic::AtomicU64::new(1.0f64.to_bits()));
        let player_config = PlayerConfig {
            bitrate: config.bitrate(),
            gapless: config.gapless,
            normalisation: config.normalisation,
            normalisation_type: NormalisationType::Auto,
            position_update_interval: Some(Duration::from_secs(1)),
            // The fork reports each track's normalisation factor here, so
            // the tap can undo it for the visualisers: they show the music,
            // not the loudness housekeeping.
            normalisation_report: Some(Arc::clone(&normalisation_factor)),
            // librespot reads this folder's tags on its own player thread
            // when the engine starts, never on the UI thread.
            local_file_directories: config.local_files.iter().cloned().collect(),
            ..PlayerConfig::default()
        };

        let mixer_builder =
            mixer::find(Some("softvol")).ok_or_else(|| anyhow!("soft volume mixer missing"))?;
        // librespot's default curve spans 60 dB logarithmically, which puts
        // half the slider below -30 dB and every level anyone wants in its
        // top quarter. The cubic curve reaches -16 dB at the middle and -7 dB
        // at three quarters, spreading the useful range across the slider.
        let mixer = mixer_builder(MixerConfig {
            volume_ctrl: VolumeCtrl::Cubic(VolumeCtrl::DEFAULT_DB_RANGE),
            ..MixerConfig::default()
        })
        .context("unable to create the mixer")?;

        let state = Arc::new(Mutex::new(LocalState {
            volume: config.initial_volume,
            ..LocalState::default()
        }));
        let audio = AudioControl::new(config.buffer_ms);
        let (sink_builder, volume) = sink_builder(
            config,
            Arc::clone(&state),
            Arc::clone(notify),
            &mixer,
            Arc::clone(&normalisation_factor),
            Arc::clone(&audio),
        );
        let player = Player::new(player_config, session.clone(), volume, sink_builder);
        let events = player.get_player_event_channel();
        let watch = Arc::default();
        tokio::spawn(run_events(
            events,
            Arc::clone(&state),
            Arc::clone(notify),
            Arc::clone(&audio),
            Arc::clone(&watch),
        ));
        Ok(KeptPlayer {
            player,
            mixer,
            state,
            audio,
            watch,
        })
    }

    /// The player and what it plays through, for the engine that replaces
    /// this one after its session dropped. Nothing stops it: the song plays
    /// on until the next engine takes it over or [`KeptPlayer::stop`].
    pub fn keep_player(&self) -> KeptPlayer {
        KeptPlayer {
            player: Arc::clone(&self.player),
            mixer: Arc::clone(&self.mixer),
            state: Arc::clone(&self.state),
            audio: Arc::clone(&self.audio),
            watch: Arc::clone(&self.watch),
        }
    }

    /// Whether the song stopped arriving and waits to be loaded again
    /// through a new session.
    pub fn stalled(&self) -> bool {
        lock(&self.watch).stalled
    }

    /// Whether a stalled song is being loaded again and has not started.
    pub fn reloading(&self) -> bool {
        lock(&self.watch).reloading.is_some()
    }

    /// Whether audio has played since the last stalled song was loaded
    /// again, asked once.
    pub fn take_recovered(&self) -> bool {
        std::mem::take(&mut lock(&self.watch).recovered)
    }

    /// The stalled song could not be picked up again: it is stopped, and
    /// shown so, and the player's events count as news again.
    pub fn abandon_reload(&self) {
        let snapshot = {
            let mut state = lock(&self.state);
            let mut watch = lock(&self.watch);
            if watch.reloading.take().is_none() {
                return;
            }
            watch.stalled = false;
            watch.loading = None;
            state.playback = Playback::Stopped;
            state.loading = false;
            state.loading_uri = None;
            state.position_at = None;
            state.clone()
        };
        (self.notify)(EngineEvent::State(snapshot));
    }

    /// Ends the session as a dropped connection would, so the reconnect
    /// that follows keeps the queue and the player (#999). Spirc notices an
    /// ended session only when something wakes it, and a stalled player
    /// sends nothing: an activation, ignored while this device is active,
    /// wakes it.
    pub fn end_stalled_session(&self) {
        self.session.shutdown();
        let _ = self.spirc.activate();
    }

    /// Whether the player still plays only what a dropped session left it:
    /// nothing has been loaded or picked up through this engine yet.
    pub fn carrying(&self) -> bool {
        self.carrying.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn stop_carrying(&self) {
        self.carrying
            .store(false, std::sync::atomic::Ordering::SeqCst);
    }

    /// Playback state to resume after replacing this engine.
    pub fn interrupted(&self) -> Option<Interrupted> {
        let ended = self
            .interrupted
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take();
        ended.or_else(|| {
            let state = self.state.lock().unwrap_or_else(|p| p.into_inner());
            lock(&self.watch).pickup(&state)
        })
    }

    pub fn device_id(&self) -> &str {
        &self.device_id
    }

    /// What this engine is heard at, kept past the engine itself: the next
    /// engine starts there.
    pub(crate) fn heard(&self) -> Heard {
        Heard {
            state: Arc::clone(&self.state),
        }
    }

    /// Applies a level set here to the mixer and the state at once, so the
    /// engine is heard at it from now on. Connect is told on release, not
    /// while the slider is still moving.
    fn note_volume(&self, volume: u16, preview: bool) -> Result<()> {
        self.mixer.set_volume(volume);
        self.state.lock().unwrap_or_else(|p| p.into_inner()).volume = volume;
        if !preview {
            self.spirc.set_volume(volume)?;
        }
        Ok(())
    }

    /// Spotify's own transcription of a track, as the raw JSON its clients
    /// read; `Ok(None)` when Spotify has none, an error when asking failed.
    pub async fn lyrics_json(&self, track_uri: &str) -> Result<Option<serde_json::Value>> {
        let Some(id) = track_uri
            .rsplit(':')
            .next()
            .and_then(|id| SpotifyId::from_base62(id).ok())
        else {
            return Ok(None);
        };
        let cover = self.album_cover(&id).await;
        let endpoint = lyrics_endpoint(&id, cover.as_ref());
        let answer = self
            .session
            .spclient()
            .request_as_json(&reqwest::Method::GET, &endpoint, None, None)
            .await;
        match answer {
            Ok(bytes) => {
                let (json, outcome) = read_lyrics(&bytes);
                log::info!("spotify lyrics {track_uri}: {outcome}");
                Ok(json)
            }
            // A redirect lands here too: librespot files it under not found,
            // and only the status in the error tells them apart.
            Err(error) if error.kind == ErrorKind::NotFound => {
                log::info!("spotify lyrics {track_uri}: not found ({error})");
                Ok(None)
            }
            Err(error) => {
                log::info!("spotify lyrics {track_uri}: failed ({error})");
                Err(anyhow!("spotify lyrics: {error}"))
            }
        }
    }

    /// The track's album cover, which the lyrics request names.
    async fn album_cover(&self, id: &SpotifyId) -> Option<FileId> {
        let uri = SpotifyUri::Track { id: *id };
        match MetadataTrack::get(&self.session, &uri).await {
            Ok(track) => track.album.covers.first().map(|cover| cover.id),
            Err(error) => {
                log::debug!("no cover to ask for lyrics with: {error}");
                None
            }
        }
    }

    /// Account playlist tree in Spotify order, including folder markers,
    /// and which of its playlists the account may add songs to.
    pub async fn rootlist(&self) -> Result<Rootlist> {
        let mut uris = Vec::new();
        let mut editable = std::collections::BTreeSet::new();
        for contents in crate::session_reads::rootlist(&self.session).await? {
            editable.extend(editable_uris(&contents));
            uris.extend(contents.items.into_iter().filter_map(|item| item.uri));
        }
        Ok(Rootlist {
            entries: parse_rootlist(&uris),
            editable,
        })
    }

    /// The streaming session, for reads that need no Web API quota.
    pub fn session(&self) -> &Session {
        &self.session
    }

    /// The device Spotify's Connect cluster names as playing. Known from
    /// the moment the session connects, and by its Connect id even for a
    /// Sonos, which the Web API reports without one.
    pub fn active_device(&self) -> Option<String> {
        self.spirc
            .watch_cluster_state()
            .borrow()
            .active_device_id
            .clone()
    }

    pub(crate) fn list_for_soloist(&self, destination: &str) -> Option<Carried> {
        let source = self.active_device()?;
        if source.is_empty() || source == destination {
            return None;
        }
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_millis() as i64)
            + 1000 * self.session.time_delta();
        if source == self.device_id {
            if !lock(&self.state).is_active() {
                return None;
            }
            let state = self.spirc.watch_player_state();
            return Carried::for_soloist(state.borrow().as_ref()?, now_ms);
        }
        lock(&self.remote_list).for_device(&source, now_ms)
    }

    pub fn shutdown(&self) {
        self.shutting_down
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let _ = self.spirc.shutdown();
        self.player.stop();
    }

    /// Ends the session but leaves the player playing, for an engine that
    /// is not kept while the song it carries is (#268).
    pub fn close_session(&self) {
        self.closing
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let _ = self.spirc.shutdown();
    }

    pub fn resume_point(&self) -> Option<PlaybackResume> {
        if let Some(snapshot) = self.spirc.disconnected_playback() {
            return Some(PlaybackResume::Session(snapshot));
        }
        self.interrupted().map(|interrupted| {
            PlaybackResume::Track(LoadSpec {
                uris: vec![interrupted.uri],
                position_ms: interrupted.position_ms,
                play: interrupted.playing,
                ..LoadSpec::default()
            })
        })
    }

    pub fn resume(&self, resume: PlaybackResume) -> Result<()> {
        // A carried song is picked up where it has got to, playing or
        // paused as it is now, not where the session dropped: the player
        // already has it, so the restore only lines its decoder up.
        let now = self.carrying().then(|| self.keep_player().now()).flatten();
        self.stop_carrying();
        if lock(&self.watch).begin_reload(std::time::Instant::now()) {
            // The song stopped arriving through the old session's
            // connection, and what it fetched stays tied to it: stopped,
            // the pickup loads it again through this session, from where it
            // got to (#999).
            self.player.stop();
        }
        match resume_from(resume, now.as_ref()) {
            PlaybackResume::Session(snapshot) => {
                self.spirc.restore_playback(snapshot).map_err(Into::into)
            }
            PlaybackResume::Track(spec) => self.send_command(PlayerCommand::Load(spec)),
        }
    }

    pub fn command(&self, command: PlayerCommand) -> Result<()> {
        if matches!(command, PlayerCommand::Load(_) | PlayerCommand::Transfer) {
            // Something else chosen replaces the song a dropped session left.
            self.stop_carrying();
        }
        if command == PlayerCommand::Toggle {
            let held = {
                let mut state = lock(&self.state);
                let watch = lock(&self.watch);
                (watch.stalled || watch.reloading.is_some()).then(|| {
                    toggle_held(&mut state);
                    state.clone()
                })
            };
            if let Some(snapshot) = held {
                (self.notify)(EngineEvent::State(snapshot));
            }
        }
        let interrupts_audio = command_interrupts_audio(
            &self.state.lock().unwrap_or_else(|p| p.into_inner()),
            &command,
        );
        if interrupts_audio {
            self.audio.interrupt();
        }
        let result = self.send_command(command);
        if interrupts_audio && result.is_err() {
            self.audio.stopped();
        }
        result
    }

    fn send_command(&self, command: PlayerCommand) -> Result<()> {
        let spirc = &self.spirc;
        match command {
            PlayerCommand::Toggle => spirc.play_pause()?,
            PlayerCommand::Next => spirc.next()?,
            PlayerCommand::Previous => {
                let state = spirc.watch_player_state();
                if Option::as_ref(&*state.borrow()).is_some_and(at_first_song) {
                    // librespot stops when it has no song to go back to;
                    // Spotify's own players restart the song and play on.
                    spirc.set_position_ms(0)?;
                } else {
                    spirc.prev()?;
                }
            }
            PlayerCommand::ClearQueue => spirc.clear_queue()?,
            PlayerCommand::AddToQueue(uri) => spirc.add_to_queue(SpotifyUri::from_uri(&uri)?)?,
            PlayerCommand::RemoveNextTrack { index, uri } => {
                spirc.remove_next_track(index, SpotifyUri::from_uri(&uri)?)?
            }
            PlayerCommand::Seek(position_ms) => spirc.set_position_ms(position_ms)?,
            PlayerCommand::Volume(volume) => self.note_volume(volume, false)?,
            PlayerCommand::VolumePreview(volume) => self.note_volume(volume, true)?,
            PlayerCommand::Shuffle(enabled) => spirc.shuffle(enabled)?,
            PlayerCommand::Repeat(mode) => match mode {
                RepeatMode::Off => {
                    spirc.repeat_track(false)?;
                    spirc.repeat(false)?;
                }
                RepeatMode::Context => {
                    spirc.repeat_track(false)?;
                    spirc.repeat(true)?;
                }
                RepeatMode::Track => {
                    spirc.repeat(false)?;
                    spirc.repeat_track(true)?;
                }
            },
            PlayerCommand::Transfer => spirc.transfer(None)?,
            PlayerCommand::Load(spec) => {
                let playing_track = spec
                    .offset_uri
                    .clone()
                    .map(PlayingTrack::Uri)
                    .or_else(|| spec.offset_index.map(PlayingTrack::Index));
                // A load resets librespot's options, including repeat. Pass
                // the user's preference even when shuffle is off.
                let repeat = self.state.lock().unwrap_or_else(|p| p.into_inner()).repeat;
                let context_options = Some(spec.context_options(repeat));
                let options = LoadRequestOptions {
                    start_playing: spec.play,
                    seek_to: spec.position_ms,
                    playing_track,
                    context_options,
                };
                let request = if let Some(context) = spec.context_uri {
                    LoadRequest::from_context_uri(context, options)
                } else if !spec.uris.is_empty() {
                    LoadRequest::from_tracks(spec.uris, options)
                } else {
                    anyhow::bail!("nothing to play");
                };
                spirc.activate()?;
                spirc.load(request)?;
            }
        }
        Ok(())
    }
}

/// What to pick up: `resume` as it was when the session dropped, or where a
/// song the player carried through the reconnect is `now`.
fn resume_from(resume: PlaybackResume, now: Option<&Interrupted>) -> PlaybackResume {
    let Some(now) = now else {
        return resume;
    };
    match resume {
        PlaybackResume::Session(snapshot) => {
            PlaybackResume::Session(Arc::new(snapshot.at_position(now.position_ms, now.playing)))
        }
        PlaybackResume::Track(mut spec) => {
            if spec.uris.first() == Some(&now.uri) {
                spec.position_ms = now.position_ms;
                spec.play = now.playing;
            }
            PlaybackResume::Track(spec)
        }
    }
}

/// The session is gone. librespot's player does not stop with it, so a
/// song playing or paused stays as it is until the next session takes it
/// over or the player is stopped (#268); a shutdown asked for stops it. A
/// song loading whose track is `load_known` stays loading too: the next
/// session loads it, and showing it stopped in between would flicker.
fn session_ended(state: &mut LocalState, shut_down: bool, load_known: bool) {
    state.connected = false;
    let kept = match state.playback {
        Playback::Playing | Playback::Paused => true,
        Playback::Loading => load_known,
        Playback::Stopped => false,
    };
    if shut_down || !kept {
        state.playback = Playback::Stopped;
        state.loading = false;
        state.loading_uri = None;
        state.position_at = None;
    }
}

/// Whether librespot's Previous has no song to go back to. Like librespot,
/// it steps over the delimiter that marks where the context's songs ended.
fn at_first_song(state: &PlayerState) -> bool {
    let mut before = state.prev_tracks.iter().rev();
    match before.next() {
        Some(last) if last.uid.starts_with("delimiter") => before.next().is_none(),
        last => last.is_none(),
    }
}

fn command_interrupts_audio(state: &LocalState, command: &PlayerCommand) -> bool {
    state.playback == Playback::Playing
        && matches!(
            command,
            PlayerCommand::Next | PlayerCommand::Previous | PlayerCommand::Load(_)
        )
}

/// Builds the audio sink and chooses where volume is applied.
///
/// The default sink opens the device on playback and reports errors instead
/// of panicking. It applies volume at output so changes affect queued audio.
/// It is the only sink: librespot's own backends are not built in.
type SinkAndVolume = (
    Box<dyn FnOnce() -> Box<dyn Sink> + Send>,
    Box<dyn VolumeGetter + Send>,
);

fn sink_builder(
    config: &EngineConfig,
    state: Arc<Mutex<LocalState>>,
    notify: Notify,
    mixer: &Arc<dyn Mixer>,
    normalisation: Arc<std::sync::atomic::AtomicU64>,
    audio: Arc<AudioControl>,
) -> SinkAndVolume {
    let device = config.audio_device.clone();
    let buffer_ms = config.buffer_ms;
    let tap = Arc::clone(&config.tap);
    let eq = Arc::clone(&config.eq);
    let notify_device = Arc::clone(&notify);
    let report: ErrorHook = Arc::new(move |message: String| {
        let snapshot = {
            let mut current = state.lock().unwrap_or_else(|p| p.into_inner());
            current.error = Some(message);
            current.clone()
        };
        notify(EngineEvent::State(snapshot));
    });
    let saved: DeviceHook = Arc::new(move |name, id| {
        notify_device(EngineEvent::AudioDevice {
            name,
            id: id.as_str().to_string(),
        });
    });
    let volume = mixer.get_soft_volume();
    // The output applies volume to queued audio. The wrapper reads the same
    // value to calculate the pre-volume limiter ceiling.
    let ceiling = mixer.get_soft_volume();
    (
        Box::new(move || {
            let sink = Box::new(
                RodioSink::new(device, report, volume, buffer_ms, Arc::clone(&audio))
                    .on_device(saved),
            );
            Box::new(Tapped::new(
                sink,
                audio,
                tap,
                ceiling,
                false,
                eq,
                normalisation,
            )) as Box<dyn Sink>
        }),
        Box::new(NoOpVolume),
    )
}

/// What an engine is heard at, for the engine that replaces it.
#[derive(Clone)]
pub(crate) struct Heard {
    state: Arc<Mutex<LocalState>>,
}

impl Heard {
    /// The level set last, which the state holds exactly: a level set here
    /// goes into the state with the mixer, and Connect reports every other
    /// change of the level.
    pub(crate) fn level(&self) -> u16 {
        self.state.lock().unwrap_or_else(|p| p.into_inner()).volume
    }

    /// An engine heard at `volume`, for tests that have no engine.
    #[cfg(test)]
    pub(crate) fn at(volume: u16) -> Self {
        Self {
            state: Arc::new(Mutex::new(LocalState {
                volume,
                ..LocalState::default()
            })),
        }
    }
}

async fn run_events(
    mut events: tokio::sync::mpsc::UnboundedReceiver<PlayerEvent>,
    state: Arc<Mutex<LocalState>>,
    notify: Notify,
    audio: Arc<AudioControl>,
    watch: Arc<Mutex<Watch>>,
) {
    let mut play_request_id = None;
    loop {
        // Only a player that plays or loads is watched: an idle one costs
        // no timer.
        let armed = watched(&lock(&state));
        let event = tokio::select! {
            event = events.recv() => match event {
                Some(event) => event,
                None => break,
            },
            _ = tokio::time::sleep(WATCH_EVERY), if armed => {
                let excused = {
                    let watch = lock(&watch);
                    audio.output_busy()
                        || watch
                            .session
                            .as_ref()
                            .is_some_and(|session| session.audio_key().is_backing_off())
                };
                let stalled = {
                    let mut current = lock(&state);
                    lock(&watch)
                        .check(&mut current, tokio::time::Instant::now().into_std(), excused)
                        .then(|| current.clone())
                };
                if let Some(snapshot) = stalled {
                    log::warn!(
                        "local playback stalled: nothing from the player for {} s",
                        STALL_AFTER.as_secs()
                    );
                    notify(EngineEvent::State(snapshot));
                    notify(EngineEvent::Stalled);
                }
                continue;
            }
        };
        if let PlayerEvent::PlayRequestIdChanged {
            play_request_id: next,
        } = &event
        {
            play_request_id = Some(*next);
            lock(&watch).request = Some(*next);
            continue;
        }
        if let (Some(current), Some(incoming)) = (play_request_id, event.get_play_request_id())
            && current != incoming
        {
            continue;
        }
        audio.handle_player_event(&event);
        let (snapshot, stalled) = {
            let mut current = lock(&state);
            let seen =
                lock(&watch).observe(&event, &mut current, tokio::time::Instant::now().into_std());
            match seen {
                Seen::Apply => (
                    apply_event(&mut current, event).then(|| current.clone()),
                    false,
                ),
                Seen::Ignore => (None, false),
                Seen::Stalled => (Some(current.clone()), true),
            }
        };
        if let Some(snapshot) = snapshot {
            notify(EngineEvent::State(snapshot));
        }
        if stalled {
            log::warn!(
                "local playback stalled: the song failed to load while the session was down"
            );
            notify(EngineEvent::Stalled);
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|p| p.into_inner())
}

/// How often a playing or loading player is looked at for silence.
const WATCH_EVERY: Duration = Duration::from_millis(250);

/// How long a playing song or a load may go without a word from the player
/// before its connection is taken for stalled (#999, #763). A playing song
/// reports where it is every second. When its audio stops arriving, the
/// player plays out what it has, then waits for more, and librespot gives
/// up after 8 seconds without any data and skips the song, marking it
/// unavailable. This comes just before, while the song is still the one
/// Spotify's playback state names, so the reconnect picks that song up. A
/// rebuffer, a seek or a first load on a slow network that is quiet for
/// less is left alone. librespot does not say when data arrives, so that
/// cannot be asked directly.
const STALL_AFTER: Duration = Duration::from_secs(7);

/// Whether the player plays or loads, so that its silence means something.
fn watched(state: &LocalState) -> bool {
    matches!(state.playback, Playback::Playing | Playback::Loading) || state.loading
}

/// Follows the player's events for signs that its audio stopped arriving,
/// and for a stalled song being loaded again through a new session.
#[derive(Default)]
struct Watch {
    /// When the player last said anything while it played or loaded.
    heard_at: Option<Instant>,
    /// The play request the player's events belong to now.
    request: Option<u64>,
    /// The track being loaded and where it starts, until it plays. The
    /// interface still shows the song before it.
    loading: Option<(String, u32)>,
    /// The audio stopped arriving: the next session loads the song again.
    stalled: bool,
    /// The stalled song was stopped to be loaded again. What its own play
    /// request says on the way out (unavailable, ended, and the one stop
    /// asked for) is not news; anything from another request is.
    reloading: Option<Reload>,
    /// The play request the last reload replaced, until audio has played
    /// through a later one.
    reloaded_from: Option<u64>,
    /// Audio played after the last reload: that recovery worked.
    recovered: bool,
    /// The session the player loads through, whose audio-key back-off is
    /// a wait of its own, not a stall.
    session: Option<Session>,
}

#[derive(Debug, PartialEq, Eq)]
struct Reload {
    request: Option<u64>,
    stop_pending: bool,
}

/// What to do with a player event.
#[derive(Debug, PartialEq, Eq)]
enum Seen {
    Apply,
    Ignore,
    /// The song failed to load because the session was gone: shown as
    /// waiting for it, not as unavailable.
    Stalled,
}

impl Watch {
    fn observe(&mut self, event: &PlayerEvent, state: &mut LocalState, now: Instant) -> Seen {
        self.heard_at = Some(now);
        if let Some(reload) = &mut self.reloading
            && event.get_play_request_id() == reload.request
        {
            match event {
                PlayerEvent::Stopped { .. } if std::mem::take(&mut reload.stop_pending) => {
                    return Seen::Ignore;
                }
                PlayerEvent::Unavailable { .. } | PlayerEvent::EndOfTrack { .. } => {
                    return Seen::Ignore;
                }
                _ => {}
            }
        }
        match event {
            PlayerEvent::Loading {
                track_id,
                position_ms,
                ..
            } => {
                self.loading = Some((track_id.to_uri(), *position_ms));
                self.stalled = false;
                self.reloading = None;
            }
            PlayerEvent::Playing { .. } | PlayerEvent::Paused { .. } => {
                self.loading = None;
                self.stalled = false;
                self.reloading = None;
            }
            PlayerEvent::PositionChanged {
                play_request_id, ..
            } if self.reloaded_from.is_some() && self.reloaded_from != Some(*play_request_id) => {
                // Sound came through the reload, not just its start.
                self.reloaded_from = None;
                self.recovered = true;
                self.stalled = false;
            }
            PlayerEvent::PositionChanged { .. }
            | PlayerEvent::PositionCorrection { .. }
            | PlayerEvent::Seeked { .. } => {
                // The audio came after all.
                if std::mem::take(&mut self.stalled) && self.loading.is_none() {
                    state.loading = false;
                }
            }
            PlayerEvent::Stopped { .. } => {
                self.loading = None;
                self.stalled = false;
                self.reloading = None;
            }
            // Already held for the next session: what the load says now is
            // the dead connection talking.
            PlayerEvent::Unavailable { .. } if self.stalled => return Seen::Ignore,
            PlayerEvent::Unavailable { track_id, .. } if !state.connected => {
                // The session dropped under the load: what failed is the
                // connection, and the next session loads the song again.
                // A song after it, prepared ahead, is prepared again.
                let uri = track_id.to_uri();
                if self
                    .loading
                    .as_ref()
                    .is_some_and(|(loading, _)| *loading == uri)
                {
                    self.stalled = true;
                    freeze(state);
                    return Seen::Stalled;
                }
                return Seen::Ignore;
            }
            _ => {}
        }
        Seen::Apply
    }

    /// Whether the player has been quiet for so long while it played or
    /// loaded that its audio has stopped arriving. Then the song holds
    /// where it got to, shown loading, until the next session picks it up.
    /// A quiet player is `excused` while it waits on something other than
    /// the network: the audio output opening or full, or an audio key
    /// held back after Spotify refused one.
    fn check(&mut self, state: &mut LocalState, now: Instant, excused: bool) -> bool {
        if !watched(state) {
            self.heard_at = None;
            return false;
        }
        if excused {
            self.heard_at = Some(now);
            return false;
        }
        let heard_at = *self.heard_at.get_or_insert(now);
        if self.stalled || now.duration_since(heard_at) < STALL_AFTER {
            return false;
        }
        self.stalled = true;
        freeze(state);
        true
    }

    /// The pickup of a stalled song is about to load it again: true when
    /// the player must stop it first. Its timer starts over.
    fn begin_reload(&mut self, now: Instant) -> bool {
        if !std::mem::take(&mut self.stalled) {
            return false;
        }
        self.reloading = Some(Reload {
            request: self.request,
            stop_pending: true,
        });
        self.reloaded_from = self.request;
        self.recovered = false;
        self.heard_at = Some(now);
        true
    }

    /// The song to pick up after a reconnect: the one being loaded, even
    /// though the interface still shows the one before it, or the one
    /// playing or paused.
    fn pickup(&self, state: &LocalState) -> Option<Interrupted> {
        match &self.loading {
            Some((uri, position_ms)) if state.playback != Playback::Stopped => Some(Interrupted {
                uri: uri.clone(),
                position_ms: *position_ms,
                playing: matches!(state.playback, Playback::Playing | Playback::Loading),
            }),
            _ => state.interrupted(),
        }
    }
}

/// Holds a stalled song where its audio got to: the position stops at the
/// last one the player reported, and the song shows as loading.
fn freeze(state: &mut LocalState) {
    state.position_at = None;
    state.loading = true;
}

/// Pause or play pressed while the song is held for the next session: shown
/// at once, as the pause Spirc takes is, since the player is stuck and says
/// nothing. The pickup then keeps it (#999).
fn toggle_held(state: &mut LocalState) {
    state.playback = match state.playback {
        Playback::Playing | Playback::Loading => Playback::Paused,
        Playback::Paused => Playback::Playing,
        Playback::Stopped => return,
    };
    state.position_at = None;
}

fn set<T: PartialEq>(target: &mut T, value: T) -> bool {
    if *target == value {
        false
    } else {
        *target = value;
        true
    }
}

/// Reports a replay's start position as a seek, once.
fn start_replay(state: &mut LocalState) -> bool {
    if std::mem::take(&mut state.replay_pending) {
        state.seek_sequence = state.seek_sequence.wrapping_add(1);
        true
    } else {
        false
    }
}

fn apply_event(state: &mut LocalState, event: PlayerEvent) -> bool {
    match event {
        PlayerEvent::Stopped { .. } => {
            let mut changed = set(&mut state.playback, Playback::Stopped);
            changed |= set(&mut state.loading, false);
            changed |= set(&mut state.loading_uri, None);
            changed |= set(&mut state.position_ms, 0);
            changed |= set(&mut state.position_at, None);
            changed
        }
        PlayerEvent::Loading {
            track_id,
            position_ms,
            ..
        } => {
            let mut changed = if state.playback == Playback::Stopped {
                set(&mut state.playback, Playback::Loading)
            } else {
                false
            };
            changed |= set(&mut state.loading, true);
            changed |= set(&mut state.loading_uri, Some(track_id.to_uri()));
            changed |= set(&mut state.position_ms, position_ms);
            changed |= set(&mut state.position_at, None);
            changed |= set(&mut state.error, None);
            changed
        }
        PlayerEvent::Playing { position_ms, .. } => {
            set(&mut state.playback, Playback::Playing);
            set(&mut state.position_ms, position_ms);
            state.position_at = Some(Instant::now());
            state.loading = false;
            state.loading_uri = None;
            start_replay(state);
            true
        }
        PlayerEvent::Paused { position_ms, .. } => {
            let mut changed = set(&mut state.playback, Playback::Paused);
            changed |= set(&mut state.loading, false);
            changed |= set(&mut state.loading_uri, None);
            changed |= set(&mut state.position_ms, position_ms);
            changed |= set(&mut state.position_at, None);
            changed | start_replay(state)
        }
        PlayerEvent::PositionCorrection { position_ms, .. }
        | PlayerEvent::PositionChanged { position_ms, .. } => {
            state.position_ms = position_ms;
            if state.playback == Playback::Playing {
                state.position_at = Some(Instant::now());
            }
            true
        }
        PlayerEvent::Seeked { position_ms, .. } => {
            state.position_ms = position_ms;
            if state.playback == Playback::Playing {
                state.position_at = Some(Instant::now());
            }
            state.seek_sequence = state.seek_sequence.wrapping_add(1);
            true
        }
        PlayerEvent::TrackChanged { audio_item } => {
            let track = local_track(&audio_item);
            state.replay_pending = state
                .track
                .as_ref()
                .is_some_and(|previous| previous.uri == track.uri);
            state.track = Some(track);
            state.error = None;
            // librespot emits this when a loaded track starts, including a
            // repeat whose URI and metadata are identical to the previous play.
            state.track_sequence = state.track_sequence.wrapping_add(1);
            true
        }
        PlayerEvent::Unavailable { track_id, .. } => {
            // A failed load never reaches Playing, so nothing else would
            // turn the spinner off.
            let mut changed = set(
                &mut state.error,
                Some(format!(
                    "This item isn't available: {}",
                    track_id.to_uri()
                )),
            );
            changed |= set(&mut state.loading, false);
            changed |= set(&mut state.loading_uri, None);
            changed
        }
        PlayerEvent::AudioKeyUnavailable { .. } => {
            let mut changed = set(&mut state.error, Some(AUDIO_KEY_REFUSED.into()));
            changed |= set(&mut state.loading, false);
            changed |= set(&mut state.loading_uri, None);
            changed
        }
        PlayerEvent::VolumeChanged { volume } => set(&mut state.volume, volume),
        PlayerEvent::SessionConnected { user_name, .. } => {
            let mut changed = set(&mut state.connected, true);
            changed |= set(&mut state.username, user_name);
            changed
        }
        // In librespot this event means the Connect device became inactive,
        // usually because another device took over. The engine session is
        // still alive, and `Load` activates it again before starting a track.
        PlayerEvent::SessionDisconnected { .. } => set(&mut state.active_client, String::new()),
        PlayerEvent::SessionClientChanged { client_name, .. } => {
            set(&mut state.active_client, client_name)
        }
        PlayerEvent::ShuffleChanged { shuffle } => set(&mut state.shuffle, shuffle),
        PlayerEvent::RepeatChanged { context, track } => {
            let mode = if track {
                RepeatMode::Track
            } else if context {
                RepeatMode::Context
            } else {
                RepeatMode::Off
            };
            set(&mut state.repeat, mode)
        }
        PlayerEvent::Preloading { .. }
        | PlayerEvent::TimeToPreloadNextTrack { .. }
        | PlayerEvent::EndOfTrack { .. }
        | PlayerEvent::PlayRequestIdChanged { .. }
        | PlayerEvent::AutoPlayChanged { .. }
        | PlayerEvent::FilterExplicitContentChanged { .. }
        // Only sent when `ConnectConfig::emit_set_queue_events` asks for it.
        | PlayerEvent::SetQueue { .. } => false,
    }
}

fn local_track(item: &AudioItem) -> LocalTrack {
    let (artists, album, is_episode) = match &item.unique_fields {
        UniqueFields::Track { artists, album, .. } => (
            artists
                .iter()
                .map(|artist| {
                    let uri = Some(artist.id.to_uri());
                    ArtistRef {
                        id: uri
                            .as_deref()
                            .and_then(crate::util::uri_id)
                            .map(str::to_string),
                        name: artist.name.clone(),
                        uri,
                    }
                })
                .collect(),
            album.clone(),
            false,
        ),
        UniqueFields::Episode { show_name, .. } => (
            vec![ArtistRef {
                name: show_name.clone(),
                ..ArtistRef::default()
            }],
            show_name.clone(),
            true,
        ),
        UniqueFields::Local { artists, album, .. } => (
            artists
                .iter()
                .map(|name| ArtistRef {
                    name: name.clone(),
                    ..ArtistRef::default()
                })
                .collect(),
            album.clone().unwrap_or_default(),
            false,
        ),
    };
    let mut covers: Vec<_> = item.covers.iter().collect();
    covers.sort_by_key(|cover| std::cmp::Reverse(cover.width));
    let art_url = covers.first().map(|cover| cover.url.clone());
    let art_small_url = covers
        .iter()
        .rev()
        .find(|cover| cover.width >= 64)
        .or(covers.last())
        .map(|cover| cover.url.clone());
    LocalTrack {
        uri: item.uri.clone(),
        title: item.name.clone(),
        artists,
        album,
        art_url,
        art_small_url,
        duration_ms: item.duration_ms,
        is_episode,
    }
}

/// The account's playlist tree, and what Spotify lets the account do to
/// the playlists in it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rootlist {
    /// The rows in Spotify's order, folder markers included.
    pub entries: Vec<RootlistEntry>,
    /// Playlists the account may add songs to, by URI, as Spotify's own
    /// permission service decorates the rootlist. The Web API's
    /// `collaborative` flag stays false for a playlist shared by
    /// invitation, so this is the only word on those.
    pub editable: std::collections::BTreeSet<String>,
}

/// The playlists in one rootlist page the account may add songs to, read
/// from the `capabilities` Spotify puts beside each row.
pub fn editable_uris(
    contents: &librespot_protocol::playlist4_external::ListItems,
) -> impl Iterator<Item = String> + '_ {
    contents
        .items
        .iter()
        .zip(&contents.meta_items)
        .filter(|(_, meta)| meta.capabilities.can_edit_items())
        .filter_map(|(item, _)| item.uri.clone())
}

/// One row of the account's playlist tree.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum RootlistEntry {
    /// A playlist, by its URI.
    Playlist(String),
    /// A folder opens; everything until its end sits inside it.
    FolderStart {
        id: String,
        name: String,
    },
    FolderEnd,
}

/// The rootlist's rows from its URIs: playlists pass through, and the
/// `start-group`/`end-group` markers Spotify brackets folders with become
/// folder rows, their names percent-decoded.
pub fn parse_rootlist(uris: &[String]) -> Vec<RootlistEntry> {
    let mut entries = Vec::new();
    let mut depth = 0usize;
    for uri in uris {
        if let Some(rest) = uri.strip_prefix("spotify:start-group:") {
            let (id, name) = match rest.split_once(':') {
                Some((id, name)) => (id.to_string(), decode_folder_name(name)),
                None => (rest.to_string(), String::new()),
            };
            entries.push(RootlistEntry::FolderStart { id, name });
            depth += 1;
        } else if uri.starts_with("spotify:end-group:") {
            if depth > 0 {
                entries.push(RootlistEntry::FolderEnd);
                depth -= 1;
            }
        } else if uri.starts_with("spotify:playlist:") {
            entries.push(RootlistEntry::Playlist(uri.clone()));
        }
    }
    // A folder Spotify never closed still closes here.
    entries.extend(std::iter::repeat_n(RootlistEntry::FolderEnd, depth));
    entries
}

/// Folder names arrive percent-encoded, with `+` for a space.
fn decode_folder_name(encoded: &str) -> String {
    let bytes = encoded.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            // The digits are read from the bytes this loop is already
            // walking. Taking them by slicing the text instead put the end
            // of the slice two bytes past a `%`, which is inside a character
            // whenever the next one is not ASCII: a panic rather than the
            // parse error the arm below is written for, on exactly the names
            // that arm exists for.
            b'%' if i + 2 < bytes.len() => {
                let digit = |byte: u8| (byte as char).to_digit(16);
                match (digit(bytes[i + 1]), digit(bytes[i + 2])) {
                    (Some(high), Some(low)) => {
                        out.push((high << 4 | low) as u8);
                        i += 3;
                    }
                    _ => {
                        out.push(b'%');
                        i += 1;
                    }
                }
            }
            byte => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The request Spotify's own client makes for a track's lyrics, which names
/// the album cover. Every lookup without the cover came back 404, so it stays
/// only for a track whose cover could not be read.
fn lyrics_endpoint(id: &SpotifyId, cover: Option<&FileId>) -> String {
    let track = id.to_base62();
    let query = "format=json&vocalRemoval=false&market=from_token";
    match cover {
        Some(cover) => {
            format!("/color-lyrics/v2/track/{track}/image/spotify:image:{cover}?{query}")
        }
        None => format!("/color-lyrics/v2/track/{track}?{query}"),
    }
}

/// What came back for a lyrics request, and what to log of it: its shape and
/// size, never its words.
fn read_lyrics(bytes: &[u8]) -> (Option<serde_json::Value>, String) {
    let Ok(json) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        return (None, format!("unparseable, {} bytes", bytes.len()));
    };
    let lines = json
        .get("lyrics")
        .and_then(|lyrics| lyrics.get("lines"))
        .and_then(|lines| lines.as_array())
        .map(Vec::len);
    let outcome = match lines {
        Some(lines) => format!("found, {lines} lines"),
        None => format!("no lines in the answer, {} bytes", bytes.len()),
    };
    (Some(json), outcome)
}

#[cfg(test)]
mod tests {
    /// A session whose bulk read timed out is left alone for five minutes,
    /// then tried again; one that never stalled is never skipped.
    #[test]
    fn a_stalled_session_is_skipped_for_bulk_reads_for_a_while() {
        let stalled = std::time::Instant::now();
        assert!(!super::bulk_paused(None, stalled));
        assert!(super::bulk_paused(Some(stalled), stalled));
        let later = |minutes: u64| stalled + std::time::Duration::from_secs(minutes * 60);
        assert!(super::bulk_paused(Some(stalled), later(4)));
        assert!(!super::bulk_paused(Some(stalled), later(5)));
    }

    #[test]
    fn loading_another_song_keeps_repeat_with_or_without_shuffle() {
        for shuffle in [None, Some(false), Some(true)] {
            for mode in [RepeatMode::Off, RepeatMode::Context, RepeatMode::Track] {
                let mut spec = LoadSpec {
                    shuffle,
                    ..LoadSpec::default()
                };
                let LoadContextOptions::Options(options) = spec.context_options(mode) else {
                    panic!("ordinary playback must supply repeat options");
                };
                assert_eq!(options.shuffle, shuffle.unwrap_or(false));
                assert_eq!(options.repeat, mode == RepeatMode::Context);
                assert_eq!(options.repeat_track, mode == RepeatMode::Track);

                // A user's new preference wins over an older player event,
                // including turning repeat off immediately before a load.
                spec.repeat = Some(mode);
                let LoadContextOptions::Options(options) = spec.context_options(mode.next()) else {
                    panic!("ordinary playback must supply repeat options");
                };
                assert_eq!(options.repeat, mode == RepeatMode::Context);
                assert_eq!(options.repeat_track, mode == RepeatMode::Track);
            }
        }
        assert!(matches!(
            LoadSpec {
                autoplay: true,
                ..LoadSpec::default()
            }
            .context_options(RepeatMode::Context),
            LoadContextOptions::Autoplay
        ));
    }

    #[test]
    fn playback_metadata_preserves_each_artist_id_and_name() {
        use librespot_metadata::artist::{ArtistWithRole, ArtistsWithRole};

        let credits = [
            (
                "spotify:artist:0000000000000000000001",
                "Tyler, the Creator",
            ),
            ("spotify:artist:0000000000000000000002", "Guest"),
        ];
        let item = AudioItem {
            track_id: uri(),
            uri: uri().to_uri(),
            files: Default::default(),
            name: "Song".into(),
            covers: vec![],
            language: vec![],
            duration_ms: 200_000,
            is_explicit: false,
            availability: Ok(()),
            alternatives: None,
            unique_fields: UniqueFields::Track {
                artists: ArtistsWithRole(
                    credits
                        .iter()
                        .map(|(uri, name)| ArtistWithRole {
                            id: librespot_core::SpotifyUri::from_uri(uri).unwrap(),
                            name: (*name).into(),
                            role: Default::default(),
                        })
                        .collect(),
                ),
                album: "Album".into(),
                album_artists: vec![],
                popularity: 0,
                number: 1,
                disc_number: 1,
            },
        };

        let track = local_track(&item);
        assert_eq!(track.artist_names(), "Tyler, the Creator, Guest");
        assert_eq!(track.artists.len(), 2);
        for (artist, (uri, name)) in track.artists.iter().zip(credits) {
            assert_eq!(artist.id.as_deref(), crate::util::uri_id(uri));
            assert_eq!(artist.uri.as_deref(), Some(uri));
            assert_eq!(artist.name, name);
        }
    }

    #[test]
    fn the_rootlist_markers_become_folders() {
        let uris: Vec<String> = [
            "spotify:playlist:aaa",
            "spotify:start-group:f1:Late%20Night+Mix",
            "spotify:playlist:bbb",
            "spotify:playlist:ccc",
            "spotify:end-group:f1",
            "spotify:playlist:ddd",
            "spotify:start-group:f2:Open",
            "spotify:playlist:eee",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let rows = parse_rootlist(&uris);
        assert_eq!(
            rows[0],
            RootlistEntry::Playlist("spotify:playlist:aaa".into())
        );
        assert_eq!(
            rows[1],
            RootlistEntry::FolderStart {
                id: "f1".into(),
                name: "Late Night Mix".into()
            }
        );
        assert_eq!(rows[4], RootlistEntry::FolderEnd);
        // The unclosed folder still closes.
        assert_eq!(rows.last(), Some(&RootlistEntry::FolderEnd));
        assert_eq!(rows.len(), 9);
    }

    #[test]
    fn a_folder_name_with_a_bare_percent_keeps_its_percent() {
        // The decoder already has an answer for a `%` that begins no escape:
        // it keeps the `%` and moves on. That answer could not be reached
        // when the next character was multi-byte, because the two digits
        // were taken by slicing the `&str` and the second byte of a slice
        // that lands inside a character is a panic, not a parse error.
        let uris: Vec<String> = ["spotify:start-group:f1:100%25 \u{c548}\u{b155}"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(
            parse_rootlist(&uris)[0],
            RootlistEntry::FolderStart {
                id: "f1".into(),
                name: "100% \u{c548}\u{b155}".into()
            }
        );

        // The same shape with nothing to decode at all.
        let raw: Vec<String> = ["spotify:start-group:f2:100% \u{c548}\u{b155}"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(
            parse_rootlist(&raw)[0],
            RootlistEntry::FolderStart {
                id: "f2".into(),
                name: "100% \u{c548}\u{b155}".into()
            }
        );
    }

    /// A playlist shared by invitation is editable by Spotify's word in the
    /// rootlist, never by the Web API's collaborative flag.
    #[test]
    fn the_rootlist_says_which_playlists_take_songs() {
        use librespot_protocol::playlist_permission::Capabilities;
        use librespot_protocol::playlist4_external::{Item, ListItems, MetaItem};

        // #given
        let mut contents = ListItems::new();
        for (uri, can_edit) in [
            ("spotify:playlist:mine", Some(true)),
            ("spotify:playlist:theirs", Some(false)),
            ("spotify:playlist:shared", Some(true)),
            ("spotify:playlist:undecorated", None),
        ] {
            let mut item = Item::new();
            item.set_uri(uri.to_string());
            contents.items.push(item);
            let mut meta = MetaItem::new();
            if let Some(can_edit) = can_edit {
                let mut capabilities = Capabilities::new();
                capabilities.set_can_edit_items(can_edit);
                meta.capabilities = protobuf::MessageField::some(capabilities);
            }
            contents.meta_items.push(meta);
        }

        // #when
        let editable: Vec<String> = editable_uris(&contents).collect();

        // #then
        assert_eq!(
            editable,
            ["spotify:playlist:mine", "spotify:playlist:shared"]
        );
    }

    use super::*;
    use librespot_core::SpotifyUri;

    /// #268: a dropped session leaves the song playing or paused where it
    /// is, for the next session to pick up; a shutdown stops it.
    #[test]
    fn a_dropped_session_keeps_the_song_and_a_shutdown_stops_it() {
        let playing = LocalState {
            connected: true,
            playback: Playback::Playing,
            track: Some(LocalTrack {
                uri: "spotify:track:left".into(),
                ..LocalTrack::default()
            }),
            position_ms: 61_000,
            position_at: Some(Instant::now()),
            ..LocalState::default()
        };
        for playback in [Playback::Playing, Playback::Paused] {
            let mut dropped = LocalState {
                playback,
                ..playing.clone()
            };
            session_ended(&mut dropped, false, false);
            assert!(!dropped.connected);
            assert_eq!(dropped.playback, playback);
            assert!(dropped.interrupted().is_some());
        }

        let mut shut = playing.clone();
        session_ended(&mut shut, true, true);
        assert_eq!(shut.playback, Playback::Stopped);
        assert_eq!(shut.position_at, None);

        let mut loading = LocalState {
            playback: Playback::Loading,
            loading: true,
            ..playing
        };
        let mut known = loading.clone();
        session_ended(&mut loading, false, false);
        assert_eq!(loading.playback, Playback::Stopped);
        assert!(!loading.loading);

        // #999: a load the engine knows the track of stays loading for the
        // next session instead of flickering through stopped.
        session_ended(&mut known, false, true);
        assert_eq!(known.playback, Playback::Loading);
        assert!(known.loading);
    }

    /// #268: the pickup of a song the player carried through the reconnect
    /// starts where the song has got to, as it plays now; another song's
    /// pickup is left as it was.
    #[test]
    fn a_carried_song_is_picked_up_where_it_has_got_to() {
        let spec = LoadSpec {
            uris: vec!["spotify:track:left".into()],
            position_ms: 42_000,
            play: true,
            ..LoadSpec::default()
        };
        let now = Interrupted {
            uri: "spotify:track:left".into(),
            position_ms: 47_500,
            playing: false,
        };
        let PlaybackResume::Track(picked) =
            resume_from(PlaybackResume::Track(spec.clone()), Some(&now))
        else {
            panic!("a track pickup stays one");
        };
        assert_eq!((picked.position_ms, picked.play), (47_500, false));

        let elsewhere = Interrupted {
            uri: "spotify:track:other".into(),
            ..now
        };
        let PlaybackResume::Track(kept) =
            resume_from(PlaybackResume::Track(spec.clone()), Some(&elsewhere))
        else {
            panic!("a track pickup stays one");
        };
        assert_eq!(kept, spec);

        let PlaybackResume::Track(untouched) =
            resume_from(PlaybackResume::Track(spec.clone()), None)
        else {
            panic!("a track pickup stays one");
        };
        assert_eq!(untouched, spec);
    }

    fn uri() -> SpotifyUri {
        SpotifyUri::from_uri("spotify:track:14XWXWv5FoCbFzLksawpEe").unwrap()
    }

    fn interlude() -> AudioItem {
        AudioItem {
            track_id: uri(),
            uri: uri().to_uri(),
            files: Default::default(),
            name: "Short interlude".into(),
            covers: vec![],
            language: vec![],
            duration_ms: 40_000,
            is_explicit: false,
            availability: Ok(()),
            alternatives: None,
            unique_fields: UniqueFields::Track {
                artists: librespot_metadata::artist::ArtistsWithRole(vec![]),
                album: "Album".into(),
                album_artists: vec![],
                popularity: 0,
                number: 1,
                disc_number: 1,
            },
        }
    }

    #[test]
    fn each_loaded_track_has_a_new_history_sequence_but_seek_and_pause_do_not() {
        let item = interlude();
        let mut state = LocalState::default();
        for sequence in [1, 2] {
            assert!(apply_event(
                &mut state,
                PlayerEvent::TrackChanged {
                    audio_item: Box::new(item.clone())
                }
            ));
            assert_eq!(state.track_sequence, sequence);
            for event in [
                PlayerEvent::Playing {
                    play_request_id: sequence,
                    track_id: uri(),
                    position_ms: 0,
                },
                PlayerEvent::Paused {
                    play_request_id: sequence,
                    track_id: uri(),
                    position_ms: 20_000,
                },
                PlayerEvent::Seeked {
                    play_request_id: sequence,
                    track_id: uri(),
                    position_ms: 0,
                },
                PlayerEvent::Playing {
                    play_request_id: sequence,
                    track_id: uri(),
                    position_ms: 0,
                },
            ] {
                apply_event(&mut state, event);
                assert_eq!(state.track_sequence, sequence);
            }
        }
    }

    /// A track on repeat plays again with the same metadata, so only a
    /// seek tells media controls that the position went back to the start
    /// (#587). The position arrives with `Playing`, after `TrackChanged`.
    #[test]
    fn a_replay_of_the_same_track_reports_its_start_as_a_seek() {
        let mut state = LocalState::default();
        apply_event(
            &mut state,
            PlayerEvent::TrackChanged {
                audio_item: Box::new(interlude()),
            },
        );
        apply_event(
            &mut state,
            PlayerEvent::Playing {
                play_request_id: 1,
                track_id: uri(),
                position_ms: 0,
            },
        );
        let first_play = state.seek_sequence;
        apply_event(
            &mut state,
            PlayerEvent::PositionChanged {
                play_request_id: 1,
                track_id: uri(),
                position_ms: 39_900,
            },
        );

        apply_event(
            &mut state,
            PlayerEvent::TrackChanged {
                audio_item: Box::new(interlude()),
            },
        );
        assert_eq!(
            state.seek_sequence, first_play,
            "the start position is not known yet"
        );
        apply_event(
            &mut state,
            PlayerEvent::Playing {
                play_request_id: 2,
                track_id: uri(),
                position_ms: 0,
            },
        );
        assert_eq!(state.seek_sequence, first_play + 1);
        assert_eq!(state.position_ms, 0);

        apply_event(
            &mut state,
            PlayerEvent::Paused {
                play_request_id: 2,
                track_id: uri(),
                position_ms: 1_000,
            },
        );
        assert_eq!(state.seek_sequence, first_play + 1, "reported once");
    }
    #[test]
    fn position_interpolates_only_while_playing() {
        let mut state = LocalState {
            playback: Playback::Paused,
            position_ms: 5_000,
            position_at: Some(Instant::now() - Duration::from_secs(2)),
            ..LocalState::default()
        };
        assert_eq!(state.position_now(), 5_000);
        state.playback = Playback::Playing;
        assert!(state.position_now() >= 7_000);
    }

    #[test]
    fn loading_keeps_a_playing_state_visible() {
        let mut state = LocalState {
            playback: Playback::Playing,
            ..LocalState::default()
        };
        apply_event(
            &mut state,
            PlayerEvent::Loading {
                play_request_id: 1,
                track_id: uri(),
                position_ms: 0,
            },
        );
        assert_eq!(state.playback, Playback::Playing);
    }

    /// Every skip and end-of-track advance loads while the previous track
    /// still shows as playing. The load itself is carried by `loading`, so
    /// the button spinner follows the engine without flipping the transport.
    #[test]
    fn a_mid_song_load_marks_the_state_loading_until_it_starts() {
        let mut state = LocalState {
            playback: Playback::Playing,
            ..LocalState::default()
        };
        assert!(apply_event(
            &mut state,
            PlayerEvent::Loading {
                play_request_id: 2,
                track_id: uri(),
                position_ms: 30_000,
            },
        ));
        assert_eq!(state.playback, Playback::Playing);
        assert!(state.loading);

        apply_event(
            &mut state,
            PlayerEvent::Playing {
                play_request_id: 2,
                track_id: uri(),
                position_ms: 0,
            },
        );
        assert!(!state.loading);

        apply_event(
            &mut state,
            PlayerEvent::Loading {
                play_request_id: 3,
                track_id: uri(),
                position_ms: 0,
            },
        );
        assert!(state.loading);
        apply_event(
            &mut state,
            PlayerEvent::Stopped {
                play_request_id: 3,
                track_id: uri(),
            },
        );
        assert!(!state.loading);

        // A load that fails has no Playing to clear the spinner, so the
        // failure events must do it themselves.
        for failure in 4..=5 {
            apply_event(
                &mut state,
                PlayerEvent::Loading {
                    play_request_id: failure,
                    track_id: uri(),
                    position_ms: 0,
                },
            );
            assert!(state.loading);
            let failed = if failure == 4 {
                PlayerEvent::Unavailable {
                    play_request_id: failure,
                    track_id: uri(),
                }
            } else {
                PlayerEvent::AudioKeyUnavailable {
                    play_request_id: failure,
                    track_id: uri(),
                }
            };
            apply_event(&mut state, failed);
            assert!(!state.loading, "failure {failure} stops the spinner");
            assert!(state.error.is_some(), "failure {failure} reports why");
        }
    }

    #[test]
    fn replacing_a_playing_track_interrupts_queued_audio() {
        let playing = LocalState {
            playback: Playback::Playing,
            ..LocalState::default()
        };
        let stopped = LocalState::default();
        let load = PlayerCommand::Load(LoadSpec::default());

        assert!(command_interrupts_audio(&playing, &PlayerCommand::Next));
        assert!(command_interrupts_audio(&playing, &PlayerCommand::Previous));
        assert!(command_interrupts_audio(&playing, &load));
        assert!(!command_interrupts_audio(&stopped, &PlayerCommand::Next));
        assert!(!command_interrupts_audio(
            &playing,
            &PlayerCommand::Seek(10)
        ));
    }

    /// librespot stops when Previous finds no song before the current one,
    /// so the engine restarts the song instead, as Spotify's players do. A
    /// delimiter alone is not a song: librespot steps over it.
    #[test]
    fn previous_restarts_the_first_song_rather_than_stopping() {
        use librespot_protocol::player::ProvidedTrack;
        let state = |before: &[(&str, &str)]| {
            let mut state = PlayerState::new();
            state.prev_tracks = before
                .iter()
                .map(|(uri, uid)| ProvidedTrack {
                    uri: (*uri).into(),
                    uid: (*uid).into(),
                    ..Default::default()
                })
                .collect();
            state
        };

        let song = ("spotify:track:a", "a");
        let delimiter = ("spotify:delimiter", "delimiter0");
        assert!(at_first_song(&state(&[])), "the playlist's first song");
        assert!(at_first_song(&state(&[delimiter])));
        assert!(!at_first_song(&state(&[song])));
        assert!(!at_first_song(&state(&[song, delimiter])));
    }

    /// Spotify making this Connect device inactive must not be mistaken for
    /// the engine session ending. A later playlist load can activate the same
    /// Spirc instance; marking it disconnected makes the UI hold that load
    /// forever while waiting for a reconnect that will never happen.
    #[test]
    fn an_inactive_connect_device_keeps_its_engine_session() {
        let mut state = LocalState {
            connected: true,
            active_client: "Spotifast".into(),
            ..LocalState::default()
        };

        assert!(apply_event(
            &mut state,
            PlayerEvent::SessionDisconnected {
                connection_id: "connection".into(),
                user_name: "listener".into(),
            },
        ));

        assert!(state.connected, "the Spotify session is still usable");
        assert!(state.active_client.is_empty());
    }

    #[test]
    fn a_rejected_audio_key_has_its_own_error() {
        let mut state = LocalState::default();

        assert!(apply_event(
            &mut state,
            PlayerEvent::AudioKeyUnavailable {
                play_request_id: 1,
                track_id: uri(),
            },
        ));
        assert_eq!(state.error.as_deref(), Some(AUDIO_KEY_REFUSED));
        assert!(!state.loading);
    }

    /// #1438: the song a load is for is known from its start, while the
    /// state still names the song before it, and only until it ends one
    /// way or the other.
    #[test]
    fn a_load_names_its_song_until_it_plays_or_fails() {
        let mut state = playing_at(120_000);
        let loading = PlayerEvent::Loading {
            play_request_id: 2,
            track_id: other(),
            position_ms: 0,
        };

        assert!(apply_event(&mut state, loading.clone()));
        assert_eq!(state.loading_uri, Some(other().to_uri()));
        assert_eq!(
            state.track.as_ref().map(|track| track.uri.clone()),
            Some(uri().to_uri()),
            "the song before it is still the one that played"
        );

        apply_event(
            &mut state,
            PlayerEvent::Playing {
                play_request_id: 2,
                track_id: other(),
                position_ms: 0,
            },
        );
        assert_eq!(state.loading_uri, None);

        apply_event(&mut state, loading);
        apply_event(
            &mut state,
            PlayerEvent::AudioKeyUnavailable {
                play_request_id: 2,
                track_id: other(),
            },
        );
        assert_eq!(state.loading_uri, None);
        assert!(!state.loading);
    }

    #[test]
    fn repeat_cycles_and_maps() {
        assert_eq!(RepeatMode::Off.next(), RepeatMode::Context);
        assert_eq!(RepeatMode::Track.next(), RepeatMode::Off);
        assert_eq!(RepeatMode::from_api("track"), RepeatMode::Track);
        assert_eq!(RepeatMode::Context.api_name(), "context");
    }

    #[test]
    fn device_id_is_stable_hex() {
        let config = EngineConfig {
            buffer_ms: crate::sink::DEFAULT_BUFFER_MS,
            tap: AudioTap::new(),
            eq: crate::eq::shared(),
            device_name: "Spotifast".into(),
            bitrate_kbps: 320,
            normalisation: false,
            autoplay: true,
            gapless: true,
            audio_device: None,
            initial_volume: 1,
            volume_dir: PathBuf::new(),
            audio_cache_dir: None,
            audio_cache_limit: None,
            proxy: crate::settings::ProxyConfig::Off,
            local_files: None,
        };
        let id = config.device_id();
        assert_eq!(id.len(), 40);
        assert_eq!(id, config.device_id());
    }

    fn other() -> SpotifyUri {
        SpotifyUri::from_uri("spotify:track:2L9M3x9RTHoJ313ajYr0dg").unwrap()
    }

    fn playing_at(position_ms: u32) -> LocalState {
        LocalState {
            connected: true,
            playback: Playback::Playing,
            track: Some(local_track(&interlude())),
            position_ms,
            position_at: Some(Instant::now()),
            ..LocalState::default()
        }
    }

    /// #999: a playing song whose audio stops arriving goes quiet. After
    /// seven seconds, before librespot gives up at eight, it holds where
    /// the player last said it was, shown loading, once; a pause is not a
    /// stall, and audio that comes after all lets it play on.
    #[test]
    fn a_quiet_player_is_taken_for_stalled_after_seven_seconds() {
        let start = Instant::now();
        let mut watch = Watch::default();
        let mut state = playing_at(0);
        let position = PlayerEvent::PositionChanged {
            play_request_id: 1,
            track_id: uri(),
            position_ms: 12_000,
        };
        assert_eq!(watch.observe(&position, &mut state, start), Seen::Apply);
        apply_event(&mut state, position);

        assert!(!watch.check(&mut state, start + Duration::from_millis(6_900), false));
        assert!(watch.check(&mut state, start + Duration::from_secs(7), false));
        assert!(watch.stalled);
        assert_eq!(state.playback, Playback::Playing, "the song stays on");
        assert!(state.loading);
        assert_eq!((state.position_ms, state.position_at), (12_000, None));
        assert!(
            !watch.check(&mut state, start + Duration::from_secs(9), false),
            "reported once"
        );

        let late = PlayerEvent::PositionChanged {
            play_request_id: 1,
            track_id: uri(),
            position_ms: 13_000,
        };
        assert_eq!(
            watch.observe(&late, &mut state, start + Duration::from_secs(10)),
            Seen::Apply
        );
        assert!(!watch.stalled);
        assert!(!state.loading, "the audio came after all");

        let mut paused = LocalState {
            playback: Playback::Paused,
            position_at: None,
            ..playing_at(3_000)
        };
        let mut idle = Watch::default();
        assert!(!idle.check(&mut paused, start, false));
        assert!(!idle.check(&mut paused, start + Duration::from_secs(60), false));
        paused.playback = Playback::Playing;
        assert!(
            !idle.check(&mut paused, start + Duration::from_secs(61), false),
            "time paused does not count"
        );
        assert!(idle.check(&mut paused, start + Duration::from_secs(68), false));
    }

    /// A rebuffer, a seek or a first load on a slow but working network
    /// leaves the player quiet for a while: six or seven seconds of it is
    /// not a stall. Neither is any wait while the audio output opens or
    /// takes no more sound (a slow Bluetooth device), nor while Spotify's
    /// refusal of an audio key holds the next request back for 3, 5 or 10
    /// seconds: reconnecting would only ask again at once.
    #[test]
    fn a_slow_network_an_output_or_a_key_back_off_is_not_a_stall() {
        let start = Instant::now();
        let mut slow = Watch::default();
        let mut state = playing_at(40_000);
        assert!(!slow.check(&mut state, start, false));
        for quiet_ms in [6_000, 6_500, 6_999] {
            assert!(!slow.check(&mut state, start + Duration::from_millis(quiet_ms), false));
        }
        let rebuffered = PlayerEvent::PositionChanged {
            play_request_id: 1,
            track_id: uri(),
            position_ms: 41_000,
        };
        slow.observe(
            &rebuffered,
            &mut state,
            start + Duration::from_millis(6_999),
        );
        assert!(!slow.check(&mut state, start + Duration::from_secs(13), false));

        let mut waiting = Watch::default();
        let mut held_back = playing_at(0);
        held_back.loading = true;
        assert!(!waiting.check(&mut held_back, start, false));
        for second in 1..=20 {
            assert!(
                !waiting.check(&mut held_back, start + Duration::from_secs(second), true),
                "excused at {second} s"
            );
        }
        assert!(
            !waiting.check(&mut held_back, start + Duration::from_secs(26), false),
            "the wait starts over once it ends"
        );
        assert!(waiting.check(&mut held_back, start + Duration::from_secs(27), false));
    }

    /// #999: pause pressed while the song is held goes to Spirc, which
    /// takes it, but the stuck player says nothing. It shows at once, and
    /// the pickup keeps it paused instead of playing the reload.
    #[test]
    fn a_pause_during_a_stall_is_kept_by_the_pickup() {
        let start = Instant::now();
        let mut watch = Watch::default();
        let mut state = playing_at(90_000);
        assert!(!watch.check(&mut state, start, false));
        assert!(watch.check(&mut state, start + STALL_AFTER, false));
        toggle_held(&mut state);
        assert_eq!(state.playback, Playback::Paused);
        assert_eq!(state.position_at, None);
        let pickup = watch.pickup(&state).unwrap();
        assert!(!pickup.playing);
        assert_eq!(pickup.position_ms, 90_000);
        toggle_held(&mut state);
        assert_eq!(state.playback, Playback::Playing);
        assert_eq!(state.position_at, None, "a held song does not count on");
        assert!(watch.pickup(&state).unwrap().playing);
    }

    /// #999: Next on a connection the VPN left dead loads and never
    /// starts. The stall names the song being loaded, not the one still
    /// shown, so the reconnect picks the chosen song up.
    #[test]
    fn a_load_that_never_starts_stalls_and_is_picked_up_as_the_chosen_song() {
        let start = Instant::now();
        let mut watch = Watch::default();
        let mut state = playing_at(200_000);
        let loading = PlayerEvent::Loading {
            play_request_id: 2,
            track_id: other(),
            position_ms: 0,
        };
        watch.observe(&loading, &mut state, start);
        apply_event(&mut state, loading);
        assert!(watch.check(&mut state, start + STALL_AFTER, false));
        assert_eq!(
            watch.pickup(&state),
            Some(Interrupted {
                uri: other().to_uri(),
                position_ms: 0,
                playing: true,
            })
        );
    }

    /// #763: the session drops while the next song asks for its key; the
    /// load fails for want of the connection. That is not an unavailable
    /// song: no error shows, and the song waits for the next session. A
    /// song failing on a live session still says it is unavailable.
    #[test]
    fn a_load_failing_while_the_session_is_down_waits_instead_of_erroring() {
        let start = Instant::now();
        let mut watch = Watch::default();
        let mut state = playing_at(0);
        let loading = PlayerEvent::Loading {
            play_request_id: 3,
            track_id: other(),
            position_ms: 0,
        };
        watch.observe(&loading, &mut state, start);
        apply_event(&mut state, loading);
        session_ended(&mut state, false, true);
        let failed = PlayerEvent::Unavailable {
            play_request_id: 3,
            track_id: other(),
        };
        assert_eq!(watch.observe(&failed, &mut state, start), Seen::Stalled);
        assert_eq!(state.error, None);
        assert!(watch.stalled);
        assert_eq!(watch.pickup(&state).unwrap().uri, other().to_uri());

        let prepared = PlayerEvent::Unavailable {
            play_request_id: 3,
            track_id: uri(),
        };
        assert_eq!(
            watch.observe(&prepared, &mut state, start),
            Seen::Ignore,
            "a song prepared ahead is prepared again"
        );

        let mut live = Watch::default();
        let mut connected = playing_at(0);
        assert_eq!(live.observe(&failed, &mut connected, start), Seen::Apply);
    }

    /// #999: the pickup of a stalled song stops it once, so it loads
    /// again through the new session. What the stalled play request says
    /// on its way out never reaches the interface, but only that request's
    /// words and only the one stop asked for: a later stop, from another
    /// device say, still stops the song, and ends the reload.
    #[test]
    fn a_reload_hides_only_the_stalled_requests_last_words() {
        let start = Instant::now();
        let mut watch = Watch {
            stalled: true,
            request: Some(1),
            ..Watch::default()
        };
        assert!(watch.begin_reload(start));
        assert!(!watch.begin_reload(start), "stopped once");
        let mut state = playing_at(61_000);
        freeze(&mut state);
        for last_words in [
            PlayerEvent::EndOfTrack {
                play_request_id: 1,
                track_id: uri(),
            },
            PlayerEvent::Unavailable {
                play_request_id: 1,
                track_id: uri(),
            },
            PlayerEvent::Stopped {
                play_request_id: 1,
                track_id: uri(),
            },
        ] {
            assert_eq!(watch.observe(&last_words, &mut state, start), Seen::Ignore);
        }
        assert!(watch.reloading.is_some());
        let stopped_elsewhere = PlayerEvent::Stopped {
            play_request_id: 1,
            track_id: uri(),
        };
        assert_eq!(
            watch.observe(&stopped_elsewhere, &mut state, start),
            Seen::Apply
        );
        assert_eq!(watch.reloading, None, "the reload is over");
        assert_eq!(
            watch.observe(
                &PlayerEvent::EndOfTrack {
                    play_request_id: 1,
                    track_id: uri(),
                },
                &mut state,
                start
            ),
            Seen::Apply
        );

        let mut again = Watch {
            stalled: true,
            request: Some(1),
            ..Watch::default()
        };
        assert!(again.begin_reload(start));
        let reload = PlayerEvent::Loading {
            play_request_id: 7,
            track_id: uri(),
            position_ms: 61_000,
        };
        assert_eq!(again.observe(&reload, &mut state, start), Seen::Apply);
        assert_eq!(again.reloading, None);
        let stopped = PlayerEvent::Stopped {
            play_request_id: 7,
            track_id: uri(),
        };
        assert_eq!(again.observe(&stopped, &mut state, start), Seen::Apply);
    }

    /// A reload that starts but never plays sound (the audio servers still
    /// unreachable after the reconnect) is not a recovery that worked:
    /// only a position from the reloaded request is.
    #[test]
    fn only_sound_from_the_reload_counts_as_recovered() {
        let start = Instant::now();
        let mut watch = Watch {
            stalled: true,
            request: Some(1),
            ..Watch::default()
        };
        let mut state = playing_at(30_000);
        assert!(watch.begin_reload(start));
        for event in [
            PlayerEvent::PositionChanged {
                play_request_id: 1,
                track_id: uri(),
                position_ms: 30_000,
            },
            PlayerEvent::Loading {
                play_request_id: 8,
                track_id: uri(),
                position_ms: 30_000,
            },
        ] {
            watch.observe(&event, &mut state, start);
            assert!(!watch.recovered);
        }
        assert!(watch.check(&mut state, start + STALL_AFTER, false));
        assert!(!watch.recovered, "it stalled again");

        assert!(watch.begin_reload(start + STALL_AFTER));
        watch.request = Some(9);
        watch.observe(
            &PlayerEvent::PositionChanged {
                play_request_id: 9,
                track_id: uri(),
                position_ms: 31_000,
            },
            &mut state,
            start + STALL_AFTER,
        );
        assert!(watch.recovered);
    }

    /// #999: a load that librespot gives up on while the song is already
    /// held is the dead connection talking, connected or not: it never
    /// shows as unavailable.
    #[test]
    fn an_unavailable_load_while_held_does_not_flash_an_error() {
        let start = Instant::now();
        let mut watch = Watch::default();
        let mut state = playing_at(0);
        let loading = PlayerEvent::Loading {
            play_request_id: 4,
            track_id: other(),
            position_ms: 0,
        };
        watch.observe(&loading, &mut state, start);
        apply_event(&mut state, loading);
        assert!(watch.check(&mut state, start + STALL_AFTER, false));
        assert!(state.connected);
        let failed = PlayerEvent::Unavailable {
            play_request_id: 4,
            track_id: other(),
        };
        assert_eq!(watch.observe(&failed, &mut state, start), Seen::Ignore);
        assert_eq!(state.error, None);
    }

    /// #999, end to end through the engine's event loop: a song plays,
    /// its audio stops arriving, the engine says it stalled, holding the
    /// song where it got to. The pickup then stops the player, which comes
    /// back stopped and then with the song loading again, and the
    /// interface never sees it stop.
    #[tokio::test(start_paused = true)]
    async fn a_simulated_network_drop_stalls_and_reloads_without_a_flicker() {
        let (sender, events) = tokio::sync::mpsc::unbounded_channel();
        let state = Arc::new(Mutex::new(LocalState {
            connected: true,
            ..LocalState::default()
        }));
        let watch: Arc<Mutex<Watch>> = Arc::default();
        let seen: Arc<Mutex<Vec<Option<LocalState>>>> = Arc::default();
        let record = Arc::clone(&seen);
        let notify: Notify = Arc::new(move |event| match event {
            EngineEvent::State(state) => lock(&record).push(Some(state)),
            EngineEvent::Stalled => lock(&record).push(None),
            _ => {}
        });
        tokio::spawn(run_events(
            events,
            Arc::clone(&state),
            notify,
            AudioControl::new(200),
            Arc::clone(&watch),
        ));
        let send = |event| sender.send(event).unwrap();
        send(PlayerEvent::PlayRequestIdChanged { play_request_id: 1 });
        send(PlayerEvent::Loading {
            play_request_id: 1,
            track_id: uri(),
            position_ms: 0,
        });
        send(PlayerEvent::TrackChanged {
            audio_item: Box::new(interlude()),
        });
        send(PlayerEvent::Playing {
            play_request_id: 1,
            track_id: uri(),
            position_ms: 0,
        });
        for second in 1..=3 {
            tokio::time::sleep(Duration::from_secs(1)).await;
            send(PlayerEvent::PositionChanged {
                play_request_id: 1,
                track_id: uri(),
                position_ms: second * 1_000,
            });
        }
        // The network goes: nothing more from the player.
        tokio::time::sleep(Duration::from_secs(6)).await;
        assert!(
            lock(&seen).iter().all(Option::is_some),
            "six quiet seconds are not a stall"
        );
        tokio::time::sleep(Duration::from_secs(3)).await;
        let stalls = lock(&seen).iter().filter(|event| event.is_none()).count();
        assert_eq!(stalls, 1, "the engine says once that it stalled");
        {
            let held = lock(&state);
            assert_eq!(held.playback, Playback::Playing);
            assert_eq!(held.position_ms, 3_000);
            assert!(held.loading);
        }

        // The new session's pickup stops the old load and loads it again.
        assert!(lock(&watch).begin_reload(Instant::now()));
        send(PlayerEvent::EndOfTrack {
            play_request_id: 1,
            track_id: uri(),
        });
        send(PlayerEvent::Stopped {
            play_request_id: 1,
            track_id: uri(),
        });
        send(PlayerEvent::PlayRequestIdChanged { play_request_id: 2 });
        send(PlayerEvent::Loading {
            play_request_id: 2,
            track_id: uri(),
            position_ms: 3_000,
        });
        send(PlayerEvent::Playing {
            play_request_id: 2,
            track_id: uri(),
            position_ms: 3_000,
        });
        tokio::time::sleep(Duration::from_millis(10)).await;
        let shown: Vec<LocalState> = lock(&seen).iter().flatten().cloned().collect();
        assert!(
            shown
                .iter()
                .skip_while(|state| state.playback != Playback::Playing)
                .all(|state| state.playback == Playback::Playing && state.error.is_none()),
            "the song never shows stopped or failed: {shown:?}"
        );
        let last = shown.last().unwrap();
        assert_eq!((last.position_ms, last.loading), (3_000, false));
        assert_eq!(lock(&watch).reloading, None);
    }

    /// A track that was playing or paused is remembered with its position;
    /// nothing is once playback has stopped.
    #[test]
    fn an_interrupted_track_is_remembered_with_its_position() {
        let mut state = LocalState {
            track: Some(LocalTrack {
                uri: "spotify:track:x".into(),
                duration_ms: 200_000,
                ..LocalTrack::default()
            }),
            playback: Playback::Playing,
            position_ms: 10_000,
            position_at: Some(Instant::now()),
            ..LocalState::default()
        };
        let resume = state.interrupted().expect("playing");
        assert_eq!(resume.uri, "spotify:track:x");
        assert!(resume.playing);
        assert!(resume.position_ms >= 10_000);
        state.playback = Playback::Paused;
        assert!(!state.interrupted().expect("paused").playing);
        state.playback = Playback::Stopped;
        assert!(state.interrupted().is_none());
        state.playback = Playback::Playing;
        state.track = None;
        assert!(state.interrupted().is_none());
    }

    /// The next engine starts at the level set last, exactly.
    #[test]
    fn an_engine_is_heard_at_the_level_set_last() {
        let set_here = 3276;
        assert_eq!(Heard::at(set_here).level(), set_here);
    }

    fn provided(uri: &str, uid: &str, provider: &str) -> ProvidedTrack {
        ProvidedTrack {
            uri: uri.into(),
            uid: uid.into(),
            provider: provider.into(),
            ..Default::default()
        }
    }

    fn carried_state(context: &str, playing: ProvidedTrack) -> PlayerState {
        let mut state = PlayerState {
            context_uri: context.into(),
            ..Default::default()
        };
        *state.track.mut_or_insert_default() = playing;
        state
    }

    #[test]
    fn soloist_picks_up_an_episode_at_its_playback_speed() {
        let episode = provided("spotify:episode:e", "", "context");
        let mut state = carried_state("spotify:webapi:list", episode);
        state.is_playing = true;
        state.timestamp = 10_000;
        state.position_as_of_timestamp = 30_000;
        state.duration = 60_000;
        state.playback_speed = 1.5;
        let list = super::Carried::for_soloist(&state, 20_000).unwrap();
        let body = crate::sonos::carried_play(&list.with_play(false));
        assert_eq!(body["command"]["options"]["seek_to"], 45_000);
        assert!(body["command"]["options"]["initially_paused"].is_null());
        assert_eq!(super::position_elsewhere(&state, 40_000), 60_000);
        assert_eq!(super::position_elsewhere(&state, 9_000), 30_000);
        state.playback_speed = 0.75;
        assert_eq!(super::position_elsewhere(&state, 20_000), 37_500);
    }

    #[test]
    fn only_an_explicit_resume_starts_a_paused_list_on_soloist() {
        let mut state = carried_state("-", provided("spotify:track:now", "", "context"));
        state.is_playing = true;
        state.is_paused = true;
        state.position_as_of_timestamp = 12_000;
        let list = super::Carried::for_soloist(&state, 20_000).unwrap();
        assert!(list.clone().with_play(false).paused);
        let resumed = list.with_play(true);
        assert!(!resumed.paused);
        let body = crate::sonos::carried_play(&resumed);
        assert!(body["command"]["options"]["initially_paused"].is_null());
        assert_eq!(body["command"]["options"]["seek_to"], 12_000);
    }

    fn check_list_to_soloist(uri: &str) {
        let mut state = carried_state(uri, provided("spotify:track:now", "", "context"));
        state.is_playing = true;
        state.timestamp = 10_000;
        state.position_as_of_timestamp = 2_000;
        state.prev_tracks = vec![provided("spotify:track:before", "", "context")];
        state.next_tracks = vec![
            provided("spotify:track:q", "q0", "queue"),
            provided("spotify:track:next", "", "context"),
        ];
        let list = super::Carried::for_soloist(&state, 11_000).unwrap();
        assert_eq!(list.play.context_uri, None);
        assert_eq!(list.play.offset_position, Some(1));
        assert_eq!(list.play.position_ms, 3_000);
        assert_eq!(list.queued, ["spotify:track:q"]);
        let body = crate::sonos::carried_play(&list);
        let command = &body["command"];
        assert_eq!(command["context"]["uri"], "");
        let tracks = &command["context"]["pages"][0]["tracks"];
        assert_eq!(tracks[0]["uri"], "spotify:track:before");
        assert_eq!(tracks[1]["uri"], "spotify:track:now");
        assert_eq!(tracks[2]["uri"], "spotify:track:next");
        assert_eq!(command["options"]["skip_to"]["track_index"], 1);
        assert_eq!(command["options"]["seek_to"], 3_000);
        state.is_paused = true;
        let paused = super::Carried::for_soloist(&state, 11_000).unwrap();
        assert!(paused.paused);
        assert_eq!(paused.play.position_ms, 2_000);
        let body = crate::sonos::carried_play(&paused);
        assert_eq!(body["command"]["options"]["initially_paused"], true);
    }

    #[test]
    fn soloist_receives_web_api_rows_instead_of_a_temporary_playlist_link() {
        check_list_to_soloist("spotify:webapi:temporary");
        let state = carried_state(
            "spotify:playlist:real",
            provided("spotify:track:now", "", "context"),
        );
        assert!(super::Carried::for_soloist(&state, 11_000).is_none());
    }

    #[test]
    fn a_list_moved_back_from_sonos_to_soloist_keeps_its_place_and_queue() {
        check_list_to_soloist("-");
        check_list_to_soloist("");
    }

    #[test]
    fn a_shuffled_list_moves_once_with_manual_copies_in_order() {
        let mut state = carried_state("-", provided("spotify:track:now", "", "context"));
        let options = state.options.mut_or_insert_default();
        options.shuffling_context = true;
        options.repeating_context = true;
        state.prev_tracks = vec![provided("spotify:track:before", "", "context")];
        state.next_tracks = vec![
            provided("spotify:track:q", "q1", "queue"),
            provided("spotify:track:r", "q2", "queue"),
            provided("spotify:track:q", "q3", "queue"),
            provided("spotify:track:gone", "", "unavailable"),
            provided("spotify:track:next", "", "context"),
            provided("spotify:delimiter", "", ""),
            provided("spotify:track:now", "", "context"),
        ];
        let list = Carried::for_soloist(&state, 0).unwrap();
        let songs = ["spotify:track:now", "spotify:track:next"];
        assert_eq!(list.play.uris, songs);
        assert_eq!(list.play.offset_position, Some(0));
        assert_eq!(
            list.queued,
            ["spotify:track:q", "spotify:track:r", "spotify:track:q"]
        );
        let body = crate::sonos::carried_play(&list);
        let options = &body["command"]["options"]["player_options_override"];
        assert_eq!(options["shuffling_context"], true);
        assert_eq!(options["repeating_context"], true);
    }

    #[test]
    fn only_the_current_devices_unnamed_list_goes_to_soloist() {
        let mut list = RemoteList::default();
        list.update(cluster("phone", "spotify:track:a", true, 0));
        assert!(list.for_device("phone", 0).is_some());
        assert!(list.for_device("speaker", 0).is_none());
        let mut named = cluster("phone", "spotify:track:b", true, 0);
        named.player_state.mut_or_insert_default().context_uri = "spotify:album:b".into();
        list.update(named);
        assert!(list.for_device("phone", 0).is_none());
        let mut state = carried_state("-", provided("spotify:track:q", "", "queue"));
        assert!(Carried::for_soloist(&state, 0).is_none());
        state.track.mut_or_insert_default().provider = "context".into();
        state.context_url = "hm://lexicon-session-provider/context-resolve".into();
        assert!(Carried::for_soloist(&state, 0).is_none());
    }

    fn cluster(active: &str, track: &str, playing: bool, volume: u32) -> Cluster {
        let mut cluster = Cluster::new();
        cluster.active_device_id = active.into();
        let state = cluster.player_state.mut_or_insert_default();
        state.track.mut_or_insert_default().uri = track.into();
        state.is_playing = playing;
        let mut device = librespot_protocol::connect::DeviceInfo::new();
        device.volume = volume;
        cluster.device.insert(active.into(), device);
        cluster
    }

    /// A knob turned on the speaker that plays is news; the position
    /// heartbeats Spotify pushes in between are not.
    #[test]
    fn another_devices_volume_is_news_and_its_heartbeat_is_not() {
        let before = cluster("sonos", "spotify:track:a", true, 30_000);
        let shown = ClusterView::of(&before);

        let mut heartbeat = before.clone();
        let state = heartbeat.player_state.mut_or_insert_default();
        state.timestamp = 1_000;
        state.position_as_of_timestamp = 61_000;
        assert!(!shown.changed_elsewhere(&ClusterView::of(&heartbeat), "this"));

        let louder = cluster("sonos", "spotify:track:a", true, 32_000);
        assert!(shown.changed_elsewhere(&ClusterView::of(&louder), "this"));
        assert_eq!(shown.volume_only(&ClusterView::of(&louder)), Some(32_000));
    }

    /// A new volume alone is shown as pushed; with anything else it waits
    /// for the poll, which brings both.
    #[test]
    fn a_volume_alone_is_carried_and_with_more_it_is_polled() {
        let shown = ClusterView::of(&cluster("sonos", "spotify:track:a", true, 30_000));
        for next in [
            cluster("phone", "spotify:track:a", true, 32_000),
            cluster("sonos", "spotify:track:b", true, 32_000),
            cluster("sonos", "spotify:track:a", false, 32_000),
        ] {
            assert_eq!(shown.volume_only(&ClusterView::of(&next)), None);
        }
        let mut gone = cluster("sonos", "spotify:track:a", true, 30_000);
        gone.device.clear();
        assert_eq!(shown.volume_only(&ClusterView::of(&gone)), None);
    }

    #[test]
    fn a_switch_pause_or_new_song_elsewhere_is_news() {
        let shown = ClusterView::of(&cluster("sonos", "spotify:track:a", true, 30_000));
        for next in [
            cluster("phone", "spotify:track:a", true, 30_000),
            cluster("sonos", "spotify:track:a", false, 30_000),
            cluster("sonos", "spotify:track:b", true, 30_000),
        ] {
            assert!(shown.changed_elsewhere(&ClusterView::of(&next), "this"));
        }
        let mut shuffled = cluster("sonos", "spotify:track:a", true, 30_000);
        shuffled
            .player_state
            .mut_or_insert_default()
            .options
            .mut_or_insert_default()
            .shuffling_context = true;
        assert!(shown.changed_elsewhere(&ClusterView::of(&shuffled), "this"));
        // Another collection started at the same song changes Playing from.
        let mut playlist = cluster("sonos", "spotify:track:a", true, 30_000);
        playlist.player_state.mut_or_insert_default().context_uri = "spotify:playlist:b".into();
        assert!(shown.changed_elsewhere(&ClusterView::of(&playlist), "this"));
    }

    /// The first push after connecting is often already a change on another
    /// device, such as a pause on the phone, so it is news and polls.
    #[test]
    fn the_first_push_after_connecting_is_news() {
        let first = ClusterView::of(&cluster("sonos", "spotify:track:a", false, 30_000));
        assert!(ClusterView::default().changed_elsewhere(&first, "this"));
        assert_eq!(ClusterView::default().volume_only(&first), None);
    }

    /// While this device plays, its own events carry every change, so its
    /// pushes ask for no poll. Playback leaving it, or arriving, does.
    #[test]
    fn this_devices_own_playback_is_not_news_but_leaving_it_is() {
        let ours = ClusterView::of(&cluster("this", "spotify:track:a", true, 30_000));
        let next_song = ClusterView::of(&cluster("this", "spotify:track:b", true, 20_000));
        assert!(!ours.changed_elsewhere(&next_song, "this"));

        let elsewhere = ClusterView::of(&cluster("sonos", "spotify:track:b", true, 20_000));
        assert!(ours.changed_elsewhere(&elsewhere, "this"));
        assert!(elsewhere.changed_elsewhere(&ours, "this"));
    }

    /// `cluster` with its song at `position_ms` when Spotify's clock read
    /// `at_ms`.
    fn at(mut cluster: Cluster, at_ms: i64, position_ms: i64) -> Cluster {
        let state = cluster.player_state.mut_or_insert_default();
        state.timestamp = at_ms;
        state.position_as_of_timestamp = position_ms;
        cluster
    }

    /// What the interface is told for `next`, pushed after `before`: nothing,
    /// to poll (`changed`), or a `volume`.
    fn told_after(before: Cluster, next: Cluster) -> Option<&'static str> {
        use futures_util::FutureExt as _;
        let told = Arc::new(Mutex::new(Vec::new()));
        let notify: Notify = {
            let told = told.clone();
            Arc::new(move |event| {
                told.lock().unwrap().push(match event {
                    EngineEvent::RemoteChanged | EngineEvent::RemoteTakeover { .. } => "changed",
                    EngineEvent::RemoteVolume { .. } => "volume",
                    _ => "something else",
                });
            })
        };
        let updates = [before, next].into_iter().map(|cluster| {
            let mut update = ClusterUpdate::new();
            update.cluster = Some(cluster).into();
            Ok::<_, librespot_core::Error>(update)
        });
        watch_cluster(
            Box::pin(futures_util::stream::iter(updates)),
            "this".into(),
            notify,
            Arc::default(),
        )
        .now_or_never()
        .expect("both pushes are there to read");
        let told = told.lock().unwrap();
        assert_eq!(told.first(), Some(&"changed"), "the first push is news");
        assert!(told.len() <= 2, "one push tells one thing: {told:?}");
        told.get(1).copied()
    }

    /// Another app moving playback to the speaker often shows the speaker
    /// paused first. Once it plays, that is a takeover from the phone.
    #[test]
    fn a_takeover_counts_from_the_device_that_played_before_a_paused_push() {
        use futures_util::FutureExt as _;
        let told = Arc::new(Mutex::new(Vec::new()));
        let notify: Notify = {
            let told = told.clone();
            Arc::new(move |event| {
                if let EngineEvent::RemoteTakeover { from, device } = event {
                    told.lock().unwrap().push((from, device));
                }
            })
        };
        let updates = [
            cluster("phone", "spotify:track:a", true, 30_000),
            cluster("sonos", "spotify:track:a", false, 30_000),
            cluster("sonos", "spotify:track:a", true, 30_000),
        ]
        .into_iter()
        .map(|cluster| {
            let mut update = ClusterUpdate::new();
            update.cluster = Some(cluster).into();
            Ok::<_, librespot_core::Error>(update)
        });
        watch_cluster(
            Box::pin(futures_util::stream::iter(updates)),
            "this".into(),
            notify,
            Arc::default(),
        )
        .now_or_never()
        .expect("every push is there to read");
        let takeover = ("phone".to_owned(), "sonos".to_owned());
        assert_eq!(*told.lock().unwrap(), vec![takeover]);
    }

    /// #1288: a seek on the phone is news. The song playing on, a stall
    /// too short to be a seek, and a paused song staying put are not.
    #[test]
    fn a_seek_on_another_device_is_news_and_playing_on_is_not() {
        let playing = |at_ms, position_ms| {
            at(
                cluster("phone", "spotify:track:a", true, 30_000),
                at_ms,
                position_ms,
            )
        };
        let before = playing(0, 30_000);
        assert_eq!(told_after(before.clone(), playing(60_000, 90_000)), None);
        assert_eq!(told_after(before.clone(), playing(60_000, 88_500)), None);
        for sought in [playing(5_000, 95_000), playing(5_000, 0)] {
            assert_eq!(told_after(before.clone(), sought), Some("changed"));
        }

        let paused = |at_ms, position_ms| {
            at(
                cluster("phone", "spotify:track:a", false, 30_000),
                at_ms,
                position_ms,
            )
        };
        let before = paused(0, 30_000);
        assert_eq!(told_after(before.clone(), paused(60_000, 30_000)), None);
        assert_eq!(told_after(before, paused(60_000, 90_000)), Some("changed"));
    }

    /// A podcast at one and a half times its speed plays on at that speed.
    #[test]
    fn a_song_plays_on_at_the_speed_its_device_names() {
        let fast = |at_ms, position_ms| {
            let mut cluster = at(
                cluster("phone", "spotify:episode:a", true, 30_000),
                at_ms,
                position_ms,
            );
            cluster.player_state.mut_or_insert_default().playback_speed = 1.5;
            cluster
        };
        assert_eq!(told_after(fast(0, 30_000), fast(10_000, 45_000)), None);
        assert_eq!(
            told_after(fast(0, 30_000), fast(10_000, 40_000)),
            Some("changed")
        );
    }

    /// A seek waits for the poll even when a new volume comes with it, and
    /// the volume alone is still carried.
    #[test]
    fn a_seek_with_a_new_volume_is_polled() {
        let before = at(cluster("sonos", "spotify:track:a", true, 30_000), 0, 30_000);
        let louder = |at_ms, position_ms| {
            at(
                cluster("sonos", "spotify:track:a", true, 32_000),
                at_ms,
                position_ms,
            )
        };
        assert_eq!(
            told_after(before.clone(), louder(5_000, 35_000)),
            Some("volume")
        );
        assert_eq!(told_after(before, louder(5_000, 95_000)), Some("changed"));
    }

    /// This device's own seek comes with the engine's events, not a poll.
    #[test]
    fn this_devices_own_seek_is_not_news() {
        let ours = |at_ms, position_ms| {
            at(
                cluster("this", "spotify:track:a", true, 30_000),
                at_ms,
                position_ms,
            )
        };
        assert_eq!(told_after(ours(0, 30_000), ours(5_000, 95_000)), None);
    }

    /// The log says which of the ways to no lyrics it was, without the words.
    #[test]
    fn a_lyrics_answer_is_described_by_its_shape_and_never_its_words() {
        let (json, outcome) = read_lyrics(b"<html>secret</html>");
        assert!(json.is_none());
        assert_eq!(outcome, "unparseable, 19 bytes");
        assert_eq!(read_lyrics(b"").1, "unparseable, 0 bytes");

        let body = br#"{"lyrics":{"lines":[{"words":"secret"},{"words":"words"}]}}"#;
        let (json, outcome) = read_lyrics(body);
        assert!(json.is_some());
        assert_eq!(outcome, "found, 2 lines");

        let (json, outcome) = read_lyrics(b"{\"message\":\"secret\"}");
        assert!(json.is_some(), "a body the caller still gets to read");
        assert_eq!(outcome, "no lines in the answer, 20 bytes");
    }

    /// The official client's request, cover included; librespot adds its
    /// `product`, `country` and `salt` after an `&`.
    #[test]
    fn the_lyrics_request_names_the_album_cover() {
        let id = SpotifyId::from_base62("4uLU6hMCjMI75M1A2tKUQC").unwrap();
        let cover = FileId::from_raw(&[0xab; 20]);
        assert_eq!(
            lyrics_endpoint(&id, Some(&cover)),
            format!(
                "/color-lyrics/v2/track/4uLU6hMCjMI75M1A2tKUQC/image/spotify:image:{}\
                 ?format=json&vocalRemoval=false&market=from_token",
                "ab".repeat(20)
            )
        );
        assert_eq!(
            lyrics_endpoint(&id, None),
            "/color-lyrics/v2/track/4uLU6hMCjMI75M1A2tKUQC\
             ?format=json&vocalRemoval=false&market=from_token"
        );
    }
}
