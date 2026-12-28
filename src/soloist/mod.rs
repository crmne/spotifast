//! Optional, user-installed Spotify Soloist. Spotifast owns only the child it
//! started, and keeps its files and credentials separate from librespot.
mod audio;
pub mod install;
mod owned;
#[cfg(target_os = "linux")]
mod priority;
mod protocol;
pub mod quality;
mod redact;
mod volume;
use crate::{
    credentials::{Grant, Lease},
    http::Http,
    paths::AppDirs,
};
use anyhow::{Context, Result, bail, ensure};
pub use audio::OutputVolume;
pub use protocol::Client;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    borrow::Cow,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::watch;

/// No Debug: a personal Soloist key is a usable secret.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Key {
    pub account: String,
    pub value: String,
}
impl Key {
    pub fn valid(&self) -> bool {
        !self.account.is_empty()
            && !self.value.is_empty()
            && self.value.len() <= 4096
            && self.value.bytes().all(|b| b.is_ascii_graphic())
    }
}

/// Why the player stopped or could not start. The interface says it in the
/// listener's language, and decides from it whether to try again unasked.
#[derive(Clone, Debug, PartialEq)]
pub enum Failure {
    Unsupported,
    NotSignedIn,
    InvalidKey,
    KeyStore,
    Download,
    NotReady,
    SlowStart,
    Stopped,
    Unstable,
    AudioLost,
    Expired,
    /// Spotify's current build kept crashing here, and there is no working
    /// build to go back to.
    BadBuild,
    Other(String),
}
impl Failure {
    /// Whether starting again could work without the listener doing anything.
    pub fn retries(&self) -> bool {
        !matches!(
            self,
            Self::Unsupported | Self::InvalidKey | Self::KeyStore | Self::Expired | Self::BadBuild
        )
    }
    pub fn message(&self, locale: crate::i18n::Locale) -> Cow<'static, str> {
        use crate::i18n::gettext;
        match self {
            Self::Unsupported => gettext(
                locale,
                "Spotify has not published Soloist for this platform. The built-in player remains available.",
            ),
            Self::NotSignedIn => gettext(
                locale,
                "Spotify hasn't confirmed your sign-in yet. Try again in a moment.",
            ),
            Self::InvalidKey => gettext(locale, "That doesn't look like a Soloist key."),
            Self::KeyStore => gettext(
                locale,
                "Spotifast couldn't reach your saved key. Unlock the system credential store and try again.",
            ),
            Self::Download => gettext(
                locale,
                "Spotifast couldn't download Soloist. Check your connection and try again.",
            ),
            Self::NotReady => gettext(
                locale,
                "Soloist stopped while starting. Check your key and this computer's audio service.",
            ),
            Self::SlowStart => gettext(locale, "Soloist took too long to start."),
            Self::Stopped => gettext(locale, "Soloist stopped unexpectedly."),
            Self::Unstable => gettext(locale, "Soloist keeps losing its connection."),
            Self::AudioLost => gettext(locale, "Soloist lost its audio output."),
            Self::Expired => gettext(
                locale,
                "This Soloist build has expired, and Spotify hasn't published a new one yet.",
            ),
            Self::BadBuild => gettext(
                locale,
                "Spotify's current Soloist build keeps crashing on this computer. Use the built-in player until Spotify publishes a new one.",
            ),
            Self::Other(error) => error.clone().into(),
        }
    }
}
impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Other(error) => f.write_str(error),
            other => write!(f, "{other:?}"),
        }
    }
}
impl std::error::Error for Failure {}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Status {
    #[default]
    Off,
    Starting,
    NeedsKey,
    Downloading {
        received: u64,
        total: u64,
    },
    Pairing {
        name: String,
        version: String,
    },
    Ready {
        name: String,
        version: String,
        expires: u64,
    },
    Failed(Failure),
}
impl Status {
    pub fn name(&self) -> Option<&str> {
        match self {
            Self::Pairing { name, .. } | Self::Ready { name, .. } => Some(name),
            _ => None,
        }
    }
}
#[derive(Clone, Debug)]
pub enum Update {
    Status(Status),
    Audio(bool),
    OutputVolume,
    Changed {
        queue: bool,
    },
    UpdateReady(String),
    UpdateFailed,
    /// A new build kept crashing, and Soloist went back to the one before.
    RolledBack,
    /// The stream Soloist reported for a file it opened: the format from its
    /// log, or the quality from the API of Soloist 2.1 and newer. `None`
    /// once it stops.
    Stream(Option<quality::Stream>),
    /// A Soloist 2.1 snapshot for this track named no quality tier, or
    /// `unknown`: whatever was cached for it no longer holds, and only it.
    /// The URI is empty when the snapshot carried no item.
    QualityUnknown(String),
    /// Soloist logged its first Connect cluster message: it has registered
    /// with Spotify, so the device list can name it now.
    Registered,
    /// The key could not be saved. It still serves until Spotifast quits.
    KeyNotKept,
}
pub type Notify = Arc<dyn Fn(Update) + Send + Sync>;

pub struct Handle {
    pub account: String,
    stop: watch::Sender<bool>,
    task: Option<tokio::task::JoinHandle<()>>,
    pub client: Client,
}
impl Handle {
    pub fn start(config: Config) -> Self {
        let (stop, stopped) = watch::channel(false);
        let client = Client::default();
        let running = client.clone();
        let account = config.account.clone();
        let notify = config.notify.clone();
        let task = tokio::spawn(async move {
            let result = run(config, running.clone(), stopped).await;
            running.clear();
            if let Err(error) = result {
                log::warn!("Soloist failed: {error:#}");
                let failure = error
                    .downcast_ref::<Failure>()
                    .cloned()
                    .unwrap_or_else(|| Failure::Other(error.to_string()));
                notify(Update::Status(Status::Failed(failure)));
            }
        });
        Self {
            account,
            stop,
            task: Some(task),
            client,
        }
    }
    pub fn is_running(&self) -> bool {
        self.task.as_ref().is_some_and(|task| !task.is_finished())
    }
    pub async fn stop(mut self) {
        self.client.clear();
        let _ = self.stop.send(true);
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        self.client.clear();
        let _ = self.stop.send(true);
    }
}

