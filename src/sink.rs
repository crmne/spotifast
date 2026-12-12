//! Audio output for local playback.
//!
//! librespot ships a rodio sink, but it opens the output device with
//! `.unwrap()` on the player thread, and the release profile aborts on any
//! panic. A Windows PC with no default playback device (nothing in the jack,
//! a Bluetooth headset that is off, a remote desktop session) therefore took
//! the whole app down the moment playback was authorized, before the
//! credential was even stored. This sink opens the device only when playback
//! starts, reports a failure on the first write (librespot answers by pausing),
//! and tells the interface why, so the app stays up as a Connect remote and
//! plays as soon as an output exists.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait};
use librespot_playback::audio_backend::{Sink, SinkError, SinkResult};
use librespot_playback::convert::Converter;
use librespot_playback::decoder::AudioPacket;
use librespot_playback::mixer::VolumeGetter;
use librespot_playback::{NUM_CHANNELS, SAMPLE_RATE};

use crate::resample::Resampler;

/// The backend name Settings uses for this sink.
pub const NAME: &str = "rodio";

/// Told about output failures, with a message fit for the interface.
pub type ErrorHook = Arc<dyn Fn(String) + Send + Sync>;

type Opener = fn(Option<&str>, u32) -> Result<Output, OpenError>;

/// How many chunks may wait in rodio's queue before `write` blocks. Chunks
/// run from a few hundred to a few thousand samples; this is about a fifth
/// of a second, which is also how long a pause takes to be heard, since
/// librespot lets the queue play out first.
const QUEUE_LIMIT: usize = 12;

/// How long a full queue may go without rodio finishing a chunk before the
/// output counts as stuck. A few times the longest device buffer.
const STALL: Duration = Duration::from_secs(2);

/// How often a waiting writer looks at its queue.
const QUEUE_WAIT: Duration = Duration::from_millis(10);

/// Watches a waiting writer's queue for an output that stopped playing.
struct Stall {
    queued: usize,
    since: Instant,
    seen: Instant,
}

impl Stall {
    fn new(queued: usize, now: Instant) -> Self {
        Self {
            queued,
            since: now,
            seen: now,
        }
    }

    /// Notes how many chunks wait; true once that has not moved for `STALL`.
    fn observe(&mut self, queued: usize, now: Instant) -> bool {
        // no wait lasts anywhere near `STALL`, so a gap that long is time
        // this thread did not run: the system slept, and the output had no
        // chance to play either. On Windows `Instant` counts that time.
        let asleep = now.duration_since(self.seen) >= STALL;
        self.seen = now;
        if queued != self.queued || asleep {
            *self = Self::new(queued, now);
            return false;
        }
        now.duration_since(self.since) >= STALL
    }
}

/// How long `stop` lets the queue play out before pausing regardless.
const DRAIN_TIMEOUT: Duration = Duration::from_secs(2);

/// How often playback looks at which output the system calls its default.
const DEFAULT_CHECK_INTERVAL: Duration = Duration::from_secs(2);

/// Default Windows device buffer length in milliseconds. A larger shared-mode
/// buffer gives a busy machine room to keep the music stream fed.
pub const DEFAULT_BUFFER_MS: u32 = 100;

/// Safe bounds for the configurable Windows output buffer.
pub const BUFFER_MS_RANGE: std::ops::RangeInclusive<u32> = 20..=500;

/// Converts a duration setting to a device buffer size. When a driver reports
/// a supported range, stay inside it because CoreAudio rejects out-of-range
/// fixed buffers rather than adjusting them for us.
fn engine_buffer(
    sample_rate: u32,
    buffer_ms: u32,
    supported: cpal::SupportedBufferSize,
) -> cpal::BufferSize {
    let buffer_ms = buffer_ms.clamp(*BUFFER_MS_RANGE.start(), *BUFFER_MS_RANGE.end());
    let frames = (u64::from(sample_rate) * u64::from(buffer_ms) / 1_000).max(1) as u32;
    match supported {
        cpal::SupportedBufferSize::Range { min, max } if min <= max && max > 0 => {
            cpal::BufferSize::Fixed(frames.clamp(min.max(1), max))
        }
        _ => cpal::BufferSize::Fixed(frames),
    }
}

