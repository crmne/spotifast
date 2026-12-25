//! The bridge between the interface thread and everything asynchronous.
//!
//! egui runs on the main thread and must never block. A dedicated tokio
//! runtime hosts the librespot engine, the Web API client, sign-in, and
//! artwork fetches; the two sides talk through channels. Every event wakes
//! the interface with `request_repaint`, so the app stays event-driven and
//! idle when nothing is happening.

use std::sync::Arc;
use std::time::{Duration, Instant};

use librespot_core::authentication::Credentials;
use tokio::sync::{mpsc, watch};

use crate::api::models::*;
use crate::api::{
    AccountId, ApiError, ApiGateway, ApiSource, NetActivity, Operation, PlayRequest, PlaylistId,
    SessionState, TokenProvider, WebTokens,
};
use crate::images::{ArtLoader, accent_color};
use crate::paths::AppDirs;
use crate::player::{
    Engine, EngineConfig, EngineEvent, Heard, KeptPlayer, LocalState, PlaybackResume, PlayerCommand,
};

pub type ApiResult<T> = Result<T, ApiError>;

/// librespot tries several access points in turn, each with its own timeout,
/// and still has to log in after that.
const ENGINE_CONNECT_TIMEOUT: Duration = Duration::from_secs(75);
const PREMIUM_NEEDED: &str = "Playing music needs Spotify Premium.";
pub const PLAYLIST_PAGE_SIZE: u32 = 50;

// librespot needs the verified account name alongside the streaming token.
fn playback_credentials(account: Option<AccountId>, access_token: String) -> Option<Credentials> {
    let account = account.filter(|account| !account.as_str().is_empty())?;
    Some(Credentials {
        username: Some(account.as_str().to_string()),
        auth_type:
            librespot_protocol::authentication::AuthenticationType::AUTHENTICATION_SPOTIFY_TOKEN,
        auth_data: access_token.into_bytes(),
    })
}

#[cfg(test)]
mod playback_authorization_tests {
    use super::*;

