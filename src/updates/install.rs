//! Downloading a release, checking it, and putting it in this copy's place.
//!
//! The order is what keeps a failure harmless. The file is fetched into a
//! private folder and checked against the release's checksums before anything
//! that is installed changes. The running program is then moved aside rather
//! than overwritten, which Windows allows and which leaves something to go
//! back to. The old process starts the new one and stays until the new one
//! has drawn a window; if it never does, the old file goes back.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use reqwest::blocking::{Client, Response};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{CHECKSUMS, CURRENT, Install, Release};
use crate::backend::Waker;

const RELEASES: &str = "https://github.com/kreatzzz/woofer/releases/download";
const LATEST: &str = "https://api.github.com/repos/kreatzzz/woofer/releases/latest";

/// A connection that has said nothing for this long is dead. The transfer as
/// a whole takes as long as it takes.
const STALL: Duration = Duration::from_secs(30);

/// How long the old process waits to see the new one's window.
const ARRIVAL: Duration = Duration::from_secs(60);

/// Where the releases are.
pub struct Server {
    client: Client,
    latest: String,
    releases: String,
}

impl Server {
    /// GitHub, over HTTPS, and nowhere a redirect might lead instead.
    pub fn github() -> Result<Self> {
        #[cfg(feature = "demo")]
        if let Some(rehearsal) = Self::rehearsal() {
            return rehearsal;
        }
        let redirects = reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() < 5 && is_github(attempt.url()) {
                attempt.follow()
            } else {
                attempt.error("the download was redirected away from GitHub")
            }
        });
        let client = Client::builder().https_only(true).redirect(redirects);
        Self::new(client, LATEST.into(), RELEASES.into())
    }

    /// A pretend release on this computer, to try an update without
    /// publishing one. Demo builds only; release builds can't be pointed
    /// anywhere else.
    #[cfg(feature = "demo")]
    fn rehearsal() -> Option<Result<Self>> {
        let port: u16 = std::env::var("WOOFER_UPDATE_PORT").ok()?.parse().ok()?;
        let base = format!("http://127.0.0.1:{port}");
        Some(Self::new(
            Client::builder().no_proxy(),
            format!("{base}/latest.json"),
            base,
        ))
    }

    fn new(
        client: reqwest::blocking::ClientBuilder,
        latest: String,
        releases: String,
    ) -> Result<Self> {
        let client = client
            .user_agent(concat!("woofer/", env!("CARGO_PKG_VERSION")))
            .timeout(STALL)
            .build()?;
        Ok(Self {
            client,
            latest,
            releases,
        })
    }

    pub fn latest(&self) -> Result<Vec<u8>> {
        self.small(&self.latest, 4 << 20)
    }

    fn get(&self, url: &str) -> Result<Response> {
        let response = self
            .client
            .get(url)
            .send()
            .context("GitHub can't be reached. Check your connection and try again.")?;
        ensure!(
            response.status() != reqwest::StatusCode::NOT_FOUND,
            "The release is still being put together. Try again in a while."
        );
        response
            .error_for_status()
            .context("GitHub couldn't answer. Try again in a while.")
    }

    /// A small document, read whole.
    fn small(&self, url: &str, limit: u64) -> Result<Vec<u8>> {
        let mut body = Vec::new();
        self.get(url)?
            .take(limit + 1)
            .read_to_end(&mut body)
            .context("The connection was lost. Try again.")?;
        ensure!(body.len() as u64 <= limit, "GitHub's answer was too long.");
        Ok(body)
    }

    /// One file of a release, streamed to disk. It has to be exactly as long
    /// as the release said. `heard` is told how much has arrived and answers
    /// whether to go on.
    fn download(
        &self,
        url: &str,
        to: &Path,
        size: u64,
        mut heard: impl FnMut(u64) -> bool,
    ) -> Result<()> {
        let mut body = self.get(url)?;
        let mut file = create_private(to)?;
        let mut chunk = vec![0; 64 << 10];
        let mut received = 0;
        loop {
            let read = body
                .read(&mut chunk)
                .context("The connection was lost during the download. Try again.")?;
            if read == 0 {
                break;
            }
            received += read as u64;
            ensure!(
                received <= size,
                "The download is larger than it should be."
            );
            file.write_all(&chunk[..read])
                .context("The download couldn't be saved. Is the disk full?")?;
            ensure!(heard(received), "Cancelled.");
        }
        ensure!(received == size, "The download stopped early. Try again.");
        file.sync_all()
            .context("The download couldn't be saved. Is the disk full?")
    }
}

