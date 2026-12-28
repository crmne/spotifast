use super::spotifast_soloist_audio;
use std::{
    ffi::c_void,
    sync::atomic::{AtomicU32, Ordering},
    thread,
    time::{Duration, Instant},
};

const STOP: u32 = 1;
const PLAYING: u32 = 2;

unsafe extern "C" {
    fn spotifast_soloist_step(running: bool, wanted: bool, idle_ms: i64) -> i32;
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

/// Whether macOS counts this process as recording.
fn capturing() -> bool {
    let process = property(1, b"id2p", Some(std::process::id()));
    process != 0 && property(process, b"piri", None) != 0
}

#[test]
#[ignore = "requires an available playback device and macOS 14.2"]
fn a_paused_route_does_not_capture() {
    extern "C" fn control(flags: *mut c_void) -> u32 {
        // SAFETY: the flags outlive the route, which the test joins.
        unsafe { &*flags.cast::<AtomicU32>() }.load(Ordering::Acquire)
    }
    extern "C" fn process(_: *mut c_void, _: *mut f32, _: usize, _: u32) {}
    extern "C" fn event(_: *mut c_void, _: u32) {}
    /// Ends the route even when an assertion fails, so the scope can join.
    struct Stop<'a>(&'a AtomicU32);
    impl Drop for Stop<'_> {
        fn drop(&mut self) {
            self.0.store(STOP, Ordering::Release);
        }
    }
    let flags = AtomicU32::new(0);
    let wait_for = |wanted: bool| {
        let deadline = Instant::now() + Duration::from_secs(4);
        while capturing() != wanted {
            assert!(Instant::now() < deadline, "capturing stayed {}", !wanted);
            thread::sleep(Duration::from_millis(20));
        }
    };
    assert!(!capturing());
    thread::scope(|scope| {
        // It taps this process, which plays nothing but the route's silence.
        let route = scope.spawn(|| {
            // SAFETY: the callbacks match the header and the flags outlive it.
            unsafe {
                spotifast_soloist_audio(
                    std::process::id(),
                    (&raw const flags).cast_mut().cast(),
                    control,
                    process,
                    event,
                )
            }
        });
        let stop = Stop(&flags);
        thread::sleep(Duration::from_millis(700));
        assert!(!capturing(), "an idle route captured");
        for _ in 0..2 {
            flags.store(PLAYING, Ordering::Release);
            wait_for(true);
            flags.store(0, Ordering::Release);
            wait_for(false);
        }
        drop(stop);
        assert_eq!(route.join().unwrap(), 0);
    });
}
