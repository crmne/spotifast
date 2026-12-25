//! Keyboard shortcuts.

use egui::{Key, Modifiers};

use crate::app::App;
use crate::model::{Action, Dialog, Page};

/// Uses the modifier users expect on the platform where Woofer is running.
pub(super) const fn platform_shortcut(ctrl: &'static str, cmd: &'static str) -> &'static str {
    if cfg!(target_os = "macos") { cmd } else { ctrl }
}

pub(super) const SIDEBAR_SHORTCUT: &str = platform_shortcut("Ctrl+B", "Cmd+B");
pub(super) const QUIT_SHORTCUT: &str = platform_shortcut("Ctrl+Q", "Cmd+Q");
pub(super) const WINAMP_SHORTCUT: &str = platform_shortcut("Ctrl+M", "Cmd+Shift+M");

pub fn handle(app: &mut App, ctx: &egui::Context) {
    let typing = ctx.memory(|memory| memory.focused().is_some());
    let mut actions = Vec::new();
    // a plain chord also matches with shift held, so the shifted ones on the
    // same letters are taken first. q is not among them on macos, where
    // cmd+shift+q is log out.
    let shifted = Modifiers::COMMAND | Modifiers::SHIFT;
    let (open_artist, open_album) = ctx.input_mut(|input| {
        if !cfg!(target_os = "macos") && input.consume_key(shifted, Key::Q) {
            actions.push(Action::ToggleQueuePanel);
        }
        (
            input.consume_key(shifted, Key::A),
            input.consume_key(shifted, Key::B),
        )
    });
    ctx.input_mut(|input| {
        let mut key = |modifiers: Modifiers, key: Key, action: Action| {
            if input.consume_key(modifiers, key) {
                actions.push(action);
            }
        };
        key(Modifiers::COMMAND, Key::F, Action::FocusSearch);
        key(Modifiers::COMMAND, Key::B, Action::ToggleSidebar);
        key(Modifiers::COMMAND, Key::Comma, Action::Open(Page::Settings));
        key(Modifiers::COMMAND, Key::Q, Action::Quit);
        // The platform's close key also works in the borderless mini player.
        key(Modifiers::COMMAND, Key::W, Action::CloseWindow);
        // winit installs its own macOS app menu, whose Hide item owns Cmd+H
        // before the window is offered the key.
        if cfg!(target_os = "macos") {
            key(
                Modifiers::COMMAND | Modifiers::SHIFT,
                Key::H,
                Action::Open(Page::Home),
            );
        } else {
            key(Modifiers::COMMAND, Key::H, Action::Open(Page::Home));
        }
        key(Modifiers::COMMAND, Key::L, Action::Open(Page::LikedSongs));
        // Cmd+M minimises on macOS.
        if cfg!(target_os = "macos") {
            key(
                Modifiers::COMMAND | Modifiers::SHIFT,
                Key::M,
                Action::ToggleWinampWindow,
            );
        } else {
            key(Modifiers::COMMAND, Key::M, Action::ToggleWinampWindow);
        }
        key(
            Modifiers::COMMAND,
            Key::Slash,
            Action::ShowDialog(Dialog::Shortcuts),
        );
        key(Modifiers::ALT, Key::ArrowLeft, Action::Back);
        key(Modifiers::ALT, Key::ArrowRight, Action::Forward);
        key(Modifiers::COMMAND, Key::ArrowLeft, Action::Previous);
        key(Modifiers::COMMAND, Key::ArrowRight, Action::Next);
        key(Modifiers::COMMAND, Key::ArrowUp, Action::VolumeBy(5));
        key(Modifiers::COMMAND, Key::ArrowDown, Action::VolumeBy(-5));
        if cfg!(target_os = "macos") {
            key(Modifiers::COMMAND, Key::U, Action::ToggleQueuePanel);
        }
        if !typing {
            key(
                Modifiers::NONE,
                Key::Questionmark,
                Action::ShowDialog(Dialog::Shortcuts),
            );
            key(Modifiers::SHIFT, Key::ArrowLeft, Action::SeekBy(-10_000));
            key(Modifiers::SHIFT, Key::ArrowRight, Action::SeekBy(10_000));
            key(Modifiers::NONE, Key::Space, Action::TogglePlay);
            key(Modifiers::NONE, Key::M, Action::ToggleMute);
            key(Modifiers::NONE, Key::S, Action::ToggleShuffle);
            key(Modifiers::NONE, Key::R, Action::CycleRepeat);
            key(Modifiers::NONE, Key::Q, Action::ToggleQueuePanel);
            key(Modifiers::NONE, Key::L, Action::ToggleLyricsPanel);
            key(Modifiers::NONE, Key::F, Action::ToggleStage);
            key(Modifiers::NONE, Key::Slash, Action::FocusSearch);
        }
    });
    if !typing
        && ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::B))
        && let Some(now) = app.now_playing().filter(|now| !now.is_episode)
    {
        actions.push(Action::ToggleSaved(now.uri));
    }
    if let Some(now) = app.now_playing().filter(|_| open_artist || open_album) {
        if open_artist && let Some(id) = now.artists.first().and_then(|artist| artist.id.clone()) {
            actions.push(Action::Open(Page::Artist(id)));
        }
        if open_album {
            if let Some(id) = now.album_id {
                actions.push(Action::Open(Page::Album(id)));
            } else if let Some(id) = now.show_id {
                actions.push(Action::Open(Page::Show(id)));
            }
        }
    }
    app.actions.extend(actions);
    // Let browser-style mouse buttons traverse the same app history as the
    // keyboard shortcuts and navigation arrows.
    let (back, forward) = ctx.input(|input| {
        (
            input.pointer.button_pressed(egui::PointerButton::Extra1),
            input.pointer.button_pressed(egui::PointerButton::Extra2),
        )
    });
    if back {
        app.actions.push(Action::Back);
    }
    if forward {
        app.actions.push(Action::Forward);
    }
    if ctx.input(|input| input.key_pressed(Key::Escape)) {
        if app.dialog.is_some() {
            app.actions.push(Action::CloseDialog);
        } else if app.show_devices {
            app.show_devices = false;
        } else if app.stage_open {
            app.actions.push(Action::ToggleStage);
        }
    }
}

