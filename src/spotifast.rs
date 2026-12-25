//! Spotifast desktop command.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod entrypoint;
mod runner;

fn main() -> eframe::Result<()> {
    entrypoint::run()
}
