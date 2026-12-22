//! Native Soloist audio adapters. The Mac controller holds source volume at
//! unity after redirecting; Windows observation undoes the source volume for
//! the visualizers.
//! The OS callbacks never run Rust DSP: a dedicated worker owns this state.
#[cfg(any(target_os = "macos", target_os = "windows"))]
use super::{Bridge, State};
use std::sync::Arc;

/// The gain Soloist itself applies at a source volume percent: 0.5 dB per
/// percent down to 10%, then a linear fade to silence.
fn soloist_gain(volume: u8) -> f64 {
    let volume = f64::from(volume.min(100));
    if volume >= 10.0 {
        10_f64.powf((volume - 100.0) / 40.0)
    } else {
        volume / 10.0 * 10_f64.powf(-90.0 / 40.0)
    }
}

struct Audio {
    shared: crate::eq::SharedEq,
    eq: crate::eq::Processor,
    tap: Arc<crate::vis::AudioTap>,
    limiter: crate::limiter::Limiter,
    resampler: Option<crate::resample::Resampler>,
    rate: u32,
    process_output: bool,
}
impl Audio {
    fn new(
        shared: crate::eq::SharedEq,
        tap: Arc<crate::vis::AudioTap>,
        process_output: bool,
    ) -> Self {
        Self {
            eq: crate::eq::Processor::new(shared.clone()),
            shared,
            tap,
            limiter: crate::limiter::Limiter::new(44_100.0),
            resampler: None,
            rate: 44_100,
            process_output,
        }
    }
    fn reset(&mut self, rate: u32) {
        self.rate = rate;
        self.eq = crate::eq::Processor::at_rate(self.shared.clone(), rate);
        self.limiter = crate::limiter::Limiter::new(f64::from(rate));
        self.resampler = crate::resample::Resampler::new(rate, 44_100, 2);
        self.tap.clear();
    }
    fn process(&mut self, samples: &mut [f32], rate: u32, volume: u8) {
        if !(8_000..=192_000).contains(&rate) || !samples.len().is_multiple_of(2) {
            samples.fill(0.0);
            return;
        }
        if self.rate != rate {
            self.reset(rate);
        }
        let mut output: Vec<f64> = samples
            .iter()
            .map(|v| if v.is_finite() { f64::from(*v) } else { 0.0 })
            .collect();
        if self.process_output {
            self.eq.process(&mut output);
        }
        // Windows captures after Soloist's volume, so the tap undoes it and
        // the visualizers see the same pre-volume signal as on Mac.
        let source = soloist_gain(volume);
        let tap_gain = if self.process_output {
            1.0
        } else if source > 0.0 {
            (1.0 / source) as f32
        } else {
            0.0
        };
        // Only the visualization copy is resampled. The Mac output stays at
        // the tap's native rate. Windows never modifies the audible signal.
        if let Some(resampler) = &mut self.resampler {
            let copy: Vec<f32> = output.iter().map(|v| *v as f32).collect();
            let copy: Vec<f64> = resampler
                .process(&copy)
                .into_iter()
                .map(f64::from)
                .collect();
            self.tap.push(&copy, tap_gain);
        } else {
            self.tap.push(&output, tap_gain);
        }
        if self.process_output {
            self.limiter.process(&mut output, 1.0);
            // Apply volume after the tap and limiter, including held audio.
            // Cubic gain matches the built-in player and PipeWire route.
            let gain = (f64::from(volume.min(100)) / 100.0).powi(3);
            for (sample, output) in samples.iter_mut().zip(output) {
                *sample = (output * gain) as f32;
            }
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
mod adapter {
    use super::*;
    use std::{cell::UnsafeCell, ffi::c_void, sync::atomic::Ordering, time::Duration};
    struct Context {
        state: Arc<State>,
        audio: UnsafeCell<Audio>,
    }
    // The native function borrows Context until it returns. Only its worker
    // calls process/event, sequentially; real-time callbacks only call control.
    unsafe extern "C" {
        fn spotifast_soloist_audio(
            pid: u32,
            context: *mut c_void,
            control: extern "C" fn(*mut c_void) -> u32,
            process: extern "C" fn(*mut c_void, *mut f32, usize, u32),
            event: extern "C" fn(*mut c_void, u32),
            #[cfg(target_os = "macos")] chosen: extern "C" fn(
                *mut c_void,
                *mut std::ffi::c_char,
                usize,
            ),
        ) -> i32;
        #[cfg(target_os = "macos")]
        fn spotifast_output_can_be_chosen() -> bool;
        #[cfg(target_os = "macos")]
        fn spotifast_soloist_delay_ms() -> u32;
    }
    #[cfg(all(test, target_os = "windows"))]
    mod windows_test {
        include!("native/windows_test.rs");
    }
    extern "C" fn control(context: *mut c_void) -> u32 {
        // SAFETY: the native worker joins its callbacks before returning.
        let state = unsafe { &(*context.cast::<Context>()).state };
        let flags = u32::from(state.stop.load(Ordering::Acquire))
            | (u32::from(state.playing.load(Ordering::Acquire)) << 1);
        #[cfg(target_os = "macos")]
        let flags = flags | (state.output_target.generation() << 2);
        flags
    }
    #[cfg(target_os = "macos")]
    extern "C" fn chosen(context: *mut c_void, uid: *mut std::ffi::c_char, room: usize) {
        // SAFETY: called on the native worker with a buffer of `room` bytes.
        let choice = unsafe { &(*context.cast::<Context>()).state }
            .output_target
            .choice();
        let id = choice.unwrap_or_default();
        if room == 0 {
            return;
        }
        // An id that cannot be passed on must not turn into the default
        // output; cut short, it names no device and counts as missing.
        let id = id.replace('\0', "?");
        let mut end = id.len().min(room - 1);
        while !id.is_char_boundary(end) {
            end -= 1;
        }
        unsafe {
            std::ptr::copy_nonoverlapping(id.as_ptr().cast(), uid, end);
            *uid.add(end) = 0;
        }
    }
    #[cfg(target_os = "macos")]
    pub fn output_can_be_chosen() -> bool {
        // SAFETY: only asks for the system's version.
        unsafe { spotifast_output_can_be_chosen() }
    }
    extern "C" fn process(context: *mut c_void, data: *mut f32, count: usize, rate: u32) {
        // SAFETY: exclusive buffer for this call; Audio has one worker owner.
        let context = unsafe { &*context.cast::<Context>() };
        let samples = unsafe { std::slice::from_raw_parts_mut(data, count) };
        let audio = unsafe { &mut *context.audio.get() };
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            #[cfg(target_os = "macos")]
            let volume = context.state.output_volume.percent();
            #[cfg(not(target_os = "macos"))]
            let volume = context.state.volume.load(Ordering::Relaxed);
            audio.process(samples, rate, volume)
        }))
        .is_err()
        {
            samples.fill(0.0);
            context.state.fail("native capture stopped");
        }
    }
    extern "C" fn event(context: *mut c_void, event: u32) {
        // SAFETY: events and processing run serially on the native worker.
        let context = unsafe { &*context.cast::<Context>() };
        match event {
            1 => {
                #[cfg(target_os = "macos")]
                context.state.delay_ms.store(
                    // SAFETY: only returns a number.
                    unsafe { spotifast_soloist_delay_ms() },
                    Ordering::Relaxed,
                );
                context.state.routed.store(true, Ordering::Release);
                log::info!("Soloist native audio capture is ready");
            }
            2 => {
                let audio = unsafe { &mut *context.audio.get() };
                audio.reset(audio.rate);
            }
            3 => {
                context.state.fail("native capture stopped");
            }
            #[cfg(target_os = "macos")]
            4 | 5 => {
                let lost = event == 4;
                if lost != context.state.output_target.lost() {
                    log::info!(
                        "Soloist's chosen audio output {}",
                        if lost { "is not available" } else { "is back" }
                    );
                }
                context.state.output_target.mark_lost(lost);
            }
            _ => {}
        }
    }
    pub fn open(
        config: crate::player::EngineConfig,
        output_volume: super::super::OutputVolume,
        output_target: super::super::OutputTarget,
    ) -> Option<Bridge> {
        let state = State::new();
        #[cfg(target_os = "macos")]
        let state = State {
            output_volume,
            output_target,
            ..state
        };
        #[cfg(not(target_os = "macos"))]
        let _ = (output_volume, output_target);
        let state = Arc::new(state);
        let worker = state.clone();
        std::thread::Builder::new().name("soloist-native-audio".into()).spawn(move || {
            while worker.child.load(Ordering::Acquire) == 0 && !worker.stop.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(20));
            }
            if worker.stop.load(Ordering::Acquire) { return; }
            let mut context = Context {
                audio: UnsafeCell::new(Audio::new(config.eq, config.tap, cfg!(target_os = "macos"))),
                state: worker.clone(),
            };
            // SAFETY: Context stays alive until every native callback ends.
            let status = unsafe { spotifast_soloist_audio(worker.child.load(Ordering::Acquire),
                (&mut context as *mut Context).cast(), control, process, event,
                #[cfg(target_os = "macos")] chosen) };
            worker.routed.store(false, Ordering::Release);
            worker.delay_ms.store(0, Ordering::Relaxed);
            // Errors before the Mac source is muted, and all Windows capture
            // errors, leave ordinary Soloist playback alone. The muted Mac
            // failure path sends event 3 and waits for child shutdown instead.
            if status != 0 && !worker.stop.load(Ordering::Acquire) {
                log::warn!("Soloist native audio capture unavailable (OS code {status}); using its ordinary output");
            }
            // No visual samples from the old child survive a reconnect.
            unsafe { &*context.audio.get() }.tap.clear();
        }).ok()?;
        Some(Bridge { state })
    }
}
#[cfg(any(target_os = "macos", target_os = "windows"))]
pub(super) use adapter::open;
#[cfg(target_os = "macos")]
pub(super) use adapter::output_can_be_chosen;