pub(crate) fn account_dir(dirs: &AppDirs, account: &str) -> PathBuf {
    dirs.state
        .join("soloist")
        .join("accounts")
        .join(format!("{:x}", Sha256::digest(account.as_bytes())))
}
pub async fn forget(dirs: &AppDirs) -> Result<()> {
    let path = dirs.state.join("soloist").join("accounts");
    match tokio::fs::remove_dir_all(path).await {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

pub struct Config {
    pub dirs: AppDirs,
    pub account: String,
    pub key: Option<String>,
    /// A key entered earlier in this session, used when the store holds none
    /// or cannot be read: a key the store refused still works until
    /// Spotifast quits (#1473).
    pub session_key: Option<String>,
    pub lease: Lease,
    pub http: Http,
    pub notify: Notify,
    pub audio_config: crate::player::EngineConfig,
    pub output_volume: OutputVolume,
    pub prefs: quality::Prefs,
}

/// The key to start with when none was just entered: the stored one for this
/// account, else one entered earlier this session. A store that cannot be
/// reached asks for the key rather than failing (#1473); only a locked or
/// broken store is an error.
fn stored_or_session_key(
    loaded: std::result::Result<crate::credentials::Loaded, crate::credentials::Error>,
    session: Option<Key>,
    account: &str,
) -> std::result::Result<Option<Key>, crate::credentials::Error> {
    use crate::credentials::Error;
    match loaded {
        Ok(loaded) => match loaded.grant {
            Some(Grant::Soloist(key)) if key.account == account => Ok(Some(key)),
            _ => Ok(session),
        },
        Err(Error::Unavailable | Error::Timeout) => Ok(session),
        Err(error) => session.map(Some).ok_or(error),
    }
}

async fn run(args: Config, client: Client, mut stopped: watch::Receiver<bool>) -> Result<()> {
    let Config {
        dirs,
        account,
        key,
        session_key,
        lease,
        http,
        notify,
        audio_config,
        output_volume,
        prefs,
    } = args;
    ensure!(install::supported(), Failure::Unsupported);
    notify(Update::Status(Status::Starting));
    let prepare = async {
        let key = match key {
            Some(value) => {
                let key = Key {
                    account: account.clone(),
                    value: value.trim().into(),
                };
                ensure!(key.valid(), Failure::InvalidKey);
                match lease.save(Grant::Soloist(key.clone())).await {
                    Ok(()) => {}
                    // A newer sign-in replaced this one while it saved.
                    Err(error @ crate::credentials::Error::Stale) => {
                        return Err(anyhow::Error::new(error).context(Failure::KeyStore));
                    }
                    // A store that cannot keep the key, such as a Flatpak
                    // with no Secret portal backend, must not stop a valid
                    // key from playing: use it for this session, as a
                    // sign-in is, and say why it will be asked for again.
                    Err(error) => {
                        log::warn!("the Soloist key could not be saved: {error:?}");
                        notify(Update::KeyNotKept);
                    }
                }
                key
            }
            None => {
                let session = session_key
                    .map(|value| Key {
                        account: account.clone(),
                        value,
                    })
                    .filter(Key::valid);
                match stored_or_session_key(lease.load().await, session, &account) {
                    Ok(Some(key)) => key,
                    Ok(None) => {
                        notify(Update::Status(Status::NeedsKey));
                        return Ok(None);
                    }
                    Err(error) => return Err(anyhow::Error::new(error).context(Failure::KeyStore)),
                }
            }
        };
        let root = dirs.state.join("soloist").join("builds");
        let data = account_dir(&dirs, &account);
        let prepare_root = root.clone();
        let prepare_data = data.clone();
        tokio::task::spawn_blocking(move || -> Result<()> {
            if let Some(parent) = prepare_root.parent() {
                install::private_dir(parent)?;
            }
            install::private_dir(&prepare_root)?;
            install::private_dir(&prepare_data)?;
            Ok(())
        })
        .await??;
        let instance =
            install::instance_id(root.parent().expect("Soloist state directory")).await?;
        // Include the installation identity as well as the account/profile:
        // different computers can have identical state paths and usernames.
        let suffix = format!(
            "{:x}",
            Sha256::digest(format!("{instance}:{}", data.to_string_lossy()).as_bytes())
        );
        let name = format!("Spotifast Soloist ({})", &suffix[..8]);
        // A build that kept crashing here is never started again. The
        // previous build stands in if the newer ones are bad.
        let trial = install::trial(&root).await;
        let mut build = None;
        for pointer in ["pending.json", "current.json", "previous.json"] {
            if let Some(saved) = install::saved(&root, pointer).await
                && !trial.is_bad(&saved.digest)
            {
                build = Some(saved);
                break;
            }
        }
        let build = match build {
            Some(build) => build,
            None => {
                let build = install::download(&root, &http, &|received, total| {
                    notify(Update::Status(Status::Downloading { received, total }))
                })
                .await
                .context(Failure::Download)?;
                if trial.is_bad(&build.digest) {
                    log::warn!(
                        "Spotify still serves Soloist {}, which kept crashing on this computer",
                        build.label()
                    );
                    bail!(Failure::BadBuild);
                }
                build
            }
        };
        Ok::<_, anyhow::Error>(Some((key, root, data, name, build)))
    };
    let prepared = tokio::select! {
        _ = stopped.changed() => return Ok(()),
        result = prepare => result?,
    };
    let Some((key, root, data, name, mut build)) = prepared else {
        return Ok(());
    };
    let keep = install::kept(&root, &build).await;
    let _ = install::collect(&root, &keep).await;
    let mut expired_retries = 0;
    loop {
        if *stopped.borrow() {
            return Ok(());
        }
        let previous = install::saved(&root, "current.json").await;
        let outcome = process(
            Player {
                root: &root,
                data: &data,
                name: &name,
                key: &key,
                build: &build,
                http: &http,
                notify: &notify,
                client: &client,
                audio_config: &audio_config,
                output_volume: &output_volume,
                prefs,
            },
            stopped.clone(),
        )
        .await;
        let outcome = match outcome {
            Ok(outcome) => outcome,
            Err(_)
                if previous
                    .as_ref()
                    .is_some_and(|old| old.digest != build.digest) =>
            {
                build = previous.expect("checked previous build");
                // Restore the pointer before retrying. If the old player also
                // fails, it must report the error instead of bouncing forever
                // between two installed builds.
                install::remember(&root, "current.json", &build).await?;
                let _ = tokio::fs::remove_file(root.join("pending.json")).await;
                notify(Update::UpdateFailed);
                continue;
            }
            Err(error) => return Err(error),
        };
        match outcome {
            Outcome::Stopped => return Ok(()),
            Outcome::Crashed { early } => {
                if !early || !bad_now(&root, &build).await? {
                    bail!(Failure::Stopped);
                }
                let Some(previous) = fallback(&root, &build).await else {
                    // Spotify may have published another build since this
                    // one was installed: a build that once worked is not
                    // looked at again until it nears expiry (#1412).
                    let progress = |received, total| {
                        notify(Update::Status(Status::Downloading { received, total }))
                    };
                    let next = tokio::select! {
                        _ = stopped.changed() => return Ok(()),
                        result = install::download(&root, &http, &progress) => result,
                    };
                    match next {
                        Ok(next) if !install::trial(&root).await.is_bad(&next.digest) => {
                            log::warn!("Trying Soloist {}, which Spotify now serves", next.label());
                            build = next;
                            continue;
                        }
                        Ok(_) => {}
                        Err(error) => {
                            log::warn!("Looking for another Soloist build failed: {error:#}")
                        }
                    }
                    log::warn!(
                        "No working Soloist build to go back to; waiting for Spotify to publish a new one"
                    );
                    bail!(Failure::BadBuild);
                };
                log::warn!("Going back to Soloist {}", previous.label());
                install::remember(&root, "current.json", &previous).await?;
                for pointer in ["previous.json", "pending.json"] {
                    let _ = tokio::fs::remove_file(root.join(pointer)).await;
                }
                notify(Update::RolledBack);
                build = previous;
            }
            Outcome::Update(next) => build = next,
            Outcome::Expired if expired_retries == 0 => {
                expired_retries += 1;
                let progress = |received, total| {
                    notify(Update::Status(Status::Downloading { received, total }))
                };
                build = tokio::select! {
                    _ = stopped.changed() => return Ok(()),
                    result = install::download(&root, &http, &progress) => result.context(Failure::Download)?,
                };
                ensure!(
                    !install::trial(&root).await.is_bad(&build.digest),
                    Failure::BadBuild
                );
            }
            Outcome::Expired => bail!(Failure::Expired),
        }
    }
}

/// Records an early crash of `build`, and whether it has now crashed early
/// often enough in a row to be bad here.
async fn bad_now(root: &std::path::Path, build: &install::Build) -> Result<bool> {
    let mut trial = install::trial(root).await;
    let limit = trial.limit(&build.digest);
    let bad = trial.crashed(build);
    let crashes = trial.crashes;
    install::record(root, &trial).await?;
    if bad {
        log::warn!(
            "Soloist {} crashed soon after starting {limit} times in a row; it will not be used again on this computer",
            build.label(),
        );
    } else {
        log::warn!(
            "Soloist {} crashed soon after starting ({crashes} of {limit} in a row before Spotifast stops using it)",
            build.label()
        );
    }
    Ok(bad)
}

/// Records a run of `build` that played or kept running: it ends its trial
/// and its row of crashes. The build it replaced stays installed, so a
/// build that later crashes at every start has one to go back to.
async fn prove(root: &std::path::Path, build: &install::Build) -> Result<()> {
    let mut trial = install::trial(root).await;
    let before = trial.clone();
    let ended = trial.proved(build);
    if trial != before {
        install::record(root, &trial).await?;
    }
    if ended {
        log::info!("Soloist {} works on this computer", build.label());
    }
    Ok(())
}

/// The build a bad `build` replaced, if it is still installed, intact and
/// not bad itself.
async fn fallback(root: &std::path::Path, build: &install::Build) -> Option<install::Build> {
    let previous = install::saved(root, "previous.json").await?;
    (previous.digest != build.digest && !install::trial(root).await.is_bad(&previous.digest))
        .then_some(previous)
}

/// Whether a player that exited by itself, after its API came up, counts
/// against its build: it failed (not a clean exit, not 10 for an
/// expired build), it never played, and it ran for less than `TRIAL`.
fn early_crash(code: Option<i32>, played: bool, ran: Duration) -> bool {
    !matches!(code, Some(0 | 10)) && !played && ran < install::TRIAL
}

enum Outcome {
    Stopped,
    Update(install::Build),
    Expired,
    /// The player exited by itself after its API came up.
    Crashed {
        early: bool,
    },
}
struct Player<'a> {
    root: &'a std::path::Path,
    data: &'a std::path::Path,
    name: &'a str,
    key: &'a Key,
    build: &'a install::Build,
    http: &'a Http,
    notify: &'a Notify,
    client: &'a Client,
    audio_config: &'a crate::player::EngineConfig,
    output_volume: &'a OutputVolume,
    prefs: quality::Prefs,
}
struct CancelDownload(tokio::task::AbortHandle);
impl Drop for CancelDownload {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// What a Soloist 2.1 `playback_state` snapshot says about its track: the
/// quality it names, or that no tier is known for it, in which case the
/// cached report must go with the snapshot that stopped naming one.
fn stream_report(message: &Value) -> Update {
    match quality::from_playback_state(message) {
        Some(stream) => Update::Stream(Some(stream)),
        None => Update::QualityUnknown(
            message["item"]["uri"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
        ),
    }
}
async fn process(player: Player<'_>, mut stopped: watch::Receiver<bool>) -> Result<Outcome> {
    let Player {
        root,
        data,
        name,
        key,
        build,
        http,
        notify,
        client,
        audio_config,
        output_volume,
        prefs,
    } = player;
    for file in ["ws.addr", "ws.port"] {
        let _ = tokio::fs::remove_file(data.join(file)).await;
    }
    let (builds, account) = (root.to_owned(), data.to_owned());
    let _ = tokio::task::spawn_blocking(move || {
        reclaim(&builds, &account);
        quality::apply(&account, &prefs);
    })
    .await;
    // PipeWire can run beside PulseAudio with no audio of its own (#1217).
    #[cfg(target_os = "linux")]
    let server = audio::Server::probe().await;
    #[cfg(target_os = "linux")]
    let routes = server.routes();
    #[cfg(not(target_os = "linux"))]
    let routes = true;
    let bridge = if routes {
        audio::Bridge::open(audio_config.clone(), output_volume.clone()).await
    } else {
        None
    };
    let mut command = tokio::process::Command::new(build.path(root));
    #[cfg(target_os = "linux")]
    if let Some(bridge) = &bridge {
        play_into(&mut command, &bridge.name);
    }
    #[cfg(target_os = "linux")]
    if server.hides_from_child() {
        log::info!("PipeWire plays no audio here, so Soloist uses its ordinary output");
        command.env("PIPEWIRE_REMOTE", audio::NO_PIPEWIRE);
    }
    command
        .args([
            "--device-name",
            name,
            "--api-key",
            &key.value,
            "--ws",
            "127.0.0.1:0",
            "--cache-size",
            "512",
            "--verbose",
        ])
        .arg("--data-dir")
        .arg(data)
        .arg("--cache-dir")
        .arg(data.join("cache"))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x08000000);
    // What makes realtime for its audio threads safe to ask for.
    #[cfg(target_os = "linux")]
    priority::bound_realtime(&mut command);
    #[cfg(target_os = "linux")]
    let terminal = terminal::attach(&mut command)
        .inspect_err(|error| log::warn!("Soloist's output stays on a pipe: {error}"))
        .ok();
    // Soloist currently requires the key in argv. Never log this command or
    // the child's output: it stays in the private data directory, without the
    // key. See the documented upstream limitation.
    // The bond ends the child with Spotifast however Spotifast exits, and
    // is let go only after the child has been reaped below.
    let (mut child, bond) = owned::spawn(command).await.context(Failure::NotReady)?;
    let started = Instant::now();
    let listening = Arc::new(tokio::sync::Notify::new());
    // Soloist 2.1 and newer report the delivered stream's quality on their
    // API snapshots; older builds report a format only in their verbose log.
    let api_quality = quality::reports_quality(&build.version);
    let mut outputs: Vec<Output> = Vec::new();
    #[cfg(target_os = "linux")]
    outputs.extend(terminal.map(terminal::reader));
    outputs.extend(child.stdout.take().map(|stdout| Box::new(stdout) as Output));
    outputs.extend(child.stderr.take().map(|stderr| Box::new(stderr) as Output));
    let (reporting, output_readers) = keep_output(
        &data.join("soloist-output.log"),
        redact::Redaction::new(&key.value, &key.account),
        notify,
        &listening,
        !api_quality,
        outputs,
    )
    .await;
    #[cfg(target_os = "macos")]
    exit_guard::watch(child.id());
    if let Some(bridge) = &bridge {
        bridge.child(child.id().context("Missing Soloist process")?);
    }
    let mut cancellation = stopped.clone();
    // Whether the API came up, this run's good run is still to be recorded,
    // and it has played: what decides whether an exit counts against the
    // build.
    let mut api_up = false;
    let mut unproven = false;
    let mut played = false;
    let work = async {
        let port = tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                if let Some(exit) = child.try_wait()? {
                    log::warn!("Soloist exited before it was ready: {exit}");
                    note_limit(&exit);
                    if exit.code() == Some(10) {
                        return Ok(None);
                    }
                    bail!(Failure::NotReady);
                }
                if let Ok(text) = tokio::fs::read_to_string(data.join("ws.port")).await
                    && let Ok(port) = text.trim().parse::<u16>()
                    && port != 0
                {
                    let address = tokio::fs::read_to_string(data.join("ws.addr")).await?;
                    ensure!(
                        address.trim() == "127.0.0.1",
                        "Soloist did not bind its API to this computer"
                    );
                    break Ok(Some(port));
                }
                tokio::select! {
                    _ = listening.notified() => {}
                    _ = tokio::time::sleep(PORT_FALLBACK) => {}
                }
            }
        })
        .await
        .context(Failure::SlowStart)??;
        let Some(port) = port else {
            return Ok(Outcome::Expired);
        };
        let mut socket = tokio::time::timeout(Duration::from_secs(5), protocol::connect(port))
            .await
            .context(Failure::SlowStart)??;
        install::adopt(root, build).await?;
        api_up = true;
        unproven = true;
        client.listening(Some(port));
        notify(Update::Status(Status::Pairing {
            name: name.into(),
            version: build.version.clone(),
        }));
        let mut audio_tick = tokio::time::interval(Duration::from_millis(250));
        let mut audio_routed = false;
        let mut repairs = audio::Repairs::default();
        let mut rebuilt_at: Option<Instant> = None;
        let mut source_volume = volume::SourceVolume::default();
        let mut listening_volume = volume::ListeningVolume::default();
        let mut idle = false;
        let mut active = true;
        let mut player_idle = false;
        let mut logged_in = false;
        let mut pending = None;
        let mut downloading: Option<tokio::task::JoinHandle<Result<install::Build>>> = None;
        let mut cancel_download = None;
        let mut checked = build.checked;
        let mut tick = tokio::time::interval(Duration::from_secs(30));
        let mut changed = Instant::now() - Duration::from_secs(10);
        let mut changes = tokio::time::interval(Duration::from_millis(400));
        changes.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut pending_change = false;
        let mut pending_queue = false;
        let mut last_reconnect = None;
        loop {
            let mut reconnected = false;
            tokio::select! {
                _ = stopped.changed() => return Ok(Outcome::Stopped),
                _ = audio_tick.tick(), if bridge.is_some() => {
                    let bridge = bridge.as_ref().expect("audio bridge");
                    if bridge.failed() {
                        if !cfg!(target_os = "linux") { bail!(Failure::AudioLost); }
                        match repairs.next(Instant::now()) {
                            audio::Repair::Wait => {}
                            audio::Repair::Rebuild => {
                                log::warn!("Rebuilding Soloist's audio route after: {}", bridge.fault().unwrap_or_default());
                                if bridge.rebuild().await { rebuilt_at = Some(Instant::now()); }
                            }
                            audio::Repair::GiveUp => bail!(Failure::AudioLost),
                        }
                        continue;
                    }
                    // A rebuilt route Soloist never came back to is a player
                    // playing into nothing: only starting it again helps.
                    if bridge.routed() { rebuilt_at = None; }
                    client.audio_delay(bridge.delay_ms());
                    if rebuilt_at.is_some_and(|at| at.elapsed() >= REROUTE_LIMIT) && bridge.playing() {
                        log::warn!("Soloist did not return to its rebuilt audio route");
                        bail!(Failure::AudioLost);
                    }
                    if source_volume.maintain(logged_in && bridge.owns_output_volume(), Instant::now())? {
                        reconnected |= protocol::send_reconnecting(&mut socket, port, json!({"command":"set_volume", "volume":100})).await?;
                        reconnected |= protocol::send_reconnecting(&mut socket, port, json!({"command":"get_state"})).await?;
                    }
                    if bridge.routed() != audio_routed { audio_routed = bridge.routed(); notify(Update::Audio(audio_routed)); }
                }
                exit = child.wait() => {
                    let exit = exit?;
                    log::warn!("Soloist exited: {exit}");
                    note_limit(&exit);
                    if exit.code() == Some(10) { return Ok(Outcome::Expired); }
                    return Ok(Outcome::Crashed { early: early_crash(exit.code(), played, started.elapsed()) });
                }
                _ = changes.tick(), if pending_change => {
                    changed = Instant::now();
                    pending_change = false;
                    notify(Update::Changed { queue: std::mem::take(&mut pending_queue) });
                }
                _ = tick.tick() => {
                    reconnected |= protocol::send_reconnecting(&mut socket, port, json!({"command":"get_auth_state"})).await?;
                    if logged_in { reconnected |= protocol::send_reconnecting(&mut socket, port, json!({"command":"get_state"})).await?; }
                    if unproven && started.elapsed() >= install::TRIAL { prove(root, build).await?; unproven = false; }
                    let mut current = build.clone();
                    current.checked = checked;
                    let waiting = install::trial(root).await.waiting(build);
                    if current.due(install::now(), waiting) && downloading.is_none() && pending.is_none() {
                        checked = install::now();
                        let root = root.to_owned();
                        let http = http.clone();
                        let task = tokio::spawn(async move { install::download(&root, &http, &|_, _| {}).await });
                        cancel_download = Some(CancelDownload(task.abort_handle()));
                        downloading = Some(task);
                    }
                    if downloading.as_ref().is_some_and(|task| task.is_finished()) {
                        let result = downloading.take().expect("finished download").await?;
                        drop(cancel_download.take());
                        match result {
                            Ok(mut next) => {
                                next.checked = checked;
                                let bad = install::trial(root).await.is_bad(&next.digest);
                                if bad { log::info!("Spotify still serves Soloist {}, which kept crashing on this computer", next.label()); }
                                if next.digest != build.digest && next.built > build.built && !bad {
                                    install::remember(root, "pending.json", &next).await?;
                                    notify(Update::UpdateReady(next.version.clone()));
                                    pending = Some(next);
                                } else {
                                    let mut same = build.clone(); same.checked = checked;
                                    install::remember(root, "current.json", &same).await?;
                                }
                            }
                            Err(_) => notify(Update::UpdateFailed),
                        }
                    }
                }
                message = protocol::receive_reconnecting(&mut socket, port) => {
                    let (message, received_after_reconnect) = message?;
                    reconnected |= received_after_reconnect;
                    if let Some(message) = message {
                        let owned = bridge.as_ref().is_some_and(|bridge| bridge.owns_output_volume());
                        let (restore, kept) = listening_volume.observe(&message, logged_in && !owned, output_volume, Instant::now());
                        if kept { notify(Update::OutputVolume); }
                        if let Some(bridge) = &bridge { bridge.update(&message); }
                        if let Some(volume) = restore {
                            reconnected |= protocol::send_reconnecting(&mut socket, port, json!({"command":"set_volume", "volume":volume})).await?;
                            reconnected |= protocol::send_reconnecting(&mut socket, port, json!({"command":"get_state"})).await?;
                        }
                        if source_volume.observe(&message, output_volume) { notify(Update::OutputVolume); }
                        if source_volume.maintain(logged_in && message["logged_in"] != false && bridge.as_ref().is_some_and(|bridge| bridge.owns_output_volume()), Instant::now())? {
                            reconnected |= protocol::send_reconnecting(&mut socket, port, json!({"command":"set_volume", "volume":100})).await?;
                            reconnected |= protocol::send_reconnecting(&mut socket, port, json!({"command":"get_state"})).await?;
                        }
                        let kind = message["type"].as_str().unwrap_or_default();
                        // The delivered quality, on the API where Soloist
                        // states it: snapshots arrive on connect, on a change
                        // of track, status, speed or quality, and on the
                        // polls below.
                        if api_quality && kind == "playback_state" {
                            notify(stream_report(&message));
                        }
                        if let Some(value) = message["is_active"].as_bool() { active = value; client.active(active); }
                        if kind == "auth_state" {
                            let authenticated = message["logged_in"].as_bool().unwrap_or(false);
                            if authenticated != logged_in {
                                logged_in = authenticated;
                                if logged_in {
                                    notify(Update::Status(Status::Ready { name: name.into(), version: build.version.clone(), expires: build.built + 90 * install::DAY }));
                                    if let Some(bridge) = &bridge { notify(Update::Audio(bridge.routed())); }
                                    reconnected |= protocol::send_reconnecting(&mut socket, port, json!({"command":"get_state"})).await?;
                                }
                                else { client.bind(None); notify(Update::Status(Status::Pairing { name: name.into(), version: build.version.clone() })); }
                            }
                        }
                        // Pausing retains the queue and context in the live child.
                        // Only an inactive device or an idle player may restart.
                        if matches!(kind, "playback_state" | "playback_changed") {
                            if message["status"] == "idle" { player_idle = true; }
                            else if matches!(message["status"].as_str(), Some("playing" | "buffering" | "paused")) { player_idle = false; }
                            if message["status"] == "playing" && !played {
                                played = true;
                                if unproven { prove(root, build).await?; unproven = false; }
                            }
                        }
                        idle = !active || player_idle;
                        if matches!(kind, "track_changed" | "playback_changed" | "device_changed" | "context_changed" | "options_changed" | "queue_changed" | "position_sync" | "volume_changed") {
                            pending_queue |= matches!(kind, "queue_changed" | "track_changed" | "options_changed");
                            if changed.elapsed() >= Duration::from_millis(400) {
                                changed = Instant::now();
                                pending_change = false;
                                notify(Update::Changed { queue: std::mem::take(&mut pending_queue) });
                            } else { pending_change = true; }
                        }
                    }
                }
            }
            if reconnected {
                // One drop is a hiccup; dropping again at once is a player
                // that won't hold a connection, and retrying would spin.
                if last_reconnect.is_some_and(|at: Instant| at.elapsed() < RECONNECT_WINDOW) {
                    bail!(Failure::Unstable);
                }
                last_reconnect = Some(Instant::now());
                notify(Update::Changed { queue: true });
            }
            if idle && let Some(next) = pending.take() {
                return Ok(Outcome::Update(next));
            }
        }
    };
    let result = tokio::select! {
        _ = cancellation.changed() => Ok(Outcome::Stopped),
        result = work => result,
    };
    // A crash also drops the event socket and the audio route, and either
    // can end the run before the exit is seen. Give the exit a moment to
    // tell a crash apart.
    let result = match result {
        Err(error) if api_up => {
            match tokio::time::timeout(Duration::from_secs(2), child.wait()).await {
                Ok(Ok(exit)) => {
                    log::warn!("Soloist exited: {exit} ({error:#})");
                    if exit.code() == Some(10) {
                        Ok(Outcome::Expired)
                    } else {
                        Ok(Outcome::Crashed {
                            early: early_crash(exit.code(), played, started.elapsed()),
                        })
                    }
                }
                _ => Err(error),
            }
        }
        result => result,
    };
    client.listening(None);
    // The child is retired here, and with it its right to report streams:
    // its readers drain at their own pace and may still hold buffered lines
    // when its replacement is already reporting through the same handle.
    // Fence them first, under the lock they report under, then reap, then
    // let the drain finish so everything the child said is logged before
    // the cache clears and ownership passes.
    *reporting.lock().unwrap_or_else(|p| p.into_inner()) = false;
    // Always reap our own child before another launch or sign-out cleanup.
    let _ = child.kill().await;
    let _ = child.wait().await;
    let _ =
        tokio::time::timeout(OUTPUT_DRAIN, futures_util::future::join_all(output_readers)).await;
    bond.release();
    #[cfg(target_os = "macos")]
    exit_guard::watch(None);
    drop(bridge);
    notify(Update::Audio(false));
    notify(Update::Stream(None));
    result
}

