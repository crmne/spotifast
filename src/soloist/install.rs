//! Direct, bounded downloads from Spotify. Installed builds are immutable;
//! replacing a small pointer never overwrites a running Windows executable.
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    io::Read,
    path::{Component, Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const CDN: &str = "soloist-builds.spotifycdn.com";
const ARCHIVE_LIMIT: usize = 80 * 1024 * 1024;
const EXPANDED_LIMIT: u64 = 160 * 1024 * 1024;
pub const DAY: u64 = 86_400;
/// A Developer ID signature from Spotify's Apple team.
#[cfg(target_os = "macos")]
const SIGNATURE: &str = r#"identifier "com.spotify.soloist" and anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] and certificate leaf[field.1.2.840.113635.100.6.1.13] and certificate leaf[subject.OU] = "2FNC3A47ZF""#;

pub fn artifact(os: &str, arch: &str) -> Option<&'static str> {
    match (os, arch) {
        ("linux", "x86_64") => Some("soloist_release_x86_64.tar.gz"),
        ("linux", "aarch64") => Some("soloist_release_arm64.tar.gz"),
        ("linux", "arm") => Some("soloist_release_arm32.tar.gz"),
        ("macos", "aarch64") => Some("soloist_release_osx_arm64.tar.gz"),
        ("windows", "x86_64") => Some("soloist_release_windows_x86_64.zip"),
        _ => None,
    }
}

pub fn supported() -> bool {
    artifact(std::env::consts::OS, std::env::consts::ARCH).is_some()
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Build {
    pub version: String,
    pub built: u64,
    pub checked: u64,
    pub digest: String,
}
impl Build {
    pub fn path(&self, root: &Path) -> PathBuf {
        root.join(&self.digest).join(executable())
    }
    pub fn usable(&self, at: u64) -> bool {
        self.built <= at.saturating_add(DAY)
            && at < self.built.saturating_add(90 * DAY)
            && self.digest.len() == 64
            && self.digest.bytes().all(|b| b.is_ascii_hexdigit())
    }
    /// Whether to look for a new build: weekly, and daily in the build's last
    /// 30 days or while a newer build that kept crashing here (`waiting`)
    /// holds it back.
    pub fn due(&self, at: u64, waiting: bool) -> bool {
        let daily = waiting || at.saturating_sub(self.built) >= 60 * DAY;
        at.saturating_sub(self.checked) >= if daily { DAY } else { 7 * DAY }
    }
    /// A short name for logs: the version and the start of the digest.
    pub fn label(&self) -> String {
        format!(
            "{} ({})",
            self.version,
            self.digest.get(..12).unwrap_or(&self.digest)
        )
    }
}

/// How long an unproven build has to play or keep running before it counts
/// as working on this computer.
pub const TRIAL: Duration = Duration::from_secs(5 * 60);
/// Early crashes in a row that make an unproven build bad here.
pub const CRASH_LIMIT: u32 = 2;
/// Early crashes in a row that make a build bad here after it once worked:
/// one more than for an unproven build, as it has earned some trust, but
/// one that now crashes at every start is no better than a new one (#1412).
pub const PROVEN_CRASH_LIMIT: u32 = 3;
/// Bad builds remembered: Spotify serves one build at a time, so a few cover
/// any build it could still be serving.
const BAD_LIMIT: usize = 8;

/// What Spotifast has learned about builds on this computer, in `trial.json`.
/// A build is on trial until it plays or keeps running for `TRIAL`; one that
/// crashes early `CRASH_LIMIT` times in a row is bad, and never used again.
/// A proven build that later crashes early `PROVEN_CRASH_LIMIT` times in a
/// row is bad too.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct Trial {
    /// The last build that played, or ran for `TRIAL`, here.
    #[serde(default)]
    pub proven: Option<String>,
    /// The build that crashed early, and how often in a row.
    #[serde(default)]
    pub crashed: Option<String>,
    #[serde(default)]
    pub crashes: u32,
    #[serde(default)]
    pub bad: Vec<Bad>,
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct Bad {
    pub digest: String,
    pub version: String,
    pub built: u64,
}
impl Trial {
    pub fn on_trial(&self, digest: &str) -> bool {
        self.proven.as_deref() != Some(digest)
    }
    pub fn is_bad(&self, digest: &str) -> bool {
        self.bad.iter().any(|bad| bad.digest == digest)
    }
    /// Whether a build newer than `build` turned out bad here, so `build`
    /// only stands in until Spotify publishes another.
    pub fn waiting(&self, build: &Build) -> bool {
        self.bad.iter().any(|bad| bad.built > build.built)
    }
    /// Records a run of `build` that played or kept running. Returns whether
    /// that ended its trial.
    pub fn proved(&mut self, build: &Build) -> bool {
        if self.crashed.as_deref() == Some(build.digest.as_str()) {
            self.crashed = None;
            self.crashes = 0;
        }
        let ended = self.on_trial(&build.digest);
        self.proven = Some(build.digest.clone());
        ended
    }
    /// How many early crashes in a row make `digest` bad here.
    pub fn limit(&self, digest: &str) -> u32 {
        if self.on_trial(digest) {
            CRASH_LIMIT
        } else {
            PROVEN_CRASH_LIMIT
        }
    }
    /// Records an early crash of `build`. Returns whether that made it bad:
    /// it crashed early `limit` times in a row, without a good run between.
    pub fn crashed(&mut self, build: &Build) -> bool {
        if self.crashed.as_deref() == Some(build.digest.as_str()) {
            self.crashes += 1;
        } else {
            self.crashed = Some(build.digest.clone());
            self.crashes = 1;
        }
        if self.crashes < self.limit(&build.digest) {
            return false;
        }
        self.crashed = None;
        self.crashes = 0;
        if !self.is_bad(&build.digest) {
            self.bad.push(Bad {
                digest: build.digest.clone(),
                version: build.version.clone(),
                built: build.built,
            });
            let extra = self.bad.len().saturating_sub(BAD_LIMIT);
            self.bad.drain(..extra);
        }
        true
    }
}
pub async fn trial(root: &Path) -> Trial {
    tokio::fs::read(root.join("trial.json"))
        .await
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}
pub async fn record(root: &Path, trial: &Trial) -> Result<()> {
    let path = root.join("trial.json");
    let bytes = serde_json::to_vec(trial)?;
    tokio::task::spawn_blocking(move || fastframe_file::write_private(&path, bytes)).await??;
    Ok(())
}
fn executable() -> &'static str {
    if cfg!(windows) {
        "soloist.exe"
    } else {
        "soloist"
    }
}