/// The clock correction in `drift.h`, which every sample on a Mac goes through.
#[cfg(all(test, target_os = "macos"))]
mod drift_tests {
    use std::ffi::c_void;
    unsafe extern "C" {
        fn spotifast_drift_test_new(rate: f64) -> *mut c_void;
        fn spotifast_drift_test_free(drift: *mut c_void);
        fn spotifast_drift_test_step(drift: *mut c_void, waiting: usize, added: usize) -> f64;
        fn spotifast_drift_test_process(
            drift: *mut c_void,
            data: *const f32,
            frames: usize,
            step: f64,
            out: *mut f32,
            room: usize,
        ) -> usize;
    }
    const RATE: f64 = 48_000.0;
    struct Drift(*mut c_void);
    impl Drift {
        fn new() -> Self {
            // SAFETY: freed once, on drop.
            Self(unsafe { spotifast_drift_test_new(RATE) })
        }
        fn step(&mut self, waiting: usize, added: usize) -> f64 {
            // SAFETY: the pointer lives as long as self.
            unsafe { spotifast_drift_test_step(self.0, waiting, added) }
        }
        fn process(&mut self, data: &[f32], step: f64) -> Vec<f32> {
            let mut out = vec![0.0; data.len() + 128];
            // SAFETY: both lengths are in stereo frames of these buffers.
            let frames = unsafe {
                spotifast_drift_test_process(
                    self.0,
                    data.as_ptr(),
                    data.len() / 2,
                    step,
                    out.as_mut_ptr(),
                    out.len() / 2,
                )
            };
            assert!(frames <= out.len() / 2);
            out.truncate(2 * frames);
            out
        }
    }
    impl Drop for Drift {
        fn drop(&mut self) {
            // SAFETY: made in new and not used again.
            unsafe { spotifast_drift_test_free(self.0) }
        }
    }
    /// A 1 kHz sine, the right channel inverted.
    fn sine(frames: usize) -> Vec<f32> {
        (0..frames)
            .flat_map(|frame| {
                let at = (frame as f64 * 1_000.0 / RATE * std::f64::consts::TAU).sin() as f32 * 0.5;
                [at, -at]
            })
            .collect()
    }