/// Points Soloist's stream at the private `sink`, whether it plays through
/// PipeWire itself or through pipewire-pulse.
#[cfg(target_os = "linux")]
fn play_into(command: &mut tokio::process::Command, sink: &str) {
    let set = |name| std::env::var(name).unwrap_or_default();
    command
        .args(["--pipewire-device", sink])
        .env("PIPEWIRE_PROPS", audio::child_props(&set("PIPEWIRE_PROPS")))
        .env("PULSE_SINK", sink)
        .env("PULSE_PROP", audio::pulse_props(&set("PULSE_PROP")));
}

/// Says so if the realtime limit may be what ended Soloist: one of its audio
/// threads ran 200 ms without sleeping, and the kernel stopped it.
fn note_limit(exit: &std::process::ExitStatus) {
    #[cfg(target_os = "linux")]
    if let Some(signal) = priority::killed_by_limit(exit) {
        log::warn!(
            "Soloist was killed with {signal}. If nothing else stopped it, a realtime audio \
             thread ran {} ms without sleeping and the kernel's RLIMIT_RTTIME ended it, \
             rather than let it hold a CPU; Spotifast starts Soloist again",
            priority::RT_TIME_LIMIT_US / 1000
        );
    }
    #[cfg(not(target_os = "linux"))]
    let _ = exit;
}

