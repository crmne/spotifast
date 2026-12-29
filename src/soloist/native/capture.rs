//! The process that captures Soloist's sound on macOS: this program again,
//! started with [`ARGUMENT`]. `macos.mm` says why it is a process of its own.
use std::{
    io,
    os::fd::AsRawFd,
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    time::{Duration, Instant},
};

const ARGUMENT: &str = "--capture-soloist";
/// How long the helper has to leave once its pipe closes.
const LEAVE_LIMIT: Duration = Duration::from_secs(1);

unsafe extern "C" {
    fn spotifast_soloist_capture(pid: u32, commands: i32, frames: i32);
}

/// Captures, when this process was started to, and returns whether it was.
pub fn run_if_asked() -> bool {
    let mut arguments = std::env::args().skip(1);
    if arguments.next().as_deref() != Some(ARGUMENT) {
        return false;
    }
    if let Some(pid) = arguments.next().and_then(|pid| pid.parse().ok()) {
        // SAFETY: standard input and output stay open for the whole call.
        unsafe { spotifast_soloist_capture(pid, 0, 1) };
    }
    true
}

/// The program to start. The bundle links to its executable from a folder
/// where macOS does not count the helper as the app itself.
pub fn program() -> PathBuf {
    let executable = std::env::current_exe().unwrap_or_default();
    bundled(&executable)
        .filter(|helper| helper.exists())
        .unwrap_or(executable)
}

fn bundled(executable: &Path) -> Option<PathBuf> {
    let contents = executable.parent()?.parent()?;
    Some(contents.join("Helpers/spotifast-capture"))
}

pub struct Helper {
    child: Child,
    commands: Option<ChildStdin>,
    frames: ChildStdout,
}

impl Helper {
    pub fn start(program: &Path, soloist: u32) -> io::Result<Self> {
        let mut child = Command::new(program)
            .arg(ARGUMENT)
            .arg(soloist.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let commands = child.stdin.take();
        let frames = child.stdout.take().ok_or(io::ErrorKind::BrokenPipe)?;
        Ok(Self {
            child,
            commands,
            frames,
        })
    }
    pub fn commands(&self) -> i32 {
        self.commands.as_ref().map_or(-1, AsRawFd::as_raw_fd)
    }
    pub fn frames(&self) -> i32 {
        self.frames.as_raw_fd()
    }
    #[cfg(test)]
    pub fn id(&self) -> u32 {
        self.child.id()
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        // The closed pipe asks it to leave, taking its tap with it.
        self.commands = None;
        let deadline = Instant::now() + LEAVE_LIMIT;
        while Instant::now() < deadline {
            if !matches!(self.child.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_helper_is_linked_from_the_bundle() {
        assert_eq!(
            bundled(Path::new("/A/Spotifast.app/Contents/MacOS/Spotifast")),
            Some("/A/Spotifast.app/Contents/Helpers/spotifast-capture".into())
        );
    }
}