pub fn private_dir(path: &Path) -> Result<()> {
    std::fs::create_dir_all(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// A path alone is not an installation identity: two computers commonly have
/// the same username and state directory. Keep a random identity across starts.
pub async fn instance_id(root: &Path) -> Result<String> {
    let path = root.join("instance-id");
    match tokio::fs::read_to_string(&path).await {
        Ok(id) => {
            ensure!(
                id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()),
                "The saved Soloist installation identity is invalid"
            );
            Ok(id)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let id = format!("{:032x}", rand::random::<u128>());
            let bytes = id.as_bytes().to_vec();
            tokio::task::spawn_blocking(move || fastframe_file::write_private(&path, bytes))
                .await??;
            Ok(id)
        }
        Err(error) => Err(error.into()),
    }
}

pub async fn saved(root: &Path, name: &str) -> Option<Build> {
    let build: Build =
        serde_json::from_slice(&tokio::fs::read(root.join(name)).await.ok()?).ok()?;
    if !build.usable(now()) {
        return None;
    }
    let bytes = tokio::fs::read(build.path(root)).await.ok()?;
    (format!("{:x}", Sha256::digest(&bytes)) == build.digest).then_some(build)
}

pub async fn remember(root: &Path, name: &str, build: &Build) -> Result<()> {
    let path = root.join(name);
    let bytes = serde_json::to_vec(build)?;
    tokio::task::spawn_blocking(move || fastframe_file::write_private(&path, bytes)).await??;
    Ok(())
}

/// A pointer as written, without checking the build it names: enough to
/// decide what to keep or replace.
async fn pointer(root: &Path, name: &str) -> Option<Build> {
    serde_json::from_slice(&tokio::fs::read(root.join(name)).await.ok()?).ok()
}

/// Makes `build` the current one, once it has started. The build it
/// replaces becomes `previous.json`, to go back to if the new one keeps
/// crashing, unless it is bad itself.
pub async fn adopt(root: &Path, build: &Build) -> Result<()> {
    if let Some(current) = pointer(root, "current.json").await
        && current.digest != build.digest
    {
        if trial(root).await.is_bad(&current.digest) {
            let _ = tokio::fs::remove_file(root.join("previous.json")).await;
        } else {
            log::info!(
                "Soloist {} replaces {}, which stays installed to go back to",
                build.label(),
                current.label()
            );
            remember(root, "previous.json", &current).await?;
        }
    }
    remember(root, "current.json", build).await?;
    let _ = tokio::fs::remove_file(root.join("pending.json")).await;
    Ok(())
}

/// The builds to keep on disk: the running one, and the current, pending and
/// previous builds the pointers name, except any that turned out bad.
pub async fn kept(root: &Path, running: &Build) -> Vec<String> {
    let trial = trial(root).await;
    let mut keep = vec![running.digest.clone()];
    for name in ["current.json", "pending.json", "previous.json"] {
        if let Some(build) = pointer(root, name).await
            && !trial.is_bad(&build.digest)
            && !keep.contains(&build.digest)
        {
            keep.push(build.digest);
        }
    }
    keep
}

/// Keep the builds in `keep` (see `kept`) and remove every other one.
/// Abandoned staging folders are collected next day.
pub async fn collect(root: &Path, keep: &[String]) -> Result<()> {
    let mut entries = tokio::fs::read_dir(root).await?;
    while let Some(entry) = entries.next_entry().await? {
        let name = entry.file_name().to_string_lossy().into_owned();
        let old_build = name.len() == 64
            && name.bytes().all(|b| b.is_ascii_hexdigit())
            && !keep.contains(&name);
        let old_stage = name.starts_with("staging-")
            && entry
                .metadata()
                .await?
                .modified()?
                .elapsed()
                .is_ok_and(|age| age > Duration::from_secs(DAY));
        if (old_build || old_stage) && entry.file_type().await?.is_dir() {
            let _ = tokio::fs::remove_dir_all(entry.path()).await;
        }
    }
    Ok(())
}

pub fn parse_version(text: &str, at: u64) -> Result<(String, u64)> {
    let words: Vec<_> = text.split_whitespace().collect();
    ensure!(
        words.first() == Some(&"soloist"),
        "Unexpected Soloist version response"
    );
    let version = words.get(1).context("Missing Soloist version")?.to_string();
    let index = words
        .iter()
        .position(|word| *word == "build")
        .context("Missing Soloist build date")?;
    let built: u64 = words
        .get(index + 1)
        .context("Missing Soloist build date")?
        .parse()?;
    ensure!(
        built <= at.saturating_add(DAY) && at < built.saturating_add(90 * DAY),
        "Spotify's downloaded Soloist build has expired. Check the computer's date and try again later."
    );
    Ok((version, built))
}

fn accepted(path: &Path, exe: &str) -> Result<Option<String>> {
    ensure!(
        path.components()
            .all(|p| matches!(p, Component::Normal(_) | Component::CurDir)),
        "Unsafe path in Soloist archive"
    );
    let name = path
        .file_name()
        .and_then(|p| p.to_str())
        .context("Invalid archive entry")?;
    ensure!(!name.contains('\\'), "Unsafe path in Soloist archive");
    Ok([exe, "THIRD_PARTY_LICENSES.txt", "CHANGELOG.md"]
        .contains(&name)
        .then(|| name.to_string()))
}

fn extract(bytes: &[u8], zipped: bool, destination: &Path, exe: &str) -> Result<()> {
    private_dir(destination)?;
    let mut seen = std::collections::HashSet::new();
    let mut total = 0u64;
    let mut save = |name: &str, size: u64, reader: &mut dyn Read| -> Result<()> {
        total = total.checked_add(size).context("Archive too large")?;
        ensure!(
            total <= EXPANDED_LIMIT && seen.insert(name.to_owned()),
            "Invalid Soloist archive size or duplicate entry"
        );
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(destination.join(name))?;
        let written = std::io::copy(&mut reader.take(size + 1), &mut file)?;
        ensure!(written == size, "Truncated Soloist archive");
        file.sync_all()?;
        Ok(())
    };
    if zipped {
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes))?;
        ensure!(archive.len() <= 64, "Too many Soloist archive entries");
        // Reject archives whose local headers tell a different story from
        // their central directory, including aliases and overlapping entries.
        archive.validate_header_consistency()?;
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i)?;
            ensure!(!entry.is_symlink(), "Link in Soloist archive");
            let name = accepted(
                Path::new(
                    entry
                        .name()
                        .context("Invalid Soloist archive filename")?
                        .as_ref(),
                ),
                exe,
            )?;
            if entry.is_file()
                && let Some(name) = name
            {
                save(&name, entry.size(), &mut entry)?;
            }
        }
    } else {
        let decoded = flate2::read::GzDecoder::new(bytes).take(EXPANDED_LIMIT + 1);
        let mut archive = tar::Archive::new(decoded);
        for (i, entry) in archive.entries()?.enumerate() {
            ensure!(i < 64, "Too many Soloist archive entries");
            let mut entry = entry?;
            let kind = entry.header().entry_type();
            ensure!(
                kind.is_file() || kind.is_dir(),
                "Link or special file in Soloist archive"
            );
            let name = accepted(&entry.path()?, exe)?;
            if kind.is_file()
                && let Some(name) = name
            {
                save(&name, entry.size(), &mut entry)?;
            }
        }
    }
    ensure!(
        seen.contains(exe),
        "Soloist executable missing from archive"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(
            destination.join(exe),
            std::fs::Permissions::from_mode(0o700),
        )?;
    }
    Ok(())
}