/// Cmd+Q ends the process inside AppKit's `terminate:`, so the event loop
/// never returns, `App::shutdown` never runs, and this task never gets to stop
/// its child (#1157). `exit` still runs its handlers, so one stops it there.
/// A kill or a crash runs none: `owned`'s watcher stops the child then.
#[cfg(target_os = "macos")]
mod exit_guard {
    use std::sync::{
        Once,
        atomic::{AtomicI32, Ordering},
    };

    static CHILD: AtomicI32 = AtomicI32::new(0);

    extern "C" fn stop_child() {
        let child = CHILD.swap(0, Ordering::SeqCst);
        if child > 0 {
            // SAFETY: sends a signal to the child this process still owns.
            unsafe { libc::kill(child, libc::SIGKILL) };
        }
    }

    /// Records the running child, or that none is running any more.
    pub fn watch(child: Option<u32>) {
        static REGISTER: Once = Once::new();
        // SAFETY: registers a handler that only reads an atomic and signals.
        REGISTER.call_once(|| unsafe {
            libc::atexit(stop_child);
        });
        let child = child.and_then(|id| i32::try_from(id).ok()).unwrap_or(0);
        CHILD.store(child, Ordering::SeqCst);
    }
}

/// How long a retired child's readers get to finish draining what the pipe
/// still holds before the run clears the stream cache. A reaped child leaves
/// EOF a few buffered lines away; a reader an inherited handle keeps open is
/// already fenced from reporting, so the bound only delays the clear.
const OUTPUT_DRAIN: Duration = Duration::from_millis(100);

