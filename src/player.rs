//! Local playback: a Spotify Connect device built on librespot.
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
    ConnectConfig, LoadContextOptions, LoadRequest, LoadRequestOptions, Options, PlaybackSnapshot,
    PlayingTrack, Spirc,
};
use librespot_core::{
    FileId, SpotifyUri,
    authentication::Credentials,
    cache::Cache,
    config::{DeviceType, SessionConfig},
    error::ErrorKind,
    session::Session,
    spotify_id::SpotifyId,
};
use librespot_metadata::{
    Metadata, Track as MetadataTrack,
    audio::{AudioItem, UniqueFields},
};
use librespot_playback::{
    audio_backend::{self, Sink},
    config::{AudioFormat, Bitrate, NormalisationType, PlayerConfig, VolumeCtrl},
    mixer::{self, Mixer, MixerConfig, NoOpVolume, VolumeGetter},
    player::{Player, PlayerEvent},
};
use sha1::{Digest, Sha1};

use crate::sink::{ErrorHook, RodioSink};
use crate::vis::{AudioTap, Tapped};

#[derive(Clone, Debug)]
pub struct EngineConfig {
    pub device_name: String,
    pub bitrate_kbps: u16,
    pub normalisation: bool,
    pub autoplay: bool,
    pub gapless: bool,
    pub backend: Option<String>,
    pub audio_device: Option<String>,
    pub initial_volume: u16,
    pub credentials_dir: PathBuf,
    pub volume_dir: PathBuf,
    pub audio_cache_dir: Option<PathBuf>,
    pub audio_cache_limit: Option<u64>,
    /// Requested output buffer length in milliseconds. The custom sink uses
    /// this on Windows; native drivers choose their own period elsewhere.
    pub buffer_ms: u32,
    /// Where the samples on their way out are copied for the visualiser.
    pub tap: Arc<AudioTap>,
    /// The equalizer's settings, shared with the window that sets them.
    pub eq: crate::eq::SharedEq,
}

impl EngineConfig {
    /// A stable Connect device id derived from the name, so Spotify keeps
    /// recognising this computer across restarts.
    pub fn device_id(&self) -> String {
        hex(&Sha1::digest(self.device_name.as_bytes()))
    }

    pub fn open_cache(&self) -> Result<Cache> {
        Cache::new(
            Some(self.credentials_dir.as_path()),
            Some(self.volume_dir.as_path()),
            self.audio_cache_dir.as_deref(),
            self.audio_cache_limit,
        )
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

/// shown when Spotify will not hand over the key that decrypts a song.
const AUDIO_KEY_REFUSED: &str =
    "Spotify refused the key for this song. Wait a few minutes, then play it again";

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
    pub artists: Vec<String>,
    pub album: String,
    pub art_url: Option<String>,
    pub art_small_url: Option<String>,
    pub duration_ms: u32,
    pub is_episode: bool,
}

impl LocalTrack {
    pub fn artist_names(&self) -> String {
        self.artists.join(", ")
    }
}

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
    pub error: Option<String>,
    pub seek_sequence: u64,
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
    /// the explicit repeat preference for a load, or the current engine mode.
    pub repeat: Option<RepeatMode>,
    /// Ask librespot to follow a context with its autoplay station rather
    /// than loading that context's own queue.
    pub autoplay: bool,
}

/// what to pick up on the next session: everything Connect knew when the
/// session dropped, queue and shuffled order included, or just the song when
/// an engine is replaced on purpose.
#[derive(Clone, Debug)]
pub enum PlaybackResume {
    Session(Arc<PlaybackSnapshot>),
    Track(LoadSpec),
}

impl PlaybackResume {
    /// the same playback from where a kept player has got to by `now`.
    fn caught_up(self, now: Option<&Interrupted>) -> Self {
        let Some(now) = now else {
            return self;
        };
        match self {
            Self::Session(snapshot) => {
                Self::Session(Arc::new(snapshot.at_position(now.position_ms, now.playing)))
            }
            Self::Track(mut spec) => {
                if spec.uris.first() == Some(&now.uri) {
                    spec.position_ms = now.position_ms;
                    spec.play = now.playing;
                }
                Self::Track(spec)
            }
        }
    }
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
    Activate,
}

