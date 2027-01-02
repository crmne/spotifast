//! Raises the threads that carry Soloist's audio. Its stream is async, so on
//! a busy machine a thread that wakes late leaves a hole in the music, or
//! hands PipeWire half a cycle, and neither counts as an xrun.
//!
//! The threads are made realtime, SCHED_RR 15. That sits between the two
//! kinds of realtime thread a desktop's audio has. PipeWire's data loops, the
//! daemon's and those of every client, Spotifast's own bridge among them,
//! ask for more than rtkit allows and get its maximum, `MaxRealtimePriority`,
//! which is 20 by default: Soloist must stay below them, since it feeds them.
//! Browsers, through cubeb, and other audio libraries ask rtkit for 10, and a
//! page that plays sound can hold dozens of such threads: Soloist must not
//! wait behind them. 15 is in the middle. On a system whose rtkit allows
//! less than 15, rtkit refuses it and the threads take the fallback below.
//!
//! Soloist is closed source, so realtime is safe only because it runs under
//! `RLIMIT_RTTIME` (`bound_realtime`): a realtime thread that runs that long
//! without sleeping is killed by the kernel instead of stalling the desktop,
//! and Spotifast starts Soloist again. rtkit grants nothing to a process
//! without that limit.
//!
//! rtkit can say no for a while: it allows each user a burst of requests, and
//! a browser starting up can spend it. So nothing is taken from its answer
//! alone: what a thread runs at is read back from `/proc`, a thread that is
//! not realtime is asked again, every 2 seconds at first and at most every 30,
//! and a thread demoted later, as rtkit does to everything it raised when it
//! thinks the machine is starving, is asked again at once. Until realtime is
//! granted a thread gets nice -11 where that is allowed, through rtkit or
//! `RLIMIT_NICE`.
//!
//! Inside Flatpak the app lives in its own PID namespace and has no access to
//! the system bus, so those calls go through the session bus's Realtime portal
//! (`org.freedesktop.portal.Realtime`), which maps the sandbox's process and
//! thread ids before forwarding them to rtkit.
use std::{
    collections::HashMap,
    fmt,
    time::{Duration, Instant},
};

/// Their names in `/proc`, cut to the kernel's 15 bytes.
const AUDIO_THREADS: [&str; 3] = ["pipewire-loop", "Audio Driver Th", "Media Mixer Ren"];
/// SCHED_RR priority: above the 10 browsers ask for, below the 20 PipeWire's
/// data loops get. See the module's notes.
const RT_PRIORITY: u32 = 15;
/// What PipeWire's own module-rt asks for a client that can't have realtime.
const NICE: i32 = -11;
/// The CPU time in microseconds a realtime thread of Soloist may take without
/// sleeping: rtkit's own default ceiling, `RTTimeUSecMax`, and 10 graph
/// cycles at the usual quantum, which no audio thread should come near.
pub const RT_TIME_LIMIT_US: u64 = 200_000;
/// Threads appear with the first playback, and may come and go with it: the
/// mixer's is made anew at each track.
const LOOK_EVERY: Duration = Duration::from_secs(2);
const STOP_CHECK: Duration = Duration::from_millis(250);
/// How long a thread that is not realtime waits before it is asked again:
/// doubled at each refusal, up to the most.
const FIRST_RETRY: Duration = Duration::from_secs(2);
const LAST_RETRY: Duration = Duration::from_secs(30);

const RTKIT: &str = "org.freedesktop.RealtimeKit1";
const RTKIT_PATH: &str = "/org/freedesktop/RealtimeKit1";
const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const PORTAL_REALTIME: &str = "org.freedesktop.portal.Realtime";

/// Where priority requests go: direct to rtkit on the system bus natively, or
/// through the session bus's Realtime portal inside Flatpak so sandbox PIDs
/// and TIDs are mapped into the host namespace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Service {
    Rtkit,
    Portal,
}
impl Service {
    fn current() -> Self {
        Self::for_sandbox(std::path::Path::new("/.flatpak-info").exists())
    }

    fn for_sandbox(sandboxed: bool) -> Self {
        if sandboxed { Self::Portal } else { Self::Rtkit }
    }

    fn connect(self) -> zbus::Result<zbus::blocking::Connection> {
        match self {
            Self::Rtkit => zbus::blocking::Connection::system(),
            Self::Portal => zbus::blocking::Connection::session(),
        }
    }

    fn target(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Rtkit => (RTKIT, RTKIT_PATH, RTKIT),
            Self::Portal => (PORTAL, PORTAL_PATH, PORTAL_REALTIME),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Rtkit => "rtkit",
            Self::Portal => "the Realtime portal",
        }
    }
}

