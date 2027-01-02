//! Runs the shared engine and API clients for the TV interface: one request
//! in, one JSON answer out, and `state`/`session` events in between.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use futures_util::StreamExt;
use librespot_core::{
    Session,
    authentication::Credentials,
    config::{DeviceType, SessionConfig},
};
use rand::seq::SliceRandom;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::runtime::Runtime;
use tokio::sync::mpsc;

use crate::api::{ApiClient, ApiSource, NetActivity, TokenProvider, WebTokens};
use crate::auth::{PLAYBACK_CLIENT_ID, StoredToken};
use crate::credentials::{self, Lease, PLAYBACK, WEB};
use crate::demo::Demo;
use crate::eq::{EqSettings, SharedEq};
use crate::host::host;
use crate::http::Http;
use crate::items::{self, Item};
use crate::made_for_you::MadeForYou;
use crate::player::{
    Engine, EngineConfig, EngineEvent, KeptPlayer, LoadSpec, LocalState, Playback, PlaybackResume,
    PlayerCommand, RepeatMode,
};
use crate::setup::Setup;
use crate::vis::{AudioTap, LAG, WIDE_BANDS, WIDE_SAMPLES, WideAnalyser};
use crate::{catalog, device_auth, lyrics, session_reads};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
/// How long a stalled session may take to notice it was ended.
const STALL_GRACE: Duration = Duration::from_secs(5);
/// Waits between failed connections; the last repeats.
const RETRY_DELAYS: [u64; 6] = [2, 5, 15, 60, 120, 300];
/// Drops within this window count towards the next wait, so a connection
/// that keeps dropping is not hammered.
const DROP_WINDOW: Duration = Duration::from_secs(600);
/// Songs handed to Connect at once; Spotify refuses much longer lists.
const MOST_TRACKS: usize = 500;
const PAGE: u32 = 50;

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    pub device_name: String,
    pub bitrate: u16,
    pub normalisation: bool,
    pub gapless: bool,
    pub autoplay: bool,
    pub cache_mb: u64,
    pub demo: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            device_name: "Spotifast TV".into(),
            bitrate: 320,
            normalisation: true,
            gapless: true,
            autoplay: true,
            cache_mb: 256,
            demo: false,
        }
    }
}

enum Message {
    /// Sign in with these, from a phone, a QR code or storage.
    Connect(Credentials),
    /// The session of this engine ended by itself.
    Ended(u64),
    Stalled(u64),
    Reconfigure,
    SignOut,
}

/// A verified Web API sign-in.
struct Web {
    api: Arc<ApiClient>,
    user: String,
    name: String,
}

pub struct Backend {
    files: PathBuf,
    cache: PathBuf,
    config: Mutex<Config>,
    http: Http,
    messages: mpsc::UnboundedSender<Message>,
    engine: RwLock<Option<Arc<Engine>>>,
    /// Whether a playback sign-in is stored, and what the session is doing.
    session: Mutex<SessionView>,
    web: RwLock<Option<Arc<Web>>>,
    web_generation: Arc<AtomicU64>,
    made_for_you: MadeForYou,
    pairing: Mutex<Option<tokio::task::JoinHandle<()>>>,
    qr: Mutex<Option<tokio::task::JoinHandle<()>>>,
    setup: Mutex<Option<Setup>>,
    tap: Arc<AudioTap>,
    eq: SharedEq,
    demo: Option<Arc<Demo>>,
}

#[derive(Clone, Default)]
struct SessionView {
    paired: bool,
    connected: bool,
    username: String,
    error: Option<String>,
}

static RUNTIME: OnceLock<Runtime> = OnceLock::new();
static BACKEND: OnceLock<Arc<Backend>> = OnceLock::new();
static ANALYSER: Mutex<Option<WideAnalyser>> = Mutex::new(None);

pub fn emit(kind: &str, data: Value) {
    if let Some(host) = host() {
        host.event(&json!({"type": kind, "data": data}).to_string());
    }
}

/// Answers `id` later, on the runtime.
pub fn request(id: i64, method: String, args: &str) {
    let args = serde_json::from_str(args).unwrap_or(Value::Null);
    let (Some(runtime), Some(backend)) = (RUNTIME.get(), BACKEND.get()) else {
        if let Some(host) = host() {
            host.reply(id, false, "Spotifast did not start");
        }
        return;
    };
    let backend = Arc::clone(backend);
    runtime.spawn(async move {
        // A task of its own, so a panic answers the request instead of
        // leaving the interface waiting for it.
        let call = tokio::spawn(async move {
            let answer = backend.dispatch(&method, args).await;
            if let Err(error) = &answer {
                log::info!("{method}: {error:#}");
            }
            answer
        });
        let (ok, body) = match call.await {
            Ok(Ok(value)) => (true, value.to_string()),
            Ok(Err(error)) => (false, error.to_string()),
            Err(_) => (false, "Something went wrong. Try again.".into()),
        };
        if let Some(host) = host() {
            host.reply(id, ok, &body);
        }
    });
}