#[allow(clippy::large_enum_variant)]
pub enum EngineEvent {
    State(LocalState),
    SessionEnded,
}

pub type Notify = Arc<dyn Fn(EngineEvent) + Send + Sync>;

/// the parts of an engine that outlive its session. librespot's player goes
/// on with what it has already fetched when the session drops, so the next
/// engine takes it over and a short drop is not heard at all.
#[derive(Clone)]
pub struct KeptPlayer {
    player: Arc<Player>,
    mixer: Arc<dyn Mixer>,
    state: Arc<Mutex<LocalState>>,
}

impl KeptPlayer {
    pub fn stop(&self) {
        self.player.stop();
    }

    /// Pauses or plays the song while there is no session to ask; false when
    /// it has none.
    pub fn toggle(&self) -> bool {
        match self.now() {
            Some(now) if now.playing => self.player.pause(),
            Some(_) => self.player.play(),
            None => return false,
        }
        true
    }

    /// The song it still has and where that is, or `None`.
    pub fn now(&self) -> Option<Interrupted> {
        self.state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .interrupted()
    }
}

pub struct Engine {
    player: Arc<Player>,
    spirc: Arc<Spirc>,
    session: Session,
    mixer: Arc<dyn Mixer>,
    device_id: String,
    state: Arc<Mutex<LocalState>>,
    /// What was playing when the session ended on its own.
    interrupted: Arc<Mutex<Option<Interrupted>>>,
    shutting_down: Arc<std::sync::atomic::AtomicBool>,
}