    #[test]
    fn without_correction_the_samples_are_the_same_in_blocks_of_any_size() {
        let source = sine(4_800);
        let mut drift = Drift::new();
        let mut heard = Vec::new();
        let mut rest = &source[..];
        for frames in [1, 7, 480, 512, 33].into_iter().cycle() {
            let (block, after) = rest.split_at((2 * frames).min(rest.len()));
            heard.extend(drift.process(block, 1.0));
            rest = after;
            if rest.is_empty() {
                break;
            }
        }
        let start = heard
            .windows(4)
            .position(|part| part == &source[2..6])
            .expect("the source is in there")
            - 2;
        let whole = heard.len() - start;
        assert!(whole > source.len() - 128);
        assert_eq!(heard[start..], source[..whole]);
    }

    #[test]
    fn a_corrected_speed_leaves_no_jump_between_blocks() {
        for step in [0.999, 1.001] {
            let mut drift = Drift::new();
            let heard: Vec<f32> = sine(48_000)
                .chunks(2 * 480)
                .flat_map(|block| drift.process(block, step))
                .collect();
            let frames = heard.len() as f64 / 2.0;
            assert!((frames * step - 48_000.0).abs() < 40.0, "{frames}");
            // The steepest a 1 kHz sine at this level gets, and a little.
            let steepest = 0.5 * std::f32::consts::TAU * 1_000.0 / RATE as f32 * 1.01;
            for pair in heard[2 * 64..].windows(3) {
                assert!((pair[2] - pair[0]).abs() <= steepest);
            }
        }
    }

