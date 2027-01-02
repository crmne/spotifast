//! The Android end of the audio path, with the interface `player.rs` and
//! `vis.rs` expect of the desktop's `sink.rs`. Sound goes to an AudioTrack
//! on the Kotlin side, which blocks while its buffer is full.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use librespot_playback::audio_backend::{Sink, SinkError, SinkResult};
use librespot_playback::convert::Converter;
use librespot_playback::decoder::AudioPacket;
use librespot_playback::mixer::VolumeGetter;
use librespot_playback::player::PlayerEvent;
use librespot_playback::{NUM_CHANNELS, SAMPLE_RATE};

use crate::host::host;

pub type ErrorHook = Arc<dyn Fn(String) + Send + Sync>;
pub type DeviceHook = Arc<dyn Fn(String, DeviceId) + Send + Sync>;

/// Named by the shared engine; Android routes sound itself.
pub struct DeviceId(String);

impl DeviceId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Coordinates an explicit track change or a seek with the audio thread, as
/// the desktop's does: what is queued is dropped at once, and packets of the
/// song being left are discarded until its replacement is loaded.
pub struct AudioControl {
    waiting_for_track: AtomicBool,
    reset_output: AtomicBool,
    reset_processing: AtomicBool,
    output_busy: AtomicBool,
}

impl AudioControl {
    pub fn new(_buffer_ms: u32) -> Arc<Self> {
        Arc::new(Self {
            waiting_for_track: AtomicBool::new(false),
            reset_output: AtomicBool::new(false),
            reset_processing: AtomicBool::new(false),
            output_busy: AtomicBool::new(false),
        })
    }

    pub(crate) fn handle_player_event(&self, event: &PlayerEvent) {
        match event {
            PlayerEvent::TrackChanged { .. } => self.track_changed(),
            PlayerEvent::Seeked { .. } => {
                self.discard();
                self.track_changed();
            }
            PlayerEvent::Stopped { .. } => self.stopped(),
            _ => {}
        }
    }

    fn discard(&self) {
        if let Some(host) = host() {
            host.audio_flush();
        }
        self.reset_output.store(true, Ordering::SeqCst);
        self.reset_processing.store(true, Ordering::SeqCst);
    }

    pub fn interrupt(&self) {
        if !self.waiting_for_track.swap(true, Ordering::SeqCst) {
            self.discard();
        }
    }

    pub fn track_changed(&self) {
        self.waiting_for_track.store(false, Ordering::SeqCst);
    }

    pub fn stopped(&self) {
        self.waiting_for_track.store(false, Ordering::SeqCst);
    }

    pub fn output_busy(&self) -> bool {
        self.output_busy.load(Ordering::SeqCst)
    }

    fn waiting_for_track(&self) -> bool {
        self.waiting_for_track.load(Ordering::SeqCst)
    }

    pub(crate) fn take_processing_reset(&self) -> bool {
        !self.waiting_for_track() && self.reset_processing.swap(false, Ordering::SeqCst)
    }
}

/// Keeps the name the shared engine uses for its output.
pub struct RodioSink {
    on_error: ErrorHook,
    volume: Box<dyn VolumeGetter + Send>,
    gain: f64,
    control: Arc<AudioControl>,
    out: Vec<i16>,
}

impl RodioSink {
    pub fn new(
        _device: Option<String>,
        on_error: ErrorHook,
        volume: Box<dyn VolumeGetter + Send>,
        _buffer_ms: u32,
        control: Arc<AudioControl>,
    ) -> Self {
        let gain = volume.attenuation_factor();
        Self {
            on_error,
            volume,
            gain,
            control,
            out: Vec::new(),
        }
    }

    pub fn on_device(self, _hook: DeviceHook) -> Self {
        self
    }
}

/// Applies a volume moving from `from` to `to` across `samples`, so a change
/// never clicks, and converts to the 16 bits every AudioTrack takes.
pub fn render(samples: &[f64], from: f64, to: f64, out: &mut Vec<i16>) {
    out.clear();
    let channels = NUM_CHANNELS as usize;
    let frames = (samples.len() / channels).max(1) as f64;
    out.extend(samples.iter().enumerate().map(|(index, sample)| {
        let gain = from + (to - from) * ((index / channels) as f64 / frames);
        (sample * gain * 32_767.0)
            .round()
            .clamp(-32_768.0, 32_767.0) as i16
    }));
}

impl Sink for RodioSink {
    fn start(&mut self) -> SinkResult<()> {
        if let Some(host) = host() {
            host.audio_play();
        }
        Ok(())
    }

    /// Never fails: librespot exits the process when a sink cannot stop.
    fn stop(&mut self) -> SinkResult<()> {
        if let Some(host) = host() {
            host.audio_pause();
        }
        Ok(())
    }

    fn write(&mut self, packet: AudioPacket, _: &mut Converter) -> SinkResult<()> {
        let samples = packet
            .samples()
            .map_err(|error| SinkError::OnWrite(error.to_string()))?;
        if self.control.waiting_for_track() {
            // Discarded at the pace it would have played: without that
            // back-pressure a cached song races to its end, and its end
            // event skips the song just chosen.
            let frames = samples.len() / NUM_CHANNELS as usize;
            std::thread::sleep(Duration::from_secs_f64(frames as f64 / SAMPLE_RATE as f64));
            return Ok(());
        }
        let Some(host) = host() else {
            return Err(SinkError::NotConnected("no audio output".into()));
        };
        if self.control.reset_output.swap(false, Ordering::SeqCst) {
            host.audio_flush();
        }
        let gain = self.volume.attenuation_factor();
        render(samples, self.gain, gain, &mut self.out);
        self.gain = gain;
        self.control.output_busy.store(true, Ordering::SeqCst);
        let written = host.audio_write(&self.out);
        self.control.output_busy.store(false, Ordering::SeqCst);
        if written {
            return Ok(());
        }
        let message = "The TV's audio output stopped working".to_string();
        (self.on_error)(message.clone());
        Err(SinkError::OnWrite(message))
    }
}