/// Makes `command`'s process start under `RLIMIT_RTTIME`, soft and hard
/// alike: without it rtkit refuses realtime, and with it a runaway realtime
/// thread is killed rather than left to hold a CPU.
///
/// Only privilege can raise a hard limit, so a computer that already allows
/// realtime threads less than the ceiling keeps its own, even none. Soloist
/// still starts there; `raise` then leaves its threads out of realtime,
/// because the kernel would end one at its first cycle.
pub fn bound_realtime(command: &mut tokio::process::Command) {
    // SAFETY: the closure runs in the child between fork and exec, and calls
    // getrlimit and setrlimit alone, which are async-signal-safe. It allocates
    // nothing.
    unsafe { command.pre_exec(limit_child) };
}

/// Takes the child from fork to exec under the limit `bound` allows.
fn limit_child() -> std::io::Result<()> {
    let mut current = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: getrlimit and setrlimit read and write only the struct here.
    unsafe {
        if libc::getrlimit(libc::RLIMIT_RTTIME, &mut current) != 0 {
            return Err(std::io::Error::last_os_error());
        }
        let limit = bound(current.rlim_max);
        if libc::setrlimit(libc::RLIMIT_RTTIME, &limit) != 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    Ok(())
}

/// The soft and hard limit a child whose hard limit is `hard` may take: the
/// ceiling, or `hard` where that is lower. Never above `hard`, which the
/// child could only have raised with privilege.
fn bound(hard: libc::rlim_t) -> libc::rlimit {
    let ceiling = RT_TIME_LIMIT_US as libc::rlim_t;
    let hard = if hard == libc::RLIM_INFINITY {
        ceiling
    } else {
        hard.min(ceiling)
    };
    libc::rlimit {
        rlim_cur: hard,
        rlim_max: hard,
    }
}

/// How Soloist ended, if it may have been the limit that ended it. The
/// kernel sends SIGKILL at the hard limit, and SIGXCPU at a soft one below it.
pub fn killed_by_limit(exit: &std::process::ExitStatus) -> Option<String> {
    use std::os::unix::process::ExitStatusExt;
    match exit.signal()? {
        libc::SIGXCPU => Some("SIGXCPU".into()),
        libc::SIGKILL => Some("SIGKILL".into()),
        _ => None,
    }
}

/// The audio threads `pid` has right now.
fn audio_threads(pid: u32) -> Vec<u32> {
    let Ok(tasks) = std::fs::read_dir(format!("/proc/{pid}/task")) else {
        return Vec::new();
    };
    tasks
        .flatten()
        .filter_map(|task| {
            let tid = task.file_name().to_str()?.parse().ok()?;
            let name = std::fs::read_to_string(task.path().join("comm")).ok()?;
            AUDIO_THREADS.contains(&name.trim_end()).then_some(tid)
        })
        .collect()
}

/// What a thread runs at, as `/proc` has it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Level {
    Realtime(u32),
    Normal(i32),
}
impl Level {
    /// The fields of a thread's `stat` after its name, which may hold spaces.
    fn parse(stat: &str) -> Option<Self> {
        let fields: Vec<&str> = stat.rsplit_once(')')?.1.split_whitespace().collect();
        let nice = fields.get(16)?.parse().ok()?;
        let rt_priority = fields.get(37)?.parse().ok()?;
        let policy: i32 = fields.get(38)?.parse().ok()?;
        Some(match policy {
            libc::SCHED_FIFO | libc::SCHED_RR => Self::Realtime(rt_priority),
            _ => Self::Normal(nice),
        })
    }

    /// `None` once the thread has gone.
    fn of(pid: u32, tid: u32) -> Option<Self> {
        Self::parse(&std::fs::read_to_string(format!("/proc/{pid}/task/{tid}/stat")).ok()?)
    }

    fn realtime(self) -> bool {
        matches!(self, Self::Realtime(_))
    }

    /// Realtime, or at least the fallback's nice.
    fn raised(self) -> bool {
        match self {
            Self::Realtime(_) => true,
            Self::Normal(nice) => nice <= NICE,
        }
    }
}
impl fmt::Display for Level {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Realtime(priority) => write!(f, "SCHED_RR {priority}"),
            Self::Normal(nice) => write!(f, "nice {nice}"),
        }
    }
}

/// One audio thread, until it goes.
struct Thread {
    /// Seen realtime when last looked at.
    realtime: bool,
    /// When it may be asked again, and the wait after that.
    next: Instant,
    wait: Duration,
    /// A refusal has been logged for it.
    warned: bool,
}

/// How the child's audio threads all stand, once none is left at normal
/// priority. Logged when it changes, so retries and new threads say nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Summary {
    Realtime(usize),
    Raised { realtime: usize, nice: usize },
}

