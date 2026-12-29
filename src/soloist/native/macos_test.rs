use super::spotifast_soloist_audio;
use std::{
    ffi::c_void,
    sync::atomic::{AtomicU32, Ordering},
    thread,
    time::{Duration, Instant},
};

const STOP: u32 = 1;
const PLAYING: u32 = 2;
/// Uses no audio device, which CI may lack.
const DEVICELESS: u32 = 4;
/// Set by the test below once the helper has opened its tap.
const OPENED: u32 = 1 << 8;

unsafe extern "C" {
    fn spotifast_soloist_step(running: bool, wanted: bool, idle_ms: i64) -> i32;
    fn spotifast_soloist_hold(running: bool, started_ms: i64) -> bool;
    fn AudioObjectGetPropertyDataSize(
        object: u32,
        address: *const [u32; 3],
        qualifier_size: u32,
        qualifier: *const c_void,
        size: *mut u32,
    ) -> i32;
    fn AudioObjectGetPropertyData(
        object: u32,
        address: *const [u32; 3],
        qualifier_size: u32,
        qualifier: *const c_void,
        size: *mut u32,
        data: *mut c_void,
    ) -> i32;
}

/// Capturing while paused makes macOS rank Spotifast above the music on a
/// phone, which then cannot keep the AirPods.
#[test]
fn the_route_runs_only_while_soloist_plays() {
    // SAFETY: a pure function of its arguments.
    let step = |running, wanted, idle| unsafe { spotifast_soloist_step(running, wanted, idle) };
    // A route opened while paused, as after an output change, stays off.
    assert_eq!(step(false, false, 0), 0);
    assert_eq!(step(false, false, 60_000), 0);
    assert_eq!(step(false, true, 0), 1);
    assert_eq!(step(true, true, 0), 0);
    // The pause between two songs does not restart it.
    assert_eq!(step(true, false, 999), 0);
    assert_eq!(step(true, false, 1_000), -1);
}

fn property(object: u32, selector: &[u8; 4], pid: Option<u32>) -> u32 {
    let address = [
        u32::from_be_bytes(*selector),
        u32::from_be_bytes(*b"glob"),
        0,
    ];
    let (mut value, mut size) = (0_u32, 4_u32);
    let (pid_size, pid) = match &pid {
        Some(pid) => (4, std::ptr::from_ref(pid).cast()),
        None => (0, std::ptr::null()),
    };
    // SAFETY: every pointer outlives the call and matches its size.
    let status = unsafe {
        AudioObjectGetPropertyData(
            object,
            &address,
            pid_size,
            pid,
            &mut size,
            (&raw mut value).cast(),
        )
    };
    assert_eq!(status, 0);
    value
}

/// Spotify's app on a phone takes AirPods back seconds after playback starts
/// here. Holding them for longer would refuse someone pressing play there.
#[test]
fn airpods_are_held_only_while_playback_starts() {
    // SAFETY: a pure function of its arguments.
    let hold = |running, started| unsafe { spotifast_soloist_hold(running, started) };
    assert!(hold(true, 0));
    assert!(hold(true, 7_999));
    assert!(!hold(true, 8_000));
    assert!(!hold(false, 0));
}

/// Whether macOS counts a process as recording (`piri`) or playing (`piro`).
fn runs(pid: u32, selector: &[u8; 4]) -> bool {
    let process = property(1, b"id2p", Some(pid));
    process != 0 && property(process, selector, None) != 0
}