#[cfg(target_os = "macos")]
async fn verify_signature(path: &Path) -> Result<()> {
    let mut command = tokio::process::Command::new("/usr/bin/codesign");
    command
        .args(["--verify", "--strict", "-R"])
        .arg(format!("={SIGNATURE}"))
        .arg(path)
        .kill_on_drop(true);
    let output = tokio::time::timeout(Duration::from_secs(10), command.output()).await??;
    ensure!(
        output.status.success(),
        "Downloaded Soloist is not signed by Spotify: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(())
}

/// Downloads Spotify's Soloist archive for this platform, extracts the player
/// into a staging folder, checks on macOS that Spotify signed it, checks that it
/// runs and that its build has not expired, then moves it into `root` under its
/// SHA-256 digest unless that build is already there. Recording the returned
/// build as current or pending is left to the caller.
pub async fn download(
    root: &Path,
    http: &crate::http::Http,
    progress: &(dyn Fn(u64, u64) + Send + Sync),
) -> Result<Build> {
    let artifact = artifact(std::env::consts::OS, std::env::consts::ARCH)
        .context("Spotify does not publish Soloist for this platform")?;
    let mut response = http
        .client()
        .map_err(anyhow::Error::msg)?
        .get(format!("https://{CDN}/{artifact}"))
        .timeout(Duration::from_secs(180))
        .send()
        .await?
        .error_for_status()?;
    ensure!(
        response.url().scheme() == "https" && response.url().host_str() == Some(CDN),
        "Soloist download left Spotify's download server"
    );
    let total = response.content_length().unwrap_or(0);
    ensure!(
        total <= ARCHIVE_LIMIT as u64,
        "Soloist download is too large"
    );
    let mut bytes = Vec::new();
    let mut reported = std::time::Instant::now();
    progress(0, total);
    while let Some(chunk) = response.chunk().await? {
        ensure!(
            bytes.len().saturating_add(chunk.len()) <= ARCHIVE_LIMIT,
            "Soloist download is too large"
        );
        bytes.extend_from_slice(&chunk);
        if reported.elapsed() >= Duration::from_millis(150) {
            progress(bytes.len() as u64, total);
            reported = std::time::Instant::now();
        }
    }
    let stage = root.join(format!("staging-{:016x}", rand::random::<u64>()));
    let extracting = stage.clone();
    let result = tokio::task::spawn_blocking(move || {
        extract(
            &bytes,
            artifact.ends_with(".zip"),
            &extracting,
            executable(),
        )
    })
    .await?;
    if let Err(error) = result {
        let _ = patiently(|| tokio::fs::remove_dir_all(&stage)).await;
        return Err(error);
    }
    let result = async {
        #[cfg(target_os = "macos")]
        verify_signature(&stage.join(executable())).await?;
        let mut command = tokio::process::Command::new(stage.join(executable()));
        command.arg("--version").kill_on_drop(true);
        #[cfg(windows)] command.creation_flags(0x08000000);
        let output = tokio::time::timeout(Duration::from_secs(10), command.output()).await??;
        ensure!(output.status.success(), "Downloaded Soloist could not run on this computer");
        let (version, built) = parse_version(std::str::from_utf8(&output.stdout)?, now())?;
        let digest = format!("{:x}", Sha256::digest(tokio::fs::read(stage.join(executable())).await?));
        let build = Build { version, built, checked: now(), digest };
        let destination = root.join(&build.digest);
        if !destination.exists() { patiently(|| tokio::fs::rename(&stage, &destination)).await?; }
        else if saved_build_matches(&build, root).await { /* The same official build is already present. */ }
        else { bail!("The installed Soloist build failed its integrity check. Remove it and try again."); }
        Ok(build)
    }.await;
    let _ = patiently(|| tokio::fs::remove_dir_all(&stage)).await;
    result
}

/// How long to wait between attempts while another program holds a file in
/// the staging folder: a little over five seconds in all.
const BUSY_WAITS: [Duration; 8] = [
    Duration::from_millis(50),
    Duration::from_millis(100),
    Duration::from_millis(200),
    Duration::from_millis(400),
    Duration::from_millis(800),
    Duration::from_millis(1200),
    Duration::from_millis(1200),
    Duration::from_millis(1200),
];

/// Windows refuses to rename or delete a folder while another program still
/// holds a file inside it open, and antivirus commonly opens a freshly
/// written or freshly run executable for a moment. That refusal is brief, so
/// try again for a few seconds before giving up with the original error.
async fn patiently<T, F, Fut>(mut attempt: F) -> std::io::Result<T>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = std::io::Result<T>>,
{
    let mut waits = BUSY_WAITS.iter();
    loop {
        match attempt().await {
            Err(error) if busy(&error) => match waits.next() {
                Some(wait) => tokio::time::sleep(*wait).await,
                _ => return Err(error),
            },
            result => return result,
        }
    }
}

/// Access denied, sharing violation and lock violation: what Windows answers
/// while another handle is open on a file in the folder.
fn busy(error: &std::io::Error) -> bool {
    cfg!(windows) && matches!(error.raw_os_error(), Some(5 | 32 | 33))
}
async fn saved_build_matches(build: &Build, root: &Path) -> bool {
    tokio::fs::read(build.path(root))
        .await
        .is_ok_and(|bytes| format!("{:x}", Sha256::digest(bytes)) == build.digest)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn platform_matrix_and_expiry_use_build_date() {
        assert!(artifact("macos", "x86_64").is_none());
        assert!(artifact("windows", "aarch64").is_none());
        assert!(artifact("windows", "x86_64").unwrap().ends_with(".zip"));
        for arch in ["arm", "aarch64", "x86_64"] {
            assert!(artifact("linux", arch).is_some());
        }
        let at = 1_800_000_000;
        assert!(parse_version(&format!("soloist 1.3 build {} (date)", at - 89 * DAY), at).is_ok());
        assert!(parse_version(&format!("soloist 1.3 build {} (date)", at - 90 * DAY), at).is_err());
        assert!(parse_version("soloist 1.3 build nonsense", at).is_err());
        assert!(parse_version(&format!("soloist 1.3 build {}", at + 2 * DAY), at).is_err());
    }
    #[test]
    fn rejects_traversal_and_windows_paths() {
        for path in ["../soloist", "/soloist", "C:\\soloist", "foo/../../soloist"] {
            assert!(accepted(Path::new(path), "soloist").is_err());
        }
        assert_eq!(
            accepted(Path::new("./soloist"), "soloist")
                .unwrap()
                .as_deref(),
            Some("soloist")
        );
    }
    fn scratch() -> PathBuf {
        std::env::temp_dir().join(format!("soloist-archive-test-{}", rand::random::<u64>()))
    }
    #[tokio::test]
    async fn installation_identity_survives_restart_and_differs_between_computers() {
        let first = scratch();
        let second = scratch();
        private_dir(&first).unwrap();
        private_dir(&second).unwrap();
        let id = instance_id(&first).await.unwrap();
        assert_eq!(id, instance_id(&first).await.unwrap());
        assert_ne!(id, instance_id(&second).await.unwrap());
        std::fs::write(first.join("instance-id"), b"broken").unwrap();
        assert!(instance_id(&first).await.is_err());
        std::fs::remove_dir_all(first).unwrap();
        std::fs::remove_dir_all(second).unwrap();
    }
    fn tarball(entries: &[(&str, &[u8], tar::EntryType)]) -> Vec<u8> {
        let mut tar = tar::Builder::new(Vec::new());
        for (name, bytes, kind) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_size(bytes.len() as u64);
            header.set_mode(0o700);
            header.set_entry_type(*kind);
            if kind.is_symlink() {
                header.set_link_name("/outside").unwrap();
            }
            header.set_cksum();
            tar.append_data(&mut header, name, *bytes).unwrap();
        }
        let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        std::io::Write::write_all(&mut gzip, &tar.into_inner().unwrap()).unwrap();
        gzip.finish().unwrap()
    }
    #[test]
    fn archive_extracts_only_the_player_and_notices() {
        let dir = scratch();
        let bytes = tarball(&[
            ("soloist", b"executable", tar::EntryType::Regular),
            (
                "THIRD_PARTY_LICENSES.txt",
                b"licenses",
                tar::EntryType::Regular,
            ),
            ("surprise.sh", b"other", tar::EntryType::Regular),
        ]);
        extract(&bytes, false, &dir, "soloist").unwrap();
        assert_eq!(std::fs::read(dir.join("soloist")).unwrap(), b"executable");
        assert!(dir.join("THIRD_PARTY_LICENSES.txt").exists());
        assert!(!dir.join("surprise.sh").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn rejects_links_duplicates_and_missing_executables() {
        for entries in [
            vec![("soloist", b"".as_slice(), tar::EntryType::Symlink)],
            vec![
                ("soloist", b"a".as_slice(), tar::EntryType::Regular),
                ("soloist", b"b".as_slice(), tar::EntryType::Regular),
            ],
            vec![("README", b"x".as_slice(), tar::EntryType::Regular)],
        ] {
            let dir = scratch();
            assert!(extract(&tarball(&entries), false, &dir, "soloist").is_err());
            let _ = std::fs::remove_dir_all(dir);
        }
    }
    #[test]
    fn extracts_windows_zip_and_checks_crc() {
        use std::io::Write;
        let mut archive = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        archive
            .start_file(
                "soloist.exe",
                zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Stored),
            )
            .unwrap();
        archive.write_all(b"executable").unwrap();
        let mut bytes = archive.finish().unwrap().into_inner();
        let dir = scratch();
        extract(&bytes, true, &dir, "soloist.exe").unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        let start = bytes.windows(10).position(|w| w == b"executable").unwrap();
        bytes[start] ^= 1;
        assert!(extract(&bytes, true, &dir, "soloist.exe").is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn zip_header_disagreements_and_traversal_never_overwrite_outside_files() {
        use std::io::Write;
        let mut archive = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        archive
            .start_file("soloist.exe", zip::write::SimpleFileOptions::default())
            .unwrap();
        archive.write_all(b"executable").unwrap();
        let bytes = archive.finish().unwrap().into_inner();
        let local = bytes.windows(4).position(|w| w == b"PK\x03\x04").unwrap() + 30;
        let central = bytes.windows(4).position(|w| w == b"PK\x01\x02").unwrap() + 46;
        for offsets in [vec![local], vec![central], vec![local, central]] {
            let root = scratch();
            private_dir(&root).unwrap();
            let outside = root.join("evil.exe");
            std::fs::write(&outside, b"leave alone").unwrap();
            let mut forged = bytes.clone();
            for offset in offsets {
                forged[offset..offset + 11].copy_from_slice(b"../evil.exe");
            }
            assert!(extract(&forged, true, &root.join("build"), "soloist.exe").is_err());
            assert_eq!(std::fs::read(outside).unwrap(), b"leave alone");
            std::fs::remove_dir_all(root).unwrap();
        }
    }
    #[test]
    #[ignore = "requires SOLOIST_QA_ZIP pointing to Spotify's current official Windows archive"]
    fn official_windows_archive_extracts() {
        let bytes = std::fs::read(std::env::var("SOLOIST_QA_ZIP").unwrap()).unwrap();
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!(
                "soloist-windows-archive-qa-{}",
                rand::random::<u64>()
            ));
        let result = extract(&bytes, true, &root, "soloist.exe");
        let _ = std::fs::remove_dir_all(root);
        result.unwrap();
    }
    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn an_ad_hoc_signed_or_unsigned_player_is_refused() {
        let dir = scratch();
        private_dir(&dir).unwrap();
        let adhoc = dir.join("adhoc");
        std::fs::copy("/usr/bin/true", &adhoc).unwrap();
        let signed = std::process::Command::new("/usr/bin/codesign")
            .args([
                "--force",
                "--sign",
                "-",
                "--identifier",
                "com.spotify.soloist",
            ])
            .arg(&adhoc)
            .status()
            .unwrap();
        let unsigned = dir.join("unsigned");
        std::fs::write(&unsigned, b"executable").unwrap();
        let adhoc = verify_signature(&adhoc).await;
        let unsigned = verify_signature(&unsigned).await;
        std::fs::remove_dir_all(dir).unwrap();
        assert!(signed.success());
        let error = adhoc.unwrap_err().to_string();
        assert!(error.contains("failed to satisfy"), "{error}");
        assert!(unsigned.is_err());
    }
    #[cfg(target_os = "macos")]
    #[tokio::test]
    #[ignore = "requires SOLOIST_QA_TAR pointing to Spotify's current official Mac archive"]
    async fn official_mac_archive_is_signed_by_spotify() {
        let bytes = std::fs::read(std::env::var("SOLOIST_QA_TAR").unwrap()).unwrap();
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("soloist-mac-archive-qa-{}", rand::random::<u64>()));
        let extracted = extract(&bytes, false, &root, "soloist");
        let verified = verify_signature(&root.join("soloist")).await;
        let _ = std::fs::remove_dir_all(root);
        extracted.unwrap();
        verified.unwrap();
    }
    fn build(name: &str, built: u64) -> Build {
        Build {
            version: name.into(),
            built,
            checked: built,
            digest: format!("{:x}", Sha256::digest(name.as_bytes())),
        }
    }
    /// The 1.3.10.42 report: a new build that crashes soon after every start
    /// is bad after its second crash in a row, and never adopted again.
    #[test]
    fn an_unproven_build_that_crashes_twice_in_a_row_is_bad() {
        let at = 1_800_000_000;
        let old = build("1.3.10.31", at - 30 * DAY);
        let new = build("1.3.10.42", at);
        let mut trial = Trial::default();
        assert!(trial.proved(&old), "the first good run ends the trial");
        assert!(!trial.proved(&old), "and only the first");
        assert!(trial.on_trial(&new.digest));
        assert!(!trial.crashed(&new), "one crash is not a pattern");
        assert!(trial.crashed(&new), "the second in a row is");
        assert!(trial.is_bad(&new.digest));
        assert!(!trial.is_bad(&old.digest));
        assert_eq!(trial.crashes, 0);
        // The working build now stands in, and looks for another daily.
        assert!(trial.waiting(&old));
        let mut old = old;
        old.checked = at;
        assert!(old.due(at + DAY, true));
        assert!(!old.due(at + DAY, false), "31 days old: not otherwise due");
        assert!(!old.due(at + DAY - 1, true), "still once a day");
        // The next build Spotify publishes is a different digest, on trial.
        let next = build("1.3.10.50", at + 2 * DAY);
        assert!(!trial.is_bad(&next.digest) && trial.on_trial(&next.digest));
        assert!(!trial.waiting(&next));
        // Remembered across restarts.
        let json = serde_json::to_vec(&trial).unwrap();
        assert_eq!(serde_json::from_slice::<Trial>(&json).unwrap(), trial);
        assert_eq!(
            serde_json::from_slice::<Trial>(b"{}").unwrap(),
            Trial::default()
        );
    }
    #[test]
    fn a_new_build_is_looked_for_weekly_then_daily() {
        let at = 1_800_000_000;
        let mut build = build("2.0.0.16", at);
        assert!(!build.due(at + 7 * DAY - 1, false));
        assert!(build.due(at + 7 * DAY, false), "a week after the last look");
        build.checked = at + 7 * DAY;
        assert!(!build.due(at + 8 * DAY, false));
        build.checked = at + 60 * DAY;
        assert!(
            build.due(at + 61 * DAY, false),
            "daily once it nears expiry"
        );
    }
    #[test]
    fn crashes_count_in_a_row_and_a_proven_build_gets_one_more() {
        let (first, second) = (build("first", 1), build("second", 2));
        let mut trial = Trial::default();
        assert!(!trial.crashed(&first));
        trial.proved(&first);
        assert_eq!(trial.crashed, None, "a good run clears the count");
        assert!(!trial.crashed(&first) && !trial.crashed(&first));
        trial.proved(&first);
        assert_eq!(trial.crashed, None, "a good run of a proven build too");
        assert!(!trial.crashed(&first) && !trial.crashed(&first));
        assert!(!trial.is_bad(&first.digest));
        // #1412: a build that once worked, then crashes at every start.
        assert!(trial.crashed(&first), "the third in a row is a pattern");
        assert!(trial.is_bad(&first.digest));
        assert!(!trial.crashed(&second));
        let mut other = Trial::default();
        assert!(!other.crashed(&first));
        assert!(
            !other.crashed(&second),
            "another build's crash breaks the row"
        );
        assert!(other.crashed(&second));
        assert!(!other.is_bad(&first.digest));
        for index in 0..BAD_LIMIT as u64 + 3 {
            let bad = build(&format!("bad-{index}"), 10 + index);
            other.crashed(&bad);
            assert!(other.crashed(&bad));
        }
        assert_eq!(other.bad.len(), BAD_LIMIT, "only the latest are kept");
        assert!(other.is_bad(&build(&format!("bad-{}", BAD_LIMIT + 2), 0).digest));
    }
    #[tokio::test]
    async fn adopting_keeps_the_replaced_build_to_go_back_to() {
        let root = scratch();
        private_dir(&root).unwrap();
        let (old, new, newer) = (build("old", 1), build("new", 2), build("newer", 3));
        adopt(&root, &old).await.unwrap();
        assert!(pointer(&root, "previous.json").await.is_none());
        remember(&root, "pending.json", &new).await.unwrap();
        adopt(&root, &new).await.unwrap();
        assert_eq!(
            pointer(&root, "current.json").await.unwrap().digest,
            new.digest
        );
        assert_eq!(
            pointer(&root, "previous.json").await.unwrap().digest,
            old.digest
        );
        assert!(pointer(&root, "pending.json").await.is_none());
        adopt(&root, &new).await.unwrap();
        assert_eq!(
            pointer(&root, "previous.json").await.unwrap().digest,
            old.digest
        );
        // A bad build is never one to go back to.
        let mut trial = Trial::default();
        trial.crashed(&new);
        trial.crashed(&new);
        record(&root, &trial).await.unwrap();
        adopt(&root, &newer).await.unwrap();
        assert!(pointer(&root, "previous.json").await.is_none());
        std::fs::remove_dir_all(root).unwrap();
    }
    /// Collecting at start must leave the build a crashing new one replaced.
    #[tokio::test]
    async fn collect_keeps_the_previous_build_and_drops_bad_and_old_ones() {
        let root = scratch();
        private_dir(&root).unwrap();
        let [old, previous, current, pending, bad] =
            ["old", "previous", "current", "pending", "bad"].map(|name| build(name, 1));
        for build in [&old, &previous, &current, &pending, &bad] {
            private_dir(&root.join(&build.digest)).unwrap();
        }
        private_dir(&root.join("staging-0000000000000001")).unwrap();
        remember(&root, "previous.json", &previous).await.unwrap();
        remember(&root, "current.json", &current).await.unwrap();
        remember(&root, "pending.json", &bad).await.unwrap();
        let mut trial = Trial::default();
        trial.crashed(&bad);
        trial.crashed(&bad);
        record(&root, &trial).await.unwrap();
        let keep = kept(&root, &pending).await;
        assert_eq!(
            keep,
            vec![
                pending.digest.clone(),
                current.digest.clone(),
                previous.digest.clone()
            ]
        );
        collect(&root, &keep).await.unwrap();
        for (build, kept) in [
            (&old, false),
            (&previous, true),
            (&current, true),
            (&pending, true),
            (&bad, false),
        ] {
            assert_eq!(root.join(&build.digest).exists(), kept, "{}", build.version);
        }
        assert!(
            root.join("staging-0000000000000001").exists(),
            "a fresh stage may be in use"
        );
        std::fs::remove_dir_all(root).unwrap();
    }
    #[tokio::test]
    async fn corrupted_build_is_never_restored_and_updates_are_due_before_expiry() {
        let root = scratch();
        let bytes = b"executable";
        let build = Build {
            version: "test".into(),
            built: now() - 65 * DAY,
            checked: now() - 2 * DAY,
            digest: format!("{:x}", Sha256::digest(bytes)),
        };
        assert!(build.due(now(), false));
        assert!(build.usable(now()));
        private_dir(build.path(&root).parent().unwrap()).unwrap();
        std::fs::write(build.path(&root), bytes).unwrap();
        remember(&root, "current.json", &build).await.unwrap();
        assert!(saved(&root, "current.json").await.is_some());
        std::fs::write(build.path(&root), b"modified").unwrap();
        assert!(saved(&root, "current.json").await.is_none());
        std::fs::remove_dir_all(root).unwrap();
    }
    /// Antivirus holding the freshly run player for a moment made the install
    /// fail with "Access is denied" and left its staging folder behind.
    #[cfg(windows)]
    #[tokio::test]
    async fn a_briefly_held_player_still_moves_into_place() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = scratch();
        let stage = root.join("staging-held");
        let destination = root.join("build");
        private_dir(&stage).unwrap();
        std::fs::write(stage.join(executable()), b"executable").unwrap();
        // Shares reading only, like a scanner: the folder can be neither
        // renamed nor removed while it is open.
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(stage.join(executable()))
            .unwrap();
        assert_eq!(
            std::fs::rename(&stage, &destination)
                .unwrap_err()
                .raw_os_error(),
            Some(5)
        );
        let release = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            drop(held);
        });
        patiently(|| tokio::fs::rename(&stage, &destination))
            .await
            .unwrap();
        release.join().unwrap();
        assert_eq!(
            std::fs::read(destination.join(executable())).unwrap(),
            b"executable"
        );
        assert!(!stage.exists());
        std::fs::remove_dir_all(root).unwrap();
    }
    #[cfg(windows)]
    #[tokio::test(start_paused = true)]
    async fn a_lasting_refusal_or_another_error_is_reported() {
        let attempts = std::cell::Cell::new(0);
        let error = patiently(|| async {
            attempts.set(attempts.get() + 1);
            Err::<(), _>(std::io::Error::from_raw_os_error(5))
        })
        .await
        .unwrap_err();
        assert_eq!(error.raw_os_error(), Some(5));
        assert_eq!(attempts.get(), BUSY_WAITS.len() + 1);
        attempts.set(0);
        let error = patiently(|| async {
            attempts.set(attempts.get() + 1);
            Err::<(), _>(std::io::Error::from(std::io::ErrorKind::NotFound))
        })
        .await
        .unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
        assert_eq!(attempts.get(), 1, "only a busy file is worth waiting for");
    }
}