/// Which of a child's threads run realtime, and when the others are asked
/// again. A thread found realtime is not asked again until it is demoted.
#[derive(Default)]
struct Raised {
    pid: u32,
    threads: HashMap<u32, Thread>,
    summary: Option<Summary>,
    /// Refusals already logged for this child: a new mixer thread at each
    /// track would repeat them.
    reasons: Vec<String>,
}
impl Raised {
    /// Asks `raise` for whatever among `threads` is due and not realtime, and
    /// believes only what `level` reads afterwards. `level` is `None` for a
    /// thread that has gone, and `raise` gives the refusal's reason.
    fn pass(
        &mut self,
        now: Instant,
        pid: u32,
        threads: &[u32],
        level: impl Fn(u32) -> Option<Level>,
        mut raise: impl FnMut(u32) -> Result<(), String>,
    ) {
        if self.pid != pid {
            *self = Self {
                pid,
                ..Self::default()
            };
        }
        self.threads.retain(|tid, _| threads.contains(tid));
        let mut levels = Vec::with_capacity(threads.len());
        for &tid in threads {
            let Some(mut at) = level(tid) else {
                self.threads.remove(&tid);
                continue;
            };
            let thread = self.threads.entry(tid).or_insert(Thread {
                realtime: false,
                next: now,
                wait: FIRST_RETRY,
                warned: false,
            });
            if !at.realtime() && thread.realtime {
                log::warn!(
                    "Soloist's audio thread {tid} was demoted to {at}; asking for realtime again"
                );
                thread.next = now;
                thread.wait = FIRST_RETRY;
            }
            if !at.realtime() && now >= thread.next {
                let refused = raise(tid).err();
                at = level(tid).unwrap_or(at);
                if !at.realtime() {
                    thread.next = now + thread.wait;
                    thread.wait = (thread.wait * 2).min(LAST_RETRY);
                    let why =
                        refused.unwrap_or_else(|| format!("rtkit agreed, but it runs at {at}"));
                    if !thread.warned {
                        thread.warned = true;
                        if self.reasons.contains(&why) {
                            log::debug!("Soloist's audio thread {tid} runs at {at}: {why}");
                        } else {
                            log::warn!(
                                "Soloist's audio thread {tid} runs at {at}, not realtime, and is asked again from time to time: {why}"
                            );
                            self.reasons.push(why);
                        }
                    }
                }
            }
            if at.realtime() && !thread.realtime {
                thread.wait = FIRST_RETRY;
                if thread.warned {
                    log::info!("Soloist's audio thread {tid} runs realtime at last, {at}");
                }
            }
            thread.realtime = at.realtime();
            levels.push(at);
        }
        self.summarize(&levels);
    }

    fn summarize(&mut self, levels: &[Level]) {
        if levels.is_empty() {
            return;
        }
        let realtime = levels.iter().filter(|at| at.realtime()).count();
        let summary = if realtime == levels.len() {
            Some(Summary::Realtime(realtime))
        } else if levels.iter().all(|at| at.raised()) {
            Some(Summary::Raised {
                realtime,
                nice: levels.len() - realtime,
            })
        } else {
            None
        };
        if summary == self.summary {
            return;
        }
        // Logged when the kind changes, not when a count does: the mixer's
        // thread is replaced at each track.
        let changed = summary.as_ref().map(std::mem::discriminant)
            != self.summary.as_ref().map(std::mem::discriminant);
        self.summary = summary;
        if !changed {
            return;
        }
        match summary {
            Some(Summary::Realtime(count)) => log::info!(
                "Soloist's audio threads all run realtime, SCHED_RR {RT_PRIORITY} ({count} so far)"
            ),
            Some(Summary::Raised { realtime, nice }) => log::info!(
                "Soloist's audio threads are all raised: {realtime} realtime, {nice} at nice {NICE} until rtkit allows realtime"
            ),
            None => {}
        }
    }
}

fn call(
    service: Service,
    bus: &mut Option<zbus::blocking::Connection>,
    method: &str,
    body: &(impl serde::Serialize + zbus::zvariant::DynamicType),
) -> zbus::Result<()> {
    let connection = match bus {
        Some(connection) => connection,
        None => bus.insert(service.connect()?),
    };
    let (destination, path, interface) = service.target();
    let called = connection.call_method(Some(destination), path, Some(interface), method, body);
    // A refusal is the service's answer. Anything else may be a connection
    // that broke, which would refuse every retry after it, so the next call
    // makes a new one.
    if called
        .as_ref()
        .is_err_and(|error| !matches!(error, zbus::Error::MethodError(..)))
    {
        *bus = None;
    }
    called?;
    Ok(())
}

fn realtime(
    service: Service,
    bus: &mut Option<zbus::blocking::Connection>,
    pid: u32,
    tid: u32,
) -> zbus::Result<()> {
    call(
        service,
        bus,
        "MakeThreadRealtimeWithPID",
        &(u64::from(pid), u64::from(tid), RT_PRIORITY),
    )
}