#[test]
#[ignore = "requires an available playback device, macOS 14.2 and a built spotifast"]
fn the_app_captures_only_while_playback_starts() {
    extern "C" fn control(flags: *mut c_void) -> u32 {
        // SAFETY: the flags outlive the route, which the test joins.
        unsafe { &*flags.cast::<AtomicU32>() }.load(Ordering::Acquire)
    }
    extern "C" fn process(_: *mut c_void, _: *mut f32, _: usize, _: u32) {}
    extern "C" fn event(flags: *mut c_void, event: u32) {
        // The route resets when the helper says it has opened its tap.
        if event == 2 {
            // SAFETY: as in `control`.
            unsafe { &*flags.cast::<AtomicU32>() }.fetch_or(OPENED, Ordering::AcqRel);
        }
    }
    /// Ends the route even when an assertion fails, so the scope can join.
    struct Stop<'a>(&'a AtomicU32);
    impl Drop for Stop<'_> {
        fn drop(&mut self) {
            self.0.store(STOP, Ordering::Release);
        }
    }
    let flags = AtomicU32::new(0);
    let own = std::process::id();
    // target/debug/deps/<test> sits below target/debug/spotifast.
    let test = std::env::current_exe().unwrap();
    let program = test.ancestors().nth(2).unwrap().join("spotifast");
    let helper = super::super::capture::Helper::start(&program, own).unwrap();
    // The app plays, the helper captures, and the app captures too.
    let wait_for = |wanted: [bool; 3]| {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let state = [
                runs(own, b"piro"),
                runs(helper.id(), b"piri"),
                runs(own, b"piri"),
            ];
            if state == wanted {
                break;
            }
            assert!(Instant::now() < deadline, "{state:?}, not {wanted:?}");
            thread::sleep(Duration::from_millis(20));
        }
    };
    thread::scope(|scope| {
        // It taps this process, which plays nothing but the route's silence.
        let route = scope.spawn(|| {
            // SAFETY: the callbacks match the header and the flags outlive it.
            unsafe {
                spotifast_soloist_audio(
                    own,
                    helper.commands(),
                    helper.frames(),
                    (&raw const flags).cast_mut().cast(),
                    control,
                    process,
                    event,
                )
            }
        });
        let stop = Stop(&flags);
        // Core Audio only lets the helper tap a process it has heard from.
        assert!(!runs(own, b"piro"));
        let deadline = Instant::now() + Duration::from_secs(10);
        while flags.load(Ordering::Acquire) & OPENED == 0 {
            assert!(Instant::now() < deadline, "the helper opened no tap");
            thread::sleep(Duration::from_millis(5));
        }
        thread::sleep(Duration::from_millis(300));
        assert!(!runs(helper.id(), b"piri"), "an idle route captured");
        flags.store(PLAYING, Ordering::Release);
        wait_for([true, true, true]);
        let held = Instant::now();
        wait_for([true, true, false]);
        assert!(held.elapsed() > Duration::from_secs(6), "let go early");
        flags.store(0, Ordering::Release);
        wait_for([false, false, false]);
        // Paused during the hold, it lets go with the rest.
        flags.store(PLAYING, Ordering::Release);
        wait_for([true, true, true]);
        flags.store(0, Ordering::Release);
        wait_for([false, false, false]);
        drop(stop);
        assert_eq!(route.join().unwrap(), 0);
    });
}

/// The app's side of the route, with this test in the helper's place.
struct FakeHelper {
    commands: std::io::PipeReader,
    frames: std::io::PipeWriter,
}

impl FakeHelper {
    const OPENED: u32 = 1;
    const SAMPLES: u32 = 2;
    const MUTED: u32 = 3;

    fn tell(&self, kind: u32, value: u32) {
        use std::io::Write;
        let frame = [kind.to_ne_bytes(), value.to_ne_bytes()].concat();
        (&self.frames).write_all(&frame).unwrap();
    }
    fn play(&self) {
        use std::io::Write;
        self.tell(Self::SAMPLES, 480);
        (&self.frames)
            .write_all(&0.1_f32.to_ne_bytes().repeat(480))
            .unwrap();
    }
    /// Waits for the app to ask for something. The stream ends with the route.
    fn asked(&mut self) -> u8 {
        use std::io::Read;
        let mut command = [0];
        self.commands
            .read_exact(&mut command)
            .expect("the route ended early");
        command[0]
    }
}

#[derive(Default)]
struct Heard {
    flags: AtomicU32,
    rate: AtomicU32,
    failures: AtomicU32,
}