fn is_github(url: &reqwest::Url) -> bool {
    url.scheme() == "https"
        && url.host_str().is_some_and(|host| {
            matches!(host, "github.com" | "api.github.com")
                || host.ends_with(".githubusercontent.com")
        })
}

/// A new file only this user can read. It never opens something already
/// there, so a planted link can't send the bytes elsewhere.
fn create_private(path: &Path) -> Result<File> {
    let mut options = File::options();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path).with_context(|| {
        format!(
            "Woofer can't write to {}.",
            path.parent().unwrap_or(path).display()
        )
    })
}

/// An empty folder only this user can open.
fn fresh_dir(path: &Path) -> Result<()> {
    remove_dir(path)?;
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder
        .create(path)
        .with_context(|| format!("Woofer can't write to {}.", path.display()))
}

fn remove_dir(path: &Path) -> Result<()> {
    match fs::remove_dir_all(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            Err(error).with_context(|| format!("Woofer can't clear {}.", path.display()))
        }
        _ => Ok(()),
    }
}

fn sha256(path: &Path) -> Result<String> {
    let mut hasher = Sha256::new();
    std::io::copy(&mut File::open(path)?, &mut hasher)?;
    Ok(format!("{:x}", hasher.finalize()))
}

/// Fetches a release's file for this copy into `folder` and proves it is the
/// one the release's checksums describe.
fn fetch(
    server: &Server,
    release: &Release,
    folder: &Path,
    heard: impl FnMut(u64) -> bool,
) -> Result<PathBuf> {
    // the check that offered the release may be a day old.
    ensure!(
        super::is_newer(&release.version, CURRENT),
        "Woofer {} isn't newer than this version.",
        release.version
    );
    let package = release
        .package
        .as_ref()
        .context("The release has no download for this computer.")?;
    let base = format!("{}/v{}", server.releases, release.version);
    let list = server.small(&format!("{base}/{CHECKSUMS}"), 64 << 10)?;
    let expected = super::checksum_for(&String::from_utf8_lossy(&list), &package.name)?;
    fresh_dir(folder)?;
    let file = folder.join(&package.name);
    server.download(
        &format!("{base}/{}", package.name),
        &file,
        package.size,
        heard,
    )?;
    ensure!(
        sha256(&file)? == expected,
        "The download doesn't match its checksum, so it wasn't installed."
    );
    Ok(file)
}

/// Puts a checked download in this copy's place. On an error the old program
/// is back where it was.
fn replace(install: &Install, download: &Path, version: &str) -> Result<()> {
    match install {
        Install::WindowsPortable(exe) => {
            let archive = fs::read(download)?;
            swap(exe, |staged| {
                staged.write_all(&exe_in_zip(&archive, version)?)?;
                Ok(())
            })
        }
        Install::AppImage(file) => swap(file, |staged| {
            std::io::copy(&mut File::open(download)?, staged)?;
            Ok(())
        }),
        Install::WindowsInstaller(exe) => {
            // the installer can't overwrite a program that is running, and
            // would close it to try. Swapping a copy in moves the running
            // one aside, so the music plays on while the installer works,
            // and there is a whole Woofer in place at every moment.
            swap(exe, |staged| {
                std::io::copy(&mut File::open(exe)?, staged)?;
                Ok(())
            })?;
            let installed = run_installer(download, exe).and_then(|()| {
                ensure!(
                    sha256(exe)? != sha256(&aside(exe))?,
                    "The installer finished without changing Woofer."
                );
                Ok(())
            });
            if installed.is_err() {
                put_back(exe)?;
            }
            installed
        }
        Install::Homebrew | Install::PackageManager | Install::ByHand => {
            bail!("This copy of Woofer can't update itself.")
        }
    }
}

