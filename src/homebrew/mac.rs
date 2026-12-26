//! Running `brew` for the cask, and opening the app again after it.

use std::ffi::OsString;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::Failure;
use crate::updates::{CONFIG, policy};

/// The installed cask this process runs from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cask {
    brew: PathBuf,
    bundle: PathBuf,
}

impl Cask {
    /// The cask that owns the running app, looked for in the same prefixes
    /// as fastframe-update does. An app opened from Finder has no Homebrew
    /// in its `PATH`, so `brew` is named by its full path.
    pub fn running() -> Option<Self> {
        let executable = std::env::current_exe().ok()?;
        let prefixes = ["/opt/homebrew", "/usr/local"]
            .into_iter()
            .map(PathBuf::from)
            .chain(std::env::var_os("HOMEBREW_PREFIX").map(PathBuf::from));
        Self::owning(&executable, prefixes)
    }

    fn owning(executable: &Path, prefixes: impl IntoIterator<Item = PathBuf>) -> Option<Self> {
        // Spotifast.app/Contents/MacOS/Spotifast
        let bundle = executable.ancestors().nth(3)?;
        let name = bundle.file_name()?;
        let installed = bundle.canonicalize().ok()?;
        prefixes.into_iter().find_map(|prefix| {
            // Each version folder links to the app Homebrew moved out of it.
            let versions = std::fs::read_dir(prefix.join("Caskroom").join(CONFIG.slug)).ok()?;
            let owns = versions.flatten().any(|version| {
                version
                    .path()
                    .join(name)
                    .canonicalize()
                    .is_ok_and(|app| app == installed)
            });
            let brew = prefix.join("bin/brew");
            (owns && brew.is_file()).then(|| Self {
                brew,
                bundle: bundle.to_owned(),
            })
        })
    }

    /// Updates the cask, and only it. What Homebrew says goes to `log`: a
    /// file, unlike a pipe, lets it finish when Spotifast quits meanwhile.
    pub fn upgrade(&self, release: &str, log: &Path) -> Result<(), Failure> {
        File::create(log).map_err(|error| Failure::Error(error.to_string()))?;
        // Homebrew refreshes its casks once a day on its own, too seldom to
        // know a new release. One tap out of reach fails this command after
        // the others are refreshed, so the upgrade goes ahead either way.
        if let Err(error) = self.brew(&["update"], log) {
            log::warn!("brew update: {error}");
        }
        let upgraded = self.brew(&["upgrade", "--cask", CONFIG.slug], log);
        // The version in place decides, not the exit code: someone may have
        // updated in a terminal since this process started, and Homebrew can
        // fail at tidying up after the new version is in.
        match (self.installed_version(), upgraded) {
            (Ok(installed), _) if reaches(&installed, release) => {
                log::info!("Homebrew has version {installed} in place");
                Ok(())
            }
            (_, Err(error)) | (Err(error), Ok(())) => Err(Failure::Error(error)),
            (Ok(_), Ok(())) => Err(Failure::NotYet),
        }
    }

    fn brew(&self, arguments: &[&str], log: &Path) -> Result<(), String> {
        let before = std::fs::metadata(log).map_or(0, |log| log.len() as usize);
        let output = File::options()
            .append(true)
            .open(log)
            .map_err(|error| error.to_string())?;
        let errors = output.try_clone().map_err(|error| error.to_string())?;
        let mut command = Command::new(&self.brew);
        command
            .args(arguments)
            // Nobody is there to answer, and Homebrew must leave the running
            // app open: Spotifast restarts itself once the update is in.
            .env("HOMEBREW_NO_ASK", "1")
            .env("HOMEBREW_NO_UPGRADE_QUIT_CASKS", "1")
            .env("HOMEBREW_NO_AUTO_UPDATE", "1")
            .env("HOMEBREW_NO_ENV_HINTS", "1")
            .env("HOMEBREW_NO_COLOR", "1")
            .stdin(Stdio::null())
            .stdout(output)
            .stderr(errors);
        own_group(&mut command);
        log::info!("running brew {}", arguments.join(" "));
        let status = command
            .status()
            .map_err(|error| format!("{}: {error}", self.brew.display()))?;
        if status.success() {
            return Ok(());
        }
        let said = std::fs::read(log).unwrap_or_default();
        let said = String::from_utf8_lossy(said.get(before..).unwrap_or_default());
        Err(complaint(&said).unwrap_or_else(|| status.to_string()))
    }