/// Plays through the route, which has muted `soloist` by the time `then` runs.
/// `extra` flags join PLAYING.
/// A helper that `then` returns outlives the route.
fn with_fake_helper(
    soloist: u32,
    extra: u32,
    then: impl FnOnce(FakeHelper, &Heard) -> Option<FakeHelper>,
) -> i32 {
    use std::os::fd::AsRawFd;
    extern "C" fn control(heard: *mut c_void) -> u32 {
        // SAFETY: `heard` outlives the route, which is joined below.
        unsafe { &*heard.cast::<Heard>() }
            .flags
            .load(Ordering::Acquire)
    }
    extern "C" fn process(heard: *mut c_void, _: *mut f32, _: usize, rate: u32) {
        // SAFETY: as in `control`.
        let heard = unsafe { &*heard.cast::<Heard>() };
        heard.rate.store(rate, Ordering::Release);
    }
    extern "C" fn event(heard: *mut c_void, event: u32) {
        if event == 3 {
            // SAFETY: as in `control`.
            let heard = unsafe { &*heard.cast::<Heard>() };
            heard.failures.fetch_add(1, Ordering::AcqRel);
        }
    }
    struct Stop<'a>(&'a Heard);
    impl Drop for Stop<'_> {
        fn drop(&mut self) {
            self.0.flags.store(STOP, Ordering::Release);
        }
    }
    let (commands, asks) = std::io::pipe().unwrap();
    let (hears, frames) = std::io::pipe().unwrap();
    let mut helper = FakeHelper { commands, frames };
    let heard = Heard::default();
    heard.flags.store(PLAYING | extra, Ordering::Release);
    thread::scope(|scope| {
        let heard = &heard;
        let route = scope.spawn(move || {
            // Closed with the route, so that `asked` never waits for one gone.
            let asks = asks;
            // SAFETY: the callbacks match the header; the pipes and `heard`
            // outlive the call.
            unsafe {
                spotifast_soloist_audio(
                    soloist,
                    asks.as_raw_fd(),
                    hears.as_raw_fd(),
                    std::ptr::from_ref(heard).cast_mut().cast(),
                    control,
                    process,
                    event,
                )
            }
        });
        let stop = Stop(heard);
        helper.tell(FakeHelper::OPENED, 48_000);
        assert_eq!(helper.asked(), b'P');
        helper.play();
        assert_eq!(helper.asked(), b'M');
        helper.tell(FakeHelper::MUTED, 0);
        let kept = then(helper, heard);
        drop(stop);
        let status = route.join().unwrap();
        drop(kept);
        status
    })
}

fn wait_until(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !done() {
        assert!(Instant::now() < deadline, "{what}");
        thread::sleep(Duration::from_millis(5));
    }
}

/// AirPods coming or going change the output. That used to fail the route,
/// and Soloist was restarted each time.
#[test]
fn playback_goes_on_when_the_output_changes() {
    let status = with_fake_helper(std::process::id(), DEVICELESS, |helper, heard| {
        for rate in [48_000, 44_100, 48_000] {
            helper.tell(FakeHelper::OPENED, rate);
            // The change resets what was held, so more than one packet.
            wait_until("no sound after the output changed", || {
                // A failed route no longer reads, and playing on would block.
                assert_eq!(heard.failures.load(Ordering::Acquire), 0);
                helper.play();
                heard.rate.load(Ordering::Acquire) == rate
            });
        }
        Some(helper)
    });
    assert_eq!(status, 0);
}

/// Soloist runs at full volume under the mutes. With the helper's gone and no
/// guard, as here without a device, it may not play on.
#[test]
fn soloist_is_held_still_when_the_helper_dies() {
    let mut soloist = std::process::Command::new("sleep")
        .arg("60")
        .spawn()
        .unwrap();
    let pid = soloist.id();
    let stopped = || {
        let state = std::process::Command::new("ps")
            .args(["-o", "state=", "-p", &pid.to_string()])
            .output()
            .unwrap();
        state.stdout.starts_with(b"T")
    };
    let result = std::panic::catch_unwind(|| {
        with_fake_helper(pid, DEVICELESS, |helper, heard| {
            assert!(!stopped());
            drop(helper);
            wait_until("the lost helper went unnoticed", || {
                heard.failures.load(Ordering::Acquire) == 1
            });
            assert!(stopped());
            None
        })
    });
    soloist.kill().unwrap();
    soloist.wait().unwrap();
    assert_ne!(result.unwrap(), 0);
}

/// The app mutes Soloist as well, so that a helper that dies does not let it
/// be heard at full volume. That mute may not count as capturing.
#[test]
#[ignore = "requires an available playback device and macOS 14.2"]
fn the_app_keeps_soloist_muted_when_the_helper_dies() {
    /// The process taps this process can see: its own, as they are private.
    fn taps() -> u32 {
        let address = [
            u32::from_be_bytes(*b"tps#"),
            u32::from_be_bytes(*b"glob"),
            0,
        ];
        let mut size = 0;
        // SAFETY: every pointer outlives the call.
        let status =
            unsafe { AudioObjectGetPropertyDataSize(1, &address, 0, std::ptr::null(), &mut size) };
        assert_eq!(status, 0);
        size / 4
    }
    let own = std::process::id();
    let before = taps();
    with_fake_helper(own, 0, |helper, heard| {
        // The hold on AirPods has a tap too, and stops capturing with it.
        wait_until("no guard and hold", || taps() == before + 2);
        heard.flags.store(0, Ordering::Release);
        wait_until("a paused app captured", || !runs(own, b"piri"));
        assert_eq!(taps(), before + 2);
        drop(helper);
        wait_until("the lost helper went unnoticed", || {
            heard.failures.load(Ordering::Acquire) == 1
        });
        assert_eq!(taps(), before + 2, "the guard went with the helper");
        None
    });
    assert_eq!(taps(), before);
}