/// Reads the program out of a portable zip by its one expected name. Nothing
/// is unpacked to a path the archive chose.
fn exe_in_zip(archive: &[u8], version: &str) -> Result<Vec<u8>> {
    let archive = crate::skin::zip::Archive::parse(archive)?;
    let folder = format!(
        "woofer-v{version}-{}-pc-windows-msvc",
        std::env::consts::ARCH
    );
    let name = format!("{folder}/woofer.exe");
    let entry = archive
        .entries()
        .iter()
        .find(|entry| entry.name == name)
        .context("The download has no woofer.exe in it.")?;
    let exe = archive.read(entry)?;
    ensure!(
        exe.starts_with(b"MZ"),
        "The download's woofer.exe isn't a program."
    );
    Ok(exe)
}

/// Runs the Inno Setup installer over the folder Woofer is in, silently.
/// The arguments go straight to the process; no shell reads them.
fn run_installer(setup: &Path, exe: &Path) -> Result<()> {
    let mut folder = std::ffi::OsString::from("/DIR=");
    folder.push(exe.parent().context("Woofer's folder is unknown.")?);
    let status = Command::new(setup)
        .args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"])
        .arg("/NOCLOSEAPPLICATIONS")
        .arg(folder)
        .status()
        .context("Windows wouldn't start the installer.")?;
    ensure!(
        status.success(),
        "The installer stopped with code {}.",
        status.code().unwrap_or(-1)
    );
    Ok(())
}

/// Where the program an update replaced waits until the new one has started.
fn aside(target: &Path) -> PathBuf {
    sibling(target, ".before-update")
}

fn sibling(target: &Path, ending: &str) -> PathBuf {
    let mut name = target.file_name().unwrap_or_default().to_os_string();
    name.push(ending);
    target.with_file_name(name)
}

fn remove_file(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            Err(error).with_context(|| format!("Woofer can't replace {}.", path.display()))
        }
        _ => Ok(()),
    }
}

/// Writes a new file beside `target`, moves the old one aside, and moves the
/// new one in. Nothing at `target` changes until the new file is complete.
fn swap(target: &Path, write: impl FnOnce(&mut File) -> Result<()>) -> Result<()> {
    let staged = sibling(target, ".update");
    let aside = aside(target);
    remove_file(&staged)?;
    remove_file(&aside)?;
    let swapped = (|| {
        let mut file = create_private(&staged)?;
        write(&mut file)?;
        file.sync_all()?;
        drop(file);
        let kept = fs::metadata(target)?.permissions();
        fs::set_permissions(&staged, kept)?;
        exchange(target, &staged, &aside)
    })();
    if swapped.is_err() {
        let _ = fs::remove_file(&staged);
    }
    swapped
}

/// Unix keeps the old file under a second name, then replaces the first one
/// in a single step.
#[cfg(unix)]
fn exchange(target: &Path, staged: &Path, aside: &Path) -> Result<()> {
    // some file systems have no hard links.
    if fs::hard_link(target, aside).is_err() {
        fs::copy(target, aside)?;
    }
    rename(staged, target).with_context(|| format!("Couldn't replace {}.", target.display()))
}

/// Windows lets a running program be renamed but not replaced, so there are
/// two steps, and the first is undone if the second fails.
#[cfg(not(unix))]
fn exchange(target: &Path, staged: &Path, aside: &Path) -> Result<()> {
    rename(target, aside).with_context(|| format!("Couldn't move {} aside.", target.display()))?;
    if let Err(error) = rename(staged, target) {
        rename(aside, target)?;
        return Err(error).with_context(|| format!("Couldn't replace {}.", target.display()));
    }
    Ok(())
}

/// Undoes a [`swap`].
fn put_back(target: &Path) -> Result<()> {
    let aside = aside(target);
    rename(&aside, target).with_context(|| {
        format!(
            "The previous Woofer couldn't be put back. It is saved as {}.",
            aside.display()
        )
    })
}

/// On Windows a virus scanner reads every new program, and one that has just
/// ended stays locked for a moment, so this asks more than once.
fn rename(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut tries = if cfg!(windows) { 30 } else { 0 };
    loop {
        match fs::rename(from, to) {
            Err(error) if tries > 0 && error.kind() != std::io::ErrorKind::NotFound => {
                tries -= 1;
                thread::sleep(Duration::from_millis(100));
            }
            done => return done,
        }
    }
}

