//! What the core asks of the platform: audio output, sealed storage and a way
//! back to the interface. Kotlin implements it over JNI, tests in memory.

use std::sync::{Arc, OnceLock};

pub trait Host: Send + Sync {
    /// Answers the request `id` with JSON, or with an error message.
    fn reply(&self, id: i64, ok: bool, body: &str);
    fn event(&self, json: &str);

    fn secret_save(&self, name: &str, value: &[u8]) -> bool;
    fn secret_load(&self, name: &str) -> Option<Vec<u8>>;
    fn secret_delete(&self, name: &str);

    /// Queues interleaved 44.1 kHz stereo, waiting for room. False when the
    /// output is gone.
    fn audio_write(&self, samples: &[i16]) -> bool;
    fn audio_play(&self);
    fn audio_pause(&self);
    /// Drops what is queued and keeps going.
    fn audio_flush(&self);
}

static HOST: OnceLock<Arc<dyn Host>> = OnceLock::new();

/// Installs the platform. The first one stays.
pub fn install(host: Arc<dyn Host>) {
    let _ = HOST.set(host);
}

pub fn host() -> Option<&'static Arc<dyn Host>> {
    HOST.get()
}