    fn installed_version(&self) -> Result<String, String> {
        let output = Command::new("/usr/libexec/PlistBuddy")
            .args(["-c", "Print :CFBundleShortVersionString"])
            .arg(self.bundle.join("Contents/Info.plist"))
            .stdin(Stdio::null())
            .output()
            .map_err(|error| error.to_string())?;
        if !output.status.success() {
            return Err(format!("{} has no version", self.bundle.display()));
        }
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    }

    /// Opens the app again once this process has quit, which must follow:
    /// a second copy would only bring the first one forward.
    pub fn reopen_after_quit(&self) -> std::io::Result<()> {
        reopen_after(std::process::id(), &["/usr/bin/open".into()], &self.bundle)
    }
}

/// Whether `installed` is `release` or newer. Not merely another version than
/// the running one: Homebrew can still be on a release in between, or someone
/// can have gone back to an older one.
fn reaches(installed: &str, release: &str) -> bool {
    policy::newest_run(installed, Some(release)) == installed
}

/// Runs `open` on `bundle` once `process` is gone. Gives up after a minute,
/// as fastframe-update's helper does, rather than open it much later.
fn reopen_after(process: u32, open: &[OsString], bundle: &Path) -> std::io::Result<()> {
    const WAIT: &str = r#"
process=$1
shift
tries=0
while kill -0 "$process" 2>/dev/null; do
    tries=$((tries + 1))
    [ "$tries" -gt 300 ] && exit 1
    sleep 0.2
done
exec "$@"
"#;
    let mut command = Command::new("/bin/sh");
    command
        .args(["-c", WAIT, "sh", &process.to_string()])
        .args(open)
        .arg(bundle)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    own_group(&mut command);
    command.spawn().map(drop)
}

/// Keeps a signal meant for Spotifast from stopping `command` with it.
fn own_group(command: &mut Command) {
    std::os::unix::process::CommandExt::process_group(command, 0);
}