/// Soloist's own account of why it stopped goes to a file beside its data.
/// Each start replaces the file, keeping the run before it beside it: people
/// restart before they report. A long run stops at `OUTPUT_LIMIT`, so what
/// led to an early exit is what stays.
///
/// Drains the child's output to `path`, reporting what the log carries until
/// the returned readers are retired. Each handle resolves once its stream
/// reaches EOF.
async fn keep_output(
    path: &std::path::Path,
    redaction: redact::Redaction,
    notify: &Notify,
    listening: &Arc<tokio::sync::Notify>,
    formats_from_log: bool,
    outputs: Vec<Output>,
) -> (Arc<Mutex<bool>>, Vec<tokio::task::JoinHandle<()>>) {
    let reporting = Arc::new(Mutex::new(true));
    let _ = tokio::fs::rename(path, path.with_extension("previous.log")).await;
    let Ok(file) = tokio::fs::File::create(path).await else {
        return (reporting, Vec::new());
    };
    let file = Arc::new(tokio::sync::Mutex::new((file, 0)));
    let redaction = Arc::new(redaction);
    let watch = Watch {
        notify: notify.clone(),
        listening: listening.clone(),
        formats_from_log,
        reporting: reporting.clone(),
    };
    let readers = outputs
        .into_iter()
        .map(|output| {
            tokio::spawn(copy_output(
                output,
                redaction.clone(),
                watch.clone(),
                file.clone(),
            ))
        })
        .collect();
    (reporting, readers)
}

type Output = Box<dyn tokio::io::AsyncRead + Unpin + Send>;

#[cfg(target_os = "linux")]
mod terminal {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

    pub fn attach(command: &mut tokio::process::Command) -> std::io::Result<OwnedFd> {
        let (mut master, mut slave) = (-1, -1);
        if unsafe {
            libc::openpty(
                &mut master,
                &mut slave,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null(),
            )
        } != 0
        {
            return Err(std::io::Error::last_os_error());
        }
        let (master, slave) =
            unsafe { (OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(slave)) };
        for fd in [&master, &slave] {
            if unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) } == -1 {
                return Err(std::io::Error::last_os_error());
            }
        }
        let mut mode: libc::termios = unsafe { std::mem::zeroed() };
        unsafe {
            if libc::tcgetattr(slave.as_raw_fd(), &mut mode) == 0 {
                libc::cfmakeraw(&mut mode);
                libc::tcsetattr(slave.as_raw_fd(), libc::TCSANOW, &mode);
            }
        }
        command.stdout(slave.try_clone()?).stderr(slave);
        Ok(master)
    }

    pub fn reader(master: OwnedFd) -> super::Output {
        Box::new(tokio::fs::File::from_std(std::fs::File::from(master)))
    }
}

fn plain(line: &str) -> Cow<'_, str> {
    if !line.contains('\u{1b}') {
        return Cow::Borrowed(line);
    }
    let mut text = String::with_capacity(line.len());
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            text.push(c);
        } else if chars.clone().next() == Some('[') {
            chars.next();
            for c in chars.by_ref() {
                if ('@'..='~').contains(&c) {
                    break;
                }
            }
        }
    }
    Cow::Owned(text)
}

#[derive(Clone)]
struct Watch {
    notify: Notify,
    listening: Arc<tokio::sync::Notify>,
    /// Whether the log carries the stream formats: Soloist 2.1 and newer
    /// report quality on the API instead, where the message loop reads it.
    formats_from_log: bool,
    /// Whether this run's child still owns the stream reports: its readers
    /// drain at their own pace, and once the run retires the child what they
    /// still hold describes a player that is gone. Held as one step with the
    /// report, and taken by the retirement before it clears the flag, so a
    /// reader either reports before its child is retired or never: a
    /// log-reporting child cannot publish buffered lines over its
    /// API-reporting replacement's fresh reports. The notify callback is a
    /// channel send that never takes this lock.
    reporting: Arc<Mutex<bool>>,
}

const OUTPUT_LIMIT: usize = 1 << 20;

const LISTENING_LINE: &str = "websocket server listening on ";
const REGISTERED_LINE: &str = "hm://connect-state/v1/cluster";
const PORT_FALLBACK: Duration = Duration::from_millis(250);

/// How long a playing Soloist has to find its rebuilt audio route.
const REROUTE_LIMIT: Duration = Duration::from_secs(5);

/// A second dropped event socket this soon after the last ends the player.
const RECONNECT_WINDOW: Duration = Duration::from_secs(30);

/// Drains one of the child's streams to the end, as a full pipe would stall it.
async fn copy_output(
    stream: impl tokio::io::AsyncRead + Unpin,
    redaction: Arc<redact::Redaction>,
    watch: Watch,
    file: Arc<tokio::sync::Mutex<(tokio::fs::File, usize)>>,
) {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
    let mut lines = tokio::io::BufReader::new(stream).lines();
    let mut reader = quality::Reader::default();
    let mut registered = false;
    while let Ok(Some(line)) = lines.next_line().await {
        let line = plain(&line);
        if line.contains(LISTENING_LINE) {
            watch.listening.notify_one();
        }
        if !registered && line.contains(REGISTERED_LINE) {
            registered = true;
            (watch.notify)(Update::Registered);
        }
        if watch.formats_from_log {
            let reporting = watch.reporting.lock().unwrap_or_else(|p| p.into_inner());
            if *reporting && let Some(stream) = reader.line(&line) {
                (watch.notify)(Update::Stream(Some(stream)));
            }
        }
        let line = format!("{}\n", redaction.line(&line));
        let mut file = file.lock().await;
        if file.1 + line.len() <= OUTPUT_LIMIT {
            file.1 += line.len();
            let _ = file.0.write_all(line.as_bytes()).await;
            let _ = file.0.flush().await;
        }
    }
}