    #[test]
    fn streaming_tokens_require_a_verified_account() {
        assert!(playback_credentials(None, "token".into()).is_none());
        assert!(playback_credentials(Some(AccountId::new("")), "token".into()).is_none());
        let credentials =
            playback_credentials(Some(AccountId::new("listener")), "token".into()).unwrap();
        assert_eq!(credentials.username.as_deref(), Some("listener"));
        assert_eq!(credentials.auth_data, b"token");
        assert_eq!(
            credentials.auth_type,
            librespot_protocol::authentication::AuthenticationType::AUTHENTICATION_SPOTIFY_TOKEN
        );
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum AuthStatus {
    Starting,
    SignedOut,
    WaitingForBrowser { url: String },
    Connecting,
    Connected { username: String },
    Failed(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemoteAction {
    Play,
    Pause,
    Next,
    Previous,
    Seek,
    Volume,
    Shuffle,
    Repeat,
}

#[derive(Clone, Debug)]
pub enum ApiRequest {
    Devices,
    PlaybackState {
        seq: u64,
    },
    Queue,
    RecentlyPlayed {
        generation: u64,
    },
    TopTracks {
        offset: u32,
        full: bool,
        generation: u64,
    },
    TopArtists {
        generation: u64,
    },
    Recommendations {
        seed_tracks: Vec<String>,
        seed_artists: Vec<String>,
        generation: u64,
    },
    Discover {
        term: String,
        generation: u64,
    },
    MyPlaylists {
        offset: u32,
    },
    Playlist {
        id: String,
        generation: u64,
    },
    PlaylistItems {
        id: String,
        offset: u32,
        generation: u64,
    },
    /// A slice of a playlist read only for who added its songs; the rows
    /// on screen stay untouched.
    PlaylistSample {
        id: String,
        offset: u32,
        generation: u64,
    },
    CreatePlaylist {
        name: String,
        public: bool,
        description: String,
    },
    UpdatePlaylist {
        id: String,
        name: Option<String>,
        description: Option<String>,
        public: Option<bool>,
    },
    AddToPlaylist {
        playlist_id: String,
        playlist_name: String,
        uris: Vec<String>,
    },
    /// Puts removed songs back, each at the position it held.
    RestoreToPlaylist {
        playlist_id: String,
        entries: Vec<(u32, String)>,
    },
    RemoveFromPlaylist {
        playlist_id: String,
        uris: Vec<String>,
        snapshot_id: Option<String>,
    },
    ReorderPlaylist {
        playlist_id: String,
        range_start: u32,
        insert_before: u32,
        snapshot_id: Option<String>,
    },
    FollowPlaylist {
        id: String,
        follow: bool,
    },
    SavedTracks {
        offset: u32,
    },
    SavedAlbums {
        offset: u32,
    },
    FollowedArtists {
        after: Option<String>,
    },
    SavedShows {
        offset: u32,
    },
    SavedEpisodes {
        offset: u32,
    },
    SetSaved {
        uris: Vec<String>,
        saved: bool,
    },
    Contains {
        uris: Vec<String>,
    },
    Search {
        query: String,
        serial: u64,
    },
    Artist {
        id: String,
    },
    ArtistTopTracks {
        id: String,
    },
    ArtistAlbums {
        id: String,
        groups: String,
        offset: u32,
    },
    RelatedArtists {
        id: String,
    },
    Album {
        id: String,
    },
    AlbumTracks {
        id: String,
        offset: u32,
    },
    Show {
        id: String,
    },
    ShowEpisodes {
        id: String,
        offset: u32,
    },
    Track {
        id: String,
    },
    Remote {
        action: RemoteAction,
        device_id: Option<String>,
        play: Option<PlayRequest>,
        position_ms: u32,
        percent: u8,
        flag: bool,
        repeat: String,
    },
    Transfer {
        device_id: String,
        play: bool,
    },
    /// Shuffle on, then start the context, one after the other: sent as two
    /// independent requests they race, and shuffle sometimes lost.
    ShufflePlay {
        device_id: Option<String>,
        play: PlayRequest,
    },
    AddToQueue {
        uri: String,
        device_id: Option<String>,
        label: String,
    },
}

impl ApiRequest {
    fn background(&self) -> bool {
        matches!(
            self,
            Self::PlaybackState { .. }
                | Self::RecentlyPlayed { .. }
                | Self::TopTracks { .. }
                | Self::TopArtists { .. }
                | Self::Recommendations { .. }
                | Self::Discover { .. }
                | Self::MyPlaylists { .. }
                | Self::PlaylistSample { .. }
                | Self::Contains { .. }
        )
    }
}

#[derive(Debug)]
pub enum ApiResponse {
    Me(ApiResult<User>),
    Devices(ApiResult<Vec<Device>>),
    PlaybackState {
        seq: u64,
        result: ApiResult<Option<PlaybackState>>,
    },
    Queue(ApiResult<Queue>),
    RecentlyPlayed {
        generation: u64,
        result: ApiResult<Vec<PlayHistory>>,
    },
    TopTracks {
        offset: u32,
        full: bool,
        generation: u64,
        result: ApiResult<Page<Track>>,
    },
    TopArtists {
        generation: u64,
        result: ApiResult<Vec<Artist>>,
    },
    Recommendations {
        generation: u64,
        result: ApiResult<Vec<Track>>,
    },
    Discover {
        term: String,
        generation: u64,
        result: ApiResult<Vec<Playlist>>,
    },
    MyPlaylists {
        offset: u32,
        result: ApiResult<Page<Playlist>>,
    },
    Playlist {
        id: String,
        generation: u64,
        result: ApiResult<Playlist>,
    },
    PlaylistItems {
        id: String,
        offset: u32,
        generation: u64,
        result: ApiResult<Page<PlaylistItem>>,
    },
    PlaylistSample {
        id: String,
        generation: u64,
        result: ApiResult<Page<PlaylistItem>>,
    },
    PlaylistCreated(ApiResult<Playlist>),
    PlaylistUpdated {
        id: String,
        result: ApiResult<()>,
    },
    PlaylistItemsChanged {
        id: String,
        message: String,
        result: ApiResult<Option<String>>,
    },
    PlaylistFollowChanged {
        id: String,
        followed: bool,
        result: ApiResult<()>,
    },
    SavedTracks {
        offset: u32,
        result: ApiResult<Page<SavedTrack>>,
    },
    SavedAlbums {
        offset: u32,
        result: ApiResult<Page<SavedAlbum>>,
    },
    FollowedArtists {
        after: Option<String>,
        result: ApiResult<CursorPage<Artist>>,
    },
    SavedShows {
        offset: u32,
        result: ApiResult<Page<SavedShow>>,
    },
    SavedEpisodes {
        offset: u32,
        result: ApiResult<Page<SavedEpisode>>,
    },
    SavedChanged {
        uris: Vec<String>,
        saved: bool,
        result: ApiResult<()>,
    },
    Contains {
        uris: Vec<String>,
        result: ApiResult<Vec<bool>>,
    },
    Search {
        query: String,
        serial: u64,
        result: ApiResult<SearchResults>,
    },
    Artist {
        id: String,
        result: ApiResult<Artist>,
    },
    ArtistTopTracks {
        id: String,
        result: ApiResult<Vec<Track>>,
    },
    ArtistAlbums {
        id: String,
        groups: String,
        offset: u32,
        result: ApiResult<Page<Album>>,
    },
    RelatedArtists {
        id: String,
        result: ApiResult<Vec<Artist>>,
    },
    Album {
        id: String,
        result: ApiResult<Album>,
    },
    AlbumTracks {
        id: String,
        offset: u32,
        result: ApiResult<Page<Track>>,
    },
    Show {
        id: String,
        result: ApiResult<Show>,
    },
    ShowEpisodes {
        id: String,
        offset: u32,
        result: ApiResult<Page<Episode>>,
    },
    Track {
        id: String,
        result: ApiResult<Track>,
    },
    Remote {
        action: RemoteAction,
        result: ApiResult<()>,
    },
    Transferred {
        device_id: String,
        result: ApiResult<()>,
    },
    QueueAdded {
        label: String,
        result: ApiResult<()>,
    },
}

pub enum Command {
    /// Start (or restart) the Web API sign-in in the browser.
    SignIn,
    CancelSignIn,
    SignOut,
    /// Authorize local playback on this computer (a separate browser grant).
    AuthorizePlayback,
    /// Get this computer's player going for a song that is waiting on it.
    StartPlayback,
    /// Reload the engine config (audio settings changed).
    RestartEngine(EngineConfig),
    Player(PlayerCommand),
    Api(ApiRequest),
    Accent {
        url: String,
    },
    Shutdown,
    /// Internal: the Web API browser flow produced a grant.
    WebSignedIn {
        source: ApiSource,
        token: Box<crate::auth::StoredToken>,
    },
    WebVerified {
        source: ApiSource,
        token: Box<crate::auth::StoredToken>,
        user: Box<User>,
    },
    /// Internal: a Web API browser flow or verification ended (success or not).
    SignInEnded {
        source: ApiSource,
    },
    /// Internal: the playback browser flow ended without a credential.
    PlaybackAuthEnded,
    /// Internal: the playback grant produced a streaming access token.
    PlaybackAuthorized {
        access_token: String,
    },
    /// Internal: an engine connection attempt finished.
    EngineConnected {
        attempt: u64,
        engine: Box<Option<Engine>>,
        error: Option<String>,
    },
    /// Internal: librespot's session ended on its own.
    Reconnect,
    /// Internal: the backoff after a failed engine connection has passed.
    RetryEngine {
        generation: u64,
    },
    /// Look for Spotify Connect receivers on the local network.
    DiscoverReceivers,
    /// Hand the account to a receiver so it joins Spotify Connect.
    ActivateReceiver(Box<crate::zeroconf::Receiver>),
    /// Ask GitHub whether a newer release exists. Manual checks report every
    /// outcome; scheduled checks only announce a newer release.
    CheckForUpdates {
        manual: bool,
    },
    /// The words of a track, from the built-in flow and then the lyrics
    /// chain behind it.
    Lyrics(Box<LyricsRequest>),
    /// The words of a track in another script and tongue, from each kind's
    /// provider chain or, behind it, Google Translate.
    Translate(Box<TranslateRequest>),
    /// Internal: a successful install explicitly trusts this module again,
    /// clearing any session-local provider failure state for its identity.
    ResetPluginHealth {
        id: String,
        sha256: String,
    },
    /// Add, replace, or remove the optional personal Web API application.
    ConfigurePersonalWebApp(Option<String>),
    /// Read a playlist's cached items from disk.
    LoadPlaylistCache {
        id: String,
    },
    /// Remember a fully loaded playlist on disk under its snapshot.
    StorePlaylistCache {
        id: String,
        snapshot: String,
        items: Vec<PlaylistItem>,
    },
    /// Resolve user ids to display names through the streaming session.
    UserNames(Vec<String>),
    /// An artist page's overview, read over the playback session.
    ArtistOverview(String),
}

pub struct LyricsRequest {
    pub provider_revision: u64,
    /// The track the answer is for, so a stale one is ignored.
    pub uri: String,
    pub query: crate::lyrics::Query,
    /// The provider plugins each kind asks, in order, so the backend asks
    /// them with the interface's own settings in hand: the backend keeps
    /// no settings of its own.
    pub chains: crate::settings::ProviderChains,
}

pub struct TranslateRequest {
    pub provider_revision: u64,
    /// The track the answer is for, so a stale one is ignored.
    pub uri: String,
    /// The lyric lines, in order.
    pub lines: Vec<String>,
    /// The Google language code to translate into.
    pub target: String,
    /// The provider plugins each kind asks, in order, with the built-in
    /// engines behind the last link. Same reasoning as [`LyricsRequest`]:
    /// the backend keeps no settings of its own.
    pub chains: crate::settings::ProviderChains,
}

pub enum Event {
    Auth(AuthStatus),
    Playback(LocalPlayback),
    /// Receivers seen on the local network that Spotify has not listed.
    Receivers(Vec<crate::zeroconf::Receiver>),
    ReceiverActivated {
        name: String,
        result: Result<(), String>,
    },
    Local(Box<LocalState>),
    /// Playback on another device changed; ask about it now.
    RemoteChanged,
    /// The volume of the device playing elsewhere, on librespot's scale.
    RemoteVolume {
        device_id: String,
        volume: u16,
    },
    Api(Box<ApiResponse>),
    Accent {
        url: String,
        color: [u8; 3],
    },
    Error(String),
    /// GitHub answered an update check, or the request failed.
    UpdateChecked {
        manual: bool,
        result: Result<Option<crate::updates::Release>, String>,
    },
    /// The words of a track, or `None` when nobody has transcribed it.
    Lyrics {
        provider_revision: u64,
        uri: String,
        result: Result<Option<crate::lyrics::Lyrics>, String>,
    },
    ArtistOverview {
        id: String,
        result: Result<crate::artist_overview::ArtistOverview, String>,
    },
    /// A playlist's items as last cached, with the snapshot they belong to.
    PlaylistCache {
        account_id: String,
        id: String,
        snapshot: String,
        items: Vec<PlaylistItem>,
    },
    /// A user id resolved to a display name (`None` when nothing answers).
    UserName {
        id: String,
        name: Option<String>,
    },
    /// The words of a track in another script and tongue, or `None` when
    /// there is nothing to add.
    Translate {
        provider_revision: u64,
        uri: String,
        target: String,
        result: Result<Option<crate::translate::Translation>, String>,
    },
    /// A provider has failed three runs in a row and is skipped for this
    /// session. The app can show the id and keep the built-in fallback alive.
    PluginDisabled {
        id: String,
        failures: u8,
    },
    /// A provider that was failing answered successfully again.
    PluginRecovered {
        id: String,
    },
    /// The verified personal Web API app, or `None` when it is disabled.
    WebApp {
        client_id: Option<String>,
    },
}

/// The state of playback on this computer, independent of Web API sign-in.
#[derive(Clone, Debug, PartialEq)]
pub enum LocalPlayback {
    /// Not authorized; local playback is unavailable but the app still works.
    Unavailable,
    /// The browser is open for the playback grant.
    Authorizing,
    /// Connecting the librespot engine.
    Connecting,
    /// This computer is a ready Spotify Connect device.
    Ready {
        device_id: String,
    },
    Failed(String),
}

/// Wakes whichever window currently exists, if any.
///
/// Background services (the runtime, MPRIS, the tray) outlive individual
/// windows: the window is destroyed when it closes to the tray and created
/// again on demand. They therefore hold this handle instead of an
/// `egui::Context`.
#[derive(Clone, Default)]
pub struct Waker(Arc<WakerState>);

#[derive(Default)]
struct WakerState {
    window: std::sync::Mutex<Option<egui::Context>>,
    /// a wake that arrived while there was no window to repaint.
    woken: std::sync::Mutex<bool>,
    bell: std::sync::Condvar,
}

impl Waker {
    pub fn attach(&self, ctx: &egui::Context) {
        *self.0.window.lock().unwrap_or_else(|p| p.into_inner()) = Some(ctx.clone());
    }

    pub fn detach(&self) {
        *self.0.window.lock().unwrap_or_else(|p| p.into_inner()) = None;
    }

    pub fn wake(&self) {
        if let Some(ctx) = self
            .0
            .window
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
        {
            ctx.request_repaint();
        }
        *self.0.woken.lock().unwrap_or_else(|p| p.into_inner()) = true;
        self.0.bell.notify_all();
    }

    /// Sleeps the windowless loop until something wakes it, or `longest`.
    pub fn sleep(&self, longest: Duration) {
        let woken = self.0.woken.lock().unwrap_or_else(|p| p.into_inner());
        let (mut woken, _) = self
            .0
            .bell
            .wait_timeout_while(woken, longest, |woken| !*woken)
            .unwrap_or_else(|p| p.into_inner());
        *woken = false;
    }
}

/// The interface's handle to the runtime.
pub struct Backend {
    commands: mpsc::UnboundedSender<Command>,
    events: std::sync::mpsc::Receiver<Event>,
    art: ArtLoader,
    activity: Arc<NetActivity>,
    thread: Option<std::thread::JoinHandle<()>>,
    offline: bool,
}

impl Backend {
    pub fn spawn(
        dirs: AppDirs,
        engine_config: EngineConfig,
        web_client_id: Option<String>,
        waker: Waker,
    ) -> Self {
        let (command_tx, command_rx) = mpsc::unbounded_channel();
        let (event_tx, event_rx) = std::sync::mpsc::channel();
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("woofer-runtime")
            .enable_all()
            .build()
            .expect("unable to start the async runtime");
        let http = reqwest::Client::builder()
            .user_agent(concat!("woofer/", env!("CARGO_PKG_VERSION")))
            .timeout(Duration::from_secs(30))
            .build()
            .expect("unable to build the HTTP client");
        let art = ArtLoader::new(http.clone(), runtime.handle().clone(), dirs.art_cache_dir());
        let activity = Arc::new(NetActivity::default());

        let worker_activity = Arc::clone(&activity);
        let worker_art = art.clone();
        let worker_commands = command_tx.clone();
        let thread = std::thread::Builder::new()
            .name("woofer-backend".to_string())
            .spawn(move || {
                runtime.block_on(async move {
                    let mut worker = Worker::new(
                        dirs,
                        engine_config,
                        web_client_id,
                        http,
                        worker_art,
                        worker_activity,
                        event_tx,
                        worker_commands,
                        waker,
                    );
                    worker.run(command_rx).await;
                });
                // Give librespot's own threads a moment to release the audio device.
                runtime.shutdown_timeout(Duration::from_secs(2));
            })
            .expect("unable to start the backend thread");

        Self {
            commands: command_tx,
            events: event_rx,
            art,
            activity,
            thread: Some(thread),
            offline: false,
        }
    }

    /// Live network activity, for the interface's busy indicator.
    pub fn activity(&self) -> &NetActivity {
        &self.activity
    }

    /// Stops Spotify-bound commands from leaving the process; artwork and
    /// shutdown still work. Used by the demo mode and by headless tests.
    #[cfg_attr(not(any(test, feature = "demo")), allow(dead_code))]
    pub fn set_offline(&mut self, offline: bool) {
        self.offline = offline;
    }

    pub fn send(&self, command: Command) {
        if self.offline
            && !matches!(
                command,
                Command::Accent { .. } | Command::ResetPluginHealth { .. } | Command::Shutdown
            )
        {
            return;
        }
        let _ = self.commands.send(command);
    }

    pub fn api(&self, request: ApiRequest) {
        self.send(Command::Api(request));
    }

    pub fn player(&self, command: PlayerCommand) {
        self.send(Command::Player(command));
    }

    pub fn poll(&self) -> Vec<Event> {
        self.events.try_iter().collect()
    }

    pub fn art(&self) -> &ArtLoader {
        &self.art
    }

    pub fn shutdown(&mut self) {
        self.send(Command::Shutdown);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct Worker {
    dirs: AppDirs,
    engine_config: EngineConfig,
    web_client_id: Option<String>,
    http: reqwest::Client,
    api: Arc<ApiGateway>,
    background_api: Arc<tokio::sync::Semaphore>,
    art: ArtLoader,
    events: std::sync::mpsc::Sender<Event>,
    commands: mpsc::UnboundedSender<Command>,
    waker: Waker,
    engine: Option<Arc<Engine>>,
    heard: Option<Heard>,
    /// True while a playback grant or engine connection is in flight, so a
    /// second attempt does not pile up.
    engine_busy: bool,
    /// the connection in flight, so signing out can drop it.
    engine_task: Option<tokio::task::AbortHandle>,
    /// bumped on sign-out: an engine from an earlier attempt belongs to the
    /// account that left.
    engine_attempt: u64,
    signed_in: bool,
    /// The plan, once the Web API has answered.
    premium: Option<bool>,
    cancel_signin: Option<watch::Sender<bool>>,
    authorizing_source: Option<ApiSource>,
    /// the playback approval page while it waits in the browser.
    playback_url: Option<String>,
    /// Spotify refused the saved credential, so only a new grant can help.
    credential_rejected: bool,
    pending_authorization: Option<ApiSource>,
    reconnects: Vec<Instant>,
    /// Failed engine connections in a row that the saved credential is
    /// retrying.
    engine_retries: usize,
    /// Bumped to drop a scheduled retry that is no longer wanted.
    engine_retry_generation: u64,
    /// The connection in flight is a background retry: it does not announce
    /// itself, and its failure keeps the error already on screen.
    engine_retry_quiet: bool,
    /// What the engine was playing when it went down, to load again once
    /// the next one is up.
    resume: Option<PlaybackResume>,
    /// the player of an engine whose session dropped, still going on what it
    /// had fetched, for the next engine to take over.
    kept_player: Option<KeptPlayer>,
    /// Runtime-only provider health; it resets when Woofer restarts.
    plugin_health: crate::plugins::manager::PluginHealth,
}

impl Worker {
    #[allow(clippy::too_many_arguments)]
    fn new(
        dirs: AppDirs,
        engine_config: EngineConfig,
        web_client_id: Option<String>,
        http: reqwest::Client,
        art: ArtLoader,
        activity: Arc<NetActivity>,
        events: std::sync::mpsc::Sender<Event>,
        commands: mpsc::UnboundedSender<Command>,
        waker: Waker,
    ) -> Self {
        Self {
            dirs,
            engine_config,
            web_client_id,
            api: Arc::new(ApiGateway::new(http.clone(), activity)),
            background_api: Arc::new(tokio::sync::Semaphore::new(4)),
            http,
            art,
            events,
            commands,
            waker,
            engine: None,
            heard: None,
            engine_busy: false,
            engine_task: None,
            engine_attempt: 0,
            signed_in: false,
            premium: None,
            cancel_signin: None,
            playback_url: None,
            credential_rejected: false,
            authorizing_source: None,
            pending_authorization: None,
            reconnects: Vec::new(),
            engine_retries: 0,
            engine_retry_generation: 0,
            engine_retry_quiet: false,
            resume: None,
            kept_player: None,
            plugin_health: crate::plugins::manager::PluginHealth::default(),
        }
    }

    fn emit(&self, event: Event) {
        let _ = self.events.send(event);
        self.waker.wake();
    }

    async fn run(&mut self, mut commands: mpsc::UnboundedReceiver<Command>) {
        self.restore_session();
        while let Some(command) = commands.recv().await {
            match command {
                Command::Shutdown => break,
                Command::SignIn => self.sign_in(),
                Command::CancelSignIn => {
                    if let Some(cancel) = self.cancel_signin.take() {
                        let _ = cancel.send(true);
                    }
                    if let Some(source) = self.authorizing_source.take()
                        && matches!(self.api.state(source), SessionState::Authorizing)
                    {
                        self.api.clear(source);
                    }
                    self.pending_authorization = None;
                }
                Command::SignOut => self.sign_out(),
                Command::AuthorizePlayback => self.authorize_playback(),
                Command::StartPlayback => self.start_playback(),
                Command::RestartEngine(config) => {
                    self.engine_config = config;
                    self.restart_engine();
                }
                Command::Player(command) => match &self.engine {
                    Some(engine) => {
                        if let Err(error) = engine.command(command) {
                            self.emit(Event::Error(format!("Playback error: {error}")));
                        }
                    }
                    // between sessions the kept player still takes a pause.
                    None if command == PlayerCommand::Toggle
                        && self.kept_player.as_ref().is_some_and(KeptPlayer::toggle) => {}
                    None if self.kept_player.is_some() => self.emit(Event::Error(
                        "Local playback is reconnecting to Spotify. Try again in a moment".into(),
                    )),
                    None => self.emit(Event::Error(
                        "Local playback isn't set up on this computer yet".into(),
                    )),
                },
                Command::Api(request) => self.dispatch(request),
                Command::Accent { url } => self.accent(url),
                Command::WebSignedIn { source, token } => {
                    if self.authorizing_source == Some(source) {
                        if let Err(error) = token.save(&self.token_path(source)) {
                            log::warn!("unable to save the Spotify sign-in: {error}");
                        }
                        self.on_web_signed_in(source, *token);
                    }
                }
                Command::WebVerified {
                    source,
                    token,
                    user,
                } => self.on_web_verified(source, *token, *user),
                Command::PlaybackAuthorized { access_token } => {
                    self.playback_url = None;
                    self.on_playback_authorized(access_token);
                }
                Command::EngineConnected {
                    attempt,
                    engine,
                    error,
                } => {
                    if attempt == self.engine_attempt {
                        self.on_engine_connected(*engine, error);
                    } else if let Some(engine) = *engine {
                        engine.shutdown();
                    }
                }
                Command::SignInEnded { source } => {
                    if self.authorizing_source == Some(source) {
                        self.cancel_signin = None;
                        self.authorizing_source = None;
                        if matches!(self.api.state(source), SessionState::Authorizing) {
                            self.api.clear(source);
                        }
                        if let Some(pending) = self.pending_authorization.take() {
                            self.sign_in_source(pending);
                        }
                    }
                }
                Command::PlaybackAuthEnded => {
                    self.playback_url = None;
                    self.cancel_signin = None;
                    if let Some(pending) = self.pending_authorization.take() {
                        self.sign_in_source(pending);
                    }
                }
                Command::Reconnect => self.reconnect_engine(),
                Command::RetryEngine { generation } => self.retry_engine(generation),
                Command::DiscoverReceivers => self.discover_receivers(),
                Command::ActivateReceiver(receiver) => self.activate_receiver(*receiver),
                Command::CheckForUpdates { manual } => self.check_for_updates(manual),
                Command::Lyrics(request) => self.fetch_lyrics(*request),
                Command::LoadPlaylistCache { id } => self.load_playlist_cache(id),
                Command::StorePlaylistCache {
                    id,
                    snapshot,
                    items,
                } => self.store_playlist_cache(id, snapshot, items),
                Command::UserNames(ids) => self.fetch_user_names(ids),
                Command::ArtistOverview(id) => self.fetch_artist_overview(id),
                Command::Translate(request) => self.fetch_translation(*request),
                Command::ResetPluginHealth { id, sha256 } => {
                    self.plugin_health.reset_identity(&id, &sha256)
                }
                Command::ConfigurePersonalWebApp(client_id) => {
                    self.configure_personal_web_app(client_id)
                }
            }
        }
        if let Some(engine) = self.engine.take() {
            engine.shutdown();
        }
        self.stop_kept_player();
    }

    // ---- Web API sign-in --------------------------------------------------

    fn restore_session(&mut self) {
        self.migrate_legacy_token();
        match crate::auth::StoredToken::load(&self.dirs.shared_web_token_file()) {
            Some(token) if token.has_scopes(crate::auth::WEB_SCOPES) => {
                self.emit(Event::Auth(AuthStatus::Connecting));
                self.on_web_signed_in(ApiSource::Shared, token);
            }
            Some(_) => self.emit(Event::Auth(AuthStatus::Failed(
                "Woofer needs one more Spotify permission. Please sign in again.".into(),
            ))),
            None => self.emit(Event::Auth(AuthStatus::SignedOut)),
        }
        let personal = self.web_client_id.as_deref().and_then(|client_id| {
            crate::auth::StoredToken::load(&self.dirs.personal_web_token_file())
                .filter(|token| token.client_id == client_id)
                .filter(|token| token.has_scopes(crate::auth::WEB_SCOPES))
        });
        if let Some(token) = personal {
            self.on_web_signed_in(ApiSource::Personal, token);
        }
    }

    fn migrate_legacy_token(&self) {
        if let Err(error) = crate::auth::StoredToken::migrate_legacy(
            &self.dirs.legacy_web_token_file(),
            &self.dirs.shared_web_token_file(),
            &self.dirs.personal_web_token_file(),
        ) {
            log::warn!("unable to migrate the previous Spotify sign-in: {error}");
        }
    }

    fn token_path(&self, source: ApiSource) -> std::path::PathBuf {
        match source {
            ApiSource::Shared => self.dirs.shared_web_token_file(),
            ApiSource::Personal => self.dirs.personal_web_token_file(),
        }
    }

    fn on_web_signed_in(&mut self, source: ApiSource, token: crate::auth::StoredToken) {
        let tokens = WebTokens::new(
            self.http.clone(),
            token.clone(),
            self.token_path(source),
            source,
        );
        self.api
            .begin_verification(source, TokenProvider::Web(tokens));
        let client = self.api.verification_client(source);
        let gateway = Arc::clone(&self.api);
        let commands = self.commands.clone();
        let events = self.events.clone();
        let waker = self.waker.clone();
        tokio::spawn(async move {
            let mut wait = Duration::from_secs(2);
            let error = loop {
                match client.me().await {
                    Ok(user) => {
                        let _ = commands.send(Command::WebVerified {
                            source,
                            token: Box::new(token),
                            user: Box::new(user),
                        });
                        return;
                    }
                    Err(error @ ApiError::SignInExpired { .. }) => break error,
                    Err(error) if error.status().is_some_and(|status| status < 500) => break error,
                    Err(error) => {
                        log::warn!("Spotify sign-in verification will retry: {error}");
                        tokio::time::sleep(wait).await;
                        wait = (wait * 2).min(Duration::from_secs(60));
                        if !matches!(gateway.state(source), SessionState::Authorizing) {
                            return;
                        }
                    }
                }
            };
            gateway.clear(source);
            let message = match source {
                ApiSource::Shared => format!("Shared Spotify sign-in failed: {error}"),
                ApiSource::Personal => {
                    format!("Personal app authorization failed: {error}")
                }
            };
            let other_ready = match source {
                ApiSource::Shared => gateway.personal_ready(),
                ApiSource::Personal => {
                    matches!(gateway.state(ApiSource::Shared), SessionState::Ready { .. })
                }
            };
            if source == ApiSource::Shared || !other_ready {
                let _ = events.send(Event::Auth(AuthStatus::Failed(message.clone())));
            }
            let _ = events.send(Event::Error(message));
            let _ = commands.send(Command::SignInEnded { source });
            waker.wake();
        });
    }

    fn on_web_verified(&mut self, source: ApiSource, token: crate::auth::StoredToken, user: User) {
        if !matches!(self.api.state(source), SessionState::Authorizing)
            || source == ApiSource::Personal
                && self.web_client_id.as_deref() != Some(token.client_id.as_str())
        {
            return;
        }
        if let Err(error) = self.api.install(source, AccountId::new(user.id.clone())) {
            self.api.clear(source);
            if source == ApiSource::Shared {
                self.emit(Event::Auth(AuthStatus::Failed(error.to_string())));
            }
            self.emit(Event::Error(error.to_string()));
            self.finish_authorization(source);
            return;
        }
        match source {
            ApiSource::Shared => {
                self.signed_in = true;
                self.emit(Event::Auth(AuthStatus::Connected {
                    username: user.name().to_string(),
                }));
                self.emit(Event::Api(Box::new(ApiResponse::Me(Ok(user.clone())))));
                let premium = user.product.as_deref().map(|product| product == "premium");
                let fresh = self.authorizing_source == Some(source);
                self.on_account_checked(premium);
                self.finish_authorization(source);
                // the browser is already open on Spotify, so approving
                // playback belongs to the same sign-in, not to the first song.
                if fresh && premium == Some(true) && !self.has_saved_credential() {
                    self.authorize_playback();
                }
                return;
            }
            ApiSource::Personal => {
                self.emit(Event::WebApp {
                    client_id: Some(token.client_id),
                });
            }
        }
        self.finish_authorization(source);
    }

    fn finish_authorization(&mut self, source: ApiSource) {
        if self.authorizing_source != Some(source) {
            return;
        }
        self.cancel_signin = None;
        self.authorizing_source = None;
        if let Some(pending) = self.pending_authorization.take() {
            self.sign_in_source(pending);
        }
    }

    fn sign_in(&mut self) {
        self.sign_in_source(ApiSource::Shared);
    }

    fn sign_in_source(&mut self, source: ApiSource) {
        if self.cancel_signin.is_some() {
            return;
        }
        let grant = match source {
            ApiSource::Shared => crate::auth::Grant::shared_web_api(),
            ApiSource::Personal => {
                let Some(client_id) = self.web_client_id.as_deref() else {
                    return;
                };
                match crate::auth::Grant::personal_web_api(client_id) {
                    Ok(grant) => grant,
                    Err(error) => {
                        self.emit(Event::Error(error.to_string()));
                        return;
                    }
                }
            }
        };
        // reserve the callback port before the browser opens, so a busy port
        // is a visible failure and not a redirect that lands on another app.
        let listener = match crate::auth::listen_for_redirect(grant.redirect_port) {
            Ok(listener) => listener,
            Err(error) => {
                if source == ApiSource::Shared {
                    self.emit(Event::Auth(AuthStatus::Failed(error.to_string())));
                } else {
                    self.emit(Event::Error(error.to_string()));
                }
                return;
            }
        };
        let flow = crate::auth::begin(grant.clone());
        let (cancel_tx, cancel_rx) = watch::channel(false);
        self.cancel_signin = Some(cancel_tx);
        self.authorizing_source = Some(source);
        self.api.set_state(source, SessionState::Authorizing);
        if source == ApiSource::Shared {
            self.emit(Event::Auth(AuthStatus::WaitingForBrowser {
                url: flow.url.clone(),
            }));
        }
        open_in_browser(flow.url.clone());
        let http = self.http.clone();
        let events = self.events.clone();
        let waker = self.waker.clone();
        let commands = self.commands.clone();
        tokio::spawn(async move {
            let result = async {
                let code = crate::auth::wait_for_code_on_listener(
                    listener,
                    &grant,
                    &flow.state,
                    cancel_rx,
                )
                .await?;
                let response =
                    crate::auth::exchange_code(&http, &grant, &code, &flow.verifier).await?;
                crate::auth::StoredToken::from_response(&grant.client_id, response, None)
            }
            .await;
            match result {
                Ok(token) => {
                    let _ = commands.send(Command::WebSignedIn {
                        source,
                        token: Box::new(token),
                    });
                }
                Err(error) => {
                    if source == ApiSource::Shared {
                        let _ = events.send(Event::Auth(AuthStatus::SignedOut));
                    }
                    let message = error.to_string();
                    if !message.contains("cancelled") {
                        let _ = events.send(Event::Error(format!("Sign-in failed: {message}")));
                    }
                    waker.wake();
                    let _ = commands.send(Command::SignInEnded { source });
                }
            }
        });
    }

    fn configure_personal_web_app(&mut self, client_id: Option<String>) {
        let authorization_in_flight = if let Some(cancel) = self.cancel_signin.as_ref() {
            let _ = cancel.send(true);
            true
        } else {
            false
        };
        self.web_client_id = client_id;
        self.api.clear(ApiSource::Personal);
        if self.web_client_id.is_none() {
            crate::auth::StoredToken::remove(&self.dirs.personal_web_token_file());
        }
        self.emit(Event::WebApp { client_id: None });
        if self.web_client_id.is_some() {
            if authorization_in_flight {
                self.pending_authorization = Some(ApiSource::Personal);
            } else {
                self.sign_in_source(ApiSource::Personal);
            }
        } else {
            self.pending_authorization = None;
        }
    }

    fn sign_out(&mut self) {
        self.signed_in = false;
        self.engine_attempt += 1;
        self.engine_busy = false;
        self.engine_retry_quiet = false;
        self.resume = None;
        self.stop_kept_player();
        if let Some(task) = self.engine_task.take() {
            task.abort();
        }
        self.carry_volume();
        if let Some(engine) = self.engine.take() {
            engine.shutdown();
        }
        if let Some(cancel) = self.cancel_signin.take() {
            let _ = cancel.send(true);
        }
        self.authorizing_source = None;
        self.pending_authorization = None;
        self.playback_url = None;
        self.credential_rejected = false;
        self.cancel_engine_retry();
        self.api.clear_all();
        crate::auth::StoredToken::remove(&self.dirs.shared_web_token_file());
        crate::auth::StoredToken::remove(&self.dirs.personal_web_token_file());
        crate::auth::StoredToken::remove(&self.dirs.legacy_web_token_file());
        let _ = std::fs::remove_file(self.dirs.credentials_dir().join("credentials.json"));
        self.emit(Event::Playback(LocalPlayback::Unavailable));
        self.emit(Event::Auth(AuthStatus::SignedOut));
    }

    // ---- local playback engine -------------------------------------------

    // streaming credentials carry the account verified by the web grant.
    fn on_playback_authorized(&mut self, access_token: String) {
        let Some(credentials) = playback_credentials(self.api.account(), access_token) else {
            self.cancel_signin = None;
            self.emit(Event::Playback(LocalPlayback::Failed(
                "Finish signing in to Spotify before enabling playback.".into(),
            )));
            return;
        };
        self.connect_engine(credentials);
    }

    fn engine_notify(&self) -> crate::player::Notify {
        let events = self.events.clone();
        let commands = self.commands.clone();
        let waker = self.waker.clone();
        Arc::new(move |event| match event {
            EngineEvent::State(state) => {
                let _ = events.send(Event::Local(Box::new(state)));
                waker.wake();
            }
            EngineEvent::SessionEnded => {
                let _ = commands.send(Command::Reconnect);
            }
            EngineEvent::RemoteChanged => {
                let _ = events.send(Event::RemoteChanged);
                waker.wake();
            }
            EngineEvent::RemoteVolume { device_id, volume } => {
                let _ = events.send(Event::RemoteVolume { device_id, volume });
                waker.wake();
            }
        })
    }

    /// Bring the engine up from a credential stored by a previous playback
    /// authorization, if there is one. Silent when there is nothing to resume.
    fn resume_engine(&mut self) {
        if self.engine.is_some() || self.engine_busy || self.premium == Some(false) {
            return;
        }
        let credentials = self
            .engine_config
            .open_cache()
            .ok()
            .and_then(|cache| cache.credentials());
        if let Some(credentials) = credentials {
            self.connect_engine(credentials);
        }
    }

    /// Replaces the engine because its settings changed. The song has to stop
    /// for that, and comes back at the same spot.
    fn restart_engine(&mut self) {
        // a connection still in flight has the old settings.
        if self.has_saved_credential()
            && let Some(task) = self.engine_task.take()
        {
            task.abort();
            self.engine_attempt += 1;
            self.engine_busy = false;
        }
        self.stop_kept_player();
        self.replace_engine(false);
    }

    /// Lets go of a player nothing is going to pick up.
    fn stop_kept_player(&mut self) {
        if let Some(player) = self.kept_player.take() {
            player.stop();
        }
    }

    /// Reconnects the engine after its session dropped. The song plays on from
    /// what is already fetched, and the new session takes it over together
    /// with the queue, so a short drop is not heard.
    fn reconnect_engine(&mut self) {
        self.replace_engine(true);
    }

    fn replace_engine(&mut self, keep_player: bool) {
        if !self.signed_in {
            return;
        }
        self.carry_volume();
        if let Some(engine) = self.engine.take() {
            self.resume = engine.resume_point();
            self.kept_player = keep_player.then(|| engine.keep_player()).flatten();
            if self.kept_player.is_none() {
                engine.shutdown();
            }
        }
        let now = Instant::now();
        self.reconnects
            .retain(|attempt| now.duration_since(*attempt) < Duration::from_secs(600));
        if self.reconnects.len() >= 6 {
            self.resume = None;
            self.stop_kept_player();
            self.emit(Event::Playback(LocalPlayback::Failed(
                "Local playback keeps dropping. Re-enable it from Settings.".into(),
            )));
            return;
        }
        self.reconnects.push(now);
        log::info!(
            "local playback session ended; reconnecting ({} of 6 in ten minutes)",
            self.reconnects.len()
        );
        self.resume_engine();
    }

    /// Tries the saved credential again after a backoff; each failure in a
    /// row waits longer, and the last delay repeats.
    fn schedule_engine_retry(&mut self) {
        let delay = engine_retry_delay(self.engine_retries);
        self.engine_retries += 1;
        self.engine_retry_generation += 1;
        let generation = self.engine_retry_generation;
        log::info!("local playback connection failed; trying again in {delay:?}");
        let commands = self.commands.clone();
        tokio::spawn(async move {
            tokio::time::sleep(delay).await;
            let _ = commands.send(Command::RetryEngine { generation });
        });
    }

    fn cancel_engine_retry(&mut self) {
        self.engine_retries = 0;
        self.engine_retry_generation += 1;
    }

    /// A scheduled retry is due. It runs quietly: the error already shown
    /// stays until the engine is back.
    fn retry_engine(&mut self, generation: u64) {
        if generation != self.engine_retry_generation
            || !self.signed_in
            || self.engine.is_some()
            || self.engine_busy
            || self.cancel_signin.is_some()
        {
            return;
        }
        self.engine_retry_quiet = true;
        self.resume_engine();
        if !self.engine_busy {
            self.engine_retry_quiet = false;
        }
    }

    // the launch configuration does not know what the listener last heard.
    fn carry_volume(&mut self) {
        if let Some(heard) = self.heard.take() {
            self.engine_config.initial_volume = heard.level();
        }
    }

    /// Whatever it takes to play here: the saved credential when there is one
    /// Spotify still accepts, the browser approval otherwise. It always
    /// answers with an event, because a song is waiting for it.
    fn start_playback(&mut self) {
        if let Some(engine) = &self.engine {
            let device_id = engine.device_id().to_string();
            self.emit(Event::Playback(LocalPlayback::Ready { device_id }));
        } else if self.engine_busy {
            // a quiet retry now has someone waiting on it.
            self.engine_retry_quiet = false;
            self.emit(Event::Playback(LocalPlayback::Connecting));
        } else if let Some(url) = self.playback_url.clone() {
            // the approval page may have been closed; show it again.
            open_in_browser(url);
            self.emit(Event::Playback(LocalPlayback::Authorizing));
        } else if !self.signed_in || self.cancel_signin.is_some() {
            self.emit(Event::Playback(LocalPlayback::Failed(
                "Finish signing in to Spotify first.".into(),
            )));
        } else if self.has_saved_credential() && !self.credential_rejected {
            self.engine_retry_quiet = false;
            self.resume_engine();
        } else {
            self.authorize_playback();
        }
    }

    /// Start (or re-enter) the playback authorization in the browser. This is
    /// a distinct grant from the Web API sign-in: it uses Spotify's streaming
    /// client identity, the one librespot can play with.
    fn authorize_playback(&mut self) {
        if self.engine_busy || self.cancel_signin.is_some() {
            return;
        }
        if self.premium == Some(false) {
            self.emit(Event::Playback(LocalPlayback::Failed(
                PREMIUM_NEEDED.into(),
            )));
            return;
        }
        let grant = crate::auth::Grant::playback();
        // same rule as the web sign-in: bind first, so a busy port fails
        // visibly and opens no browser.
        let listener = match crate::auth::listen_for_redirect(grant.redirect_port) {
            Ok(listener) => listener,
            Err(error) => {
                self.emit(Event::Playback(LocalPlayback::Failed(error.to_string())));
                return;
            }
        };
        let flow = crate::auth::begin(grant.clone());
        let (cancel_tx, cancel_rx) = watch::channel(false);
        self.cancel_signin = Some(cancel_tx);
        self.playback_url = Some(flow.url.clone());
        self.emit(Event::Playback(LocalPlayback::Authorizing));
        open_in_browser(flow.url.clone());
        let http = self.http.clone();
        let events = self.events.clone();
        let waker = self.waker.clone();
        let commands = self.commands.clone();
        tokio::spawn(async move {
            let result = async {
                let code = crate::auth::wait_for_code_on_listener(
                    listener,
                    &grant,
                    &flow.state,
                    cancel_rx,
                )
                .await?;
                crate::auth::exchange_code(&http, &grant, &code, &flow.verifier).await
            }
            .await;
            match result {
                Ok(token) => {
                    let _ = commands.send(Command::PlaybackAuthorized {
                        access_token: token.access_token,
                    });
                }
                Err(error) => {
                    let message = error.to_string();
                    if message.contains("cancelled") {
                        let _ = events.send(Event::Playback(LocalPlayback::Unavailable));
                    } else {
                        let _ = events.send(Event::Playback(LocalPlayback::Failed(message)));
                    }
                    waker.wake();
                    let _ = commands.send(Command::PlaybackAuthEnded);
                }
            }
        });
    }

    /// Spawn an engine connection so a slow or hung librespot handshake can
    /// never block the command loop (this was the cause of the app freezing
    /// on "Connecting to Spotify"). `Engine::connect` stores the reusable
    /// credential itself, so authorizing once is enough.
    fn connect_engine(&mut self, credentials: Credentials) {
        if self.engine_busy {
            return;
        }
        if self.premium == Some(false) {
            self.emit(Event::Playback(LocalPlayback::Failed(
                PREMIUM_NEEDED.into(),
            )));
            return;
        }
        self.cancel_signin = None;
        self.engine_busy = true;
        if !self.engine_retry_quiet {
            self.emit(Event::Playback(LocalPlayback::Connecting));
        }
        let config = self.engine_config.clone();
        let notify = self.engine_notify();
        let commands = self.commands.clone();
        let attempt = self.engine_attempt;
        let kept = self.kept_player.clone();
        let task = tokio::spawn(async move {
            let cache = match config.open_cache() {
                Ok(cache) => cache,
                Err(error) => {
                    let _ = commands.send(Command::EngineConnected {
                        attempt,
                        engine: Box::new(None),
                        error: Some(error.to_string()),
                    });
                    return;
                }
            };
            let connected = tokio::time::timeout(
                ENGINE_CONNECT_TIMEOUT,
                Engine::connect(&config, credentials, cache, notify, kept),
            )
            .await;
            let outcome = match connected {
                Ok(Ok(engine)) => Command::EngineConnected {
                    attempt,
                    engine: Box::new(Some(engine)),
                    error: None,
                },
                Ok(Err(error)) => {
                    log::error!("engine connect failed: {error:#}");
                    Command::EngineConnected {
                        attempt,
                        engine: Box::new(None),
                        error: Some(friendly_connect_error(&error)),
                    }
                }
                Err(_) => Command::EngineConnected {
                    attempt,
                    engine: Box::new(None),
                    error: Some("Connecting to Spotify timed out".into()),
                },
            };
            let _ = commands.send(outcome);
        });
        self.engine_task = Some(task.abort_handle());
    }

    fn on_engine_connected(&mut self, engine: Option<Engine>, error: Option<String>) {
        self.engine_busy = false;
        self.engine_task = None;
        let quiet = std::mem::take(&mut self.engine_retry_quiet);
        match engine {
            Some(engine) => {
                self.cancel_engine_retry();
                self.credential_rejected = false;
                let device_id = engine.device_id().to_string();
                let engine = Arc::new(engine);
                self.heard = Some(engine.heard());
                let kept = self.kept_player.take();
                if let Some(resume) = self.resume.take() {
                    log::info!("picking playback up again on the new session");
                    if let Err(error) = engine.resume(resume, kept.as_ref()) {
                        log::warn!("unable to pick playback up again: {error}");
                    }
                }
                self.engine = Some(engine);
                self.reconnects.clear();
                self.emit(Event::Playback(LocalPlayback::Ready { device_id }));
            }
            None => {
                let message = error.unwrap_or_else(|| "Local playback is unavailable".into());
                self.credential_rejected = is_terminal_connect_error(&message);
                // a dropped or reset connection is not a rejected grant: keep
                // trying the saved credential in the background.
                let retrying = self.signed_in
                    && !is_terminal_connect_error(&message)
                    && self.has_saved_credential();
                if retrying {
                    self.schedule_engine_retry();
                }
                // a song still playing out the drop carries on through the
                // retries. anything else would start up out of nowhere.
                let playing_on = self
                    .kept_player
                    .as_ref()
                    .is_some_and(|kept| kept.now().is_some());
                if !(retrying && playing_on) {
                    self.resume = None;
                    self.stop_kept_player();
                }
                // the song playing on is still ours to control meanwhile.
                if !quiet && self.kept_player.is_none() {
                    self.emit(Event::Playback(LocalPlayback::Failed(message)));
                }
            }
        }
    }

    fn has_saved_credential(&self) -> bool {
        self.engine_config
            .open_cache()
            .ok()
            .and_then(|cache| cache.credentials())
            .is_some()
    }

    /// The plan gates the engine because librespot 0.8 calls `exit(1)` from
    /// inside its session the moment Spotify tells it the account is not
    /// Premium; no error path of ours can catch that, so a Free account must
    /// never reach it. When the API cannot say, the engine comes back as it
    /// always did.
    fn on_account_checked(&mut self, premium: Option<bool>) {
        self.premium = premium;
        if premium == Some(false) {
            self.stop_kept_player();
            self.carry_volume();
            if let Some(engine) = self.engine.take() {
                engine.shutdown();
            }
            if self.has_saved_credential() {
                self.emit(Event::Playback(LocalPlayback::Failed(
                    PREMIUM_NEEDED.into(),
                )));
            }
            return;
        }
        self.resume_engine();
    }

    // ---- receivers on the local network -----------------------------------

    /// Browses for receivers Spotify's device list does not know about. The
    /// browse blocks, so it runs off the runtime's worker threads.
    fn discover_receivers(&self) {
        let events = self.events.clone();
        let waker = self.waker.clone();
        tokio::task::spawn_blocking(move || {
            match crate::zeroconf::discover(std::time::Duration::from_secs(3)) {
                Ok(receivers) => {
                    let _ = events.send(Event::Receivers(receivers));
                    waker.wake();
                }
                Err(error) => log::debug!("no receivers found on the network: {error}"),
            }
        });
    }

    /// Hands the stored playback credential to a receiver, which makes it log
    /// in and appear in the ordinary device list.
    fn activate_receiver(&self, receiver: crate::zeroconf::Receiver) {
        let events = self.events.clone();
        let waker = self.waker.clone();
        let credentials_dir = self.dirs.credentials_dir();
        tokio::task::spawn_blocking(move || {
            let name = receiver.name.clone();
            let result = (|| -> Result<(), String> {
                let credentials = crate::zeroconf::Credentials::load(&credentials_dir)
                    .map_err(|_| {
                        "Enable playback on this computer first, so there is an account to hand over"
                            .to_string()
                    })?;
                let http = reqwest::blocking::Client::builder()
                    .timeout(std::time::Duration::from_secs(8))
                    .build()
                    .map_err(|error| error.to_string())?;
                let info = crate::zeroconf::get_info(&http, &receiver)
                    .map_err(|error| error.to_string())?;
                crate::zeroconf::add_user(&http, &receiver, &info, &credentials, "Woofer")
                    .map_err(|error| error.to_string())
            })();
            let _ = events.send(Event::ReceiverActivated { name, result });
            waker.wake();
        });
    }

    fn check_for_updates(&self, manual: bool) {
        let events = self.events.clone();
        let waker = self.waker.clone();
        std::thread::spawn(move || {
            let result = crate::updates::newer_release().map_err(|error| error.to_string());
            let _ = events.send(Event::UpdateChecked { manual, result });
            waker.wake();
        });
    }

    fn fetch_lyrics(&self, request: LyricsRequest) {
        let http = self.http.clone();
        let events = self.events.clone();
        let waker = self.waker.clone();
        let cache_dir = self.dirs.lyrics_cache_dir();
        let engine = self.engine.clone();
        let dirs = self.dirs.clone();
        let plugin_health = self.plugin_health.clone();
        tokio::spawn(async move {
            // Spotify's own words go first: they follow the recording
            // exactly. Everything else, a signed-out session included,
            // falls back to LRCLIB.
            let result = match spotify_lyrics(engine, &request.uri, &cache_dir).await {
                Some(found) => Ok(Some(found)),
                None => match crate::lyrics::fetch(&http, &cache_dir, &request.query).await {
                    Ok(Some(found)) => Ok(Some(found)),
                    // a network error must not prevent a local provider from answering.
                    fallback => match plugin_lyrics(
                        &dirs,
                        &request.chains,
                        &request.query,
                        &plugin_health,
                        &events,
                    )
                    .await
                    {
                        Some(found) => Ok(Some(found)),
                        None => fallback.map_err(|error| format!("{error:#}")),
                    },
                },
            };
            let _ = events.send(Event::Lyrics {
                provider_revision: request.provider_revision,
                uri: request.uri,
                result,
            });
            waker.wake();
        });
    }

    /// Hand the interface a playlist's cached items, if any are on disk.
    /// Whether they are still true is the interface's call: it compares
    /// the snapshot against the live playlist before adopting them.
    fn load_playlist_cache(&self, id: String) {
        let Some(account) = self.api.account() else {
            return;
        };
        let events = self.events.clone();
        let waker = self.waker.clone();
        let path = self
            .dirs
            .account_playlist_cache_dir(account.as_str())
            .join(format!("{id}.json"));
        let account_id = account.as_str().to_string();
        tokio::spawn(async move {
            let Ok(text) = tokio::fs::read_to_string(&path).await else {
                return;
            };
            let Ok(cached) = serde_json::from_str::<CachedPlaylist>(&text) else {
                return;
            };
            let _ = events.send(Event::PlaylistCache {
                account_id,
                id,
                snapshot: cached.snapshot,
                items: cached.items,
            });
            waker.wake();
        });
    }

    fn fetch_translation(&self, request: TranslateRequest) {
        let http = self.http.clone();
        let events = self.events.clone();
        let waker = self.waker.clone();
        let dirs = self.dirs.clone();
        let cache_dir = self.dirs.translations_cache_dir();
        let plugin_health = self.plugin_health.clone();
        tokio::spawn(async move {
            let lines: Vec<&str> = request.lines.iter().map(String::as_str).collect();
            // Whoever answers — a plugin or the built-in translator — the
            // answer lands the same way.
            let result = translate_lines(
                &http,
                &dirs,
                &cache_dir,
                &request,
                &lines,
                &plugin_health,
                &events,
            )
            .await;
            let _ = events.send(Event::Translate {
                provider_revision: request.provider_revision,
                uri: request.uri,
                target: request.target,
                result,
            });
            waker.wake();
        });
    }

    fn store_playlist_cache(&self, id: String, snapshot: String, items: Vec<PlaylistItem>) {
        let Some(account) = self.api.account() else {
            return;
        };
        let path = self
            .dirs
            .account_playlist_cache_dir(account.as_str())
            .join(format!("{id}.json"));
        tokio::spawn(async move {
            if let Some(parent) = path.parent() {
                let _ = tokio::fs::create_dir_all(parent).await;
            }
            if let Ok(text) = serde_json::to_string(&CachedPlaylist { snapshot, items }) {
                let temporary = path.with_extension("json.tmp");
                if tokio::fs::write(&temporary, text).await.is_ok() {
                    let _ = tokio::fs::rename(temporary, path).await;
                }
            }
        });
    }

    /// Ask Spotify who is behind each user id. Only the streaming session
    /// can ask; without one the interface shows the bare ids.
    fn fetch_user_names(&self, ids: Vec<String>) {
        let Some(engine) = self.engine.clone() else {
            return;
        };
        let events = self.events.clone();
        let waker = self.waker.clone();
        tokio::spawn(async move {
            for id in ids {
                let name = engine.user_display_name(&id).await;
                let _ = events.send(Event::UserName { id, name });
                waker.wake();
            }
        });
    }

    fn fetch_artist_overview(&self, id: String) {
        let events = self.events.clone();
        let waker = self.waker.clone();
        let Some(engine) = self.engine.clone() else {
            let _ = events.send(Event::ArtistOverview {
                id,
                result: Err("Spotify is still connecting".into()),
            });
            waker.wake();
            return;
        };
        tokio::spawn(async move {
            let result = engine
                .artist_overview(&id)
                .await
                .map_err(|error| format!("{error:#}"));
            if let Err(error) = &result {
                log::warn!("artist overview {id}: {error}");
            }
            let _ = events.send(Event::ArtistOverview { id, result });
            waker.wake();
        });
    }

    // ---- api ----------------------------------------------------------------

    fn dispatch(&self, request: ApiRequest) {
        let api = Arc::clone(&self.api);
        let background_api = Arc::clone(&self.background_api);
        let background = request.background();
        let events = self.events.clone();
        let waker = self.waker.clone();
        tokio::spawn(async move {
            let _background_permit = if background {
                background_api.acquire_owned().await.ok()
            } else {
                None
            };
            let (response, expired) = handle(&api, request).await;
            if let Some(api_source) = expired {
                api.clear(api_source);
                if api_source == ApiSource::Personal {
                    let _ = events.send(Event::WebApp { client_id: None });
                } else {
                    let _ = events.send(Event::Auth(AuthStatus::Failed(
                        "Your Spotify sign-in expired. Please sign in again.".into(),
                    )));
                }
            }
            let _ = events.send(Event::Api(Box::new(response)));
            waker.wake();
        });
    }

    fn accent(&self, url: String) {
        let art = self.art.clone();
        let events = self.events.clone();
        let waker = self.waker.clone();
        tokio::spawn(async move {
            if let Ok(bytes) = art.fetch(&url).await {
                let color = tokio::task::spawn_blocking(move || accent_color(&bytes))
                    .await
                    .ok()
                    .flatten();
                if let Some(color) = color {
                    let _ = events.send(Event::Accent { url, color });
                    waker.wake();
                }
            }
        });
    }
}

/// Seconds between background attempts to bring the engine back after a
/// failure that was not a rejected credential. The last delay repeats, so a
/// session lost overnight comes back on its own for one attempt per ten
/// minutes.
const ENGINE_RETRY_DELAYS: [u64; 6] = [5, 15, 60, 120, 300, 600];

fn engine_retry_delay(retries: usize) -> Duration {
    Duration::from_secs(ENGINE_RETRY_DELAYS[retries.min(ENGINE_RETRY_DELAYS.len() - 1)])
}

/// Opens a page off the runtime's workers and waits for the launcher: a
/// detached `xdg-open` child stays a zombie on Linux until Woofer exits.
fn open_in_browser(url: String) {
    tokio::task::spawn_blocking(move || {
        if let Err(error) = crate::opener::open(&url) {
            log::warn!("unable to open a browser: {error}");
        }
    });
}

/// Spotify refused the account or its credential, as opposed to the
/// connection failing on the way; trying again cannot help.
fn is_terminal_connect_error(message: &str) -> bool {
    let lower = message.to_lowercase();
    lower.contains("badcredentials")
        || lower.contains("bad credentials")
        || lower.contains("rejected the saved sign-in")
        || lower.contains("premium")
}

fn friendly_connect_error(error: &anyhow::Error) -> String {
    let text = format!("{error:#}");
    let lower = text.to_lowercase();
    if lower.contains("badcredentials") || lower.contains("bad credentials") {
        "Spotify rejected the saved sign-in. Please sign in again.".to_string()
    } else if lower.contains("premium") {
        PREMIUM_NEEDED.to_string()
    } else if lower.contains("dns") || lower.contains("connect") || lower.contains("resolve") {
        format!("Couldn't reach Spotify: {text}")
    } else {
        text
    }
}

fn operation_for(api: &ApiGateway, request: &ApiRequest) -> Operation {
    match request {
        ApiRequest::Devices
        | ApiRequest::PlaybackState { .. }
        | ApiRequest::Queue
        | ApiRequest::Remote { .. }
        | ApiRequest::Transfer { .. }
        | ApiRequest::ShufflePlay { .. }
        | ApiRequest::AddToQueue { .. } => Operation::Playback,
        ApiRequest::RecentlyPlayed { .. }
        | ApiRequest::TopTracks { .. }
        | ApiRequest::TopArtists { .. }
        | ApiRequest::SavedTracks { .. }
        | ApiRequest::SavedAlbums { .. }
        | ApiRequest::FollowedArtists { .. }
        | ApiRequest::SavedShows { .. }
        | ApiRequest::SavedEpisodes { .. }
        | ApiRequest::SetSaved { .. } => Operation::UserData,
        // Development Mode cannot answer membership for playlists it omits.
        ApiRequest::Contains { uris } => {
            if uris.iter().any(|uri| uri.starts_with("spotify:playlist:")) {
                Operation::UnsupportedDevelopmentMode
            } else {
                Operation::UserData
            }
        }
        ApiRequest::MyPlaylists { .. } => Operation::PlaylistLibrary,
        ApiRequest::CreatePlaylist { .. } => Operation::PlaylistCreation,
        ApiRequest::Discover { .. } | ApiRequest::Search { .. } => Operation::PlaylistSearch,
        ApiRequest::Playlist { id, .. } => Operation::PlaylistMetadata(api.playlist_access(id)),
        ApiRequest::PlaylistItems { id, .. } | ApiRequest::PlaylistSample { id, .. } => {
            Operation::PlaylistItems(api.playlist_access(id))
        }
        ApiRequest::UpdatePlaylist { id, .. } | ApiRequest::FollowPlaylist { id, .. } => {
            Operation::PlaylistMutation(api.playlist_access(id))
        }
        ApiRequest::AddToPlaylist { playlist_id, .. }
        | ApiRequest::RestoreToPlaylist { playlist_id, .. }
        | ApiRequest::RemoveFromPlaylist { playlist_id, .. }
        | ApiRequest::ReorderPlaylist { playlist_id, .. } => {
            Operation::PlaylistMutation(api.playlist_access(playlist_id))
        }
        ApiRequest::Recommendations { .. }
        | ApiRequest::ArtistTopTracks { .. }
        | ApiRequest::RelatedArtists { .. } => Operation::UnsupportedDevelopmentMode,
        ApiRequest::Artist { .. }
        | ApiRequest::ArtistAlbums { .. }
        | ApiRequest::Album { .. }
        | ApiRequest::AlbumTracks { .. }
        | ApiRequest::Show { .. }
        | ApiRequest::ShowEpisodes { .. }
        | ApiRequest::Track { .. } => Operation::Catalog,
    }
}

/// recommendations are an optional Home shelf: current Development Mode apps
/// may return 403 or 404 because Spotify no longer exposes that endpoint to
/// them. Keep that platform limitation from turning the whole shelf into an
/// error while preserving other API failures for diagnostics.
fn recommendations_unavailable(error: &ApiError) -> bool {
    matches!(error.status(), Some(403 | 404 | 410))
}

fn observe_playlists(api: &ApiGateway, response: &ApiResponse) {
    match response {
        ApiResponse::Discover {
            result: Ok(playlists),
            ..
        } => api.observe_playlists(playlists),
        ApiResponse::MyPlaylists {
            result: Ok(page), ..
        } => api.observe_playlists(&page.items),
        ApiResponse::Playlist {
            result: Ok(playlist),
            ..
        }
        | ApiResponse::PlaylistCreated(Ok(playlist)) => api.observe_playlist(playlist),
        ApiResponse::Search {
            result: Ok(results),
            ..
        } => {
            if let Some(playlists) = &results.playlists {
                api.observe_playlists(&playlists.items);
            }
        }
        ApiResponse::PlaylistUpdated {
            id,
            result: Err(error),
        }
        | ApiResponse::PlaylistItemsChanged {
            id,
            result: Err(error),
            ..
        }
        | ApiResponse::PlaylistItems {
            id,
            result: Err(error),
            ..
        }
        | ApiResponse::PlaylistSample {
            id,
            result: Err(error),
            ..
        }
        | ApiResponse::PlaylistFollowChanged {
            id,
            result: Err(error),
            ..
        } if error.status() == Some(403) => {
            api.invalidate_playlist_access(&PlaylistId::new(id.clone()));
        }
        _ => {}
    }
}

async fn handle(api: &ApiGateway, request: ApiRequest) -> (ApiResponse, Option<ApiSource>) {
    let selected = api.client_for(operation_for(api, &request));
    let expired = std::cell::Cell::new(None);
    macro_rules! routed {
        ($method:ident($($argument:expr),* $(,)?)) => {{
            let result = match &selected {
                Ok(client) => client.$method($($argument),*).await,
                Err(error) => Err(error.clone()),
            };
            if let Err(ApiError::SignInExpired { api_source }) = &result {
                expired.set(Some(*api_source));
            }
            result
        }};
    }

    let response = match request {
        ApiRequest::Devices => ApiResponse::Devices(routed!(devices())),
        ApiRequest::PlaybackState { seq } => ApiResponse::PlaybackState {
            seq,
            result: routed!(playback_state()),
        },
        ApiRequest::Queue => ApiResponse::Queue(routed!(queue())),
        ApiRequest::RecentlyPlayed { generation } => ApiResponse::RecentlyPlayed {
            generation,
            result: routed!(recently_played(50)).map(|page| page.items),
        },
        ApiRequest::TopTracks {
            offset,
            full,
            generation,
        } => ApiResponse::TopTracks {
            result: routed!(top_tracks("short_term", if full { 50 } else { 20 }, offset)),
            offset,
            full,
            generation,
        },
        ApiRequest::TopArtists { generation } => ApiResponse::TopArtists {
            generation,
            result: routed!(top_artists("medium_term", 20)).map(|page| page.items),
        },
        ApiRequest::Recommendations {
            seed_tracks,
            seed_artists,
            generation,
        } => {
            let result = routed!(recommendations(&seed_tracks, &seed_artists, 20)).or_else(|error| {
                if recommendations_unavailable(&error) {
                    log::info!(
                        "Spotify recommendations are unavailable; hiding the Home shelf: {error}"
                    );
                    Ok(Vec::new())
                } else {
                    Err(error)
                }
            });
            ApiResponse::Recommendations { generation, result }
        }
        ApiRequest::Discover { term, generation } => {
            let result = routed!(search(&term, &["playlist"]))
                .map(|results| results.playlists.map(|page| page.items).unwrap_or_default());
            ApiResponse::Discover {
                term,
                generation,
                result,
            }
        }
        ApiRequest::MyPlaylists { offset } => ApiResponse::MyPlaylists {
            offset,
            result: routed!(my_playlists(offset, 50)),
        },
        ApiRequest::Playlist { id, generation } => ApiResponse::Playlist {
            result: routed!(playlist(&id)),
            id,
            generation,
        },
        ApiRequest::PlaylistItems {
            id,
            offset,
            generation,
        } => ApiResponse::PlaylistItems {
            result: routed!(playlist_items(&id, offset, PLAYLIST_PAGE_SIZE)),
            id,
            offset,
            generation,
        },
        ApiRequest::PlaylistSample {
            id,
            offset,
            generation,
        } => ApiResponse::PlaylistSample {
            result: routed!(playlist_items(&id, offset, PLAYLIST_PAGE_SIZE)),
            id,
            generation,
        },
        ApiRequest::CreatePlaylist {
            name,
            public,
            description,
        } => ApiResponse::PlaylistCreated(routed!(create_playlist(&name, public, &description))),
        ApiRequest::UpdatePlaylist {
            id,
            name,
            description,
            public,
        } => ApiResponse::PlaylistUpdated {
            result: routed!(update_playlist(
                &id,
                name.as_deref(),
                description.as_deref(),
                public
            )),
            id,
        },
        ApiRequest::AddToPlaylist {
            playlist_id,
            playlist_name,
            uris,
        } => ApiResponse::PlaylistItemsChanged {
            result: routed!(add_playlist_items(&playlist_id, &uris, None)),
            id: playlist_id,
            message: format!("Added to {playlist_name}"),
        },
        ApiRequest::RestoreToPlaylist {
            playlist_id,
            entries,
        } => {
            // one after another: each position counts on the ones before it.
            let mut result = Ok(None);
            for (position, uri) in entries {
                result = routed!(add_playlist_items(&playlist_id, &[uri], Some(position)));
                if result.is_err() {
                    break;
                }
            }
            ApiResponse::PlaylistItemsChanged {
                result,
                id: playlist_id,
                message: "Put back".to_string(),
            }
        }
        ApiRequest::RemoveFromPlaylist {
            playlist_id,
            uris,
            snapshot_id,
        } => ApiResponse::PlaylistItemsChanged {
            result: routed!(remove_playlist_items(
                &playlist_id,
                &uris,
                snapshot_id.as_deref()
            )),
            id: playlist_id,
            message: "Removed from playlist".to_string(),
        },
        ApiRequest::ReorderPlaylist {
            playlist_id,
            range_start,
            insert_before,
            snapshot_id,
        } => ApiResponse::PlaylistItemsChanged {
            result: routed!(reorder_playlist(
                &playlist_id,
                range_start,
                insert_before,
                snapshot_id.as_deref()
            )),
            id: playlist_id,
            message: String::new(),
        },
        ApiRequest::FollowPlaylist { id, follow } => ApiResponse::PlaylistFollowChanged {
            result: if follow {
                routed!(follow_playlist(&id))
            } else {
                routed!(unfollow_playlist(&id))
            },
            id,
            followed: follow,
        },
        ApiRequest::SavedTracks { offset } => ApiResponse::SavedTracks {
            offset,
            result: routed!(saved_tracks(offset, 50)),
        },
        ApiRequest::SavedAlbums { offset } => ApiResponse::SavedAlbums {
            offset,
            result: routed!(saved_albums(offset, 50)),
        },
        ApiRequest::FollowedArtists { after } => ApiResponse::FollowedArtists {
            result: routed!(followed_artists(after.as_deref(), 50)),
            after,
        },
        ApiRequest::SavedShows { offset } => ApiResponse::SavedShows {
            offset,
            result: routed!(saved_shows(offset, 50)),
        },
        ApiRequest::SavedEpisodes { offset } => ApiResponse::SavedEpisodes {
            offset,
            result: routed!(saved_episodes(offset, 50)),
        },
        ApiRequest::SetSaved { uris, saved } => ApiResponse::SavedChanged {
            result: if saved {
                routed!(save(&uris))
            } else {
                routed!(unsave(&uris))
            },
            uris,
            saved,
        },
        ApiRequest::Contains { uris } => ApiResponse::Contains {
            result: routed!(contains(&uris)),
            uris,
        },
        ApiRequest::Search { query, serial } => ApiResponse::Search {
            result: routed!(search(
                &query,
                &["track", "artist", "album", "playlist", "show", "episode"]
            )),
            query,
            serial,
        },
        ApiRequest::Artist { id } => ApiResponse::Artist {
            result: routed!(artist(&id)),
            id,
        },
        ApiRequest::ArtistTopTracks { id } => ApiResponse::ArtistTopTracks {
            result: routed!(artist_top_tracks(&id)),
            id,
        },
        ApiRequest::ArtistAlbums { id, groups, offset } => ApiResponse::ArtistAlbums {
            result: routed!(artist_albums(&id, &groups, offset, 50)),
            id,
            groups,
            offset,
        },
        ApiRequest::RelatedArtists { id } => ApiResponse::RelatedArtists {
            result: routed!(related_artists(&id)),
            id,
        },
        ApiRequest::Album { id } => ApiResponse::Album {
            result: routed!(album(&id)),
            id,
        },
        ApiRequest::AlbumTracks { id, offset } => ApiResponse::AlbumTracks {
            result: routed!(album_tracks(&id, offset, 50)),
            id,
            offset,
        },
        ApiRequest::Show { id } => ApiResponse::Show {
            result: routed!(show(&id)),
            id,
        },
        ApiRequest::ShowEpisodes { id, offset } => ApiResponse::ShowEpisodes {
            result: routed!(show_episodes(&id, offset, 50)),
            id,
            offset,
        },
        ApiRequest::Track { id } => ApiResponse::Track {
            result: routed!(track(&id)),
            id,
        },
        ApiRequest::Remote {
            action,
            device_id,
            play,
            position_ms,
            percent,
            flag,
            repeat,
        } => {
            let device = device_id.as_deref();
            let result = match action {
                RemoteAction::Play => routed!(play(device, play.as_ref())),
                RemoteAction::Pause => routed!(pause(device)),
                RemoteAction::Next => routed!(next(device)),
                RemoteAction::Previous => routed!(previous(device)),
                RemoteAction::Seek => routed!(seek(position_ms, device)),
                RemoteAction::Volume => routed!(set_volume(percent, device)),
                RemoteAction::Shuffle => routed!(set_shuffle(flag, device)),
                RemoteAction::Repeat => routed!(set_repeat(&repeat, device)),
            };
            ApiResponse::Remote { action, result }
        }
        ApiRequest::ShufflePlay { device_id, play } => ApiResponse::Remote {
            action: RemoteAction::Play,
            result: routed!(shuffle_play(device_id.as_deref(), &play)),
        },
        ApiRequest::Transfer { device_id, play } => ApiResponse::Transferred {
            result: routed!(transfer(&device_id, play)),
            device_id,
        },
        ApiRequest::AddToQueue {
            uri,
            device_id,
            label,
        } => ApiResponse::QueueAdded {
            result: routed!(add_to_queue(&uri, device_id.as_deref())),
            label,
        },
    };
    observe_playlists(api, &response);
    (response, expired.get())
}

/// Spotify's transcription of the track, when the local session can ask for
/// one. Answers are cached like LRCLIB's, "none" included; `None` falls
/// back to LRCLIB.
async fn spotify_lyrics(
    engine: Option<Arc<Engine>>,
    uri: &str,
    cache_dir: &std::path::Path,
) -> Option<crate::lyrics::Lyrics> {
    let id = uri.strip_prefix("spotify:track:")?;
    // answers from before the request named the cover are kept only for what
    // they found: nearly all their "none"s were the request's doing.
    let path = cache_dir.join(format!("spotify-v2-{id}.json"));
    let before = cache_dir.join(format!("spotify-{id}.json"));
    if let Some(cached) = crate::lyrics::cached(&path) {
        return cached;
    }
    if let Some(Some(found)) = crate::lyrics::cached(&before) {
        return Some(found);
    }
    let found_before = || {
        crate::lyrics::previously_found(&path).or_else(|| crate::lyrics::previously_found(&before))
    };
    let Some(engine) = engine else {
        return found_before();
    };
    match engine.lyrics_json(uri).await {
        Ok(json) => {
            let found = json.as_ref().and_then(crate::lyrics::from_spotify);
            crate::lyrics::store(&path, &found);
            found
        }
        Err(error) => {
            log::debug!("spotify lyrics unavailable: {error:#}");
            found_before()
        }
    }
}

/// The per-line aids for `lines`: each kind's provider chain, in the order
/// the user set, with the built-in engines behind the last link, both
/// kinds combined into one answer. When no plugin is asked at all, this is
/// the built-in flow it always was.
async fn translate_lines(
    http: &reqwest::Client,
    dirs: &AppDirs,
    cache_dir: &std::path::Path,
    request: &TranslateRequest,
    lines: &[&str],
    plugin_health: &crate::plugins::manager::PluginHealth,
    events: &std::sync::mpsc::Sender<Event>,
) -> Result<Option<crate::translate::Translation>, String> {
    use crate::plugins::manager;
    let plugins = manager::list_metadata_cached(dirs);
    // The words first: when the reader's language is already the song's,
    // there is nothing to add, and no spelling is asked for either.
    let translated = match first_provider_data(
        &plugins,
        &request.chains,
        "translate",
        plugin_health,
        |plugin, change| report_plugin_health(events, plugin, change),
        |plugin| {
            let plugin = plugin.clone();
            async move {
                plugin_half(
                    dirs,
                    cache_dir,
                    &plugin,
                    "translate",
                    &request.chains,
                    &request.target,
                    lines,
                )
                .await
            }
        },
    )
    .await
    {
        Some(half) => Some(half),
        None => crate::translate::fetch_translation_only(http, cache_dir, lines, &request.target)
            .await
            .map(|found| found.map(|found| half_of(&found, "translate")))
            .map_err(|error| format!("{error:#}"))?,
    };
    let Some(translated) = translated else {
        return Ok(None);
    };
    let romanized = match first_provider_data(
        &plugins,
        &request.chains,
        "romanize",
        plugin_health,
        |plugin, change| report_plugin_health(events, plugin, change),
        |plugin| {
            let plugin = plugin.clone();
            async move {
                plugin_half(
                    dirs,
                    cache_dir,
                    &plugin,
                    "romanize",
                    &request.chains,
                    &request.target,
                    lines,
                )
                .await
            }
        },
    )
    .await
    {
        Some(half) => Some(half),
        None => Some(
            crate::translate::fetch_romanization_only(http, cache_dir, lines, &request.target)
                .await
                .map(|found| {
                    found
                        .map(|found| half_of(&found, "romanize"))
                        .unwrap_or_default()
                })
                .map_err(|error| format!("{error:#}"))?,
        ),
    };
    Ok(Some(crate::translate::Translation {
        // A cached "the plugin had nothing" is an empty spelling, not a
        // missing half.
        romanized: romanized.unwrap_or_default(),
        translated,
    }))
}

/// Asks a kind's chain, in order, and stops at the first provider holding
/// data. A miss is no data and a failure is not the app's either — both
/// move down the chain, with a note in the log; `None` is the whole chain
/// coming up empty. The per-plugin ask is a parameter, so tests can stand
/// in for the sandbox.
async fn first_provider_data<T, F, Fut, N>(
    plugins: &[crate::plugins::manager::Plugin],
    chains: &crate::settings::ProviderChains,
    kind: &str,
    plugin_health: &crate::plugins::manager::PluginHealth,
    mut notify: N,
    mut ask: F,
) -> Option<T>
where
    F: FnMut(&crate::plugins::manager::Plugin) -> Fut,
    Fut: std::future::Future<Output = Result<Option<T>, String>>,
    N: FnMut(&crate::plugins::manager::Plugin, crate::plugins::manager::PluginHealthChange),
{
    use crate::plugins::manager;
    for plugin in manager::chain_plugins(plugins, chains.for_kind(kind), kind) {
        if !plugin_health.enabled(plugin) {
            log::debug!(
                "the plugin {} is disabled after repeated failures; the chain moves on",
                plugin.id
            );
            continue;
        }
        match ask(plugin).await {
            Ok(Some(found)) => {
                notify(plugin, plugin_health.success(plugin));
                return Some(found);
            }
            Ok(None) => {
                notify(plugin, plugin_health.success(plugin));
                log::debug!(
                    "the plugin {} has no {kind} for this; the chain moves on",
                    plugin.id
                )
            }
            Err(error) => {
                let change = plugin_health.failure(plugin);
                notify(plugin, change);
                log::debug!(
                    "the plugin {} failed its {kind} run; the chain moves on: {error}",
                    plugin.id
                );
            }
        }
    }
    None
}

fn report_plugin_health(
    events: &std::sync::mpsc::Sender<Event>,
    plugin: &crate::plugins::manager::Plugin,
    change: crate::plugins::manager::PluginHealthChange,
) {
    let event = match change {
        crate::plugins::manager::PluginHealthChange::Disabled(failures) => {
            Some(Event::PluginDisabled {
                id: plugin.id.clone(),
                failures,
            })
        }
        crate::plugins::manager::PluginHealthChange::Recovered => Some(Event::PluginRecovered {
            id: plugin.id.clone(),
        }),
        crate::plugins::manager::PluginHealthChange::None
        | crate::plugins::manager::PluginHealthChange::Failure(_)
        | crate::plugins::manager::PluginHealthChange::AlreadyDisabled => None,
    };
    if let Some(event) = event {
        let _ = events.send(event);
    }
}

// options affect the answer, but their values never belong in a file name.
fn configured_provider(
    plugin: &crate::plugins::manager::Plugin,
    chains: &crate::settings::ProviderChains,
) -> (crate::plugins::Options, String) {
    let options = plugin
        .manifest()
        .options(chains.options.get(&plugin.sha256));
    let key = if options.is_empty() {
        plugin.sha256.clone()
    } else {
        crate::plugins::manager::sha256(
            &serde_json::to_vec(&(&plugin.sha256, &options)).expect("string options serialize"),
        )
    };
    (options, key)
}

// cache hits and misses. transient failures should be retried.
async fn plugin_half(
    dirs: &AppDirs,
    cache_dir: &std::path::Path,
    plugin: &crate::plugins::manager::Plugin,
    kind: &str,
    chains: &crate::settings::ProviderChains,
    target: &str,
    lines: &[&str],
) -> Result<Option<Vec<Option<String>>>, String> {
    use crate::plugins::{host, manager};
    // Read and verify the module before looking in the cache. The digest and
    // manifest version are part of the key, and this also catches a file
    // replaced after the plugin list was loaded.
    let wasm = manager::wasm_bytes(dirs, plugin)?;
    // one module may answer both kinds for exactly the same lines and target.
    let (options, key) = configured_provider(plugin, chains);
    let path = manager::cache_path_for(
        &cache_dir.join(kind),
        &plugin.id,
        &plugin.version,
        &key,
        target,
        lines,
    );
    if let Some(cached) = crate::translate::read_cached(&path) {
        return Ok(cached.map(|found| half_of(&found, kind)));
    }
    let found =
        host::run_translation_with_options(&wasm, &plugin.manifest(), kind, target, lines, options)
            .await?;
    crate::translate::store_cached(&path, &found);
    Ok(found.map(|found| half_of(&found, kind)))
}

/// The lyrics chain's answer for the track: each provider in turn, its
/// answer cached in its own drawer beside the built-in lyrics files —
/// misses included, for the same reason. `None` is every link, and every
/// link behind them, coming up empty.
async fn plugin_lyrics(
    dirs: &AppDirs,
    chains: &crate::settings::ProviderChains,
    query: &crate::lyrics::Query,
    plugin_health: &crate::plugins::manager::PluginHealth,
    events: &std::sync::mpsc::Sender<Event>,
) -> Option<crate::lyrics::Lyrics> {
    use crate::plugins::{host, manager};
    let plugins = manager::list_metadata_cached(dirs);
    let lyrics_cache_dir = dirs.lyrics_cache_dir();
    first_provider_data(
        &plugins,
        chains,
        "lyrics",
        plugin_health,
        |plugin, change| report_plugin_health(events, plugin, change),
        |plugin| {
            let plugin = plugin.clone();
            let lyrics_cache_dir = lyrics_cache_dir.clone();
            async move {
                let wasm = manager::wasm_bytes(dirs, &plugin)?;
                let (options, key) = configured_provider(&plugin, chains);
                let cache_path = manager::lyrics_cache_path_for(
                    &lyrics_cache_dir,
                    &plugin.id,
                    &plugin.version,
                    &key,
                    query,
                );
                if let Some(cached) = crate::lyrics::cached(&cache_path) {
                    return Ok(cached);
                }
                let found =
                    host::run_lyrics_with_options(&wasm, &plugin.manifest(), query, options).await;
                // A hit or an honest miss is worth remembering; a failure is
                // not the cache's business.
                if let Ok(stored) = &found {
                    crate::lyrics::store(&cache_path, stored);
                }
                found
            }
        },
    )
    .await
}

/// The half of an answer the kind asked for: a plugin run produces the
/// whole `Translation` shape, but a translate plugin is believed about
/// words and a romanize plugin about spelling.
fn half_of(found: &crate::translate::Translation, kind: &str) -> Vec<Option<String>> {
    if kind == "romanize" {
        found.romanized.clone()
    } else {
        found.translated.clone()
    }
}

/// A playlist's items on disk, valid for exactly one snapshot.
#[derive(serde::Serialize, serde::Deserialize)]
struct CachedPlaylist {
    snapshot: String,
    items: Vec<PlaylistItem>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::LoadSpec;

    /// A worker over a throwaway directory, with its event stream in hand.
    fn test_worker(
        name: &str,
    ) -> (
        tokio::runtime::Runtime,
        Worker,
        std::sync::mpsc::Receiver<Event>,
        std::path::PathBuf,
    ) {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let _entered = runtime.enter();
        let root = std::env::temp_dir().join(format!("woofer-{name}-{}", std::process::id()));
        let dirs = AppDirs {
            config: root.join("config"),
            state: root.join("state"),
            cache: root.join("cache"),
        };
        let config = EngineConfig {
            device_name: "Woofer".into(),
            bitrate_kbps: 320,
            normalisation: false,
            autoplay: true,
            gapless: true,
            backend: None,
            audio_device: None,
            initial_volume: 52_428,
            credentials_dir: dirs.credentials_dir(),
            volume_dir: dirs.volume_dir(),
            audio_cache_dir: None,
            audio_cache_limit: None,
            buffer_ms: crate::sink::DEFAULT_BUFFER_MS,
            tap: crate::vis::AudioTap::new(),
            eq: crate::eq::shared(),
        };
        let http = reqwest::Client::new();
        let art = ArtLoader::new(http.clone(), runtime.handle().clone(), dirs.art_cache_dir());
        let (events, receiver) = std::sync::mpsc::channel();
        let (commands, _receiver) = mpsc::unbounded_channel();
        let worker = Worker::new(
            dirs,
            config,
            None,
            http,
            art,
            Arc::new(NetActivity::default()),
            events,
            commands,
            Waker::default(),
        );
        (runtime, worker, receiver, root)
    }

    #[test]
    fn replacing_an_engine_keeps_the_level_last_heard() {
        let (runtime, mut worker, _events, root) = test_worker("reconnect-volume");
        let _entered = runtime.enter();
        for replacement in 0..3 {
            worker.signed_in = true;
            worker.engine_config.initial_volume = 52_428;
            worker.heard = Some(Heard::at(3_276));
            match replacement {
                0 => worker.reconnect_engine(),
                1 => worker.sign_out(),
                _ => worker.on_account_checked(Some(false)),
            }
            assert_eq!(worker.engine_config.initial_volume, 3_276);
            assert!(worker.heard.is_none());
            worker.engine_config.initial_volume = 100;
            worker.carry_volume();
            assert_eq!(
                worker.engine_config.initial_volume, 100,
                "the previous engine cannot overwrite a later setting"
            );
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    /// a wake while the tray loop is busy counts for its next sleep, and only
    /// that one.
    #[test]
    fn a_wake_cuts_the_tray_sleep_short_once() {
        let waker = Waker::default();
        waker.wake();
        let started = Instant::now();
        waker.sleep(Duration::from_secs(5));
        assert!(started.elapsed() < Duration::from_secs(1));
        let started = Instant::now();
        waker.sleep(Duration::from_millis(50));
        assert!(started.elapsed() >= Duration::from_millis(50));
    }

    /// signing out drops the connection in flight, so the account that left
    /// cannot come back as a playing engine for the next one.
    #[test]
    fn signing_out_drops_an_engine_that_is_still_connecting() {
        let (runtime, mut worker, _events, root) = test_worker("sign-out-connecting");
        let _entered = runtime.enter();
        worker.signed_in = true;
        let hanging = runtime.spawn(std::future::pending::<()>());
        worker.engine_task = Some(hanging.abort_handle());
        worker.engine_busy = true;
        worker.resume = Some(PlaybackResume::Track(LoadSpec::default()));
        let attempt = worker.engine_attempt;

        worker.sign_out();

        assert!(runtime.block_on(hanging).unwrap_err().is_cancelled());
        assert!(!worker.engine_busy, "the next account can connect");
        assert_ne!(
            worker.engine_attempt, attempt,
            "a late answer is recognised"
        );
        assert!(worker.resume.is_none());
        let _ = std::fs::remove_dir_all(root);
    }

    /// a busy web callback port is a persistent failure, and no browser opens.
    #[test]
    fn occupied_login_port_fails_before_the_browser_opens() {
        let (runtime, mut worker, events, root) = test_worker("occupied-login-port");
        let _entered = runtime.enter();
        let _occupied =
            std::net::TcpListener::bind(("127.0.0.1", crate::auth::SHARED_WEB_REDIRECT_PORT))
                .unwrap();
        for _ in 0..2 {
            worker.sign_in_source(ApiSource::Shared);
            let received: Vec<_> = events.try_iter().collect();
            assert!(received.iter().any(|event| matches!(event,
                Event::Auth(AuthStatus::Failed(message)) if message.contains("3001")
            )));
            assert!(
                !received.iter().any(|event| matches!(
                    event,
                    Event::Auth(AuthStatus::WaitingForBrowser { .. })
                ))
            );
            assert!(worker.cancel_signin.is_none());
            assert!(worker.authorizing_source.is_none());
        }
        let _ = std::fs::remove_dir_all(root);
    }

    /// a song waiting for this computer always gets an answer, and a retry in
    /// the background stops being quiet about it.
    #[test]
    fn a_waiting_song_always_hears_back_from_the_player() {
        let (runtime, mut worker, events, root) = test_worker("start-playback");
        let _entered = runtime.enter();
        worker.start_playback();
        assert!(matches!(
            events.try_recv().unwrap(),
            Event::Playback(LocalPlayback::Failed(message)) if message.contains("signing in")
        ));

        worker.signed_in = true;
        worker.engine_busy = true;
        worker.engine_retry_quiet = true;
        worker.start_playback();
        assert!(matches!(
            events.try_recv().unwrap(),
            Event::Playback(LocalPlayback::Connecting)
        ));
        assert!(!worker.engine_retry_quiet, "its failure will be shown");

        worker.engine_busy = false;
        worker.premium = Some(false);
        worker.start_playback();
        assert!(matches!(
            events.try_recv().unwrap(),
            Event::Playback(LocalPlayback::Failed(message)) if message == PREMIUM_NEEDED
        ));
        let _ = std::fs::remove_dir_all(root);
    }

    /// the same for playback authorization: a visible failure, nothing started.
    #[test]
    fn occupied_playback_port_fails_before_the_browser_opens() {
        let (runtime, mut worker, events, root) = test_worker("occupied-playback-port");
        let _entered = runtime.enter();
        let _occupied =
            std::net::TcpListener::bind(("127.0.0.1", crate::auth::PLAYBACK_REDIRECT_PORT))
                .unwrap();
        worker.authorize_playback();
        let received: Vec<_> = events.try_iter().collect();
        assert!(received.iter().any(|event| matches!(event,
            Event::Playback(LocalPlayback::Failed(message)) if message.contains("8898")
        )));
        assert!(
            !received
                .iter()
                .any(|event| matches!(event, Event::Playback(LocalPlayback::Authorizing)))
        );
        assert!(worker.cancel_signin.is_none());

        // a new Premium sign-in goes straight on to approving playback; one
        // restored at launch waits for the first song.
        let user = User {
            id: "listener".into(),
            product: Some("premium".into()),
            ..User::default()
        };
        let token = crate::auth::StoredToken::default();
        for fresh in [false, true] {
            worker.api.clear(ApiSource::Shared);
            worker
                .api
                .set_state(ApiSource::Shared, SessionState::Authorizing);
            worker.authorizing_source = fresh.then_some(ApiSource::Shared);
            worker.on_web_verified(ApiSource::Shared, token.clone(), user.clone());
            let asked = events.try_iter().any(|event| {
                matches!(event,
                Event::Playback(LocalPlayback::Failed(message)) if message.contains("8898"))
            });
            assert_eq!(asked, fresh);
        }
        let _ = std::fs::remove_dir_all(root);
    }

    /// old "none"s stop counting, old finds keep working, and an expired find
    /// still answers when there is no session to ask.
    #[tokio::test]
    async fn spotify_lyrics_answers_are_versioned() {
        let root =
            std::env::temp_dir().join(format!("woofer-spotify-lyrics-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let found = Some(crate::lyrics::Lyrics {
            lines: crate::lyrics::parse_lrc("[00:01.00] A test line"),
            synced: true,
            instrumental: false,
        });

        crate::lyrics::store(&root.join("spotify-kept.json"), &found);
        assert_eq!(
            spotify_lyrics(None, "spotify:track:kept", &root).await,
            found
        );

        crate::lyrics::store(&root.join("spotify-gone.json"), &None);
        assert!(
            spotify_lyrics(None, "spotify:track:gone", &root)
                .await
                .is_none()
        );

        let stale = root.join("spotify-v2-old.json");
        crate::lyrics::store(&stale, &found);
        let old = std::time::SystemTime::now() - Duration::from_secs(60 * 60 * 24 * 60);
        std::fs::File::options()
            .write(true)
            .open(&stale)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(old))
            .unwrap();
        assert!(crate::lyrics::cached(&stale).is_none());
        assert_eq!(
            spotify_lyrics(None, "spotify:track:old", &root).await,
            found
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    /// a reset connection is retried quietly with a growing backoff; a
    /// rejected credential is not, and signing out cancels what is waiting.
    #[test]
    fn failed_engine_connection_retries_with_the_saved_credential() {
        let (runtime, mut worker, events, root) = test_worker("engine-retry");
        let _entered = runtime.enter();
        worker.signed_in = true;
        let reset = "Couldn't reach Spotify: connection reset";

        // nothing saved, nothing to retry with.
        worker.on_engine_connected(None, Some(reset.into()));
        assert_eq!(worker.engine_retries, 0);

        worker
            .engine_config
            .open_cache()
            .unwrap()
            .save_credentials(&Credentials::with_password("alice", "dummy-grant"));
        let _ = events.try_iter().count();
        worker.on_engine_connected(None, Some(reset.into()));
        assert_eq!(worker.engine_retries, 1);
        let shown = |events: &std::sync::mpsc::Receiver<Event>| {
            events
                .try_iter()
                .filter(|event| matches!(event, Event::Playback(LocalPlayback::Failed(_))))
                .count()
        };
        assert_eq!(shown(&events), 1);

        // a superseded retry does nothing.
        worker.retry_engine(worker.engine_retry_generation - 1);
        assert!(!worker.engine_busy);

        // a background retry that fails again keeps the error already shown.
        worker.engine_retry_quiet = true;
        worker.on_engine_connected(None, Some(reset.into()));
        assert_eq!(worker.engine_retries, 2);
        assert_eq!(shown(&events), 0);
        assert!(!worker.engine_retry_quiet);

        let rejected = "Spotify rejected the saved sign-in. Please sign in again.";
        worker.cancel_engine_retry();
        worker.on_engine_connected(None, Some(rejected.into()));
        assert_eq!(worker.engine_retries, 0);
        assert_eq!(shown(&events), 1);

        worker.on_engine_connected(None, Some(reset.into()));
        let generation = worker.engine_retry_generation;
        worker.sign_out();
        assert_eq!(worker.engine_retries, 0);
        assert!(worker.engine_retry_generation > generation);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn engine_retries_back_off_then_settle_at_ten_minutes() {
        let seconds: Vec<u64> = (0..8).map(|n| engine_retry_delay(n).as_secs()).collect();
        assert_eq!(seconds, [5, 15, 60, 120, 300, 600, 600, 600]);
        assert!(is_terminal_connect_error(PREMIUM_NEEDED));
        assert!(!is_terminal_connect_error("Couldn't reach Spotify: reset"));
    }

    #[tokio::test]
    #[ignore = "requires the built starter module"]
    async fn starter_installs_and_caches_each_kind_separately() {
        use crate::plugins::manager;
        let root = std::env::temp_dir().join(format!("woofer-starter-{}", std::process::id()));
        let dirs = AppDirs {
            config: root.join("config"),
            state: root.join("state"),
            cache: root.join("cache"),
        };
        let wasm = std::fs::read(
            "plugins/starter/target/wasm32-unknown-unknown/release/woofer_plugin_starter.wasm",
        )
        .unwrap();
        let plugin = manager::install_blocking(&dirs, &wasm).unwrap();
        assert_eq!(
            manager::list_metadata_cached(&dirs),
            std::slice::from_ref(&plugin)
        );
        let cache = dirs.translations_cache_dir();
        for kind in ["translate", "romanize", "translate", "romanize"] {
            let expected = if kind == "translate" {
                "Good morning"
            } else {
                "Ohayō"
            };
            let answer = plugin_half(
                &dirs,
                &cache,
                &plugin,
                kind,
                &Default::default(),
                "en",
                &["おはよう"],
            )
            .await
            .unwrap();
            assert_eq!(answer, Some(vec![Some(expected.into())]));
            assert!(
                plugin_half(
                    &dirs,
                    &cache,
                    &plugin,
                    kind,
                    &Default::default(),
                    "en",
                    &["other"]
                )
                .await
                .unwrap()
                .is_none()
            );
        }
        let mut chains = crate::settings::ProviderChains::default();
        chains.options.insert(
            plugin.sha256.clone(),
            [("greeting".into(), "Morning!".into())].into(),
        );
        let configured = plugin_half(
            &dirs,
            &cache,
            &plugin,
            "translate",
            &chains,
            "en",
            &["おはよう"],
        )
        .await
        .unwrap();
        assert_eq!(configured, Some(vec![Some("Morning!".into())]));
        manager::remove(&dirs, &plugin.id);
        assert!(manager::list_metadata_cached(&dirs).is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }

    /// A listed plugin without a folder behind it, for the pure walks.
    fn provider(id: &str, kind: &str) -> crate::plugins::manager::Plugin {
        crate::plugins::manager::Plugin {
            id: id.to_string(),
            name: id.to_string(),
            publisher: "kreatzzz".to_string(),
            version: "1.0.0".to_string(),
            homepage: String::new(),
            capabilities: vec![crate::plugins::PluginManifest::provider_capability(kind)],
            domains: Vec::new(),
            settings: Vec::new(),
            sha256: String::new(),
        }
    }

    #[test]
    fn missing_recommendations_endpoint_hides_only_that_optional_shelf() {
        for status in [403, 404, 410] {
            let error = ApiError::Status {
                status,
                message: "not available".into(),
            };
            assert!(recommendations_unavailable(&error));
        }
        for status in [400, 429, 500] {
            let error = ApiError::Status {
                status,
                message: "request failed".into(),
            };
            assert!(!recommendations_unavailable(&error));
        }
    }

    fn chains(translate: &[&str]) -> crate::settings::ProviderChains {
        crate::settings::ProviderChains {
            translate: translate.iter().map(|id| id.to_string()).collect(),
            ..crate::settings::ProviderChains::default()
        }
    }

    #[tokio::test]
    async fn the_chain_stops_at_the_first_provider_holding_data() {
        let plugins = vec![
            provider("acme", "translate"),
            provider("deepl", "translate"),
        ];
        let held = chains(&["acme", "deepl"]);
        let health = crate::plugins::manager::PluginHealth::default();
        let found: Option<String> = first_provider_data(
            &plugins,
            &held,
            "translate",
            &health,
            |_, _| {},
            |plugin| {
                let id = plugin.id.clone();
                async move {
                    match id.as_str() {
                        // The first link has nothing for this input.
                        "acme" => Ok(None),
                        _ => Ok(Some(format!("data from {id}"))),
                    }
                }
            },
        )
        .await;
        assert_eq!(found.unwrap(), "data from deepl");
    }

    #[tokio::test]
    async fn a_failure_moves_the_chain_its_way_down() {
        let plugins = vec![
            provider("acme", "translate"),
            provider("deepl", "translate"),
        ];
        let held = chains(&["acme", "deepl"]);
        let health = crate::plugins::manager::PluginHealth::default();
        let found: Option<String> = first_provider_data(
            &plugins,
            &held,
            "translate",
            &health,
            |_, _| {},
            |plugin| {
                let id = plugin.id.clone();
                async move {
                    match id.as_str() {
                        // A trap, a timeout, a refused URL: the same to the walk.
                        "acme" => Err("the sandbox ran dry".to_string()),
                        _ => Ok(Some(format!("data from {id}"))),
                    }
                }
            },
        )
        .await;
        assert_eq!(found.unwrap(), "data from deepl");
    }

    #[tokio::test]
    async fn three_failures_disable_a_provider_for_the_session() {
        let plugins = vec![
            provider("acme", "translate"),
            provider("deepl", "translate"),
        ];
        let held = chains(&["acme", "deepl"]);
        let health = crate::plugins::manager::PluginHealth::default();
        let acme_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let mut disabled_notifications = 0;
        for _ in 0..3 {
            let calls = Arc::clone(&acme_calls);
            let found: Option<String> = first_provider_data(
                &plugins,
                &held,
                "translate",
                &health,
                |plugin, change| {
                    if plugin.id == "acme"
                        && matches!(
                            change,
                            crate::plugins::manager::PluginHealthChange::Disabled(_)
                        )
                    {
                        disabled_notifications += 1;
                    }
                },
                |plugin| {
                    let id = plugin.id.clone();
                    let calls = Arc::clone(&calls);
                    async move {
                        if id == "acme" {
                            calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            Err("upstream is down".into())
                        } else {
                            Ok(Some("fallback".into()))
                        }
                    }
                },
            )
            .await;
            assert_eq!(found.as_deref(), Some("fallback"));
        }
        assert_eq!(acme_calls.load(std::sync::atomic::Ordering::Relaxed), 3);
        assert_eq!(disabled_notifications, 1);

        // The disabled plugin is skipped without invoking its callback or
        // counting another failure; the next provider remains deterministic.
        let calls = Arc::clone(&acme_calls);
        let found: Option<String> = first_provider_data(
            &plugins,
            &held,
            "translate",
            &health,
            |_, _| {},
            |plugin| {
                let id = plugin.id.clone();
                let calls = Arc::clone(&calls);
                async move {
                    if id == "acme" {
                        calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        Err("must not run".into())
                    } else {
                        Ok(Some("fallback".into()))
                    }
                }
            },
        )
        .await;
        assert_eq!(found.as_deref(), Some("fallback"));
        assert_eq!(acme_calls.load(std::sync::atomic::Ordering::Relaxed), 3);
    }

    #[tokio::test]
    async fn a_chain_of_misses_and_failures_answers_none() {
        let plugins = vec![
            provider("acme", "translate"),
            provider("deepl", "translate"),
        ];
        let held = chains(&["acme", "deepl"]);
        let health = crate::plugins::manager::PluginHealth::default();
        let found: Option<String> = first_provider_data(
            &plugins,
            &held,
            "translate",
            &health,
            |_, _| {},
            |plugin| {
                let id = plugin.id.clone();
                async move {
                    match id.as_str() {
                        "acme" => Ok(None),
                        _ => Err("broken".to_string()),
                    }
                }
            },
        )
        .await;
        assert_eq!(found, None);
    }

    #[tokio::test]
    async fn an_empty_chain_resolves_to_nothing_and_the_built_ins_answer() {
        // No plugin is in the chain, so the walk resolves to nothing and
        // the built-ins — standing behind the walk, never inside it —
        // would answer.
        let plugins = vec![provider("acme", "translate")];
        let found = first_provider_data(
            &plugins,
            &crate::settings::ProviderChains::default(),
            "translate",
            &crate::plugins::manager::PluginHealth::default(),
            |_, _| {},
            |_| async { Ok(Some("data".to_string())) },
        )
        .await;
        assert_eq!(found, None);
        // With the plugin seated, the same walk asks it first.
        let held = chains(&["acme"]);
        let health = crate::plugins::manager::PluginHealth::default();
        let found = first_provider_data(
            &plugins,
            &held,
            "translate",
            &health,
            |_, _| {},
            |_| async { Ok(Some("data".to_string())) },
        )
        .await;
        assert_eq!(found.unwrap(), "data");
    }
}