pub struct RodioSink {
    /// The output device name from Settings; `None` means the default.
    device: Option<String>,
    output: Option<Output>,
    on_error: ErrorHook,
    /// The player's volume, applied here at the output so a change is heard
    /// at once instead of after the queue drains.
    volume: Box<dyn VolumeGetter + Send>,
    applied_volume: f32,
    /// Keeps asking which output the system calls its default.
    watch: Option<DefaultWatch>,
    /// How much sound to ask the device to hold, in milliseconds.
    buffer_ms: u32,
    open: Opener,
}

struct Output {
    sink: rodio::Sink,
    _stream: rodio::OutputStream,
    /// The name of the device the stream was opened on.
    device_name: Option<String>,
    /// Set from the audio thread when the stream dies (device unplugged).
    failed: Arc<AtomicBool>,
    /// The stream's actual rate, and a stateful converter when it differs
    /// from Spotify's 44.1 kHz source.
    sample_rate: u32,
    resampler: Option<Resampler>,
}

impl Output {
    fn failed(&self) -> bool {
        self.failed.load(Ordering::Relaxed)
    }
}

impl RodioSink {
    pub fn new(
        device: Option<String>,
        on_error: ErrorHook,
        volume: Box<dyn VolumeGetter + Send>,
        buffer_ms: u32,
    ) -> Self {
        Self {
            device,
            output: None,
            on_error,
            volume,
            applied_volume: -1.0,
            watch: None,
            buffer_ms,
            open: open_output,
        }
    }

    /// Moves to the system's default output when that changes while the
    /// listener has not picked a device: headphones plugged in, a Bluetooth
    /// speaker connected, another device chosen in the sound settings. The
    /// stream was opened on one device and would keep playing through it
    /// otherwise. Windows and macOS are asked; on Linux PipeWire and
    /// PulseAudio move the stream themselves, and ALSA's answer never
    /// changes, so nothing is asked there. The asking runs on its own thread
    /// because device enumeration can block the decoder.
    fn follow_default(&mut self, at_once: bool) {
        if cfg!(target_os = "linux") || self.device.is_some() {
            return;
        }
        let Some(output) = &self.output else {
            return;
        };
        let watch = self.watch.get_or_insert_with(DefaultWatch::start);
        let current = if at_once { watch.ask() } else { watch.name() };
        if current.is_some() && current != output.device_name {
            log::info!(
                "the default audio output is now {}; moving playback to it",
                current.as_deref().unwrap_or("[unknown device]")
            );
            self.output = None;
        }
    }

    fn apply_volume(&mut self) {
        let factor = self.volume.attenuation_factor() as f32;
        if let Some(output) = &self.output
            && factor != self.applied_volume
        {
            output.sink.set_volume(factor);
            self.applied_volume = factor;
        }
    }

    /// Opens the output if it is not open, or if it died since.
    fn open_if_needed(&mut self) -> Result<(), OpenError> {
        if self.output.as_ref().is_some_and(Output::failed) {
            log::warn!("the audio output stopped working; reopening it");
            self.output = None;
        }
        if self.output.is_none() {
            self.output = Some((self.open)(self.device.as_deref(), self.buffer_ms)?);
            self.applied_volume = -1.0;
        }
        Ok(())
    }

    fn ensure_open(&mut self) -> SinkResult<()> {
        self.open_if_needed().map_err(|error| {
            let message = error.to_string();
            log::error!("{message}");
            (self.on_error)(message.clone());
            SinkError::ConnectionRefused(message)
        })
    }
}

impl Sink for RodioSink {
    // librespot exits if start fails inside its playing loop; a failed write
    // pauses cleanly, so the first packet reports an unavailable device.
    fn start(&mut self) -> SinkResult<()> {
        take_precedence();
        self.follow_default(true);
        if let Err(error) = self.open_if_needed() {
            log::debug!("audio output not open at start: {error}");
            return Ok(());
        }
        self.apply_volume();
        if let Some(output) = &self.output {
            output.sink.play();
        }
        Ok(())
    }