/// The bars for the sound leaving the speaker now; `None` at rest.
pub fn spectrum() -> Option<[f32; WIDE_BANDS]> {
    let backend = BACKEND.get()?;
    let mut analyser = ANALYSER.lock().unwrap_or_else(|p| p.into_inner());
    let analyser = analyser.get_or_insert_default();
    let levels = analyser.step(&backend.tap.window(WIDE_SAMPLES, LAG), Instant::now());
    (!analyser.settled()).then_some(levels)
}

fn field<'a>(args: &'a Value, name: &str) -> Result<&'a str> {
    args[name]
        .as_str()
        .filter(|text| !text.is_empty())
        .with_context(|| format!("missing {name}"))
}

fn strings(args: &Value, name: &str) -> Vec<String> {
    args[name]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|value| value.as_str().map(str::to_owned))
        .collect()
}

fn number(args: &Value, name: &str) -> u32 {
    args[name]
        .as_u64()
        .and_then(|value| u32::try_from(value).ok())
        .unwrap_or_default()
}

pub fn state_json(state: &LocalState) -> Value {
    let track = state.track.as_ref().map(|track| {
        json!({
            "kind": if track.is_episode { "episode" } else { "track" },
            "uri": track.uri,
            "title": track.title,
            "subtitle": track.artist_names(),
            "image": track.art_small_url.as_ref().or(track.art_url.as_ref()),
            "imageLarge": track.art_url,
            "durationMs": track.duration_ms,
            "playable": true,
            "artists": track.artists.iter().map(|artist| json!({
                "name": artist.name,
                "uri": artist.uri.clone().unwrap_or_default(),
            })).collect::<Vec<_>>(),
            "album": {"name": track.album, "uri": ""},
        })
    });
    json!({
        "track": track,
        "playing": state.playback == Playback::Playing,
        "loading": state.loading || state.playback == Playback::Loading,
        "stopped": state.playback == Playback::Stopped,
        "loadingUri": state.loading_uri,
        "positionMs": state.position_now(),
        "volume": u32::from(state.volume) * 100 / u32::from(u16::MAX),
        "shuffle": state.shuffle,
        "repeat": state.repeat.api_name(),
        "error": state.error,
        "trackSequence": state.track_sequence,
    })
}

impl Backend {
    pub fn start(files: PathBuf, cache: PathBuf, config: &str) -> Result<()> {
        if BACKEND.get().is_some() {
            return Ok(());
        }
        let config: Config = serde_json::from_str(config)?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(3)
            .enable_all()
            .build()?;
        let http = Http::new()?;
        let (messages, inbox) = mpsc::unbounded_channel();
        let tap = AudioTap::new();
        let eq = crate::eq::shared();
        let demo = config
            .demo
            .then(|| Demo::start(Arc::clone(&tap), Arc::clone(&eq)));
        let stored = (!config.demo)
            .then(|| credentials::load::<Credentials>(PLAYBACK))
            .flatten();
        let token = (!config.demo)
            .then(|| credentials::load::<StoredToken>(WEB))
            .flatten();
        let backend = Arc::new(Self {
            files,
            cache,
            config: Mutex::new(config),
            made_for_you: MadeForYou::new(http.clone()),
            http,
            messages,
            engine: RwLock::default(),
            session: Mutex::new(SessionView {
                paired: stored.is_some(),
                ..SessionView::default()
            }),
            web: RwLock::default(),
            web_generation: Arc::default(),
            pairing: Mutex::default(),
            qr: Mutex::default(),
            setup: Mutex::default(),
            tap,
            eq,
            demo,
        });
        runtime.spawn(Arc::clone(&backend).supervise(inbox));
        if let Some(stored) = stored {
            let _ = backend.messages.send(Message::Connect(stored));
        }
        if let Some(token) = token {
            runtime.spawn(Arc::clone(&backend).restore_web(token));
        }
        let _ = BACKEND.set(backend);
        let _ = RUNTIME.set(runtime);
        Ok(())
    }

    // ---- the playback session ---------------------------------------------