fn high_priority_on(
    service: Service,
    bus: &mut Option<zbus::blocking::Connection>,
    pid: u32,
    tid: u32,
) -> zbus::Result<()> {
    call(
        service,
        bus,
        "MakeThreadHighPriorityWithPID",
        &(u64::from(pid), u64::from(tid), NICE),
    )
}

#[cfg(test)]
pub(super) fn high_priority(
    bus: &mut Option<zbus::blocking::Connection>,
    pid: u32,
    tid: u32,
) -> zbus::Result<()> {
    high_priority_on(Service::current(), bus, pid, tid)
}

/// What a raised RLIMIT_NICE allows without rtkit.
fn renice(tid: u32) -> bool {
    // SAFETY: setpriority reads nothing of ours; on Linux PRIO_PROCESS takes
    // a thread id, and a thread that has gone only makes it fail.
    unsafe { libc::setpriority(libc::PRIO_PROCESS as _, tid as _, NICE) == 0 }
}

/// The hard realtime time limit `/proc` shows for `pid`, in microseconds.
/// `None` when it cannot be read, or is unlimited.
fn realtime_time(pid: u32) -> Option<u64> {
    realtime_time_in(&std::fs::read_to_string(format!("/proc/{pid}/limits")).ok()?)
}

/// The same, from the contents of a `limits` file.
fn realtime_time_in(limits: &str) -> Option<u64> {
    let line = limits
        .lines()
        .find(|line| line.starts_with("Max realtime timeout"))?;
    line.split_whitespace().nth(4)?.parse().ok()
}

/// Realtime, else nice -11 through `service`, else through RLIMIT_NICE.
/// Whether any of it took is for `/proc` to say; the error is why not.
fn raise(
    service: Service,
    bus: &mut Option<zbus::blocking::Connection>,
    pid: u32,
    tid: u32,
) -> Result<(), String> {
    // rtkit accepts a hard limit of zero, and then the kernel ends the thread
    // at its first cycle, with SIGXCPU, so realtime is never asked for there.
    let refused = match realtime_time(pid) {
        Some(0) => String::from("this computer allows a realtime thread no time at all"),
        _ => match realtime(service, bus, pid, tid) {
            Ok(()) => return Ok(()),
            Err(error) => format!("{} refused realtime: {error}", service.name()),
        },
    };
    // Spends no more of rtkit's burst on a thread that has nice already.
    if !Level::of(pid, tid).is_some_and(Level::raised)
        && high_priority_on(service, bus, pid, tid).is_err()
    {
        renice(tid);
    }
    Err(refused)
}