/// Stops a Soloist that an earlier Spotifast left running. It still holds the
/// data directory's lock, so a new player would exit before it is ready
/// (#1140). Only a process started from one of our own builds is stopped: the
/// recorded PID may since belong to an unrelated program.
fn reclaim(builds: &std::path::Path, data: &std::path::Path) {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
    let Some(pid) = std::fs::read_to_string(data.join("soloist.pid"))
        .ok()
        .and_then(|text| text.trim().parse().ok())
        .map(Pid::from_u32)
    else {
        return;
    };
    let Ok(builds) = builds.canonicalize() else {
        return;
    };
    let mut system = System::new();
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[pid]),
        true,
        ProcessRefreshKind::nothing().with_exe(UpdateKind::Always),
    );
    let Some(process) = system.process(pid) else {
        return;
    };
    let ours = process
        .exe()
        .and_then(|exe| exe.canonicalize().ok())
        .is_some_and(|exe| exe.starts_with(&builds));
    if !ours || !process.kill() {
        return;
    }
    log::info!("Stopped a Soloist left running by an earlier Spotifast");
    let deadline = Instant::now() + Duration::from_secs(2);
    while !exited(&mut system, pid) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Whether a stopped process has released what it held: it is gone, or only
/// a zombie is left for a parent that may never reap it.
fn exited(system: &mut sysinfo::System, pid: sysinfo::Pid) -> bool {
    use sysinfo::{ProcessRefreshKind, ProcessStatus, ProcessesToUpdate};
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[pid]),
        true,
        ProcessRefreshKind::nothing(),
    );
    if system
        .process(pid)
        .is_some_and(|process| process.status() == ProcessStatus::Zombie)
    {
        return true;
    }
    // A dying process can drop out of sysinfo's view before it has exited and
    // released its lock; the kernel still knows it until it is reaped.
    #[cfg(unix)]
    {
        // SAFETY: signal 0 sends nothing; it only asks whether the PID exists.
        let alive = unsafe { libc::kill(pid.as_u32() as libc::pid_t, 0) } == 0;
        !alive && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
    }
    #[cfg(not(unix))]
    {
        system.process(pid).is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Soloist on libpulse reads neither `--pipewire-device` nor
    /// `PIPEWIRE_PROPS`, and played past the equalizer (#1347).
    #[cfg(target_os = "linux")]
    #[test]
    fn soloist_is_sent_to_the_private_sink_through_pulse_too() {
        let mut command = tokio::process::Command::new("soloist");
        let env = |command: &tokio::process::Command, name: &str| {
            command
                .as_std()
                .get_envs()
                .find(|(key, _)| *key == name)
                .and_then(|(_, value)| value?.to_str().map(str::to_owned))
        };
        assert_eq!(env(&command, "PULSE_SINK"), None, "no route, no sink");
        play_into(&mut command, "spotifast.soloist.1234");
        let args: Vec<_> = command.as_std().get_args().collect();
        assert_eq!(args, ["--pipewire-device", "spotifast.soloist.1234"]);
        assert_eq!(
            env(&command, "PULSE_SINK").as_deref(),
            Some("spotifast.soloist.1234")
        );
        for name in ["PIPEWIRE_PROPS", "PULSE_PROP"] {
            let props = env(&command, name).expect(name).replace(' ', "");
            assert!(props.contains("channelmix.lock-volumes=true"), "{props}");
        }
        assert_eq!(
            audio::pulse_props("media.role=Music"),
            format!("media.role=Music {}", audio::pulse_props("")),
            "the user's own come first, so ours win"
        );
    }

    fn key(account: &str, value: &str) -> Key {
        Key {
            account: account.into(),
            value: value.into(),
        }
    }

    fn stored(
        grant: Option<Grant>,
    ) -> std::result::Result<crate::credentials::Loaded, crate::credentials::Error> {
        Ok(crate::credentials::Loaded {
            grant,
            warning: None,
        })
    }

    /// A store that cannot be reached, such as a Flatpak with no Secret
    /// portal backend, asks for the key, or uses the one entered this
    /// session, instead of failing (#1473).
    #[test]
    fn an_unreachable_store_falls_back_to_the_session_key_or_asks() {
        use crate::credentials::Error;
        let session = Some(key("me", "session-key"));
        for error in [Error::Unavailable, Error::Timeout] {
            assert!(matches!(
                stored_or_session_key(Err(error), session.clone(), "me"),
                Ok(Some(found)) if found.value == "session-key"
            ));
            assert!(matches!(
                stored_or_session_key(Err(error), None, "me"),
                Ok(None)
            ));
        }
        // A locked store still says so when there is no key to fall back on.
        assert!(matches!(
            stored_or_session_key(Err(Error::Locked), None, "me"),
            Err(Error::Locked)
        ));
        assert!(matches!(
            stored_or_session_key(Err(Error::Locked), session, "me"),
            Ok(Some(found)) if found.value == "session-key"
        ));
    }

    #[test]
    fn the_stored_key_wins_and_another_account_s_is_not_used() {
        let session = Some(key("me", "session-key"));
        assert!(matches!(
            stored_or_session_key(stored(Some(Grant::Soloist(key("me", "saved-key")))), session.clone(), "me"),
            Ok(Some(found)) if found.value == "saved-key"
        ));
        assert!(matches!(
            stored_or_session_key(stored(Some(Grant::Soloist(key("other", "saved-key")))), session.clone(), "me"),
            Ok(Some(found)) if found.value == "session-key"
        ));
        assert!(matches!(
            stored_or_session_key(stored(None), session, "me"),
            Ok(Some(_))
        ));
        assert!(matches!(
            stored_or_session_key(stored(None), None, "me"),
            Ok(None)
        ));
    }
    #[tokio::test]
    async fn soloist_output_is_redacted_and_its_signals_reported() {
        use tokio::io::AsyncWriteExt;
        // The system's temporary folder, as the other tests here use: a
        // checkout copied without its target folder has no ./target.
        let path = std::env::temp_dir().join(format!("soloist-output-{}", rand::random::<u64>()));
        let file = tokio::fs::File::create(&path).await.unwrap();
        let (mut child, stream) = tokio::io::duplex(4096);
        let updates = Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = updates.clone();
        let listening = Arc::new(tokio::sync::Notify::new());
        let copy = tokio::spawn(copy_output(
            stream,
            Arc::new(redact::Redaction::new("secret", "listener")),
            Watch {
                notify: Arc::new(move |update| seen.lock().unwrap().push(update)),
                listening: listening.clone(),
                formats_from_log: true,
                reporting: Arc::new(Mutex::new(true)),
            },
            Arc::new(tokio::sync::Mutex::new((file, 0))),
        ));
        child
            .write_all(
                b"started with secret\n\
                  \x1b[32mapi: websocket server listening on 127.0.0.1:50389\x1b[0m\n\
                  logged in as listener\n\
                  websocket: received message with ident: hm://connect-state/v1/cluster\n\
                  websocket: received message with ident: hm://connect-state/v1/cluster\n\
                  \ttrack_uri: spotify:track:a\n\
                  \tcodec: flac\n\
                  \tbitrate: 1400000 bits/s\n\
                  \tsample rate: 44100 Hz\n",
            )
            .await
            .unwrap();
        drop(child);
        copy.await.unwrap();
        let kept = tokio::fs::read_to_string(&path).await.unwrap();
        tokio::fs::remove_file(&path).await.unwrap();
        assert!(kept.starts_with("started with <key>\napi: websocket server listening on 127.0.0.1:50389\nlogged in as <account>\n"));
        assert!(!kept.contains('\u{1b}'));
        tokio::time::timeout(Duration::from_secs(1), listening.notified())
            .await
            .expect("the listening line wakes the port wait");
        let updates = updates.lock().unwrap();
        let registered = updates
            .iter()
            .filter(|update| matches!(update, Update::Registered))
            .count();
        assert_eq!(registered, 1, "registration is reported once");
        assert!(updates.iter().any(|update| matches!(
            update,
            Update::Stream(Some(stream)) if stream.uri == "spotify:track:a" && stream.codec == "flac"
        )));
    }

    /// Soloist 2.1 reports stream quality on its API: its log lines stay
    /// diagnostics, and must not reach the player bar a second time.
    #[tokio::test]
    async fn the_log_names_no_format_once_the_api_reports_quality() {
        use tokio::io::AsyncWriteExt;
        let path = std::env::temp_dir().join(format!("soloist-output-{}", rand::random::<u64>()));
        let file = tokio::fs::File::create(&path).await.unwrap();
        let (mut child, stream) = tokio::io::duplex(4096);
        let updates = Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = updates.clone();
        let listening = Arc::new(tokio::sync::Notify::new());
        let copy = tokio::spawn(copy_output(
            stream,
            Arc::new(redact::Redaction::new("secret", "listener")),
            Watch {
                notify: Arc::new(move |update| seen.lock().unwrap().push(update)),
                listening,
                formats_from_log: false,
                reporting: Arc::new(Mutex::new(true)),
            },
            Arc::new(tokio::sync::Mutex::new((file, 0))),
        ));
        child
            .write_all(
                b"\ttrack_uri: spotify:track:a\n\
                  \tcodec: flac\n\
                  \tbitrate: 1400000 bits/s\n\
                  \tsample rate: 44100 Hz\n",
            )
            .await
            .unwrap();
        drop(child);
        copy.await.unwrap();
        tokio::fs::remove_file(&path).await.unwrap();
        assert!(
            updates
                .lock()
                .unwrap()
                .iter()
                .all(|update| !matches!(update, Update::Stream(_))),
            "the log reported a format the API already names"
        );
    }

    /// A retired child still holds buffered output when its replacement is
    /// already reporting through the same handle: once the run retires it,
    /// its log lines keep being written but stop reporting streams, so they
    /// cannot overwrite what the newer child named.
    #[tokio::test]
    async fn a_retired_child_reports_no_streams() {
        use tokio::io::AsyncWriteExt;
        let path = std::env::temp_dir().join(format!("soloist-output-{}", rand::random::<u64>()));
        let file = tokio::fs::File::create(&path).await.unwrap();
        let (mut child, stream) = tokio::io::duplex(4096);
        let updates = Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = updates.clone();
        // The flag as this run leaves it once the child has been retired.
        let reporting = Arc::new(Mutex::new(false));
        let copy = tokio::spawn(copy_output(
            stream,
            Arc::new(redact::Redaction::new("secret", "listener")),
            Watch {
                notify: Arc::new(move |update| seen.lock().unwrap().push(update)),
                listening: Arc::new(tokio::sync::Notify::new()),
                formats_from_log: true,
                reporting: reporting.clone(),
            },
            Arc::new(tokio::sync::Mutex::new((file, 0))),
        ));
        child
            .write_all(
                b"\ttrack_uri: spotify:track:a\n\
                  \tcodec: flac\n\
                  \tbitrate: 1400000 bits/s\n\
                  \tsample rate: 44100 Hz\n",
            )
            .await
            .unwrap();
        drop(child);
        copy.await.unwrap();
        let kept = tokio::fs::read_to_string(&path).await.unwrap();
        tokio::fs::remove_file(&path).await.unwrap();
        assert!(
            updates.lock().unwrap().is_empty(),
            "the retired child republished a buffered format"
        );
        assert!(
            kept.contains("codec: flac"),
            "the log still keeps what it said"
        );
    }

    /// The latest snapshot is the truth about its track: Soloist 2.1 naming
    /// a tier reports it, and a snapshot that names none, however it withholds
    /// it, invalidates that track alone.
    #[test]
    fn a_snapshot_without_a_known_tier_invalidates_its_track() {
        let known = json!({
            "type": "playback_state",
            "item": {"uri": "spotify:track:a"},
            "audio_quality": {"tier": "lossless", "source_bit_depth": 24},
        });
        assert!(matches!(
            stream_report(&known),
            Update::Stream(Some(stream)) if stream.uri == "spotify:track:a"
                && stream.tier == Some(quality::Tier::Lossless)
        ));
        for unknown in [
            json!({"item": {"uri": "spotify:track:a"}, "audio_quality": {"tier": "unknown"}}),
            json!({"item": {"uri": "spotify:track:a"}, "audio_quality": null}),
            json!({"item": {"uri": "spotify:track:a"}}),
        ] {
            assert!(
                matches!(stream_report(&unknown),
                    Update::QualityUnknown(uri) if uri == "spotify:track:a"),
                "{unknown}"
            );
        }
        // A snapshot with no item invalidates only the item-less report.
        assert!(matches!(stream_report(&json!({})), Update::QualityUnknown(uri) if uri.is_empty()));
    }
    /// `run` wraps its failures in context; the interface has to see through it.
    #[test]
    fn failures_survive_the_error_chain_and_say_whether_to_retry() {
        let error = Err::<(), _>(anyhow::anyhow!("connection reset"))
            .context(Failure::Download)
            .unwrap_err();
        assert_eq!(error.downcast_ref::<Failure>(), Some(&Failure::Download));
        assert!(Failure::Stopped.retries());
        assert!(Failure::NotSignedIn.retries());
        for failure in [
            Failure::InvalidKey,
            Failure::KeyStore,
            Failure::Expired,
            Failure::BadBuild,
        ] {
            assert!(!failure.retries(), "{failure:?} needs the listener");
        }
    }
    /// What counts against an unproven build: a failed exit soon after
    /// starting, before it played. Not a clean exit, not an expired build.
    #[test]
    fn only_a_failed_early_exit_before_playing_counts_as_a_crash() {
        let soon = Duration::from_secs(7);
        // 0xc0000005, an access violation, as Windows reports it.
        assert!(early_crash(Some(0xc0000005_u32 as i32), false, soon));
        assert!(early_crash(Some(1), false, soon));
        assert!(early_crash(None, false, soon), "killed by a signal");
        assert!(!early_crash(Some(10), false, soon), "expired");
        assert!(!early_crash(Some(0), false, soon), "a clean exit");
        assert!(!early_crash(Some(1), true, soon), "it played");
        assert!(
            !early_crash(Some(1), false, install::TRIAL),
            "it ran its trial"
        );
    }
    /// A new build crashes twice: Soloist goes back to the build it replaced,
    /// unless that one is gone too.
    #[tokio::test]
    async fn a_build_that_keeps_crashing_falls_back_to_the_one_it_replaced() {
        let root =
            std::env::temp_dir().join(format!("soloist-fallback-test-{}", rand::random::<u64>()));
        let installed = |name: &str| {
            let bytes = name.as_bytes();
            let build = install::Build {
                version: name.into(),
                built: install::now() - install::DAY,
                checked: install::now(),
                digest: format!("{:x}", Sha256::digest(bytes)),
            };
            install::private_dir(build.path(&root).parent().unwrap()).unwrap();
            std::fs::write(build.path(&root), bytes).unwrap();
            build
        };
        let (old, new) = (installed("1.3.10.31"), installed("1.3.10.42"));
        install::adopt(&root, &old).await.unwrap();
        install::adopt(&root, &new).await.unwrap();
        assert!(!bad_now(&root, &new).await.unwrap());
        assert!(bad_now(&root, &new).await.unwrap());
        assert_eq!(fallback(&root, &new).await.unwrap().digest, old.digest);
        // The working build stands in. With nothing before it, there is
        // nothing to go back to.
        install::adopt(&root, &old).await.unwrap();
        prove(&root, &old).await.unwrap();
        assert!(fallback(&root, &old).await.is_none());
        std::fs::remove_dir_all(root).unwrap();
    }
    /// #1412: a build that played here once, then crashes at every start,
    /// goes back to the build that worked before it, which proving the
    /// newer one no longer deletes.
    #[tokio::test]
    async fn a_proven_build_that_starts_crashing_falls_back_to_the_one_before() {
        let root =
            std::env::temp_dir().join(format!("soloist-proven-test-{}", rand::random::<u64>()));
        let installed = |name: &str| {
            let bytes = name.as_bytes();
            let build = install::Build {
                version: name.into(),
                built: install::now() - install::DAY,
                checked: install::now(),
                digest: format!("{:x}", Sha256::digest(bytes)),
            };
            install::private_dir(build.path(&root).parent().unwrap()).unwrap();
            std::fs::write(build.path(&root), bytes).unwrap();
            build
        };
        let (old, new) = (installed("1.3.10.42"), installed("1.4.0.7"));
        install::adopt(&root, &old).await.unwrap();
        prove(&root, &old).await.unwrap();
        install::adopt(&root, &new).await.unwrap();
        prove(&root, &new).await.unwrap();
        assert_eq!(
            fallback(&root, &new).await.unwrap().digest,
            old.digest,
            "the build before a proven one stays to go back to"
        );
        let keep = install::kept(&root, &new).await;
        assert!(keep.contains(&old.digest), "and on disk");
        // An odd crash, then a good run: the row starts again.
        assert!(!bad_now(&root, &new).await.unwrap());
        assert!(!bad_now(&root, &new).await.unwrap());
        prove(&root, &new).await.unwrap();
        assert!(!bad_now(&root, &new).await.unwrap());
        assert!(!bad_now(&root, &new).await.unwrap());
        assert!(bad_now(&root, &new).await.unwrap(), "every start crashes");
        assert!(install::trial(&root).await.is_bad(&new.digest));
        assert_eq!(fallback(&root, &new).await.unwrap().digest, old.digest);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn keys_are_account_scoped_and_reject_control_characters() {
        assert!(
            Key {
                account: "a".into(),
                value: "dummy-key".into()
            }
            .valid()
        );
        assert!(
            !Key {
                account: "".into(),
                value: "dummy-key".into()
            }
            .valid()
        );
        assert!(
            !Key {
                account: "a".into(),
                value: "key\n--pair".into()
            }
            .valid()
        );
    }
    /// A Soloist from an earlier run holds the data directory's lock, so a
    /// new one would exit before it is ready (#1140).
    #[cfg(unix)]
    #[test]
    fn reclaims_a_leftover_soloist_from_this_installation() {
        let root =
            std::env::temp_dir().join(format!("soloist-reclaim-test-{}", rand::random::<u64>()));
        let builds = root.join("builds");
        let data = root.join("account");
        std::fs::create_dir_all(builds.join("digest")).unwrap();
        std::fs::create_dir_all(&data).unwrap();
        // Keeps its name: Nix's coreutils is one program that goes by it.
        let player = builds.join("digest").join("sleep");
        std::fs::copy(on_path("sleep"), &player).unwrap();
        // macOS kills a copied system binary at launch unless it is re-signed.
        #[cfg(target_os = "macos")]
        assert!(
            std::process::Command::new("codesign")
                .args(["--force", "--sign", "-"])
                .arg(&player)
                .status()
                .unwrap()
                .success()
        );
        let pid = orphan(&player);
        std::fs::write(data.join("soloist.pid"), &pid).unwrap();

        reclaim(&builds, &data);

        let survived = running(&pid);
        if survived {
            let _ = std::process::Command::new("kill")
                .args(["-9", &pid])
                .status();
        }
        std::fs::remove_dir_all(root).unwrap();
        assert!(!survived, "the leftover Soloist is still running");
    }

    /// Finds a tool on `PATH`: the Nix build sandbox has no `/bin/sleep`.
    #[cfg(unix)]
    fn on_path(tool: &str) -> PathBuf {
        std::env::split_paths(&std::env::var_os("PATH").unwrap())
            .map(|dir| dir.join(tool))
            .find(|path| path.is_file())
            .unwrap_or_else(|| panic!("{tool} is not on PATH"))
    }

    /// Starts `program` the way a leftover Soloist runs: its parent is gone.
    /// Returns its PID once it is running `program` itself.
    #[cfg(unix)]
    fn orphan(program: &std::path::Path) -> String {
        let output = std::process::Command::new("sh")
            .args(["-c", "\"$0\" 30 >/dev/null 2>&1 & echo $!"])
            .arg(program)
            .output()
            .unwrap();
        let pid = String::from_utf8(output.stdout).unwrap().trim().to_owned();
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if process_name(&pid).ends_with("sleep") {
                return pid;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("the orphan never started {}", program.display());
    }

    /// A zombie no longer runs, even if nothing has reaped it yet.
    #[cfg(unix)]
    fn running(pid: &str) -> bool {
        let state = process_state(pid);
        !state.is_empty() && !state.starts_with('Z')
    }

    /// `/proc` holds these on Linux, where `ps` may not be installed, as in a
    /// clean Arch chroot.
    #[cfg(target_os = "linux")]
    fn process_name(pid: &str) -> String {
        std::fs::read_to_string(format!("/proc/{pid}/comm"))
            .unwrap_or_default()
            .trim()
            .to_owned()
    }

    /// The state letter comes after the name, which may hold spaces or
    /// brackets of its own.
    #[cfg(target_os = "linux")]
    fn process_state(pid: &str) -> String {
        std::fs::read_to_string(format!("/proc/{pid}/stat"))
            .ok()
            .and_then(|stat| Some(stat.rsplit_once(')')?.1.trim().to_owned()))
            .unwrap_or_default()
    }

    #[cfg(all(unix, not(target_os = "linux")))]
    fn process_name(pid: &str) -> String {
        ps(pid, "comm=")
    }

    #[cfg(all(unix, not(target_os = "linux")))]
    fn process_state(pid: &str) -> String {
        ps(pid, "stat=")
    }

    #[cfg(all(unix, not(target_os = "linux")))]
    fn ps(pid: &str, field: &str) -> String {
        let output = std::process::Command::new("ps")
            .args(["-o", field, "-p", pid])
            .output()
            .unwrap();
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }

    /// A stopped Soloist whose parent never reaps it stays a zombie, as under
    /// a Linux PID 1 that does not reap orphans. It has already released its
    /// lock, so the start must not wait on it. On macOS launchd always reaps,
    /// and the wait is bounded either way.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_stopped_process_left_as_a_zombie_counts_as_exited() {
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let pid = sysinfo::Pid::from_u32(child.id());
        // Kill without reaping, so only a zombie is left.
        child.kill().unwrap();
        let mut system = sysinfo::System::new();
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut gone = exited(&mut system, pid);
        while !gone && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
            gone = exited(&mut system, pid);
        }
        let _ = child.wait();
        assert!(gone, "a zombie was taken for a running process");
    }

    /// The recorded PID may now belong to an unrelated program.
    #[cfg(unix)]
    #[test]
    fn leaves_processes_outside_the_soloist_builds_alone() {
        let root =
            std::env::temp_dir().join(format!("soloist-reclaim-test-{}", rand::random::<u64>()));
        let builds = root.join("builds");
        let data = root.join("account");
        std::fs::create_dir_all(&builds).unwrap();
        std::fs::create_dir_all(&data).unwrap();
        // Nothing recorded yet: nothing to do.
        reclaim(&builds, &data);
        let mut other = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        std::fs::write(data.join("soloist.pid"), other.id().to_string()).unwrap();

        reclaim(&builds, &data);

        let stopped = other.try_wait().unwrap();
        let _ = other.kill();
        let _ = other.wait();
        std::fs::remove_dir_all(root).unwrap();
        assert!(stopped.is_none(), "an unrelated process was stopped");
    }

    /// Explicit live smoke test, never run by normal tests or CI. The caller
    /// provides a personal key via a secret manager. No playback is started.
    #[tokio::test]
    #[ignore = "downloads and starts Spotify Soloist; requires SOLOIST_QA_KEY from a secret manager"]
    async fn native_start_and_stop() {
        let value = std::env::var("SOLOIST_QA_KEY").expect("SOLOIST_QA_KEY is required");
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("soloist-smoke-{}", rand::random::<u64>()));
        let dirs = AppDirs {
            config: root.join("config"),
            state: root.join("state"),
            cache: root.join("cache"),
        };
        let store = crate::credentials::Store::in_memory(dirs.clone());
        let (events, mut receive) = tokio::sync::mpsc::unbounded_channel();
        let audio_config = crate::app::engine_config(
            &dirs,
            &crate::settings::Settings::default(),
            crate::settings::ProxyConfig::Off,
            crate::vis::AudioTap::new(),
            crate::eq::shared(),
        );
        let handle = Handle::start(Config {
            dirs,
            account: "native-smoke-test".into(),
            key: Some(value),
            session_key: None,
            lease: store.lease(crate::credentials::Slot::Soloist),
            http: Http::default(),
            notify: Arc::new(move |event| {
                let _ = events.send(event);
            }),
            audio_config,
            output_volume: OutputVolume::default(),
            prefs: quality::Prefs::default(),
        });
        let result = tokio::time::timeout(Duration::from_secs(120), async {
            while let Some(event) = receive.recv().await {
                match event {
                    Update::Status(Status::Pairing { version, .. }) => {
                        println!("Official Soloist {version} started and exposed its loopback API");
                        return Ok(());
                    }
                    Update::Status(Status::Failed(error)) => return Err(error.to_string()),
                    _ => {}
                }
            }
            Err("Soloist ended without a setup status".into())
        })
        .await;
        handle.stop().await;
        tokio::fs::remove_dir_all(root).await.unwrap();
        assert!(
            matches!(&result, Ok(Ok(()))),
            "Live smoke test failed: {result:?}"
        );
    }
}