/// What an update leaves on disk for the next start to read. The new version
/// removes it once its window is up, which is how the old one knows.
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Handover {
    /// The version that should be running next.
    to: String,
    /// Why it isn't, when the old one had to come back.
    #[serde(default)]
    error: Option<String>,
}

impl Handover {
    fn read(path: &Path) -> Option<Self> {
        serde_json::from_slice(&fs::read(path).ok()?).ok()
    }

    fn write(&self, path: &Path) -> Result<()> {
        fs::write(path, serde_json::to_vec(self)?)
            .with_context(|| format!("Woofer can't write to {}.", path.display()))
    }
}

/// How the last update went, told once.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Updated(String),
    Reverted(String),
}

/// How far the update the listener asked for has come.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Stage {
    #[default]
    Idle,
    /// Bytes received so far.
    Downloading(u64),
    Installing,
    /// The new version is in place and waits for this one to end.
    Ready,
    /// What went wrong, in words for the listener.
    Failed(String),
}

/// The one update a running app can be busy with.
pub struct Updater {
    install: Install,
    /// The private folder for downloads, emptied before each one.
    folder: PathBuf,
    handover: PathBuf,
    stage: Arc<Mutex<Stage>>,
    cancelled: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
    waker: Waker,
    settled: bool,
}

impl Updater {
    pub fn new(state: &Path, waker: Waker) -> Self {
        Self {
            install: Install::detect(),
            folder: state.join("update"),
            handover: state.join("update.json"),
            stage: Default::default(),
            cancelled: Default::default(),
            worker: None,
            waker,
            settled: false,
        }
    }

    pub fn install(&self) -> &Install {
        &self.install
    }

    /// Shows a stage and a kind of copy that aren't real, for pictures.
    #[cfg(feature = "demo")]
    pub fn pose(&mut self, install: Install, stage: Stage) {
        self.install = install;
        *lock(&self.stage) = stage;
    }

    pub fn stage(&self) -> Stage {
        lock(&self.stage).clone()
    }

    pub fn busy(&self) -> bool {
        matches!(
            self.stage(),
            Stage::Downloading(_) | Stage::Installing | Stage::Ready
        )
    }

    /// Starts fetching and installing `release`, off the interface thread.
    pub fn start(&mut self, release: Release) {
        if self.busy() {
            return;
        }
        *lock(&self.stage) = Stage::Downloading(0);
        self.cancelled = Default::default();
        let (install, folder) = (self.install.clone(), self.folder.clone());
        let handover = self.handover.clone();
        let (stage, waker) = (Arc::clone(&self.stage), self.waker.clone());
        let cancelled = Arc::clone(&self.cancelled);
        self.worker = Some(thread::spawn(move || {
            let mut shown = Instant::now();
            let heard = |received| {
                *lock(&stage) = Stage::Downloading(received);
                if shown.elapsed() >= Duration::from_millis(80) {
                    shown = Instant::now();
                    waker.wake();
                }
                !cancelled.load(Ordering::Relaxed)
            };
            let result = Server::github()
                .and_then(|server| fetch(&server, &release, &folder, heard))
                .and_then(|download| {
                    // past this point there is something to finish, so a
                    // cancel counts only up to here.
                    {
                        let mut stage = lock(&stage);
                        ensure!(!cancelled.load(Ordering::Relaxed), "Cancelled.");
                        *stage = Stage::Installing;
                    }
                    waker.wake();
                    let next = Handover {
                        to: release.version.clone(),
                        error: None,
                    };
                    next.write(&handover)?;
                    replace(&install, &download, &release.version)
                        .inspect_err(|_| drop(fs::remove_file(&handover)))
                });
            let _ = fs::remove_dir_all(&folder);
            *lock(&stage) = match result {
                Ok(()) => Stage::Ready,
                Err(_) if cancelled.load(Ordering::Relaxed) => Stage::Idle,
                Err(error) => {
                    log::warn!("the update failed: {error:#}");
                    Stage::Failed(error.to_string())
                }
            };
            waker.wake();
        }));
    }