/// Keeps `child`'s audio threads raised while `playing`, until `stopped`.
/// Blocks on D-Bus, so this has a thread of its own.
pub fn watch(child: impl Fn() -> u32, playing: impl Fn() -> bool, stopped: impl Fn() -> bool) {
    let service = Service::current();
    let mut bus = None;
    let mut raised = Raised::default();
    let mut looked = None::<Instant>;
    while !stopped() {
        std::thread::sleep(STOP_CHECK);
        if !playing() || looked.is_some_and(|at| at.elapsed() < LOOK_EVERY) {
            continue;
        }
        let now = Instant::now();
        looked = Some(now);
        let pid = child();
        if pid == 0 {
            continue;
        }
        raised.pass(
            now,
            pid,
            &audio_threads(pid),
            |tid| Level::of(pid, tid),
            |tid| raise(service, &mut bus, pid, tid),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, sync::mpsc};

    /// A thread of this process under `name`, parked until the sender goes.
    fn named(name: &str) -> (u32, mpsc::Sender<()>) {
        let (id, tid) = mpsc::channel();
        let (stop, wait) = mpsc::channel::<()>();
        std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                // SAFETY: gettid takes nothing and cannot fail.
                id.send(unsafe { libc::gettid() } as u32).unwrap();
                let _ = wait.recv();
            })
            .unwrap();
        (tid.recv().unwrap(), stop)
    }

    #[test]
    fn audio_threads_are_found_by_name_and_only_those() {
        let (audio, _keep) = named("pipewire-loop");
        let (other, _keep_other) = named("Default Worker");
        let found = audio_threads(std::process::id());
        assert!(found.contains(&audio));
        assert!(!found.contains(&other));
        assert_eq!(audio_threads(u32::MAX), Vec::<u32>::new());
    }

    /// A fake machine: what each thread runs at, and what rtkit does when
    /// asked, which can change between passes.
    struct Fake {
        levels: RefCell<HashMap<u32, Level>>,
        grants: RefCell<Option<Level>>,
        asked: RefCell<Vec<u32>>,
    }
    impl Fake {
        fn new(threads: &[u32]) -> Self {
            Self {
                levels: RefCell::new(threads.iter().map(|&tid| (tid, NORMAL)).collect()),
                grants: RefCell::new(None),
                asked: RefCell::default(),
            }
        }

        fn pass(&self, raised: &mut Raised, now: Instant, pid: u32, threads: &[u32]) {
            raised.pass(
                now,
                pid,
                threads,
                |tid| self.levels.borrow().get(&tid).copied(),
                |tid| {
                    self.asked.borrow_mut().push(tid);
                    match *self.grants.borrow() {
                        Some(level) => {
                            self.levels.borrow_mut().insert(tid, level);
                            Ok(())
                        }
                        None => Err("burst limit".into()),
                    }
                },
            );
        }

        fn asked(&self) -> Vec<u32> {
            std::mem::take(&mut self.asked.borrow_mut())
        }
    }

    const NORMAL: Level = Level::Normal(0);
    const REALTIME: Level = Level::Realtime(RT_PRIORITY);

    fn secs(start: Instant, secs: u64) -> Instant {
        start + Duration::from_secs(secs)
    }

    /// A thread found realtime is not asked again, a new one is asked as it
    /// appears, and a restarted child starts over: its thread ids are its own.
    #[test]
    fn a_realtime_thread_is_asked_for_once_and_new_ones_when_they_appear() {
        let start = Instant::now();
        let fake = Fake::new(&[1, 2, 3]);
        *fake.grants.borrow_mut() = Some(REALTIME);
        let mut raised = Raised::default();
        fake.pass(&mut raised, start, 7, &[1, 2]);
        assert_eq!(fake.asked(), [1, 2]);
        fake.pass(&mut raised, secs(start, 2), 7, &[1, 2, 3]);
        assert_eq!(fake.asked(), [3]);
        fake.pass(&mut raised, secs(start, 60), 7, &[1, 2, 3]);
        assert_eq!(fake.asked(), Vec::<u32>::new());
        fake.levels.borrow_mut().insert(1, NORMAL);
        fake.pass(&mut raised, secs(start, 62), 8, &[1]);
        assert_eq!(fake.asked(), [1]);
    }

    /// A refused thread is asked again after 2, 4, 8 and 16 seconds, then
    /// every 30, until rtkit agrees; then never again.
    #[test]
    fn a_refused_thread_is_asked_again_with_backoff_until_it_is_realtime() {
        let start = Instant::now();
        let fake = Fake::new(&[1]);
        let mut raised = Raised::default();
        let mut asked_at = Vec::new();
        for second in 0..=150 {
            if second == 125 {
                *fake.grants.borrow_mut() = Some(REALTIME);
            }
            fake.pass(&mut raised, secs(start, second), 7, &[1]);
            if !fake.asked().is_empty() {
                asked_at.push(second);
            }
        }
        assert_eq!(asked_at, [0, 2, 6, 14, 30, 60, 90, 120, 150]);
        assert!(raised.threads[&1].realtime);
        assert_eq!(raised.summary, Some(Summary::Realtime(1)));
    }

    /// rtkit's answer alone proves nothing: a thread it claims to have raised
    /// but that `/proc` shows at normal priority is asked again.
    #[test]
    fn a_grant_that_did_not_take_is_asked_again() {
        let start = Instant::now();
        let fake = Fake::new(&[1]);
        *fake.grants.borrow_mut() = Some(NORMAL);
        let mut raised = Raised::default();
        fake.pass(&mut raised, start, 7, &[1]);
        fake.pass(&mut raised, secs(start, 2), 7, &[1]);
        assert_eq!(fake.asked(), [1, 1]);
        assert_eq!(raised.summary, None);
    }

    /// A realtime thread demoted later is asked again at once, and its wait
    /// starts over from 2 seconds.
    #[test]
    fn a_demoted_thread_is_raised_again_at_once() {
        let start = Instant::now();
        let fake = Fake::new(&[1, 2]);
        *fake.grants.borrow_mut() = Some(REALTIME);
        let mut raised = Raised::default();
        fake.pass(&mut raised, start, 7, &[1, 2]);
        assert_eq!(fake.asked(), [1, 2]);
        *fake.grants.borrow_mut() = None;
        fake.levels.borrow_mut().insert(2, NORMAL);
        fake.pass(&mut raised, secs(start, 40), 7, &[1, 2]);
        assert_eq!(fake.asked(), [2]);
        assert_eq!(raised.summary, None);
        fake.pass(&mut raised, secs(start, 41), 7, &[1, 2]);
        assert_eq!(fake.asked(), Vec::<u32>::new());
        *fake.grants.borrow_mut() = Some(REALTIME);
        fake.pass(&mut raised, secs(start, 42), 7, &[1, 2]);
        assert_eq!(fake.asked(), [2]);
        assert_eq!(raised.summary, Some(Summary::Realtime(2)));
    }

    /// Threads that have gone are forgotten, and a thread that is at nice
    /// -11 counts as raised while it waits for realtime.
    #[test]
    fn gone_threads_are_forgotten_and_nice_counts_as_raised() {
        let start = Instant::now();
        let fake = Fake::new(&[1, 2]);
        *fake.grants.borrow_mut() = Some(Level::Normal(NICE));
        let mut raised = Raised::default();
        fake.pass(&mut raised, start, 7, &[1, 2]);
        assert_eq!(
            raised.summary,
            Some(Summary::Raised {
                realtime: 0,
                nice: 2
            })
        );
        fake.levels.borrow_mut().remove(&2);
        fake.pass(&mut raised, secs(start, 2), 7, &[1, 2]);
        assert_eq!(raised.threads.keys().collect::<Vec<_>>(), [&1]);
        fake.pass(&mut raised, secs(start, 3), 7, &[1]);
        assert_eq!(raised.threads.len(), 1);
    }

    #[test]
    fn a_thread_s_level_is_read_from_its_stat() {
        let stat = |nice: &str, rt: &str, policy: &str| {
            let mut fields = vec!["0"; 39];
            fields[16] = nice;
            fields[37] = rt;
            fields[38] = policy;
            format!("12 (Media Mixer Ren) {}", fields.join(" "))
        };
        assert_eq!(
            Level::parse(&stat("0", "15", "2")),
            Some(Level::Realtime(15))
        );
        assert_eq!(
            Level::parse(&stat("0", "10", "1")),
            Some(Level::Realtime(10))
        );
        assert_eq!(
            Level::parse(&stat("-11", "0", "0")),
            Some(Level::Normal(-11))
        );
        assert_eq!(Level::parse("12 (x) 1 2"), None);
        let (tid, _keep) = named("Audio Driver Th");
        assert!(matches!(
            Level::of(std::process::id(), tid),
            Some(Level::Normal(_))
        ));
        assert_eq!(Level::of(std::process::id(), u32::MAX), None);
    }

    /// The limit is there before Soloist runs a line, soft and hard, and its
    /// children have it too: the ceiling, or this computer's own hard limit
    /// where that is lower. PipeWire's module-rt can leave the test process
    /// below the ceiling once any test here has made a context.
    #[tokio::test]
    async fn a_spawned_child_runs_under_the_realtime_limit() {
        let expected = realtime_time(std::process::id())
            .map_or(RT_TIME_LIMIT_US, |hard| hard.min(RT_TIME_LIMIT_US));
        let mut command = tokio::process::Command::new("sleep");
        command.arg("30").kill_on_drop(true);
        bound_realtime(&mut command);
        let mut child = command.spawn().unwrap();
        let limits =
            std::fs::read_to_string(format!("/proc/{}/limits", child.id().unwrap())).unwrap();
        let _ = child.kill().await;
        let line = limits
            .lines()
            .find(|line| line.starts_with("Max realtime timeout"))
            .unwrap();
        let fields: Vec<&str> = line.split_whitespace().collect();
        assert_eq!(fields[3], expected.to_string(), "{line}");
        assert_eq!(fields[4], expected.to_string(), "{line}");
        assert_eq!(fields[5], "us", "{line}");
    }

    /// A limit cannot be raised without privilege: what the child gets is the
    /// ceiling or the computer's own hard limit, whichever is lower.
    #[test]
    fn a_bound_is_never_above_the_hard_limit() {
        let ceiling = RT_TIME_LIMIT_US as libc::rlim_t;
        for hard in [0, 1, 50_000, ceiling, ceiling * 2, libc::RLIM_INFINITY] {
            let limit = bound(hard);
            assert_eq!(limit.rlim_cur, limit.rlim_max);
            assert!(limit.rlim_max <= ceiling);
            if hard != libc::RLIM_INFINITY {
                assert!(limit.rlim_max <= hard, "raised a hard limit of {hard}");
            }
        }
        assert_eq!(bound(0).rlim_max, 0);
        assert_eq!(bound(libc::RLIM_INFINITY).rlim_max, ceiling);
    }

    /// A computer that forbids realtime outright can be lowered no further,
    /// and Soloist still starts: the hard limit stays at zero instead of the
    /// spawn failing on a limit it may not raise. This process's own limit is
    /// unlimited in CI, so the child takes zero for itself.
    #[test]
    fn a_child_starts_on_a_computer_that_forbids_realtime() {
        // SAFETY: fork, and the child calls getrlimit, setrlimit and _exit,
        // which are async-signal-safe, before either runtime sees it.
        let pid = unsafe { libc::fork() };
        assert!(pid >= 0, "fork failed");
        if pid == 0 {
            let zero = libc::rlimit {
                rlim_cur: 0,
                rlim_max: 0,
            };
            // SAFETY: setrlimit reads only the struct above.
            let lowered = unsafe { libc::setrlimit(libc::RLIMIT_RTTIME, &zero) } == 0;
            // SAFETY: _exit ends the child alone, and takes an int.
            unsafe { libc::_exit(i32::from(!lowered || limit_child().is_err())) };
        }
        let mut status = 0;
        // SAFETY: waitpid takes the child above and a status to fill.
        let waited = unsafe { libc::waitpid(pid, &mut status, 0) };
        assert_eq!(waited, pid);
        assert!(libc::WIFEXITED(status));
        assert_eq!(
            libc::WEXITSTATUS(status),
            0,
            "the child could not start under a hard limit of zero"
        );
    }

    /// The guard that keeps realtime out of a computer that allows none reads
    /// the hard limit from the child's `limits` file.
    #[test]
    fn the_hard_realtime_time_limit_is_read_from_the_limits_file() {
        let limits = |hard: &str| {
            format!(
                "Limit                     Soft Limit           Hard Limit           Units     \n\
                 Max realtime timeout      {hard:<20} {hard:<20} us        \n"
            )
        };
        assert_eq!(realtime_time_in(&limits("200000")), Some(200_000));
        assert_eq!(realtime_time_in(&limits("0")), Some(0));
        assert_eq!(realtime_time_in(&limits("unlimited")), None);
        assert_eq!(realtime_time_in("Max nice priority 0 0\n"), None);
    }

    #[test]
    fn only_the_limit_s_signals_are_blamed_on_it() {
        use std::os::unix::process::ExitStatusExt;
        let status = std::process::ExitStatus::from_raw;
        assert_eq!(
            killed_by_limit(&status(libc::SIGKILL)).as_deref(),
            Some("SIGKILL")
        );
        assert_eq!(
            killed_by_limit(&status(libc::SIGXCPU)).as_deref(),
            Some("SIGXCPU")
        );
        assert_eq!(killed_by_limit(&status(libc::SIGTERM)), None);
        assert_eq!(killed_by_limit(&status(10 << 8)), None, "an exit code");
    }

    #[test]
    fn flatpak_uses_the_realtime_portal_and_native_uses_rtkit() {
        assert_eq!(Service::for_sandbox(true), Service::Portal);
        assert_eq!(Service::for_sandbox(false), Service::Rtkit);
        assert_eq!(
            Service::Portal.target(),
            (PORTAL, PORTAL_PATH, PORTAL_REALTIME)
        );
        assert_eq!(Service::Rtkit.target(), (RTKIT, RTKIT_PATH, RTKIT));
        assert_eq!(Service::Portal.name(), "the Realtime portal");
        assert_eq!(Service::Rtkit.name(), "rtkit");
    }

    /// Calls to the Realtime portal go over the session bus to
    /// `org.freedesktop.portal.Realtime` with `(pid, tid, priority)` and keep
    /// the connection cached across portal refusals.
    #[test]
    fn realtime_portal_calls_use_the_session_bus_and_handle_refusals() {
        const CHILD: &str = "SPOTIFAST_REALTIME_PORTAL_BUS";
        if std::env::var_os(CHILD).is_none() {
            let root = std::env::temp_dir().join(format!(
                "spotifast-realtime-portal-{:016x}",
                rand::random::<u64>()
            ));
            std::fs::create_dir(&root).unwrap();
            let config = root.join("session.conf");
            std::fs::write(&config, r#"<busconfig><type>session</type><listen>unix:tmpdir=/tmp</listen><auth>EXTERNAL</auth><policy context="default"><allow own="*"/><allow send_destination="*"/><allow receive_sender="*"/></policy></busconfig>"#).unwrap();
            let result = std::process::Command::new("dbus-run-session")
                .arg("--config-file")
                .arg(config)
                .arg("--")
                .arg(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "soloist::priority::tests::realtime_portal_calls_use_the_session_bus_and_handle_refusals",
                    "--nocapture",
                ])
                .env(CHILD, "1")
                .output()
                .unwrap();
            let _ = std::fs::remove_dir_all(root);
            assert!(
                result.status.success(),
                "{}\n{}",
                String::from_utf8_lossy(&result.stdout),
                String::from_utf8_lossy(&result.stderr)
            );
            return;
        }
        let portal = zbus::blocking::Connection::session().unwrap();
        portal.request_name(PORTAL).unwrap();
        let messages = zbus::blocking::MessageIterator::from(&portal);
        let server = portal.clone();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut step = 0usize;
            for message in messages.flatten() {
                let header = message.header();
                if header.path().map(|p| p.as_str()) != Some(PORTAL_PATH)
                    || header.interface().map(|i| i.as_str()) != Some(PORTAL_REALTIME)
                {
                    continue;
                }
                let member = header.member().unwrap().to_string();
                let record = match member.as_str() {
                    "MakeThreadRealtimeWithPID" => {
                        let (pid, tid, prio): (u64, u64, u32) =
                            message.body().deserialize().unwrap();
                        (member, pid, tid, i64::from(prio))
                    }
                    "MakeThreadHighPriorityWithPID" => {
                        let (pid, tid, nice): (u64, u64, i32) =
                            message.body().deserialize().unwrap();
                        (member, pid, tid, i64::from(nice))
                    }
                    other => panic!("unexpected portal method: {other}"),
                };
                tx.send(record).unwrap();
                match step {
                    0 | 1 => server.reply(&header, &()).unwrap(),
                    2 | 3 => server
                        .reply_error(
                            &header,
                            "org.freedesktop.portal.Error.NotAllowed",
                            &"Permission denied",
                        )
                        .unwrap(),
                    4 => server
                        .reply_error(
                            &header,
                            "org.freedesktop.DBus.Error.UnknownInterface",
                            &"No such interface",
                        )
                        .unwrap(),
                    _ => break,
                }
                step += 1;
                if step == 5 {
                    break;
                }
            }
        });

        let mut bus = None;
        realtime(Service::Portal, &mut bus, 102, 125).unwrap();
        let first_name = bus
            .as_ref()
            .and_then(|connection| connection.unique_name().cloned())
            .expect("cached session bus connection");
        high_priority_on(Service::Portal, &mut bus, 102, 125).unwrap();
        assert_eq!(
            bus.as_ref().and_then(|c| c.unique_name().cloned()),
            Some(first_name.clone()),
            "portal calls reuse the session bus connection"
        );

        let (tid, _keep) = named("Audio Driver Th");
        let err = raise(Service::Portal, &mut bus, u32::MAX, tid).unwrap_err();
        assert!(
            err.starts_with("the Realtime portal refused realtime:"),
            "unexpected error message: {err}"
        );
        assert!(
            err.contains("NotAllowed"),
            "portal denial must be reported: {err}"
        );
        assert_eq!(
            bus.as_ref().and_then(|c| c.unique_name().cloned()),
            Some(first_name.clone()),
            "a portal MethodError keeps the session bus connection"
        );

        let missing = realtime(Service::Portal, &mut bus, 102, 137).unwrap_err();
        assert!(matches!(missing, zbus::Error::MethodError(..)));
        assert_eq!(
            bus.as_ref().and_then(|c| c.unique_name().cloned()),
            Some(first_name),
            "an unsupported portal interface keeps the session bus connection"
        );

        let seen: Vec<_> = (0..5).map(|_| rx.recv().unwrap()).collect();
        let bad_pid = u64::from(u32::MAX);
        let rt = i64::from(RT_PRIORITY);
        let nice = i64::from(NICE);
        assert_eq!(
            seen,
            [
                ("MakeThreadRealtimeWithPID".into(), 102, 125, rt),
                ("MakeThreadHighPriorityWithPID".into(), 102, 125, nice),
                (
                    "MakeThreadRealtimeWithPID".into(),
                    bad_pid,
                    u64::from(tid),
                    rt
                ),
                (
                    "MakeThreadHighPriorityWithPID".into(),
                    bad_pid,
                    u64::from(tid),
                    nice
                ),
                ("MakeThreadRealtimeWithPID".into(), 102, 137, rt),
            ]
        );
    }

    /// Asks the machine's real rtkit about a thread of this test alone.
    #[test]
    #[ignore = "requires rtkit on the system bus"]
    fn rtkit_raises_a_thread_by_its_process_and_thread_id() {
        let (tid, _keep) = named("Audio Driver Th");
        let mut bus = None;
        high_priority(&mut bus, std::process::id(), tid).unwrap();
        assert_eq!(
            Level::of(std::process::id(), tid),
            Some(Level::Normal(NICE))
        );
    }

    /// The same for realtime, which rtkit grants only under the limit. Run it
    /// in a process of its own: it sets the limit on this one.
    #[test]
    #[ignore = "requires rtkit on the system bus, and sets this process's RLIMIT_RTTIME"]
    fn rtkit_makes_a_thread_realtime_under_the_limit() {
        let (tid, _keep) = named("Media Mixer Ren");
        let mut bus = None;
        assert!(
            realtime(Service::Rtkit, &mut bus, std::process::id(), tid).is_err(),
            "not without the limit"
        );
        let limit = libc::rlimit {
            rlim_cur: RT_TIME_LIMIT_US as libc::rlim_t,
            rlim_max: RT_TIME_LIMIT_US as libc::rlim_t,
        };
        // SAFETY: setrlimit reads the struct above and nothing else.
        assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_RTTIME, &limit) }, 0);
        realtime(Service::Rtkit, &mut bus, std::process::id(), tid).unwrap();
        assert_eq!(Level::of(std::process::id(), tid), Some(REALTIME));
    }
}
