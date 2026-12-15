//! The header's "Update fork" button. The work is `spotifast-update-chat`,
//! a script outside the repository: `--check` says whether upstream has a
//! newer tag, and without it the script rebases, builds, installs and
//! restarts the app.

use std::time::{Duration, Instant};

const SCRIPT: &str = "spotifast-update-chat";
/// The script's exit code for "a newer version exists".
const NEWER: i32 = 10;
pub const CHECK_EVERY: Duration = Duration::from_secs(6 * 60 * 60);

#[derive(Debug, PartialEq, Eq)]
pub enum Event {
    /// The newer upstream version, if any.
    Checked(Option<String>),
    Updated(Result<(), String>),
}

/// What the script printed last: its own message comes after any build log.
fn last_line(text: &[u8]) -> Option<String> {
    String::from_utf8_lossy(text)
        .lines()
        .map(str::trim)
        .rfind(|line| !line.is_empty())
        .map(str::to_owned)
}

/// `nova versão: v0.19.0 (atual v0.18.0)` names the version third.
fn newer_version(stdout: &[u8]) -> Option<String> {
    String::from_utf8_lossy(stdout)
        .split_whitespace()
        .nth(2)
        .map(str::to_owned)
}

pub async fn check() -> Event {
    let newer = match tokio::process::Command::new(SCRIPT)
        .arg("--check")
        .stdin(std::process::Stdio::null())
        .output()
        .await
    {
        Ok(output) if output.status.code() == Some(NEWER) => newer_version(&output.stdout),
        Ok(_) => None,
        Err(error) => {
            log::warn!("fork check: couldn't run `{SCRIPT}`: {error}");
            None
        }
    };
    Event::Checked(newer)
}

/// Runs in its own process group, so the script outlives the app it
/// restarts.
pub async fn update() -> Event {
    let output = tokio::process::Command::new(SCRIPT)
        .process_group(0)
        .stdin(std::process::Stdio::null())
        .output()
        .await;
    Event::Updated(match output {
        Ok(output) if output.status.success() => Ok(()),
        Ok(output) => Err(last_line(&output.stderr)
            .unwrap_or_else(|| format!("`{SCRIPT}` exited with {}", output.status))),
        Err(error) => Err(format!("couldn't run `{SCRIPT}`: {error}")),
    })
}

#[derive(Default)]
pub struct State {
    /// The upstream version waiting to be installed.
    pub newer: Option<String>,
    pub updating: bool,
    checking: bool,
    checked_at: Option<Instant>,
}

impl State {
    pub fn check_due_at(&self) -> Option<Instant> {
        (!self.checking && !self.updating).then(|| {
            self.checked_at
                .map_or_else(Instant::now, |at| at + CHECK_EVERY)
        })
    }

    pub fn check_due(&self) -> bool {
        self.check_due_at().is_some_and(|at| at <= Instant::now())
    }

    pub fn start_check(&mut self) {
        self.checking = true;
        self.checked_at = Some(Instant::now());
    }

    pub fn apply(&mut self, event: Event) -> Option<Result<(), String>> {
        match event {
            Event::Checked(newer) => {
                self.checking = false;
                self.newer = newer;
                None
            }
            Event::Updated(result) => {
                self.updating = false;
                Some(result)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_script_message_is_its_last_line() {
        assert_eq!(
            last_line(b"Compiling x\nerror: boom\nconflito no rebase. Resolva em /repo\n\n"),
            Some("conflito no rebase. Resolva em /repo".into())
        );
        assert_eq!(last_line(b" \n"), None);
    }

    #[test]
    fn the_version_comes_from_the_check_line() {
        assert_eq!(
            newer_version(b"nova vers\xc3\xa3o: v0.19.0 (atual v0.18.0)\n"),
            Some("v0.19.0".into())
        );
    }

    #[test]
    fn a_check_runs_again_only_after_its_interval() {
        let mut state = State::default();
        assert!(state.check_due());
        state.start_check();
        assert!(!state.check_due());
        state.apply(Event::Checked(Some("v9".into())));
        assert!(!state.check_due());
        assert_eq!(state.newer.as_deref(), Some("v9"));
    }
}