    /// Stops a download. Installing is seconds long and is left to finish.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    /// Called with the first frame on screen: tells how an update that led
    /// here went, and clears up after it.
    pub fn settle(&mut self) -> Option<Outcome> {
        if std::mem::replace(&mut self.settled, true) {
            return None;
        }
        let handover = Handover::read(&self.handover);
        let _ = fs::remove_file(&self.handover);
        if let Some(target) = self.install.target() {
            let (old, staged) = (aside(target), sibling(target, ".update"));
            let folder = self.folder.clone();
            // Windows holds on to the old program until its process ends.
            thread::spawn(move || {
                let _ = fs::remove_file(staged);
                let _ = fs::remove_dir_all(folder);
                for _ in 0..40 {
                    if !old.exists() || fs::remove_file(&old).is_ok() {
                        return;
                    }
                    thread::sleep(Duration::from_millis(250));
                }
            });
        }
        let outcome = outcome(handover?);
        if let Some(Outcome::Reverted(why)) = &outcome {
            // the dialog goes on saying it after the first notice has gone.
            *lock(&self.stage) = Stage::Failed(why.clone());
        }
        outcome
    }

    /// Called as the app ends. An installation in progress is waited for, so
    /// it is never abandoned halfway; the answer is the program to start
    /// next, if the app is ending for an update.
    pub fn finish(&mut self) -> Option<Relaunch> {
        self.cancel();
        if self.stage() == Stage::Installing
            && let Some(worker) = self.worker.take()
        {
            let _ = worker.join();
            return None;
        }
        (self.stage() == Stage::Ready).then(|| Relaunch {
            target: self.install.target().map(Path::to_path_buf),
            handover: self.handover.clone(),
        })
    }
}

fn lock(stage: &Mutex<Stage>) -> MutexGuard<'_, Stage> {
    stage
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn outcome(handover: Handover) -> Option<Outcome> {
    if let Some(error) = handover.error {
        Some(Outcome::Reverted(error))
    } else if handover.to == CURRENT {
        Some(Outcome::Updated(handover.to))
    } else {
        None
    }
}

/// The last thing an updated app does: start its successor.
pub struct Relaunch {
    target: Option<PathBuf>,
    handover: PathBuf,
}

impl Relaunch {
    /// Starts the new version and waits for its window. If it ends without
    /// one, the old version goes back and starts instead. Everything the two
    /// would share has to be let go of first.
    pub fn run(self) {
        let Some(target) = self.target.clone() else {
            return;
        };
        let Err(error) = start(&target).and_then(|child| self.watch(child, ARRIVAL)) else {
            return;
        };
        log::warn!("the new version did not start: {error:#}");
        let next = Handover::read(&self.handover).map_or(String::new(), |next| next.to);
        let result = put_back(&target);
        let note = Handover {
            error: Some(match &result {
                Ok(()) => format!("Woofer {next} didn't start, so this is {CURRENT} again."),
                Err(error) => error.to_string(),
            }),
            to: next,
        };
        let _ = note.write(&self.handover);
        if let Err(error) = result.and_then(|()| start(&target)) {
            log::error!("could not go back to this version: {error:#}");
        }
    }

    fn watch(&self, mut child: std::process::Child, patience: Duration) -> Result<()> {
        let since = Instant::now();
        while since.elapsed() < patience {
            if !self.handover.exists() {
                return Ok(());
            }
            if let Some(status) = child.try_wait()? {
                // it may have finished its first frame and quit in between.
                ensure!(!self.handover.exists(), "it ended at once: {status}");
                return Ok(());
            }
            thread::sleep(Duration::from_millis(100));
        }
        // slow, but alive: leave it to it.
        Ok(())
    }
}