    /// Never fails: librespot exits the process when a sink cannot stop.
    fn stop(&mut self) -> SinkResult<()> {
        if let Some(output) = &self.output {
            let deadline = Instant::now() + DRAIN_TIMEOUT;
            while !output.sink.empty() && !output.failed() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(10));
            }
            output.sink.pause();
        }
        Ok(())
    }

    fn write(&mut self, packet: AudioPacket, converter: &mut Converter) -> SinkResult<()> {
        let samples = packet
            .samples()
            .map_err(|error| SinkError::OnWrite(error.to_string()))?;
        let samples = converter.f64_to_f32(samples);
        self.follow_default(false);
        self.ensure_open()?;
        self.apply_volume();
        let Some(output) = &mut self.output else {
            return Err(SinkError::NotConnected(
                "the audio output is not open".into(),
            ));
        };
        let samples = match &mut output.resampler {
            Some(resampler) => resampler.process(&samples),
            None => samples,
        };
        output.sink.append(rodio::buffer::SamplesBuffer::new(
            NUM_CHANNELS as rodio::ChannelCount,
            output.sample_rate as rodio::SampleRate,
            samples,
        ));
        self.wait_for_room()
    }
}

impl RodioSink {
    /// Lets rodio drain a little; without this the whole track would be
    /// decoded into memory at once.
    fn wait_for_room(&mut self) -> SinkResult<()> {
        let mut stall: Option<Stall> = None;
        loop {
            let Some(output) = &self.output else {
                return Ok(());
            };
            let queued = output.sink.len();
            if queued <= QUEUE_LIMIT {
                return Ok(());
            }
            let now = Instant::now();
            let stuck = if output.failed() {
                // headphones that connect, a new default output or a device
                // that went away: move to the output to use now and carry on
                // instead of stopping the music.
                log::warn!("the audio output stopped working; reopening it");
                true
            } else {
                // a stream can also stop asking for sound without an error,
                // and then nothing would ever make room. Start it over.
                let stalled = stall
                    .get_or_insert_with(|| Stall::new(queued, now))
                    .observe(queued, now);
                if stalled {
                    log::warn!("the audio output stopped playing for {STALL:?}; opening it again");
                }
                stalled
            };
            if stuck {
                self.output = None;
                // only an output that will not open stops the music.
                self.ensure_open()?;
                self.apply_volume();
                stall = None;
                continue;
            }
            thread::sleep(QUEUE_WAIT);
        }
    }
}

/// Opens the stream at Spotify's stereo 44.1 kHz when possible, otherwise at
/// the device's own rate. The converter in `Output` handles the latter case.
/// On Windows the configured buffer is requested; other platforms keep the
/// driver's native callback period, which is safer for CoreAudio, ALSA,
/// PulseAudio, and PipeWire.
fn open_stream(
    device: &cpal::Device,
    on_error: impl FnMut(cpal::StreamError) + Send + Clone + 'static,
    buffer_ms: u32,
) -> Result<rodio::OutputStream, rodio::StreamError> {
    let supported = device
        .default_output_config()
        .map(|config| *config.buffer_size())
        .unwrap_or(cpal::SupportedBufferSize::Unknown);
    let builder = |sample_rate: u32, fixed_buffer: bool| -> Result<_, rodio::StreamError> {
        let builder = rodio::OutputStreamBuilder::from_device(device.clone())?
            .with_channels(NUM_CHANNELS as rodio::ChannelCount)
            .with_sample_rate(sample_rate as rodio::SampleRate)
            .with_error_callback(on_error.clone());
        Ok(if fixed_buffer {
            builder.with_buffer_size(engine_buffer(sample_rate, buffer_ms, supported))
        } else {
            builder
        })
    };
    let fixed_buffer = cfg!(windows);
    if let Ok(stream) = builder(SAMPLE_RATE, fixed_buffer)?.open_stream() {
        return Ok(stream);
    }
    if let Ok(config) = device.default_output_config()
        && let Ok(stream) = builder(config.sample_rate().0, fixed_buffer)?.open_stream()
    {
        return Ok(stream);
    }
    // If a driver rejects both explicit configurations, let rodio choose its
    // own supported stream rather than making playback unavailable.
    builder(SAMPLE_RATE, false)?.open_stream_or_fallback()
}

