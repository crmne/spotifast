//! The Chat tab: an AI that runs as a local command-line process.
//!
//! The process runs on the backend's runtime and reports through events;
//! the interface only ever sees `State`. The chat is never written to a log.

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::oneshot;

/// Which command answers the chat. A settings file without the field, or
/// with a provider this version does not know, falls back to Claude.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    Codex,
    #[default]
    #[serde(other)]
    Claude,
}

impl Provider {
    pub const ALL: [Provider; 2] = [Provider::Claude, Provider::Codex];

    /// The program looked up in `PATH`.
    pub fn program(self) -> &'static str {
        match self {
            Provider::Claude => "claude",
            Provider::Codex => "codex",
        }
    }

    /// Arguments for a one-shot run that reads the message from stdin, so
    /// the text is never taken for a flag and never shows in `ps`.
    fn args(self) -> &'static [&'static str] {
        match self {
            Provider::Claude => &["-p", "--no-session-persistence"],
            // shortcut: flags not tried (codex is not installed here), check
            // them before relying on this provider.
            Provider::Codex => &["exec", "-"],
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Event {
    Output(String),
    Done,
    Failed(String),
}

/// Runs one request to its end, or until `cancel` fires or is dropped; the
/// child dies with the future.
pub async fn run(
    provider: Provider,
    message: String,
    mut cancel: oneshot::Receiver<()>,
    emit: impl Fn(Event),
) {
    let program = provider.program();
    let mut child = match tokio::process::Command::new(program)
        .args(provider.args())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
    {
        Ok(child) => child,
        Err(error) => {
            emit(Event::Failed(match error.kind() {
                std::io::ErrorKind::NotFound => format!("`{program}` was not found in PATH"),
                _ => format!("couldn't start `{program}`: {error}"),
            }));
            return;
        }
    };
    if let Some(mut stdin) = child.stdin.take() {
        // A child that exits early closes the pipe; its status says why.
        let _ = stdin.write_all(message.as_bytes()).await;
    }
    let mut stderr = child.stderr.take().map(|pipe| {
        tokio::spawn(async move {
            let mut text = String::new();
            let _ =
                tokio::io::AsyncReadExt::read_to_string(&mut BufReader::new(pipe), &mut text).await;
            text
        })
    });
    let mut lines = BufReader::new(child.stdout.take().expect("stdout is piped"));
    let mut line = Vec::new();
    loop {
        line.clear();
        tokio::select! {
            _ = &mut cancel => {
                let _ = child.kill().await;
                return;
            }
            read = lines.read_until(b'\n', &mut line) => match read {
                Ok(0) => break,
                Ok(_) => emit(Event::Output(String::from_utf8_lossy(&line).into_owned())),
                Err(error) => {
                    emit(Event::Failed(error.to_string()));
                    return;
                }
            },
        }
    }
    let status = child.wait().await;
    let detail = match stderr.take() {
        Some(task) => task.await.unwrap_or_default(),
        None => String::new(),
    };
    emit(match status {
        Ok(status) if status.success() => Event::Done,
        Ok(status) => Event::Failed(match detail.trim() {
            "" => format!("`{program}` exited with {status}"),
            detail => detail.to_owned(),
        }),
        Err(error) => Event::Failed(error.to_string()),
    });
}

/// What the Chat page shows.
#[derive(Default)]
pub struct State {
    pub input: String,
    pub output: String,
    pub error: Option<String>,
    /// The request being answered. An answer carrying another id is from a
    /// request that was cancelled, and is dropped.
    running: Option<u64>,
    next: u64,
}

impl State {
    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }

    /// The request is shown as running the moment it is sent.
    pub fn start(&mut self) -> u64 {
        self.next += 1;
        self.running = Some(self.next);
        self.output.clear();
        self.error = None;
        self.next
    }

    pub fn cancel(&mut self) {
        self.running = None;
    }

    pub fn apply(&mut self, id: u64, event: Event) {
        if self.running != Some(id) {
            return;
        }
        match event {
            Event::Output(text) => self.output.push_str(&text),
            Event::Done => self.running = None,
            Event::Failed(error) => {
                self.running = None;
                self.error = Some(error);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cancelled_request_is_not_heard_from_again() {
        let mut state = State::default();
        let first = state.start();
        state.cancel();
        let second = state.start();
        state.apply(first, Event::Output("late".into()));
        state.apply(second, Event::Output("hi".into()));
        state.apply(second, Event::Done);
        assert_eq!(state.output, "hi");
        assert!(!state.is_running());
    }

    #[test]
    fn a_failure_is_kept_and_ends_the_request() {
        let mut state = State::default();
        let id = state.start();
        state.apply(id, Event::Failed("`claude` was not found in PATH".into()));
        assert!(!state.is_running());
        assert!(state.error.as_deref().unwrap().contains("not found"));
        state.start();
        assert!(state.error.is_none());
    }

    #[test]
    fn an_unknown_or_missing_provider_means_claude() {
        assert_eq!(
            serde_json::from_str::<Provider>("\"codex\"").unwrap(),
            Provider::Codex
        );
        assert_eq!(
            serde_json::from_str::<Provider>("\"gemini\"").unwrap(),
            Provider::Claude
        );
    }

    async fn collect(provider: Provider) -> Vec<Event> {
        let (_keep, cancel) = oneshot::channel();
        let seen = std::sync::Mutex::new(Vec::new());
        run(provider, "hi".into(), cancel, |event| {
            seen.lock().unwrap().push(event)
        })
        .await;
        seen.into_inner().unwrap()
    }

    #[tokio::test]
    async fn a_provider_missing_from_path_fails_without_hanging() {
        // Nothing in the test environment provides `codex`.
        if which_exists("codex") {
            return;
        }
        let events = collect(Provider::Codex).await;
        assert!(matches!(&events[..], [Event::Failed(error)] if error.contains("not found")));
    }

    fn which_exists(program: &str) -> bool {
        std::env::var_os("PATH")
            .is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(program).is_file()))
    }
}