    /// Owns the engine: connects it, brings it back after a dropped session
    /// with the song still playing, and replaces it when settings change.
    async fn supervise(self: Arc<Self>, mut inbox: mpsc::UnboundedReceiver<Message>) {
        let mut generation = 0u64;
        let mut wanted: Option<Credentials> = None;
        let mut kept: Option<KeptPlayer> = None;
        let mut resume: Option<PlaybackResume> = None;
        let mut failures = 0usize;
        let mut drops: Vec<Instant> = Vec::new();
        let mut retry_at: Option<tokio::time::Instant> = None;
        loop {
            let message = tokio::select! {
                message = inbox.recv() => match message {
                    Some(message) => Some(message),
                    None => return,
                },
                _ = tokio::time::sleep_until(retry_at.unwrap_or_else(tokio::time::Instant::now)),
                    if retry_at.is_some() => None,
            };
            match message {
                Some(Message::Connect(credentials)) => {
                    self.drop_engine();
                    if let Some(kept) = kept.take() {
                        kept.stop();
                    }
                    resume = None;
                    failures = 0;
                    wanted = Some(credentials);
                }
                Some(Message::SignOut) => {
                    self.drop_engine();
                    if let Some(kept) = kept.take() {
                        kept.stop();
                    }
                    resume = None;
                    wanted = None;
                    retry_at = None;
                    generation += 1;
                    continue;
                }
                Some(Message::Stalled(from)) => {
                    if from == generation
                        && let Some(engine) = self.engine()
                    {
                        engine.end_stalled_session();
                        let messages = self.messages.clone();
                        tokio::spawn(async move {
                            tokio::time::sleep(STALL_GRACE).await;
                            let _ = messages.send(Message::Ended(from));
                        });
                    }
                    continue;
                }
                Some(Message::Ended(from)) => {
                    if from != generation {
                        continue;
                    }
                    let Some(engine) = self.take_engine() else {
                        continue;
                    };
                    resume = engine.resume_point();
                    kept = Some(engine.keep_player());
                    engine.close_session();
                    self.show_session(|view| view.connected = false);
                    drops.retain(|at| at.elapsed() < DROP_WINDOW);
                    let wait = match drops.len() {
                        0 => 0,
                        count => RETRY_DELAYS[(count - 1).min(RETRY_DELAYS.len() - 1)],
                    };
                    drops.push(Instant::now());
                    generation += 1;
                    retry_at = Some(tokio::time::Instant::now() + Duration::from_secs(wait));
                    continue;
                }
                Some(Message::Reconfigure) => {
                    let Some(engine) = self.take_engine() else {
                        // The attempt under way, or the next, reads the new
                        // configuration when it starts.
                        continue;
                    };
                    resume = engine.resume_point();
                    engine.shutdown();
                    self.show_session(|view| view.connected = false);
                }
                None => {}
            }
            retry_at = None;
            let Some(credentials) = wanted.clone() else {
                continue;
            };
            generation += 1;
            match self.connect(credentials, kept.clone(), generation).await {
                Ok(engine) => {
                    failures = 0;
                    if let Some(reusable) = engine.credentials() {
                        wanted = Some(reusable.clone());
                        let saved = tokio::task::spawn_blocking(move || {
                            credentials::save(PLAYBACK, &reusable)
                        })
                        .await;
                        if let Ok(Err(error)) = saved {
                            emit("notice", json!(error.to_string()));
                        }
                    }
                    if kept.take().is_some_and(|kept| !kept.has_song()) {
                        resume = None;
                    }
                    if let Some(resume) = resume.take()
                        && let Err(error) = engine.resume(resume)
                    {
                        log::warn!("could not pick the song up again: {error:#}");
                        engine.abandon_reload();
                    }
                    let username = engine.session().username();
                    *self.engine.write().unwrap_or_else(|p| p.into_inner()) =
                        Some(Arc::new(engine));
                    self.show_session(|view| {
                        *view = SessionView {
                            paired: true,
                            connected: true,
                            username,
                            error: None,
                        };
                    });
                }
                Err(error) => {
                    let text = format!("{error:#}");
                    log::error!("engine connect failed: {text}");
                    let lower = text.to_lowercase();
                    if lower.contains("bad credentials") || lower.contains("badcredentials") {
                        wanted = None;
                        credentials::delete(PLAYBACK);
                        self.show_session(|view| {
                            *view = SessionView {
                                error: Some(
                                    "Spotify no longer accepts this TV's sign-in. Pair it again."
                                        .into(),
                                ),
                                ..SessionView::default()
                            };
                        });
                        continue;
                    }
                    // Spotify was reached, so trying again changes nothing.
                    if lower.contains("login request was denied") {
                        wanted = None;
                        self.show_session(|view| {
                            *view = SessionView {
                                error: Some(
                                    "Spotify didn't accept that sign-in. Try a new code.".into(),
                                ),
                                ..SessionView::default()
                            };
                        });
                        continue;
                    }
                    let premium = lower.contains("premium");
                    self.show_session(|view| {
                        view.connected = false;
                        view.error = Some(if premium {
                            "Spotify Premium is required to play music here.".into()
                        } else {
                            "Can't reach Spotify. Trying again…".into()
                        });
                    });
                    if premium {
                        wanted = None;
                        continue;
                    }
                    let wait = RETRY_DELAYS[failures.min(RETRY_DELAYS.len() - 1)];
                    failures += 1;
                    retry_at = Some(tokio::time::Instant::now() + Duration::from_secs(wait));
                }
            }
        }
    }

    async fn connect(
        &self,
        credentials: Credentials,
        kept: Option<KeptPlayer>,
        generation: u64,
    ) -> Result<Engine> {
        let config = self.engine_config();
        let cache = config.open_cache()?;
        let messages = self.messages.clone();
        let notify = Arc::new(move |event: EngineEvent| match event {
            EngineEvent::State(state) => emit("state", state_json(&state)),
            EngineEvent::SessionEnded => {
                let _ = messages.send(Message::Ended(generation));
            }
            EngineEvent::Stalled => {
                let _ = messages.send(Message::Stalled(generation));
            }
            EngineEvent::LocalHistory(_) => emit("queue", Value::Null),
            EngineEvent::RemoteChanged | EngineEvent::RemoteTakeover { .. } => {
                emit("remote", Value::Null);
            }
            EngineEvent::AudioDevice { .. } | EngineEvent::RemoteVolume { .. } => {}
        });
        tokio::time::timeout(
            CONNECT_TIMEOUT,
            Engine::connect(&config, None, credentials, cache, notify, kept),
        )
        .await
        .context("connecting to Spotify timed out")?
    }

