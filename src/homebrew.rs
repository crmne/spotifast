//! Updates a copy Homebrew installed, when the person asks in the update
//! window: it runs the command the window shows, then opens the new version.
//!
//! Homebrew stays in charge of the installation. Spotifast only starts
//! `brew`, reads which version is in place afterwards, and restarts.

use std::path::Path;

use crate::updates::CONFIG;

#[cfg(target_os = "macos")]
mod mac;

/// How the update window's Homebrew update is going.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Progress {
    #[default]
    Idle,
    /// `brew` is running, or the app is about to restart.
    Running,
    Failed(Failure),
}

/// Why the installed version is still the running one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// Homebrew doesn't have the release yet: the cask follows it by a while.
    NotYet,
    /// What Homebrew, or the system, said.
    Error(String),
}

/// The command that updates the cask, as the update window shows it.
pub fn command() -> String {
    format!("brew upgrade --cask {}", CONFIG.slug)
}

/// Updates the cask this copy came from to `release`, or to what is newer by
/// then, and opens it once this process has quit, which must follow. Blocks
/// until Homebrew is done, and writes what it says to `log`.
#[cfg(target_os = "macos")]
pub fn update(release: &str, log: &Path) -> Result<(), Failure> {
    let cask =
        mac::Cask::running().ok_or_else(|| Failure::Error("brew: command not found".into()))?;
    cask.upgrade(release, log)?;
    cask.reopen_after_quit()
        .map_err(|error| Failure::Error(error.to_string()))
}

/// Spotifast's cask is a Mac app, so no other copy comes from it.
#[cfg(not(target_os = "macos"))]
pub fn update(_release: &str, _log: &Path) -> Result<(), Failure> {
    Err(Failure::Error("Homebrew casks are Mac apps".into()))
}