    #[test]
    fn a_faster_or_slower_output_neither_empties_nor_fills_the_buffer() {
        // Ten minutes at 300 parts per million, far more than devices differ.
        let block = vec![0.0; 2 * 480];
        for clock in [0.9997, 1.0, 1.0003] {
            let mut drift = Drift::new();
            let cushion = 0.08 * RATE;
            let mut waiting = cushion;
            for _ in 0..60_000 {
                let step = drift.step(waiting as usize, 480);
                assert!((step - 1.0).abs() <= 0.001);
                waiting += drift.process(&block, step).len() as f64 / 2.0;
                waiting -= 480.0 * clock;
                assert!(
                    (waiting - cushion).abs() < 0.025 * RATE,
                    "{waiting} frames wait at {clock}"
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mac_eq_shapes_the_tap_and_output_but_windows_only_observes() {
        for processing in [false, true] {
            let eq = crate::eq::shared();
            {
                let mut settings = eq.lock().unwrap();
                settings.on = true;
                settings.preamp_db = 6.0;
            }
            let tap = crate::vis::AudioTap::new();
            let mut audio = Audio::new(eq, tap.clone(), processing);
            let mut samples = vec![0.1; 4410];
            audio.process(&mut samples, 44_100, 100);
            let expected = if processing {
                0.1 * 10_f32.powf(6.0 / 20.0)
            } else {
                0.1
            };
            assert!((tap.window(32, 0)[31] - expected).abs() < 0.0001);
            assert!((samples[samples.len() - 1] - expected).abs() < 0.0001);
        }
    }
    #[test]
    fn mac_output_fader_leaves_eq_visuals_unchanged_even_at_zero() {
        for rate in [44_100, 48_000] {
            let eq = crate::eq::shared();
            {
                let mut settings = eq.lock().unwrap();
                settings.on = true;
                settings.preamp_db = 6.0;
            }
            let tap = crate::vis::AudioTap::new();
            let mut audio = Audio::new(eq, tap.clone(), true);
            let expected = 0.1 * 10_f32.powf(6.0 / 20.0);
            // Changes use the same live processor, including its held samples.
            for volume in [100, 50, 0, 25, 100] {
                let mut samples = vec![0.1; rate as usize / 5];
                audio.process(&mut samples, rate, volume);
                assert!(
                    tap.window(256, 0)
                        .iter()
                        .all(|v| (*v - expected).abs() < 0.0001)
                );
                let gain = (f32::from(volume) / 100.0).powi(3);
                assert!((samples[samples.len() - 1] - expected * gain).abs() < 0.0001);
                if volume == 0 {
                    assert!(samples.iter().all(|v| *v == 0.0));
                }
            }
        }
    }
    #[test]
    fn soloist_volume_curve_matches_its_output() {
        for (volume, db) in [
            (100, 0.0),
            (72, -14.0),
            (40, -30.0),
            (10, -45.0),
            (5, -51.02),
            (1, -65.0),
        ] {
            let measured = 20.0 * soloist_gain(volume).log10();
            assert!((measured - db).abs() < 0.05, "{volume}%: {measured} dB");
        }
        assert_eq!(soloist_gain(0), 0.0);
    }
    #[test]
    fn windows_observer_undoes_source_volume_only_for_the_visualizers() {
        let tap = crate::vis::AudioTap::new();
        let mut audio = Audio::new(crate::eq::shared(), tap.clone(), false);
        for volume in [100, 50, 10, 5, 1] {
            let heard = 0.1 * soloist_gain(volume) as f32;
            let mut samples = vec![heard; 4410];
            audio.process(&mut samples, 44_100, volume);
            assert!(samples.iter().all(|v| *v == heard));
            assert!(
                tap.window(100, 0).iter().all(|v| (*v - 0.1).abs() < 0.0001),
                "{volume}%"
            );
        }
        let mut samples = vec![0.1; 4410];
        audio.process(&mut samples, 44_100, 0);
        assert!(samples.iter().all(|v| *v == 0.1));
        assert!(tap.window(100, 0).iter().all(|v| *v == 0.0));
    }
    #[test]
    fn pause_and_format_changes_clear_old_audio() {
        let tap = crate::vis::AudioTap::new();
        let mut audio = Audio::new(crate::eq::shared(), tap.clone(), true);
        audio.process(&mut vec![0.25; 4800], 48_000, 100);
        assert!(tap.window(100, 0).iter().any(|v| *v > 0.1));
        audio.reset(48_000);
        audio.process(&mut vec![0.0; 4800], 48_000, 100);
        assert!(tap.window(100, 0).iter().all(|v| *v == 0.0));
        let mut silence = vec![0.0; 4410];
        audio.process(&mut silence, 44_100, 100);
        assert!(silence.iter().all(|v| *v == 0.0));
        assert!(tap.window(100, 0).iter().all(|v| *v == 0.0));
    }
    #[test]
    fn native_capture_never_invents_audio_when_the_source_is_muted() {
        let tap = crate::vis::AudioTap::new();
        let mut audio = Audio::new(crate::eq::shared(), tap.clone(), false);
        audio.process(&mut vec![0.0; 4800], 48_000, 100);
        assert!(tap.window(100, 0).iter().all(|v| *v == 0.0));
        let mut invalid = vec![f32::NAN; 200];
        audio.process(&mut invalid, 1, 100);
        assert!(invalid.iter().all(|v| *v == 0.0));
    }
}