    fn engine_config(&self) -> EngineConfig {
        let config = self.config();
        EngineConfig {
            device_name: config.device_name,
            bitrate_kbps: config.bitrate,
            normalisation: config.normalisation,
            autoplay: config.autoplay,
            gapless: config.gapless,
            audio_device: None,
            // The remote's volume keys drive the TV; this stays out of the way.
            initial_volume: u16::MAX,
            volume_dir: self.files.join("volume"),
            audio_cache_dir: (config.cache_mb > 0).then(|| self.cache.join("audio")),
            audio_cache_limit: Some(config.cache_mb * 1024 * 1024),
            buffer_ms: 200,
            tap: Arc::clone(&self.tap),
            eq: Arc::clone(&self.eq),
            proxy: crate::settings::ProxyConfig::Off,
            local_files: None,
        }
    }

    fn config(&self) -> Config {
        self.config
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    fn engine(&self) -> Option<Arc<Engine>> {
        self.engine
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    fn take_engine(&self) -> Option<Arc<Engine>> {
        self.engine
            .write()
            .unwrap_or_else(|p| p.into_inner())
            .take()
    }

    fn drop_engine(&self) {
        if let Some(engine) = self.take_engine() {
            engine.shutdown();
        }
    }

    fn need_engine(&self) -> Result<Arc<Engine>> {
        self.engine().ok_or_else(|| {
            anyhow!(if self.view().paired {
                "Still connecting to Spotify. Try again in a moment."
            } else {
                "Pair this TV with Spotify first."
            })
        })
    }

    fn need_session(&self) -> Result<Session> {
        Ok(self.need_engine()?.session().clone())
    }

    fn view(&self) -> SessionView {
        self.session
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    fn show_session(&self, change: impl FnOnce(&mut SessionView)) {
        change(&mut self.session.lock().unwrap_or_else(|p| p.into_inner()));
        emit("session", self.status());
    }

    fn status(&self) -> Value {
        if self.demo.is_some() {
            return json!({
                "paired": true, "connected": true, "username": "demo",
                "web": true, "webName": "Demo", "demo": true,
            });
        }
        let view = self.view();
        let web = self.web();
        json!({
            "paired": view.paired,
            "connected": view.connected,
            "username": view.username,
            "error": view.error,
            "web": web.is_some(),
            "webName": web.map(|web| web.name.clone()),
            "demo": false,
        })
    }

    // ---- pairing ----------------------------------------------------------

    /// Shows this TV in the Spotify app of every phone on the network until
    /// one of them picks it and hands over a sign-in.
    fn start_pairing(self: &Arc<Self>) -> Result<Value> {
        let config = self.engine_config();
        let mut slot = self.pairing.lock().unwrap_or_else(|p| p.into_inner());
        if slot.as_ref().is_none_or(|task| task.is_finished()) {
            let mut discovery = librespot_discovery::Discovery::builder(
                config.device_id(),
                PLAYBACK_CLIENT_ID.into(),
            )
            .name(config.device_name.clone())
            .device_type(DeviceType::Tv)
            .launch()
            .map_err(|error| anyhow!("This TV can't be shown on your network: {error}"))?;
            let messages = self.messages.clone();
            *slot = Some(tokio::spawn(async move {
                if let Some(credentials) = discovery.next().await {
                    emit("pairing", json!("connecting"));
                    let _ = messages.send(Message::Connect(credentials));
                    // The phone reads the answer to its request first.
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }
                discovery.shutdown().await;
            }));
        }
        Ok(json!({"name": config.device_name}))
    }

    /// A QR code to sign in with. Emits `qr` when it is used up, so the
    /// screen can show a new one.
    async fn start_qr(&self) -> Result<Value> {
        let http = self.http.client().map_err(anyhow::Error::msg)?;
        let pending = device_auth::begin(&http).await?;
        let answer = json!({
            "url": pending.url(),
            "address": pending.verification_uri.trim_start_matches("https://"),
            "code": pending.user_code,
        });
        let messages = self.messages.clone();
        let task = tokio::spawn(async move {
            match device_auth::wait(&http, &pending).await {
                Ok(token) => {
                    emit("pairing", json!("connecting"));
                    let _ = messages.send(Message::Connect(Credentials::with_access_token(token)));
                }
                Err(error) => emit("qr", json!(error.to_string())),
            }
        });
        let old = self
            .qr
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .replace(task);
        if let Some(old) = old {
            old.abort();
        }
        Ok(answer)
    }

    fn stop_pairing(&self) {
        if let Some(qr) = self.qr.lock().unwrap_or_else(|p| p.into_inner()).take() {
            qr.abort();
        }
        let task = self
            .pairing
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take();
        if let Some(task) = task {
            task.abort();
        }
    }

    // ---- the Web API sign-in ----------------------------------------------

    fn web(&self) -> Option<Arc<Web>> {
        self.web.read().unwrap_or_else(|p| p.into_inner()).clone()
    }

    fn need_web(&self) -> Result<Arc<ApiClient>> {
        self.web()
            .map(|web| Arc::clone(&web.api))
            .context("This needs your Spotify Client ID. Add it under Settings → Account.")
    }

    /// Makes `token` the Web API sign-in once Spotify has named its account.
    pub async fn adopt_web(&self, token: StoredToken) -> Result<()> {
        let lease = Lease::next(&self.web_generation);
        let tokens = WebTokens::new(
            self.http.clone(),
            token,
            lease.clone(),
            ApiSource::Personal,
            Arc::new(|error| emit("notice", json!(error.to_string()))),
        );
        // A personal app gets at most ten results per request.
        let api = ApiClient::new(
            self.http.clone(),
            Arc::new(NetActivity::default()),
            10,
            10,
            ApiSource::Personal,
        );
        api.set_token_provider(Some(TokenProvider::Web(Arc::clone(&tokens))));
        let user = api.me().await?;
        let paired = self.view().username;
        if !paired.is_empty() && paired != user.id {
            bail!("That is a different Spotify account from the one paired with this TV.");
        }
        if !lease.current() {
            bail!("The sign-in was replaced.");
        }
        if let Err(error) = tokens.remember().await {
            emit("notice", json!(error.to_string()));
        }
        let name = user.display_name.clone().unwrap_or_else(|| user.id.clone());
        *self.web.write().unwrap_or_else(|p| p.into_inner()) = Some(Arc::new(Web {
            api: Arc::new(api),
            user: user.id,
            name,
        }));
        emit("session", self.status());
        Ok(())
    }

    async fn restore_web(self: Arc<Self>, token: StoredToken) {
        for wait in RETRY_DELAYS {
            match self.adopt_web(token.clone()).await {
                Ok(()) => return,
                Err(error) => {
                    log::warn!("Web API sign-in not restored: {error:#}");
                    let expired =
                        error
                            .downcast_ref::<crate::api::ApiError>()
                            .is_some_and(|error| {
                                matches!(error, crate::api::ApiError::SignInExpired { .. })
                            });
                    if expired {
                        credentials::delete(WEB);
                        emit(
                            "notice",
                            json!("Your Client ID sign-in expired. Add it again in Settings."),
                        );
                        return;
                    }
                }
            }
            tokio::time::sleep(Duration::from_secs(wait)).await;
        }
    }

    fn sign_out_web(&self) {
        self.web_generation.fetch_add(1, Ordering::SeqCst);
        *self.web.write().unwrap_or_else(|p| p.into_inner()) = None;
        credentials::delete(WEB);
    }

    pub fn http(&self) -> &Http {
        &self.http
    }

    // ---- requests ---------------------------------------------------------

    async fn dispatch(self: &Arc<Self>, method: &str, args: Value) -> Result<Value> {
        match method {
            "status" => return Ok(self.status()),
            "eq" => {
                let bands = args["bands"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or_default();
                let mut settings = EqSettings {
                    on: args["on"].as_bool().unwrap_or(false),
                    preamp_db: args["preamp"].as_f64().unwrap_or(0.0) as f32,
                    mono: args["mono"].as_bool().unwrap_or(false),
                    ..EqSettings::default()
                };
                for (band, value) in settings.bands_db.iter_mut().zip(bands) {
                    *band = value.as_f64().unwrap_or(0.0) as f32;
                }
                *self.eq.lock().unwrap_or_else(|p| p.into_inner()) = settings.clamped();
                return Ok(Value::Null);
            }
            "eqPresets" => {
                return Ok(crate::eq::PRESETS
                    .iter()
                    .map(|preset| json!({"name": preset.name, "bands": preset.bands_db}))
                    .collect());
            }
            "qr" => return qr(field(&args, "text")?),
            _ => {}
        }
        if let Some(demo) = &self.demo {
            return demo.dispatch(method, &args);
        }
        match method {
            "configure" => {
                let config: Config = serde_json::from_value(args)?;
                let changed = {
                    let mut current = self.config.lock().unwrap_or_else(|p| p.into_inner());
                    std::mem::replace(&mut *current, config.clone()) != config
                };
                if changed {
                    let _ = self.messages.send(Message::Reconfigure);
                }
                Ok(Value::Null)
            }
            "pairStart" => self.start_pairing(),
            "qrStart" => self.start_qr().await,
            "pairStop" => {
                self.stop_pairing();
                Ok(Value::Null)
            }
            "setupStart" => {
                // Dropping the old page first frees its port.
                let old = self.setup.lock().unwrap_or_else(|p| p.into_inner()).take();
                if let Some(old) = old {
                    old.stop().await;
                }
                let setup = Setup::start(Arc::clone(self)).await?;
                let answer =
                    json!({"url": setup.url, "address": setup.address, "code": setup.code});
                *self.setup.lock().unwrap_or_else(|p| p.into_inner()) = Some(setup);
                Ok(answer)
            }
            "setupStop" => {
                let setup = self.setup.lock().unwrap_or_else(|p| p.into_inner()).take();
                if let Some(setup) = setup {
                    setup.stop().await;
                }
                Ok(Value::Null)
            }
            "signOutWeb" => {
                self.sign_out_web();
                emit("session", self.status());
                Ok(Value::Null)
            }
            "signOut" => {
                self.sign_out_web();
                credentials::delete(PLAYBACK);
                let _ = self.messages.send(Message::SignOut);
                self.show_session(|view| *view = SessionView::default());
                Ok(Value::Null)
            }
            "hello" => Ok(Value::Null),
            // Whether Spotify has refused a song's key and is being given time.
            "throttled" => {
                Ok(json!(self.engine().is_some_and(|engine| {
                    engine.session().audio_key().is_backing_off()
                })))
            }
            "details" => {
                let songs = catalog::songs(&self.need_session()?, &strings(&args, "uris")).await;
                Ok(json!(songs))
            }
            "play" => self.play(&args).await,
            "command" => self.command(&args),
            "queue" => self.queue().await,
            "home" => self.home(field(&args, "section")?, &args).await,
            "library" => self.library(field(&args, "kind")?, &args).await,
            "open" => {
                self.open(field(&args, "uri")?, number(&args, "offset"))
                    .await
            }
            "radio" => {
                let seed = field(&args, "uri")?;
                let station =
                    crate::util::station_uri(seed).context("Spotify has no radio for this")?;
                let tracks = session_reads::station(&self.need_session()?, &station).await?;
                Ok(
                    json!({"uri": station, "items": tracks.iter().map(items::track).collect::<Vec<_>>()}),
                )
            }
            "search" => self.search(field(&args, "query")?).await,
            "lyrics" => self.lyrics(&args).await,
            "saved" => self.is_saved(&strings(&args, "uris")).await,
            "save" => {
                let uri = field(&args, "uri")?;
                let on = args["saved"].as_bool().unwrap_or(true);
                catalog::set_saved(&self.need_session()?, uri, on).await?;
                Ok(json!(on))
            }
            "devices" => {
                let devices = self.need_web()?.devices().await?;
                Ok(serde_json::to_value(devices)?)
            }
            "transfer" => {
                let api = self.need_web()?;
                api.transfer(field(&args, "id")?, true).await?;
                Ok(Value::Null)
            }
            _ => bail!("unknown request {method}"),
        }
    }

    async fn play(&self, args: &Value) -> Result<Value> {
        let engine = self.need_engine()?;
        let mut spec = LoadSpec {
            context_uri: args["context"].as_str().map(|context| {
                // The interface's own name for Liked Songs.
                if context == "spotify:collection" {
                    crate::link::liked_songs_uri(&engine.session().username())
                } else {
                    context.to_owned()
                }
            }),
            uris: strings(args, "uris"),
            offset_uri: args["offsetUri"].as_str().map(str::to_owned),
            position_ms: number(args, "positionMs"),
            play: true,
            shuffle: args["shuffle"].as_bool(),
            ..LoadSpec::default()
        };
        // Every song once, in an order of our own, instead of Spotify's
        // shuffle, which favours some songs over others.
        // An artist's whole catalogue is known only to Spotify's.
        let artist = spec.context_uri.as_deref().and_then(crate::util::uri_kind) == Some("artist");
        if args["trueShuffle"].as_bool() == Some(true) && !artist {
            if let Some(context) = spec.context_uri.take() {
                spec.uris = self.all_songs(engine.session(), &context).await?;
            }
            spec.uris.shuffle(&mut rand::rng());
            spec.shuffle = Some(false);
        }
        if spec.context_uri.is_none() {
            spec.uris.truncate(MOST_TRACKS);
            if spec.uris.is_empty() {
                bail!("There is nothing to play here.");
            }
        }
        engine.command(PlayerCommand::Load(spec))?;
        Ok(Value::Null)
    }

    /// Every song URI of a playlist, album or Liked Songs.
    async fn all_songs(&self, session: &Session, context: &str) -> Result<Vec<String>> {
        if context.ends_with(":collection") {
            return catalog::saved(session, "track").await;
        }
        let id = crate::util::uri_id(context).context("no id")?;
        match crate::util::uri_kind(context) {
            Some("playlist") => {
                let mut uris = Vec::new();
                let mut offset = 0;
                loop {
                    let page = session_reads::sample(session, id, offset, 500)
                        .await
                        .map_err(catalog::failure)?;
                    let next = page.next_offset();
                    uris.extend(
                        page.items
                            .iter()
                            .filter_map(|row| row.playable())
                            .map(|item| item.uri().to_owned()),
                    );
                    match next {
                        Some(next) if next > offset => offset = next,
                        _ => return Ok(uris),
                    }
                }
            }
            Some("album") => {
                let (_, songs) = catalog::album(session, context).await?;
                Ok(songs.into_iter().map(|song| song.uri).collect())
            }
            Some("artist") => {
                let songs = session_reads::artist_top_tracks(session, id)
                    .await
                    .map_err(catalog::failure)?;
                Ok(songs.into_iter().map(|song| song.uri).collect())
            }
            _ => bail!("This can't be shuffled."),
        }
    }

    fn command(&self, args: &Value) -> Result<Value> {
        let engine = self.need_engine()?;
        let value = &args["value"];
        // Several skips in one go: each one drops the load before it ahead of
        // its key request, so Spotify is asked only for the song landed on.
        if args["name"] == "next" {
            for _ in 0..number(args, "value").clamp(1, 50) {
                engine.command(PlayerCommand::Next)?;
            }
            return Ok(Value::Null);
        }
        engine.command(match field(args, "name")? {
            "toggle" => PlayerCommand::Toggle,
            "previous" => PlayerCommand::Previous,
            "seek" => PlayerCommand::Seek(number(args, "value")),
            "shuffle" => PlayerCommand::Shuffle(value.as_bool().unwrap_or(false)),
            "repeat" => {
                PlayerCommand::Repeat(RepeatMode::from_api(value.as_str().unwrap_or("off")))
            }
            "volume" => PlayerCommand::Volume(
                (number(args, "value").min(100) * u32::from(u16::MAX) / 100) as u16,
            ),
            "enqueue" => PlayerCommand::AddToQueue(field(args, "value")?.to_owned()),
            "unqueue" => PlayerCommand::RemoveNextTrack {
                index: number(args, "index") as usize,
                uri: field(args, "value")?.to_owned(),
            },
            "clearQueue" => PlayerCommand::ClearQueue,
            "transferHere" => PlayerCommand::Transfer,
            name => bail!("unknown command {name}"),
        })?;
        Ok(Value::Null)
    }

    async fn queue(&self) -> Result<Value> {
        let engine = self.need_engine()?;
        let (context, next) = engine.upcoming();
        let uris: Vec<String> = next.iter().take(60).map(|(uri, _)| uri.clone()).collect();
        let songs = catalog::songs(engine.session(), &uris).await;
        // Rows Spotify had no details for are left out, so each keeps the
        // engine's own index, which removing it needs.
        let mut songs = songs.into_iter().peekable();
        let mut rows = Vec::new();
        for (index, (uri, queued)) in next.iter().take(60).enumerate() {
            if let Some(mut song) = songs.next_if(|song| song.uri == *uri) {
                song.queued = *queued;
                rows.push(json!({"index": index, "item": song}));
            }
        }
        Ok(json!({"context": context, "rows": rows}))
    }

    async fn home(&self, section: &str, args: &Value) -> Result<Value> {
        let cards: Vec<Item> = match section {
            "recent" => {
                let history = self.need_web()?.recently_played(50, None, None).await?;
                let mut seen = std::collections::HashSet::new();
                history
                    .items
                    .iter()
                    .filter(|row| seen.insert(row.track.uri.clone()))
                    .take(20)
                    .map(|row| items::track(&row.track))
                    .collect()
            }
            "madeForYou" | "topMixes" => {
                let api = self.need_web()?;
                let force = args["refresh"].as_bool().unwrap_or(false);
                let shelves = self
                    .made_for_you
                    .load(&self.need_session()?, force, || async move {
                        api.home_context_token().await
                    })
                    .await?;
                let shelf = if section == "topMixes" {
                    shelves.top_mixes?
                } else {
                    shelves.made_for_you
                };
                shelf.iter().map(items::playlist).collect()
            }
            "topTracks" => {
                let page = self.need_web()?.top_tracks("short_term", 20, 0).await?;
                page.items.iter().map(items::track).collect()
            }
            "topArtists" => {
                let page = self.need_web()?.top_artists("medium_term", 20).await?;
                page.items.iter().map(items::artist).collect()
            }
            _ => bail!("unknown section {section}"),
        };
        Ok(json!(cards))
    }

    async fn library(&self, kind: &str, args: &Value) -> Result<Value> {
        let session = self.need_session()?;
        if kind == "playlists" {
            let playlists = session_reads::library(&session)
                .await
                .map_err(catalog::failure)?;
            let cards: Vec<Item> = playlists.iter().map(items::playlist).collect();
            return Ok(json!({"items": cards, "total": cards.len(), "next": null}));
        }
        let uris = catalog::saved(
            &session,
            match kind {
                "songs" => "track",
                "albums" => "album",
                "artists" => "artist",
                _ => bail!("unknown library {kind}"),
            },
        )
        .await?;
        let offset = number(args, "offset") as usize;
        let size = if kind == "songs" { PAGE as usize } else { 30 };
        let page = uris
            .get(offset..uris.len().min(offset + size))
            .unwrap_or_default();
        let rows = if kind == "songs" {
            catalog::songs(&session, page).await
        } else {
            catalog::cards(&session, page).await
        };
        if rows.is_empty() && !page.is_empty() {
            bail!("Spotify didn't answer. Try again.");
        }
        let next = offset + page.len();
        Ok(json!({
            "items": rows,
            "total": uris.len(),
            "next": (next < uris.len()).then_some(next),
            "uri": crate::link::liked_songs_uri(&session.username()),
        }))
    }

    async fn open(&self, uri: &str, offset: u32) -> Result<Value> {
        let session = self.need_session()?;
        let id = crate::util::uri_id(uri).context("no id")?;
        match crate::util::uri_kind(uri) {
            Some("playlist") => {
                let rows = session_reads::items(&session, id, offset, PAGE);
                let (header, page) = if offset == 0 {
                    let (header, page) = tokio::join!(session_reads::playlist(&session, id), rows);
                    (Some(header.map_err(catalog::failure)?), page)
                } else {
                    (None, rows.await)
                };
                let page = page.map_err(catalog::failure)?;
                let rows = page.items.iter().filter_map(|row| row.playable());
                Ok(json!({
                    "header": header.as_ref().map(items::playlist),
                    "description": header.as_ref().and_then(|header| header.description.clone()),
                    "items": rows.map(items::playable).collect::<Vec<_>>(),
                    "total": page.total,
                    "next": page.next_offset(),
                }))
            }
            Some("album") => {
                let (header, songs) = catalog::album(&session, uri).await?;
                Ok(json!({"header": header, "total": songs.len(), "items": songs, "next": null}))
            }
            Some("artist") => {
                let page = catalog::artist(&session, uri).await?;
                Ok(json!({
                    "header": page.artist,
                    "total": page.top.len(),
                    "items": page.top,
                    "next": null,
                    "shelves": [
                        {"id": "albums", "items": page.albums},
                        {"id": "singles", "items": page.singles},
                        {"id": "related", "items": page.related},
                    ],
                }))
            }
            Some("show") => {
                let api = self.need_web()?;
                let episodes = api.show_episodes(id, offset, PAGE).await?;
                let show = api.show(id).await?;
                let header = items::show(&show);
                let next = episodes.next_offset();
                let rows = episodes.items.iter().map(|episode| {
                    let mut row = items::episode(episode);
                    row.subtitle = show.name.clone();
                    row
                });
                Ok(json!({
                    "header": header,
                    "items": rows.collect::<Vec<_>>(),
                    "total": episodes.total,
                    "next": next,
                }))
            }
            _ => bail!("This can't be opened here."),
        }
    }

    async fn search(&self, query: &str) -> Result<Value> {
        let api = self.need_web()?;
        let found = api
            .search(query, &["track", "artist", "album", "playlist", "show"])
            .await?;
        fn shelf<T>(page: Option<crate::api::models::Page<T>>, card: fn(&T) -> Item) -> Vec<Item> {
            page.iter().flat_map(|page| &page.items).map(card).collect()
        }
        Ok(json!([
            {"id": "songs", "items": shelf(found.tracks, items::track)},
            {"id": "artists", "items": shelf(found.artists, items::artist)},
            {"id": "albums", "items": shelf(found.albums, items::album)},
            {"id": "playlists", "items": shelf(found.playlists, items::playlist)},
            {"id": "shows", "items": shelf(found.shows, items::show)},
        ]))
    }

    /// Spotify's own lyrics first, then LRCLIB's, as on the desktop.
    async fn lyrics(&self, args: &Value) -> Result<Value> {
        let uri = field(args, "uri")?;
        if let Some(engine) = self.engine()
            && let Ok(Some(answer)) = engine.lyrics_json(uri).await
            && let Some(found) = lyrics::from_spotify(&answer)
        {
            return Ok(lyrics_json(&found, "Spotify"));
        }
        let query = lyrics::Query {
            artist: args["artist"].as_str().unwrap_or_default().to_owned(),
            title: args["title"].as_str().unwrap_or_default().to_owned(),
            album: args["album"].as_str().unwrap_or_default().to_owned(),
            duration_ms: number(args, "durationMs"),
        };
        let client = self.http.client().map_err(anyhow::Error::msg)?;
        let found = lyrics::fetch(&client, &self.cache.join("lyrics"), &query).await?;
        Ok(found.map_or(Value::Null, |found| lyrics_json(&found, "LRCLIB")))
    }

    async fn is_saved(&self, uris: &[String]) -> Result<Value> {
        let Some(first) = uris.first() else {
            return Ok(json!([]));
        };
        if let Some(web) = self.web()
            && let Ok(saved) = web.api.contains(uris).await
        {
            return Ok(json!(saved));
        }
        let kind = crate::util::uri_kind(first).unwrap_or("track");
        let saved = catalog::saved(&self.need_session()?, kind).await?;
        Ok(uris.iter().map(|uri| saved.contains(uri)).collect())
    }
}

fn lyrics_json(found: &lyrics::Lyrics, source: &str) -> Value {
    json!({
        "synced": found.synced,
        "instrumental": found.instrumental,
        "source": source,
        "lines": found.lines.iter().map(|line| json!({
            "at": line.at_ms,
            "text": line.text,
        })).collect::<Vec<_>>(),
    })
}

/// A QR code as its width and a string of 0 and 1.
fn qr(text: &str) -> Result<Value> {
    let code = qrcode::QrCode::new(text.as_bytes())?;
    let cells: String = code
        .to_colors()
        .iter()
        .map(|cell| {
            if *cell == qrcode::Color::Dark {
                '1'
            } else {
                '0'
            }
        })
        .collect();
    Ok(json!({"width": code.width(), "cells": cells}))
}