/// Keeps the decoder ahead of ordinary application work on Windows. The
/// audio callback has its own real-time scheduling; this only protects the
/// producer that keeps the bounded output queue fed.
#[cfg(windows)]
fn take_precedence() {
    use windows_sys::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL,
    };
    // SAFETY: the current thread's pseudo-handle needs no closing, and the
    // call only changes its scheduling priority.
    unsafe {
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
    }
}

#[cfg(not(windows))]
fn take_precedence() {}

/// Last default-output name, polled away from the decoder because device
/// enumeration can block on Windows driver stacks.
struct DefaultWatch(Arc<Mutex<Option<String>>>);

impl DefaultWatch {
    fn start() -> Self {
        let shared = Arc::new(Mutex::new(None));
        let weak = Arc::downgrade(&shared);
        let watching = thread::Builder::new()
            .name("audio-default-watch".into())
            .spawn(move || {
                while let Some(shared) = weak.upgrade() {
                    let name = default_output_name();
                    *shared.lock().unwrap_or_else(PoisonError::into_inner) = name;
                    drop(shared);
                    thread::sleep(DEFAULT_CHECK_INTERVAL);
                }
            });
        if let Err(error) = watching {
            log::warn!("cannot watch the default audio output: {error}");
        }
        Self(shared)
    }

    /// The answer from the last background poll.
    fn name(&self) -> Option<String> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Ask synchronously when playback starts, before the first samples go
    /// out, while subsequent polls stay off the decoder thread.
    fn ask(&self) -> Option<String> {
        let name = default_output_name();
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = name.clone();
        name
    }
}

fn default_output_name() -> Option<String> {
    cpal::default_host()
        .default_output_device()
        .and_then(|device| device.name().ok())
}