pub const SHORTCUTS: &[(&str, &str)] = &[
    ("Space", "Play or pause"),
    (
        platform_shortcut("Ctrl+←  /  Ctrl+→", "Cmd+←  /  Cmd+→"),
        "Previous or next",
    ),
    ("Shift+←  /  Shift+→", "Seek 10 seconds"),
    (
        platform_shortcut("Ctrl+↑  /  Ctrl+↓", "Cmd+↑  /  Cmd+↓"),
        "Volume up or down",
    ),
    ("M", "Mute or unmute"),
    ("B", "Like or unlike the playing song"),
    ("S", "Toggle shuffle"),
    ("R", "Cycle repeat"),
    ("Q", "Show the queue"),
    ("L", "Show the lyrics"),
    ("F", "Full-screen player"),
    (platform_shortcut("Ctrl+F  or  /", "Cmd+F  or  /"), "Search"),
    (SIDEBAR_SHORTCUT, "Show or hide the sidebar"),
    ("Alt+←  /  Alt+→", "Back or forward"),
    (platform_shortcut("Ctrl+H", "Cmd+Shift+H"), "Home"),
    (platform_shortcut("Ctrl+L", "Cmd+L"), "Liked Songs"),
    (
        platform_shortcut("Ctrl+Shift+A", "Cmd+Shift+A"),
        "Go to the playing artist",
    ),
    (
        platform_shortcut("Ctrl+Shift+B", "Cmd+Shift+B"),
        "Go to the playing album",
    ),
    (WINAMP_SHORTCUT, "Winamp mini player"),
    (platform_shortcut("Ctrl+,", "Cmd+,"), "Settings"),
    (
        platform_shortcut("Ctrl+/ or ?", "Cmd+/ or ?"),
        "Keyboard shortcuts",
    ),
    (platform_shortcut("Ctrl+W", "Cmd+W"), "Close the window"),
    (QUIT_SHORTCUT, "Quit"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::AppOptions;
    use crate::paths::AppDirs;
    use crate::settings::Settings;

    #[test]
    fn shortcut_constants_name_the_platform_modifier() {
        let expected = if cfg!(target_os = "macos") {
            ["Cmd+B", "Cmd+Q", "Cmd+Shift+M"]
        } else {
            ["Ctrl+B", "Ctrl+Q", "Ctrl+M"]
        };
        assert_eq!([SIDEBAR_SHORTCUT, QUIT_SHORTCUT, WINAMP_SHORTCUT], expected);
    }

    #[test]
    fn shortcut_dialog_never_names_the_other_command_modifier() {
        let other = if cfg!(target_os = "macos") {
            "Ctrl+"
        } else {
            "Cmd+"
        };
        for (keys, _) in SHORTCUTS {
            assert!(!keys.contains(other), "wrong modifier in {keys}");
        }
    }

    #[test]
    fn shortcut_dialog_names_platform_reserved_alternatives() {
        let label = |description| {
            SHORTCUTS
                .iter()
                .find(|(_, candidate)| *candidate == description)
                .map(|(keys, _)| *keys)
                .unwrap()
        };
        if cfg!(target_os = "macos") {
            assert_eq!(label("Home"), "Cmd+Shift+H");
            assert_eq!(label("Winamp mini player"), "Cmd+Shift+M");
        } else {
            assert_eq!(label("Home"), "Ctrl+H");
            assert_eq!(label("Winamp mini player"), "Ctrl+M");
        }
    }

    #[test]
    fn b_toggles_the_playing_song_in_liked_songs() {
        let root =
            std::env::temp_dir().join(format!("woofer-like-shortcut-test-{}", std::process::id()));
        let dirs = AppDirs {
            config: root.join("config"),
            state: root.join("state"),
            cache: root.join("cache"),
        };
        let mut app = App::new(
            &crate::backend::Waker::default(),
            dirs,
            Settings::default(),
            AppOptions {
                media_controls: false,
                tray: false,
            },
        );
        crate::demo::populate(&mut app);

        let ctx = egui::Context::default();
        let input = egui::RawInput {
            events: vec![egui::Event::Key {
                key: Key::B,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |_ui| handle(&mut app, &ctx));
        output.textures_delta.clear();

        assert!(matches!(
            app.actions.as_slice(),
            [Action::ToggleSaved(uri)] if uri == "spotify:track:trk0"
        ));
        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn command_w_requests_a_window_close() {
        let root =
            std::env::temp_dir().join(format!("woofer-close-shortcut-test-{}", std::process::id()));
        let dirs = AppDirs {
            config: root.join("config"),
            state: root.join("state"),
            cache: root.join("cache"),
        };
        let mut app = App::new(
            &crate::backend::Waker::default(),
            dirs,
            Settings::default(),
            AppOptions {
                media_controls: false,
                tray: false,
            },
        );
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            events: vec![egui::Event::Key {
                key: Key::W,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::COMMAND,
            }],
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |_ui| handle(&mut app, &ctx));
        output.textures_delta.clear();

        assert!(matches!(app.actions.as_slice(), [Action::CloseWindow]));
        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(root);
    }

    /// ctrl+q matches ctrl+shift+q too, so the order the chords are read in
    /// decides whether the queue opens or the app quits.
    #[test]
    fn shifted_chords_win_over_the_plain_ones() {
        let root =
            std::env::temp_dir().join(format!("woofer-shifted-chord-test-{}", std::process::id()));
        let dirs = AppDirs {
            config: root.join("config"),
            state: root.join("state"),
            cache: root.join("cache"),
        };
        let mut app = App::new(
            &crate::backend::Waker::default(),
            dirs,
            Settings::default(),
            AppOptions {
                media_controls: false,
                tray: false,
            },
        );
        crate::demo::populate(&mut app);
        let ctx = egui::Context::default();
        let mut press = |key| {
            let input = egui::RawInput {
                events: vec![egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::COMMAND | Modifiers::SHIFT,
                }],
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |_ui| handle(&mut app, &ctx));
            output.textures_delta.clear();
            std::mem::take(&mut app.actions)
        };

        if !cfg!(target_os = "macos") {
            assert!(matches!(
                press(Key::Q).as_slice(),
                [Action::ToggleQueuePanel]
            ));
        }
        assert!(matches!(
            press(Key::B).as_slice(),
            [Action::Open(Page::Album(_))]
        ));
        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(root);
    }
}
