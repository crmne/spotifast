//! Spotifast's core for Android. Everything under `#[path]` is the desktop
//! app's own source; the modules beside this file stand in for the desktop
//! services those sources name (audio output, credential store, catalogs).
#![allow(dead_code, unused_imports)]

#[path = "../../../src/api/mod.rs"]
pub mod api;
#[path = "../../../src/auth.rs"]
pub mod auth;
#[path = "../../../src/eq.rs"]
pub mod eq;
#[path = "../../../src/limiter.rs"]
pub mod limiter;
#[path = "../../../src/link.rs"]
pub mod link;
#[path = "../../../src/lyrics.rs"]
pub mod lyrics;
#[path = "../../../src/made_for_you.rs"]
pub mod made_for_you;
#[path = "../../../src/player.rs"]
pub mod player;
#[path = "../../../src/prerelease.rs"]
pub mod prerelease;
#[path = "../../../src/session_reads.rs"]
pub mod session_reads;
#[path = "../../../src/vis.rs"]
pub mod vis;

pub mod backend;
pub mod catalog;
pub mod credentials;
pub mod demo;
pub mod device_auth;
pub mod host;
pub mod http;
pub mod i18n;
pub mod items;
#[cfg(target_os = "android")]
mod jni_bridge;
pub mod settings;
pub mod setup;
pub mod sink;
pub mod util;

/// The limit `api::client` checks a cover upload against. The TV uploads none.
pub mod playlist_cover {
    pub const MAX_PAYLOAD: usize = 256_000;
}