/// The line that says what went wrong: Homebrew's first `Error:`, or
/// whatever it said last.
fn complaint(output: &str) -> Option<String> {
    let mut lines = output
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty());
    lines
        .clone()
        .find_map(|line| line.strip_prefix("Error: "))
        .or_else(|| lines.next_back())
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::updates::VERSION;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::time::{Duration, Instant};

    /// A Homebrew prefix whose `brew` is `script`, and the app it installed.
    struct Prefix(PathBuf);

    impl Prefix {
        fn new(name: &str, script: &str) -> Self {
            let root = std::env::temp_dir()
                .join(format!("spotifast-homebrew-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            let version = root.join("Caskroom/spotifast").join(VERSION);
            std::fs::create_dir_all(&version).unwrap();
            std::fs::create_dir_all(root.join("bin")).unwrap();
            let prefix = Self(root);
            std::fs::create_dir_all(prefix.bundle().join("Contents/MacOS")).unwrap();
            symlink(prefix.bundle(), version.join("Spotifast.app")).unwrap();
            prefix.installs(VERSION);
            let brew = prefix.0.join("bin/brew");
            std::fs::write(&brew, format!("#!/bin/sh\n{script}\n")).unwrap();
            std::fs::set_permissions(&brew, std::fs::Permissions::from_mode(0o755)).unwrap();
            prefix
        }

        fn bundle(&self) -> PathBuf {
            self.0.join("Applications/Spotifast.app")
        }

        fn installs(&self, version: &str) {
            std::fs::write(
                self.bundle().join("Contents/Info.plist"),
                format!(
                    "<?xml version=\"1.0\"?><plist version=\"1.0\"><dict>\
                     <key>CFBundleShortVersionString</key><string>{version}</string>\
                     </dict></plist>"
                ),
            )
            .unwrap();
        }

        fn cask(&self) -> Option<Cask> {
            Cask::owning(
                &self.bundle().join("Contents/MacOS/Spotifast"),
                [self.0.join("elsewhere"), self.0.clone()],
            )
        }

        fn upgrade(&self) -> Result<(), Failure> {
            self.cask()
                .unwrap()
                .upgrade("999.0.0", &self.0.join("homebrew.log"))
        }
    }

    impl Drop for Prefix {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn only_the_app_the_cask_links_to_is_updated() {
        let prefix = Prefix::new("owner", "exit 0");
        assert_eq!(
            prefix.cask(),
            Some(Cask {
                brew: prefix.0.join("bin/brew"),
                bundle: prefix.bundle(),
            })
        );
        let copy = prefix.0.join("Desktop/Spotifast.app/Contents/MacOS");
        std::fs::create_dir_all(&copy).unwrap();
        assert_eq!(
            Cask::owning(&copy.join("Spotifast"), [prefix.0.clone()]),
            None,
            "another copy of the app"
        );
        std::fs::remove_file(prefix.0.join("bin/brew")).unwrap();
        assert_eq!(prefix.cask(), None, "no Homebrew left to run");
    }

    /// Homebrew refreshes its casks first, then upgrades this one alone,
    /// without questions and without closing the app.
    #[test]
    fn the_update_runs_homebrew_for_this_cask_alone() {
        let prefix = Prefix::new(
            "upgrade",
            r#"here=$(dirname "$0")/..
echo "$* ask=$HOMEBREW_NO_ASK quit=$HOMEBREW_NO_UPGRADE_QUIT_CASKS" >> "$here/calls"
[ "$1" = update ] && { echo "Error: one tap is out of reach"; exit 1; }
echo Upgraded
/usr/libexec/PlistBuddy -c "Set :CFBundleShortVersionString 999.0.0" "$here/Applications/Spotifast.app/Contents/Info.plist""#,
        );
        assert_eq!(prefix.upgrade(), Ok(()), "a tap out of reach stops nothing");
        assert_eq!(
            std::fs::read_to_string(prefix.0.join("calls")).unwrap(),
            "update ask=1 quit=1\nupgrade --cask spotifast ask=1 quit=1\n"
        );
        assert_eq!(
            std::fs::read_to_string(prefix.0.join("homebrew.log")).unwrap(),
            "Error: one tap is out of reach\nUpgraded\n",
            "the log keeps both commands"
        );
    }

    #[test]
    fn a_cask_that_is_not_out_yet_is_no_update() {
        let prefix = Prefix::new("not-yet", "echo 'Warning: already installed'");
        assert_eq!(prefix.upgrade(), Err(Failure::NotYet));
        // Homebrew is still on a release in between, or on an older one.
        for behind in ["998.0.0", "0.0.1"] {
            prefix.installs(behind);
            assert_eq!(prefix.upgrade(), Err(Failure::NotYet), "{behind}");
        }
        // Updated in a terminal while this version kept running.
        prefix.installs("999.0.0");
        assert_eq!(prefix.upgrade(), Ok(()));
    }

    #[test]
    fn a_failure_says_what_homebrew_said() {
        let prefix = Prefix::new(
            "failure",
            "[ $1 = update ] && echo 'Error: offline' && exit 1
             echo '==> Upgrading'; echo 'Error: No space left' >&2; echo 'See the log'; exit 1",
        );
        assert_eq!(
            prefix.upgrade(),
            Err(Failure::Error("No space left".into()))
        );
    }

    #[test]
    fn the_complaint_is_the_error_or_the_last_line() {
        assert_eq!(
            complaint("==> Fetching\nError: one\nError: two\n").as_deref(),
            Some("one")
        );
        assert_eq!(
            complaint("==> Fetching\ncurl failed\n\n").as_deref(),
            Some("curl failed")
        );
        assert_eq!(complaint("\n"), None);
    }

    /// The app opens after the old process is gone, never beside it, from a
    /// path with a space in it.
    #[test]
    fn the_app_opens_only_after_this_one_quits() {
        let prefix = Prefix::new("reopen", "exit 0");
        let bundle = prefix.0.join("My Apps");
        let mut running = Command::new("sleep").arg("60").spawn().unwrap();
        reopen_after(running.id(), &["mkdir".into()], &bundle).unwrap();
        std::thread::sleep(Duration::from_millis(600));
        assert!(!bundle.exists(), "opened beside the running app");
        running.kill().unwrap();
        running.wait().unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !bundle.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(bundle.exists(), "never opened");
    }
}