#[derive(Debug, thiserror::Error)]
enum OpenError {
    #[error("No audio output device was found. Connect or enable one, then press play again.")]
    NoDevice,
    #[error("Cannot list the audio devices: {0}")]
    Devices(#[from] cpal::DevicesError),
    #[error("Cannot open the audio output: {0}")]
    Stream(#[from] rodio::StreamError),
}

fn open_output(preferred: Option<&str>, buffer_ms: u32) -> Result<Output, OpenError> {
    let host = cpal::default_host();
    let device = match preferred.map(str::trim).filter(|name| !name.is_empty()) {
        Some(name) => {
            let chosen = host
                .output_devices()?
                .find(|device| device.name().is_ok_and(|found| found == name));
            match chosen {
                Some(device) => device,
                None => {
                    log::warn!("audio device {name:?} is not available; using the default");
                    host.default_output_device().ok_or(OpenError::NoDevice)?
                }
            }
        }
        None => host.default_output_device().ok_or(OpenError::NoDevice)?,
    };
    let device_name = device.name().ok();
    log::info!(
        "audio output: {}",
        device_name.as_deref().unwrap_or("[unknown device]")
    );

    let failed = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&failed);
    let on_error = move |error: cpal::StreamError| {
        log::error!("audio stream error: {error}");
        flag.store(true, Ordering::Relaxed);
    };
    let mut stream = open_stream(&device, on_error, buffer_ms)?;
    stream.log_on_drop(false);
    let sample_rate = stream.config().sample_rate();
    let resampler = Resampler::new(SAMPLE_RATE, sample_rate, NUM_CHANNELS as usize);
    if resampler.is_some() {
        log::info!(
            "the output runs at {sample_rate} Hz; the music is converted from {SAMPLE_RATE} Hz"
        );
    }
    let sink = rodio::Sink::connect_new(stream.mixer());
    Ok(Output {
        sink,
        _stream: stream,
        device_name,
        failed,
        sample_rate,
        resampler,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// an output whose queue keeps moving is never stuck however long the
    /// wait; one that finishes nothing for `STALL` is, and the clock starts
    /// over each time it moves.
    #[test]
    fn only_an_output_that_stops_playing_counts_as_stuck() {
        let start = Instant::now();
        let mut stall = Stall::new(20, start);
        assert!(!stall.observe(20, start + STALL / 2));
        assert!(!stall.observe(19, start + STALL), "it moved");
        assert!(!stall.observe(19, start + STALL + STALL / 2));
        assert!(stall.observe(19, start + STALL * 2), "nothing for STALL");
        assert!(!stall.observe(18, start + STALL * 3), "moving again");
    }

    /// the time a sleeping system stood still is not the output's fault:
    /// waking up starts the count again, and only an output that then
    /// finishes nothing for `STALL` is stuck.
    #[test]
    fn a_system_that_slept_is_not_a_stuck_output() {
        let start = Instant::now();
        let woke = start + Duration::from_secs(7);
        let mut stall = Stall::new(20, start);
        assert!(!stall.observe(20, start + QUEUE_WAIT));
        assert!(!stall.observe(20, woke), "asleep, not stuck");
        assert!(!stall.observe(20, woke + STALL / 2));
        assert!(stall.observe(20, woke + STALL), "stuck after waking");
    }
    use std::sync::Mutex;

    #[test]
    fn buffer_duration_scales_with_sample_rate() {
        let unknown = cpal::SupportedBufferSize::Unknown;
        assert_eq!(
            engine_buffer(44_100, 100, unknown),
            cpal::BufferSize::Fixed(4_410)
        );
        assert_eq!(
            engine_buffer(48_000, 100, unknown),
            cpal::BufferSize::Fixed(4_800)
        );
        assert_eq!(
            engine_buffer(44_100, 20, unknown),
            cpal::BufferSize::Fixed(882)
        );
    }

    #[test]
    fn buffer_duration_stays_inside_driver_range() {
        let range = cpal::SupportedBufferSize::Range {
            min: 64,
            max: 2_048,
        };
        assert_eq!(
            engine_buffer(44_100, 100, range),
            cpal::BufferSize::Fixed(2_048)
        );
        assert_eq!(
            engine_buffer(44_100, 20, range),
            cpal::BufferSize::Fixed(882)
        );
        let tiny = cpal::SupportedBufferSize::Range {
            min: 4_096,
            max: 8_192,
        };
        assert_eq!(
            engine_buffer(44_100, 20, tiny),
            cpal::BufferSize::Fixed(4_096)
        );
    }

    #[test]
    fn invalid_buffer_settings_are_clamped() {
        let unknown = cpal::SupportedBufferSize::Unknown;
        assert_eq!(
            engine_buffer(44_100, 0, unknown),
            engine_buffer(44_100, *BUFFER_MS_RANGE.start(), unknown)
        );
        assert_eq!(
            engine_buffer(44_100, 100_000, unknown),
            engine_buffer(44_100, *BUFFER_MS_RANGE.end(), unknown)
        );
    }

    /// starting without an output must not make librespot exit the process.
    #[test]
    fn starting_without_a_device_succeeds_and_the_first_packet_reports_the_error() {
        let reported: Arc<Mutex<Option<String>>> = Arc::default();
        let store = Arc::clone(&reported);
        let mut sink = RodioSink::new(
            None,
            Arc::new(move |message| *store.lock().unwrap() = Some(message)),
            Box::new(librespot_playback::mixer::NoOpVolume),
            DEFAULT_BUFFER_MS,
        );
        sink.open = |_, _| Err(OpenError::NoDevice);
        let mut converter = Converter::new(None);
        for _ in 0..2 {
            *reported.lock().unwrap() = None;
            assert!(sink.start().is_ok());
            assert!(reported.lock().unwrap().is_none());
            let packet = AudioPacket::Samples(vec![0.0; 441 * NUM_CHANNELS as usize]);
            let Err(SinkError::ConnectionRefused(message)) = sink.write(packet, &mut converter)
            else {
                panic!("the first packet must report the missing output");
            };
            assert_eq!(reported.lock().unwrap().as_deref(), Some(message.as_str()));
            assert!(message.contains("No audio output device"));
            assert!(sink.stop().is_ok());
        }
    }
}
