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

    /// The arguments to run: the MCP tools when `SPOTIFAST_CHAT_MCP` is set,
    /// otherwise the restricted shell.
    // shortcut: the env switch stays until the MCP path passes real use.
    fn run_args(self) -> Option<Vec<String>> {
        if std::env::var_os("SPOTIFAST_CHAT_MCP").is_some()
            && let Provider::Claude = self
        {
            return Some(mcp_args());
        }
        Some(self.args()?.into_iter().map(str::to_owned).collect())
    }

    /// Arguments for a one-shot run that reads the message from stdin, so
    /// the text is never taken for a flag and never shows in `ps`. The run
    /// may use the shell only for the four `spotifast` commands, nothing
    /// else on the machine; `dontAsk` denies the rest instead of asking.
    /// `None` when no way of restricting the provider has been verified.
    fn args(self) -> Option<Vec<&'static str>> {
        match self {
            Provider::Claude => Some(vec![
                "-p",
                // The cheapest model: choosing a song needs no more.
                "--model",
                "haiku",
                "--no-session-persistence",
                "--tools",
                "Bash",
                "--allowedTools",
                "Bash(spotifast play-search:*)",
                "Bash(spotifast queue-search:*)",
                "Bash(spotifast play-uri:*)",
                "Bash(spotifast now-playing:*)",
                "Bash(spotifast devices:*)",
                "--permission-mode",
                "dontAsk",
                "--strict-mcp-config",
                "--setting-sources",
                "",
                "--disable-slash-commands",
                "--system-prompt",
                SYSTEM_PROMPT,
            ]),
            // shortcut: codex is not installed here, so its flags and its
            // sandbox are unverified; it stays off until they are.
            Provider::Codex => None,
        }
    }
}

const SYSTEM_PROMPT: &str = "You control Spotifast, a Spotify player, for the user. \
You may run only these commands: `spotifast play-search <words>` (add \
`--kind artist|album|playlist|show` for anything but a song), \
`spotifast queue-search <words>` (adds one song to the queue), \
`spotifast play-uri <uri>`, `spotifast now-playing` and `spotifast devices`. \
Run nothing else, ever. To play music, run play-search. It waits until the \
music starts, then prints what plays, or an error. \
queue-search prints nothing when it works. \
For \"similar to X\" or \"in the style of X\", never use X itself: pick \
five songs by different artists similar to X from your own knowledge, play-search \
the first, and queue-search each of the others (artist and title in the words). \
To only add songs to the queue, use queue-search alone. \
Then tell the user in one short sentence what is playing, in their language. \
If a command prints an error, report that message and play nothing else. \
If the request is not about playing music, say you can only \
play music and run no command. Write every reply terse, like a smart caveman: \
answer first, drop articles, filler and pleasantries, use short fragments, \
and keep names, titles and errors exact.";

const MCP_PROMPT: &str = "You control Spotifast, a Spotify player, for the user, \
with the spotifast tools only. `play` waits until the music starts and returns \
what plays, or an error. For \"similar to X\" or \"in the style of X\", never use X \
itself: pick five songs by different artists similar to X from your own \
knowledge, `play` the first and `queue` each of the others (artist and title). \
To only add songs, use `queue`. Then tell the user in one short sentence what \
plays, in their language. If a tool returns an error, report it and play nothing \
else. If the request is not about playing music, say you can only play music and \
use no tool. Write every reply terse, like a smart caveman: answer first, drop \
articles, filler and pleasantries, use short fragments, and keep names, titles \
and errors exact.";

/// Claude with no shell at all: only the tools of `spotifast mcp`.
fn mcp_args() -> Vec<String> {
    let exe = std::env::current_exe()
        .map_or_else(|_| "spotifast".into(), |p| p.to_string_lossy().into_owned());
    let config =
        serde_json::json!({"mcpServers": {"spotifast": {"command": exe, "args": ["mcp"]}}});
    [
        "-p",
        "--model",
        "haiku",
        "--no-session-persistence",
        "--tools",
        "",
        "--mcp-config",
        &config.to_string(),
        "--strict-mcp-config",
        "--allowedTools",
        "mcp__spotifast",
        "--permission-mode",
        "dontAsk",
        "--setting-sources",
        "",
        "--disable-slash-commands",
        "--system-prompt",
        MCP_PROMPT,
    ]
    .map(str::to_owned)
    .to_vec()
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
    let Some(args) = provider.run_args() else {
        emit(Event::Failed(format!(
            "`{program}` is not supported yet: its permissions cannot be limited to music commands"
        )));
        return;
    };
    let mut child = match tokio::process::Command::new(program)
        .args(args)
        // Away from any project, so no project file reaches the AI.
        .current_dir(std::env::temp_dir())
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
    /// The conversation on screen; never written anywhere. Each message is
    /// answered on its own: the AI is not given the earlier ones.
    pub messages: Vec<Message>,
    pub error: Option<String>,
    /// The request being answered. An answer carrying another id is from a
    /// request that was cancelled, and is dropped.
    running: Option<u64>,
    next: u64,
}

pub struct Message {
    pub from_user: bool,
    pub text: String,
}

impl State {
    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }

    /// The request is shown as running the moment it is sent.
    pub fn start(&mut self, message: &str) -> u64 {
        self.next += 1;
        self.running = Some(self.next);
        self.messages.push(Message {
            from_user: true,
            text: message.to_owned(),
        });
        self.messages.push(Message {
            from_user: false,
            text: String::new(),
        });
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
            Event::Output(text) => {
                if let Some(answer) = self.messages.last_mut() {
                    answer.text.push_str(&text);
                }
            }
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
        let first = state.start("one");
        state.cancel();
        let second = state.start("two");
        state.apply(first, Event::Output("late".into()));
        state.apply(second, Event::Output("hi".into()));
        state.apply(second, Event::Done);
        let texts: Vec<_> = state.messages.iter().map(|m| m.text.as_str()).collect();
        assert_eq!(texts, ["one", "", "two", "hi"]);
        assert!(!state.is_running());
    }

    #[test]
    fn a_failure_is_kept_and_ends_the_request() {
        let mut state = State::default();
        let id = state.start("hi");
        state.apply(id, Event::Failed("`claude` was not found in PATH".into()));
        assert!(!state.is_running());
        assert!(state.error.as_deref().unwrap().contains("not found"));
        state.start("again");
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
    async fn a_provider_that_cannot_be_limited_does_not_run() {
        let events = collect(Provider::Codex).await;
        assert!(matches!(&events[..], [Event::Failed(error)] if error.contains("not supported")));
    }

    #[test]
    fn the_mcp_run_has_no_shell_and_only_the_spotifast_tools() {
        let args = mcp_args();
        assert!(args.windows(2).any(|pair| pair == ["--tools", ""]));
        assert!(
            args.windows(2)
                .any(|pair| pair == ["--allowedTools", "mcp__spotifast"])
        );
        assert!(args.iter().any(|a| a == "--strict-mcp-config"));
        assert!(!args.iter().any(|a| a.starts_with("Bash")));
    }

    #[test]
    fn claude_may_run_only_the_music_commands() {
        let args = Provider::Claude.args().unwrap();
        let allowed: Vec<_> = args.iter().filter(|a| a.starts_with("Bash(")).collect();
        assert_eq!(allowed.len(), 5);
        assert!(allowed.iter().all(|a| a.starts_with("Bash(spotifast ")));
        assert!(args.contains(&"dontAsk"));
        assert!(args.windows(2).any(|pair| pair == ["--model", "haiku"]));
    }
}
