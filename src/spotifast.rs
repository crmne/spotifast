//! Spotifast desktop command.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod entrypoint;

fn main() -> eframe::Result<()> {
    if spotifast::soloist::captured() {
        return Ok(());
    }
    entrypoint::run()
}
