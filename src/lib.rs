//! Woofer's internals, exposed so diagnostics and tests can reach them.

pub mod api;
pub mod app;
pub mod artist_overview;
pub mod auth;
pub mod backend;
pub mod bidi;
#[cfg(any(test, feature = "demo"))]
pub mod demo;
#[cfg(any(test, feature = "demo"))]
mod demo_records;
pub mod eq;
pub mod images;
pub mod limiter;
pub mod lyrics;
#[cfg(target_os = "macos")]
pub mod mac_menu;
pub mod media;
#[cfg(target_os = "linux")]
#[path = "mpris.rs"]
pub mod media_controls;
#[cfg(not(target_os = "linux"))]
#[path = "media_native.rs"]
pub mod media_controls;
pub mod model;
pub mod opener;
pub mod paths;
pub mod player;
pub mod plugins;
pub mod resample;
pub mod settings;
pub mod single_instance;
pub mod sink;
pub mod skin;
pub mod system_fonts;
pub mod theme;
pub mod translate;
#[cfg(target_os = "linux")]
pub mod tray;
#[cfg(not(target_os = "linux"))]
#[path = "tray_native.rs"]
pub mod tray;
pub mod ui;
pub mod updates;
pub mod util;
pub mod vis;
pub mod winamp;
pub mod zeroconf;