impl Engine {
    /// Connects to Spotify and announces this device on Spotify Connect. A
    /// player `kept` from a dropped session plays on through this one.
    pub async fn connect(
        config: &EngineConfig,
        credentials: Credentials,
        cache: Cache,
        notify: Notify,
        kept: Option<KeptPlayer>,
    ) -> Result<Self> {
        let device_id = config.device_id();
        let session_config = SessionConfig {
            device_id: device_id.clone(),
            autoplay: Some(config.autoplay),
            ..SessionConfig::default()
        };
        let session = Session::new(session_config, Some(cache));
        let taken_over = kept.is_some();
        let KeptPlayer {
            player,
            mixer,
            state,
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
        if taken_over {
            // before Spirc's task runs, so all it loads comes through the new
            // session.
            player.set_session(session.clone());
        }

        {
            let mut current = state.lock().unwrap_or_else(|p| p.into_inner());
            current.connected = true;
            current.username = session.username();
            notify(EngineEvent::State(current.clone()));
        }

        let shutting_down = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let interrupted: Arc<Mutex<Option<Interrupted>>> = Arc::default();
        let ended_flag = Arc::clone(&shutting_down);
        let ended_notify = Arc::clone(&notify);
        let ended_state = Arc::clone(&state);
        let ended_interrupted = Arc::clone(&interrupted);
        tokio::spawn(async move {
            spirc_task.await;
            let shut_down = ended_flag.load(std::sync::atomic::Ordering::SeqCst);
            {
                let mut current = ended_state.lock().unwrap_or_else(|p| p.into_inner());
                // Kept before the state is marked stopped, so a reconnect
                // knows what to pick up.
                *ended_interrupted.lock().unwrap_or_else(|p| p.into_inner()) =
                    current.interrupted();
                session_ended(&mut current, shut_down);
                ended_notify(EngineEvent::State(current.clone()));
            }
            if !shut_down {
                ended_notify(EngineEvent::SessionEnded);
            }
        });

        Ok(Self {
            player,
            spirc: Arc::new(spirc),
            session,
            mixer,
            device_id,
            state,
            interrupted,
            shutting_down,
        })
    }

    /// A new player with the mixer, output and state it plays through.
    fn start_player(
        config: &EngineConfig,
        session: &Session,
        notify: &Notify,
    ) -> Result<KeptPlayer> {
        let player_config = PlayerConfig {
            bitrate: config.bitrate(),
            gapless: config.gapless,
            normalisation: config.normalisation,
            normalisation_type: NormalisationType::Auto,
            position_update_interval: Some(Duration::from_secs(1)),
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
        let (sink_builder, volume) =
            sink_builder(config, Arc::clone(&state), Arc::clone(notify), &mixer);
        let player = Player::new(player_config, session.clone(), volume, sink_builder);
        let events = player.get_player_event_channel();
        tokio::spawn(run_events(events, Arc::clone(&state), Arc::clone(notify)));
        Ok(KeptPlayer {
            player,
            mixer,
            state,
        })
    }

    /// The player, for the engine that replaces this one after its session
    /// dropped. `None` while the session still stands: an engine replaced on
    /// purpose has to let go of the player.
    pub fn keep_player(&self) -> Option<KeptPlayer> {
        let connected = self
            .state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .connected;
        (!connected).then(|| KeptPlayer {
            player: Arc::clone(&self.player),
            mixer: Arc::clone(&self.mixer),
            state: Arc::clone(&self.state),
        })
    }

    /// What the engine that replaces this one should pick up.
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

    /// Picks playback up, from where the song a player was kept with is now.
    pub fn resume(&self, resume: PlaybackResume, kept: Option<&KeptPlayer>) -> Result<()> {
        match resume.caught_up(kept.and_then(KeptPlayer::now).as_ref()) {
            PlaybackResume::Session(snapshot) => Ok(self.spirc.restore_playback(snapshot)?),
            PlaybackResume::Track(spec) => self.command(PlayerCommand::Load(spec)),
        }
    }

    /// What to resume after this engine is replaced: what was playing when
    /// its session ended, or what is playing now if the session still
    /// stands and the engine is being restarted anyway.
    fn interrupted(&self) -> Option<Interrupted> {
        let ended = self
            .interrupted
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take();
        ended.or_else(|| {
            self.state
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .interrupted()
        })
    }

    pub fn device_id(&self) -> &str {
        &self.device_id
    }

    /// the level this engine is heard at, kept for its replacement.
    pub(crate) fn heard(&self) -> Heard {
        Heard {
            state: Arc::clone(&self.state),
        }
    }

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
            Ok(bytes) => Ok(serde_json::from_slice(&bytes).ok()),
            // a redirect is filed under not found too; the status in the
            // error is the only thing that tells them apart.
            Err(error) if error.kind == ErrorKind::NotFound => {
                log::info!("spotify lyrics {track_uri}: not found ({error})");
                Ok(None)
            }
            Err(error) => Err(anyhow!("spotify lyrics: {error}")),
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

    /// An artist page's overview (banner, popular songs, related artists,
    /// monthly listeners) from the Pathfinder query Spotify's clients use.
    pub async fn artist_overview(
        &self,
        id: &str,
    ) -> Result<crate::artist_overview::ArtistOverview> {
        let login = self
            .session
            .login5()
            .auth_token()
            .await
            .map_err(|error| anyhow!("artist overview sign-in: {error}"))?;
        let client_token = self
            .session
            .spclient()
            .client_token()
            .await
            .map_err(|error| anyhow!("artist overview client token: {error}"))?;
        let response = reqwest::Client::new()
            .post(crate::artist_overview::ENDPOINT)
            .bearer_auth(&login.access_token)
            .header("client-token", client_token)
            .json(&crate::artist_overview::query(id))
            .timeout(std::time::Duration::from_secs(15))
            .send()
            .await?;
        let status = response.status();
        if !status.is_success() {
            return Err(anyhow!("artist overview: Spotify answered {status}"));
        }
        let body: serde_json::Value = response.json().await?;
        crate::artist_overview::parse(&body).map_err(|error| anyhow!(error))
    }

    /// The display name behind a user id, from the profile view Spotify's
    /// clients read; `None` when nothing answers.
    pub async fn user_display_name(&self, user_id: &str) -> Option<String> {
        let bytes = self
            .session
            .spclient()
            .get_user_profile(user_id, Some(0), Some(0))
            .await
            .ok()?;
        let json: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
        json.get("name")
            .and_then(|value| value.as_str())
            .map(str::to_string)
    }

    pub fn shutdown(&self) {
        self.shutting_down
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let _ = self.spirc.shutdown();
        self.player.stop();
    }

    pub fn command(&self, command: PlayerCommand) -> Result<()> {
        let spirc = &self.spirc;
        match command {
            PlayerCommand::Toggle => spirc.play_pause()?,
            PlayerCommand::Next => spirc.next()?,
            PlayerCommand::Previous => spirc.prev()?,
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
            PlayerCommand::Activate => spirc.activate()?,
            PlayerCommand::Load(spec) => {
                let playing_track = spec
                    .offset_uri
                    .clone()
                    .map(PlayingTrack::Uri)
                    .or_else(|| spec.offset_index.map(PlayingTrack::Index));
                // librespot resets repeat on load unless it is supplied.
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

/// The session is gone, but librespot's player is not: a song playing or
/// paused stays as it is for the next session, unless the end was asked for.
fn session_ended(state: &mut LocalState, shut_down: bool) {
    state.connected = false;
    if shut_down || !matches!(state.playback, Playback::Playing | Playback::Paused) {
        state.playback = Playback::Stopped;
        state.position_at = None;
    }
}

pub(crate) struct Heard {
    state: Arc<Mutex<LocalState>>,
}

impl Heard {
    pub(crate) fn level(&self) -> u16 {
        self.state.lock().unwrap_or_else(|p| p.into_inner()).volume
    }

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

/// The audio sink for a new player, and where the volume is applied.
///
/// The default is this crate's own sink, which opens the output device when
/// playback starts and reports failure instead of panicking. It also sets
/// the volume at the output rather than in the player: the player scales
/// samples before they queue in the sink, so a change there was heard only
/// once the queue had drained. librespot's other backends (PulseAudio on
/// Linux) stay available to whoever chose one in Settings, volume and all.
type SinkAndVolume = (
    Box<dyn FnOnce() -> Box<dyn Sink> + Send>,
    Box<dyn VolumeGetter + Send>,
);

fn sink_builder(
    config: &EngineConfig,
    state: Arc<Mutex<LocalState>>,
    notify: Notify,
    mixer: &Arc<dyn Mixer>,
) -> SinkAndVolume {
    let device = config.audio_device.clone();
    let buffer_ms = config.buffer_ms;
    let tap = Arc::clone(&config.tap);
    let eq = Arc::clone(&config.eq);
    let report: ErrorHook = Arc::new(move |message: String| {
        let snapshot = {
            let mut current = state.lock().unwrap_or_else(|p| p.into_inner());
            current.error = Some(message);
            current.clone()
        };
        notify(EngineEvent::State(snapshot));
    });
    if let Some(name) = config
        .backend
        .as_deref()
        .filter(|name| *name != crate::sink::NAME)
    {
        match audio_backend::find(Some(name.to_string())) {
            Some(builder) => {
                // Apply volume after the tap and limiter, so the same EQ
                // boost remains available at a quiet output level.
                let applied = mixer.get_soft_volume();
                return (
                    Box::new(move || {
                        let sink = builder(device, AudioFormat::S16);
                        Box::new(Tapped::new(sink, tap, applied, true, eq)) as Box<dyn Sink>
                    }),
                    Box::new(NoOpVolume),
                );
            }
            None => log::warn!("audio backend {name:?} is unavailable; using the default"),
        }
    }
    let volume = mixer.get_soft_volume();
    // The custom output applies volume to already queued audio. The wrapper
    // reads the same shared getter to place its limiter ceiling before it.
    let ceiling = mixer.get_soft_volume();
    (
        Box::new(move || {
            let sink = Box::new(RodioSink::new(device, report, volume, buffer_ms));
            Box::new(Tapped::new(sink, tap, ceiling, false, eq)) as Box<dyn Sink>
        }),
        Box::new(NoOpVolume),
    )
}

async fn run_events(
    mut events: tokio::sync::mpsc::UnboundedReceiver<PlayerEvent>,
    state: Arc<Mutex<LocalState>>,
    notify: Notify,
) {
    let mut play_request_id = None;
    while let Some(event) = events.recv().await {
        if let PlayerEvent::PlayRequestIdChanged {
            play_request_id: next,
        } = &event
        {
            play_request_id = Some(*next);
            continue;
        }
        if let (Some(current), Some(incoming)) = (play_request_id, event.get_play_request_id())
            && current != incoming
        {
            continue;
        }
        let snapshot = {
            let mut current = state.lock().unwrap_or_else(|p| p.into_inner());
            if apply_event(&mut current, event) {
                Some(current.clone())
            } else {
                None
            }
        };
        if let Some(snapshot) = snapshot {
            notify(EngineEvent::State(snapshot));
        }
    }
}

fn set<T: PartialEq>(target: &mut T, value: T) -> bool {
    if *target == value {
        false
    } else {
        *target = value;
        true
    }
}

fn apply_event(state: &mut LocalState, event: PlayerEvent) -> bool {
    match event {
        PlayerEvent::Stopped { .. } => {
            let mut changed = set(&mut state.playback, Playback::Stopped);
            changed |= set(&mut state.position_ms, 0);
            changed |= set(&mut state.position_at, None);
            changed
        }
        PlayerEvent::Loading { position_ms, .. } => {
            let mut changed = if state.playback == Playback::Stopped {
                set(&mut state.playback, Playback::Loading)
            } else {
                false
            };
            changed |= set(&mut state.position_ms, position_ms);
            changed |= set(&mut state.position_at, None);
            changed |= set(&mut state.error, None);
            changed
        }
        PlayerEvent::Playing { position_ms, .. } => {
            let mut changed = set(&mut state.playback, Playback::Playing);
            changed |= set(&mut state.position_ms, position_ms);
            state.position_at = Some(Instant::now());
            changed || true
        }
        PlayerEvent::Paused { position_ms, .. } => {
            let mut changed = set(&mut state.playback, Playback::Paused);
            changed |= set(&mut state.position_ms, position_ms);
            changed |= set(&mut state.position_at, None);
            changed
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
            let mut changed = set(&mut state.track, Some(local_track(&audio_item)));
            changed |= set(&mut state.error, None);
            changed
        }
        PlayerEvent::Unavailable { track_id, .. } => set(
            &mut state.error,
            Some(format!("This item isn't available: {}", track_id.to_uri())),
        ),
        // the player stops by itself after this one: Spotify refuses keys to an
        // account for a while, so the songs behind it would fare no better.
        PlayerEvent::AudioKeyUnavailable { .. } => {
            set(&mut state.error, Some(AUDIO_KEY_REFUSED.to_string()))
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
        | PlayerEvent::SessionDisconnected { .. }
        | PlayerEvent::SessionClientChanged { .. }
        | PlayerEvent::SetQueue { .. } => false,
    }
}

fn local_track(item: &AudioItem) -> LocalTrack {
    let (artists, album, is_episode) = match &item.unique_fields {
        UniqueFields::Track { artists, album, .. } => (
            artists.iter().map(|artist| artist.name.clone()).collect(),
            album.clone(),
            false,
        ),
        UniqueFields::Episode { show_name, .. } => {
            (vec![show_name.clone()], show_name.clone(), true)
        }
        UniqueFields::Local { artists, album, .. } => (
            artists.iter().cloned().collect(),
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

/// The request Spotify's own client makes for a track's lyrics, which names
/// the album cover. Every lookup without the cover came back 404, so the bare
/// path stays only for a track whose cover could not be read.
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

#[cfg(test)]
mod tests {
    use super::*;
    use librespot_core::SpotifyUri;

    fn uri() -> SpotifyUri {
        SpotifyUri::from_uri("spotify:track:14XWXWv5FoCbFzLksawpEe").unwrap()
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

    /// a refused key says why playback ended, and the stop librespot sends
    /// right behind it does not wipe that out.
    #[test]
    fn a_refused_audio_key_stops_and_says_why() {
        let mut state = LocalState {
            playback: Playback::Playing,
            ..LocalState::default()
        };
        apply_event(
            &mut state,
            PlayerEvent::AudioKeyUnavailable {
                play_request_id: 1,
                track_id: uri(),
            },
        );
        apply_event(
            &mut state,
            PlayerEvent::Stopped {
                play_request_id: 1,
                track_id: uri(),
            },
        );
        assert_eq!(state.playback, Playback::Stopped);
        assert_eq!(state.error.as_deref(), Some(AUDIO_KEY_REFUSED));
    }

    /// Spotify making this Connect device inactive must not be mistaken for
    /// the engine session ending. A later playlist load can activate the same
    /// Spirc instance; marking it disconnected makes the UI hold that load
    /// forever while waiting for a reconnect that will never happen.
    #[test]
    fn an_inactive_connect_device_keeps_its_engine_session() {
        let mut state = LocalState {
            connected: true,
            ..LocalState::default()
        };

        apply_event(
            &mut state,
            PlayerEvent::SessionDisconnected {
                connection_id: "connection".into(),
                user_name: "listener".into(),
            },
        );

        assert!(state.connected, "the Spotify session is still usable");
    }

    #[test]
    fn repeat_cycles_and_maps() {
        assert_eq!(RepeatMode::Off.next(), RepeatMode::Context);
        assert_eq!(RepeatMode::Track.next(), RepeatMode::Off);
        assert_eq!(RepeatMode::from_api("track"), RepeatMode::Track);
        assert_eq!(RepeatMode::Context.api_name(), "context");
    }

    #[test]
    fn loading_another_song_retains_repeat_with_or_without_shuffle() {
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
            .context_options(RepeatMode::Track),
            LoadContextOptions::Autoplay
        ));
    }

    #[test]
    fn device_id_is_stable_hex() {
        let config = EngineConfig {
            buffer_ms: crate::sink::DEFAULT_BUFFER_MS,
            tap: AudioTap::new(),
            eq: crate::eq::shared(),
            device_name: "Woofer".into(),
            bitrate_kbps: 320,
            normalisation: false,
            autoplay: true,
            gapless: true,
            backend: None,
            audio_device: None,
            initial_volume: 1,
            credentials_dir: PathBuf::new(),
            volume_dir: PathBuf::new(),
            audio_cache_dir: None,
            audio_cache_limit: None,
        };
        let id = config.device_id();
        assert_eq!(id.len(), 40);
        assert_eq!(id, config.device_id());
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

    #[test]
    fn a_dropped_session_keeps_the_song_and_a_shutdown_stops_it() {
        let song = |playback| LocalState {
            connected: true,
            playback,
            track: Some(LocalTrack {
                uri: "spotify:track:left".into(),
                ..LocalTrack::default()
            }),
            position_ms: 61_000,
            ..LocalState::default()
        };
        for playback in [Playback::Playing, Playback::Paused] {
            let mut dropped = song(playback);
            session_ended(&mut dropped, false);
            assert!(!dropped.connected);
            assert_eq!(dropped.playback, playback);

            let mut shut = song(playback);
            session_ended(&mut shut, true);
            assert_eq!(shut.playback, Playback::Stopped);
        }
        // a song that never started has nothing fetched to go on with.
        let mut loading = song(Playback::Loading);
        session_ended(&mut loading, false);
        assert_eq!(loading.playback, Playback::Stopped);
    }

    #[test]
    fn a_kept_song_is_picked_up_where_it_has_got_to() {
        let spec = LoadSpec {
            uris: vec!["spotify:track:left".into()],
            position_ms: 42_000,
            play: true,
            ..LoadSpec::default()
        };
        let caught_up =
            |now: Option<&Interrupted>| match PlaybackResume::Track(spec.clone()).caught_up(now) {
                PlaybackResume::Track(spec) => spec,
                PlaybackResume::Session(_) => panic!("a track pickup stays one"),
            };
        let mut now = Interrupted {
            uri: "spotify:track:left".into(),
            position_ms: 47_500,
            playing: false,
        };
        let picked = caught_up(Some(&now));
        assert_eq!((picked.position_ms, picked.play), (47_500, false));
        now.uri = "spotify:track:other".into();
        assert_eq!(caught_up(Some(&now)), spec);
        assert_eq!(caught_up(None), spec);
    }

    /// the official client's request, cover included; librespot adds its own
    /// `product`, `country` and `salt` after an `&`.
    #[test]
    fn the_lyrics_request_names_the_album_cover() {
        let id = SpotifyId::from_base62("4uLU6hMCjMI75M1A2tKUQC").unwrap();
        let cover = FileId::from_raw(&[0xab; 20]);
        assert_eq!(
            lyrics_endpoint(&id, Some(&cover)),
            format!(
                "/color-lyrics/v2/track/4uLU6hMCjMI75M1A2tKUQC/image/spotify:image:{}?format=json&vocalRemoval=false&market=from_token",
                "ab".repeat(20)
            )
        );
        assert_eq!(
            lyrics_endpoint(&id, None),
            "/color-lyrics/v2/track/4uLU6hMCjMI75M1A2tKUQC?format=json&vocalRemoval=false&market=from_token"
        );
    }
}