fn start(target: &Path) -> Result<std::process::Child> {
    let mut command = Command::new(target);
    // an AppImage sets these for itself; the old one's would mislead it.
    for name in ["APPIMAGE", "APPDIR", "ARGV0", "OWD"] {
        command.env_remove(name);
    }
    Ok(command.spawn()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::updates::Package;
    use std::net::TcpListener;

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("woofer-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
            let path = self.0.join(name);
            fs::write(&path, bytes).unwrap();
            path
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Serves canned answers by path on loopback until the test ends.
    fn serve(answers: Vec<(String, String, Vec<u8>)>) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let mut request = [0; 2048];
                let read = stream.read(&mut request).unwrap_or(0);
                let request = String::from_utf8_lossy(&request[..read]).into_owned();
                let path = request.split(' ').nth(1).unwrap_or("").to_string();
                let (head, body) = answers
                    .iter()
                    .find(|(known, ..)| *known == path)
                    .map_or(("404 Not Found", &[][..]), |(_, head, body)| {
                        (head.as_str(), body)
                    });
                let _ = write!(stream, "HTTP/1.1 {head}\r\nConnection: close\r\n\r\n");
                let _ = stream.write_all(body);
            }
        });
        Server::new(Client::builder().no_proxy(), format!("{base}/latest"), base).unwrap()
    }

    const NAME: &str = "woofer.AppImage";

    fn release(version: &str, size: usize) -> Release {
        Release {
            version: version.into(),
            url: String::new(),
            notes: String::new(),
            package: Some(Package {
                name: NAME.into(),
                size: size as u64,
            }),
        }
    }

    fn published(body: &[u8], digest: &str) -> Server {
        let ok = || "200 OK".to_string();
        serve(vec![
            (
                format!("/v99.0.0/{CHECKSUMS}"),
                ok(),
                format!("{digest}  {NAME}\n").into_bytes(),
            ),
            (format!("/v99.0.0/{NAME}"), ok(), body.to_vec()),
        ])
    }

    fn digest(bytes: &[u8]) -> String {
        format!("{:x}", Sha256::digest(bytes))
    }

    #[test]
    fn a_download_that_matches_replaces_the_old_file_and_can_be_undone() {
        let folder = Folder::new("update-whole");
        let work = folder.0.join("work");
        let target = folder.file("Woofer.AppImage", b"old");
        let body = vec![7; 300_000];
        let server = published(&body, &digest(&body));
        let mut last = 0;
        let download = fetch(&server, &release("99.0.0", body.len()), &work, |received| {
            assert!(received > last);
            last = received;
            true
        })
        .unwrap();
        assert_eq!(last, 300_000);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
            assert_eq!((mode(&work), mode(&download)), (0o700, 0o600));
            fs::set_permissions(&target, fs::Permissions::from_mode(0o755)).unwrap();
        }

        let install = Install::AppImage(target.clone());
        replace(&install, &download, "99.0.0").unwrap();
        assert_eq!(fs::read(&target).unwrap(), body);
        assert_eq!(fs::read(aside(&target)).unwrap(), b"old");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&target).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o755, "still something to run");
        }

        put_back(&target).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"old");
        assert!(!aside(&target).exists());
    }

    #[test]
    fn a_download_that_does_not_match_is_refused() {
        let folder = Folder::new("update-refused");
        let work = folder.0.join("work");
        let refusal = |server: &Server, release: &Release| {
            fetch(server, release, &work, |_| true)
                .unwrap_err()
                .to_string()
        };
        let body = b"not what was promised";
        let wrong = published(body, &"0".repeat(64));
        assert!(refusal(&wrong, &release("99.0.0", body.len())).contains("checksum"));
        let right = published(body, &digest(body));
        assert!(refusal(&right, &release("99.0.0", 5)).contains("larger"));
        assert!(refusal(&right, &release("99.0.0", 500)).contains("early"));
        assert!(refusal(&right, &release("99.0.1", 5)).contains("put together"));
        // an older release is refused before anything is asked for.
        assert!(refusal(&right, &release("0.0.1", body.len())).contains("newer"));
        assert!(refusal(&right, &release(CURRENT, body.len())).contains("newer"));
    }

    /// The latest real release, its redirects, checksums and zip included.
    #[test]
    #[ignore = "downloads the latest release from GitHub"]
    fn live_the_published_zip_can_be_fetched_and_opened() {
        let folder = Folder::new("update-live");
        let server = Server::github().unwrap();
        let portable = Install::WindowsPortable(folder.0.join("woofer.exe"));
        let release = super::super::newer(&server.latest().unwrap(), "0.0.1", &portable)
            .unwrap()
            .unwrap();
        let package = release.package.unwrap();
        let base = format!("{RELEASES}/v{}", release.version);
        let list = server.small(&format!("{base}/{CHECKSUMS}"), 64 << 10);
        let list = String::from_utf8(list.unwrap()).unwrap();
        let zip = folder.0.join("woofer.zip");
        let url = format!("{base}/{}", package.name);
        server.download(&url, &zip, package.size, |_| true).unwrap();
        let expected = crate::updates::checksum_for(&list, &package.name).unwrap();
        assert_eq!(sha256(&zip).unwrap(), expected);
        let exe = exe_in_zip(&fs::read(&zip).unwrap(), &release.version).unwrap();
        assert!(exe.len() > 1 << 20);
    }

    #[test]
    fn a_download_stops_when_asked() {
        let folder = Folder::new("update-cancel");
        let body = vec![1; 500_000];
        let server = published(&body, &digest(&body));
        let release = release("99.0.0", body.len());
        let mut heard = 0;
        let result = fetch(&server, &release, &folder.0.join("work"), |_| {
            heard += 1;
            false
        });
        assert!(result.is_err());
        assert_eq!(heard, 1);
    }

    #[test]
    fn only_https_on_github_is_followed() {
        let allowed = |url: &str| is_github(&reqwest::Url::parse(url).unwrap());
        assert!(allowed("https://github.com/kreatzzz/woofer"));
        assert!(allowed(
            "https://release-assets.githubusercontent.com/x?sig=y"
        ));
        assert!(!allowed("http://github.com/kreatzzz/woofer"));
        assert!(!allowed("https://github.com.evil.example/"));
        assert!(!allowed("https://evilgithubusercontent.com/"));
        assert!(!allowed("https://github.com@evil.example/"));

        // the real client refuses plain HTTP outright.
        let server = Server::github().unwrap();
        assert!(server.small("http://127.0.0.1:9/", 10).is_err());
    }

    #[test]
    fn an_answer_that_never_ends_is_cut_off() {
        let server = serve(vec![("/latest".into(), "200 OK".into(), vec![b'x'; 9000])]);
        assert!(server.small(&server.latest, 8999).is_err());
        assert_eq!(server.small(&server.latest, 9000).unwrap().len(), 9000);
    }

    #[test]
    fn only_the_expected_program_leaves_the_zip() {
        let folder = format!("woofer-v9.0.0-{}-pc-windows-msvc", std::env::consts::ARCH);
        let inside = format!("{folder}/woofer.exe");
        let climbing = format!("../{folder}/woofer.exe");
        let zip = |entries: &[(&str, &[u8], bool)]| crate::skin::zip::write(entries);

        let archive = zip(&[
            ("../../woofer.exe", b"MZ bad", true),
            (&climbing, b"MZ bad", true),
            (&inside, b"MZ good", true),
        ]);
        let target = Folder::new("update-zip");
        let exe = target.0.join("app").join("woofer.exe");
        fs::create_dir_all(exe.parent().unwrap()).unwrap();
        fs::write(&exe, b"MZ old").unwrap();
        let download = target.file("woofer.zip", &archive);
        let install = Install::WindowsPortable(exe.clone());
        replace(&install, &download, "9.0.0").unwrap();
        assert_eq!(fs::read(&exe).unwrap(), b"MZ good");
        // the zip, the folder, and in it the two programs: nothing else.
        assert_eq!(fs::read_dir(&target.0).unwrap().count(), 2);
        assert_eq!(fs::read_dir(exe.parent().unwrap()).unwrap().count(), 2);

        for broken in [
            zip(&[("../../woofer.exe", b"MZ bad", true)]),
            zip(&[(&inside, b"a script", false)]),
            b"not a zip".to_vec(),
        ] {
            let download = target.file("woofer.zip", &broken);
            assert!(replace(&install, &download, "9.0.0").is_err());
            assert_eq!(fs::read(&exe).unwrap(), b"MZ good", "left alone");
            assert!(!sibling(&exe, ".update").exists());
        }
    }

    #[test]
    fn a_folder_that_cannot_be_written_changes_nothing() {
        let folder = Folder::new("update-unwritable");
        let target = folder.file("woofer", b"old");
        // a folder standing where the staged file goes can't be cleared.
        fs::create_dir(sibling(&target, ".update")).unwrap();
        assert!(swap(&target, |_| Ok(())).is_err());
        assert_eq!(fs::read(&target).unwrap(), b"old");
    }

    /// A stand-in for the installer, which gets the folder as one argument
    /// however it is spelled.
    #[cfg(unix)]
    fn installer(folder: &Folder, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = folder.file("setup.exe", format!("#!/bin/sh\n{body}\n").as_bytes());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_installer_leaves_the_old_program() {
        let folder = Folder::new("update-installer");
        fs::create_dir(folder.0.join("My $(app)")).unwrap();
        let exe = folder.file("My $(app)/woofer.exe", b"old");
        let install = Install::WindowsInstaller(exe.clone());

        let find = r#"for a; do case "$a" in /DIR=*) dir="${a#/DIR=}";; esac; done"#;
        let good = installer(
            &folder,
            &format!("{find}\nprintf new > \"$dir/woofer.exe\""),
        );
        replace(&install, &good, "9.0.0").unwrap();
        assert_eq!(fs::read(&exe).unwrap(), b"new");
        assert_eq!(fs::read(aside(&exe)).unwrap(), b"old");

        let bad = installer(
            &folder,
            &format!("{find}\nprintf half > \"$dir/woofer.exe\"\nexit 5"),
        );
        let error = replace(&install, &bad, "9.0.0").unwrap_err();
        assert!(error.to_string().contains("code 5"), "{error}");
        assert_eq!(fs::read(&exe).unwrap(), b"new", "as it was before");

        let idle = installer(&folder, "exit 0");
        assert!(replace(&install, &idle, "9.0.0").is_err());
        assert_eq!(fs::read(&exe).unwrap(), b"new");
    }

    #[cfg(unix)]
    #[test]
    fn a_version_that_does_not_start_is_taken_back() {
        let folder = Folder::new("update-relaunch");
        let handover = folder.0.join("update.json");
        let ran = folder.0.join("ran");
        let script = |line: &str| {
            let path = installer(&folder, line);
            fs::read(path).unwrap()
        };
        let relaunch = || Relaunch {
            target: Some(folder.0.join("woofer")),
            handover: handover.clone(),
        };
        let next = Handover {
            to: "9.0.0".into(),
            error: None,
        };
        let old = script(&format!("echo old > '{}'", ran.display()));
        let new = script("exit 3");
        let target = folder.file("woofer", &old);
        let executable = fs::metadata(folder.0.join("setup.exe"))
            .unwrap()
            .permissions();
        fs::set_permissions(&target, executable).unwrap();

        next.write(&handover).unwrap();
        swap(&target, |file| Ok(file.write_all(&new)?)).unwrap();
        relaunch().run();
        assert_eq!(fs::read(&target).unwrap(), old);
        let note = Handover::read(&handover).unwrap();
        assert!(matches!(outcome(note), Some(Outcome::Reverted(why)) if why.contains("9.0.0")));

        for _ in 0..100 {
            if ran.exists() {
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
        assert!(ran.exists(), "the old version runs again");

        // one that clears the handover has arrived, and stays.
        next.write(&handover).unwrap();
        let new = script(&format!("rm '{}'; sleep 1", handover.display()));
        swap(&target, |file| Ok(file.write_all(&new)?)).unwrap();
        relaunch().run();
        assert_eq!(fs::read(&target).unwrap(), new);
    }

    #[test]
    fn the_next_start_says_how_it_went_once() {
        let folder = Folder::new("update-settle");
        let mut updater = Updater::new(&folder.0, Waker::default());
        let next = Handover {
            to: CURRENT.into(),
            error: None,
        };
        next.write(&updater.handover).unwrap();
        assert_eq!(updater.settle(), Some(Outcome::Updated(CURRENT.into())));
        assert!(!updater.handover.exists());
        assert_eq!(updater.settle(), None);

        // closed before the restart, and started again by hand: no news.
        let other = Handover {
            to: "9.9.9".into(),
            error: None,
        };
        assert_eq!(outcome(other), None);
    }

    #[test]
    fn a_copy_that_cannot_update_itself_says_so_and_stops() {
        let folder = Folder::new("update-by-hand");
        let mut updater = Updater::new(&folder.0, Waker::default());
        assert_eq!(updater.install(), &Install::ByHand);
        let mut release = release("99.0.0", 1);
        release.package = None;
        updater.start(release);
        updater.worker.take().unwrap().join().unwrap();
        assert!(matches!(updater.stage(), Stage::Failed(_)));
        assert!(updater.finish().is_none());
    }
}
