use std::borrow::Cow;

use egui::{Align, CornerRadius, Frame, Layout, Margin, RichText, Stroke};

use crate::app::App;
use crate::homebrew::{Failure, Progress};
use crate::i18n::{Locale, gettext};
use crate::model::Action;
use crate::theme::{self, Icon};
use crate::updates::{DownloadState, Manager, Origin, Route};

pub fn show(app: &mut App, ctx: &egui::Context) {
    if !app.show_update {
        return;
    }
    let Some(release) = app.update.clone() else {
        app.show_update = false;
        return;
    };
    let palette = app.palette;
    let locale = app.locale;
    let title = gettext(locale, "Update Spotifast");
    let mut close = ctx.input(|input| input.key_pressed(egui::Key::Escape));
    let frame = Frame::new()
        .fill(palette.overlay)
        .stroke(Stroke::new(1.0, palette.outline))
        .corner_radius(CornerRadius::same(theme::RADIUS + 4))
        .inner_margin(Margin::same(24))
        .shadow(egui::epaint::Shadow {
            offset: [0, 10],
            blur: 40,
            spread: 0,
            color: palette.shadow,
        });
    egui::Window::new(title.as_ref())
        .id(egui::Id::unique("spotifast-update"))
        .title_bar(false)
        .resizable(false)
        .auto_sized()
        .frame(frame)
        .default_width(420.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ctx, |ui| {
            ui.set_width(420.0_f32.min((ctx.content_rect().width() - 64.0).max(240.0)));
            ui.horizontal(|ui| {
                theme::text(ui, title.as_ref(), theme::bold(20.0), palette.text);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    close |= theme::icon_button(
                        ui,
                        Icon::X,
                        18.0,
                        palette.secondary,
                        palette.text,
                        &gettext(locale, "Close update"),
                    )
                    .clicked();
                });
            });
            ui.add_space(4.0);
            theme::text(
                ui,
                format!("{} → {}", env!("CARGO_PKG_VERSION"), release.version),
                theme::regular(14.0),
                palette.secondary,
            );
            ui.add_space(20.0);
            let mut action = None;
            let mut release_link = gettext(locale, "Release notes");
            let mut release_url = release.url.clone();
            match &app.update_download {
                DownloadState::Downloading { received, total } => {
                    let checking = *total > 0 && received == total;
                    theme::text(
                        ui,
                        if checking {
                            gettext(locale, "Checking download…")
                        } else {
                            gettext(locale, "Downloading update…")
                        },
                        theme::medium(14.0),
                        palette.text,
                    );
                    ui.add_space(8.0);
                    if *total > 0 {
                        ui.add(
                            egui::ProgressBar::new(*received as f32 / *total as f32)
                                .fill(palette.accent)
                                .desired_height(6.0),
                        );
                        ui.add_space(6.0);
                        theme::text(
                            ui,
                            // Translators: {received} and {total} are sizes in megabytes, such as 12.5.
                            gettext(locale, "{received} of {total} MB")
                                .replace(
                                    "{received}",
                                    &format!("{:.1}", *received as f64 / 1_000_000.0),
                                )
                                .replace("{total}", &format!("{:.1}", *total as f64 / 1_000_000.0)),
                            theme::regular(12.0),
                            palette.secondary,
                        );
                    } else {
                        theme::spinner(ui, 16.0, palette.accent);
                    }
                }
                DownloadState::Ready(_) => {
                    theme::text(
                        ui,
                        gettext(locale, "Ready to install"),
                        theme::semibold(14.0),
                        palette.text,
                    );
                    ui.add_space(6.0);
                    restart_warning(ui, locale, palette.secondary);
                    if app.update_offer() == Some(crate::updates::Offer::Automatic) {
                        ui.add_space(6.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new(gettext(
                                    locale,
                                    "If you don't restart now, it installs the next time Spotifast starts.",
                                ))
                                .font(theme::regular(14.0))
                                .color(palette.secondary),
                            )
                            .wrap(),
                        );
                    }
                    action = Some((gettext(locale, "Restart to update"), Action::InstallUpdate));
                }
                DownloadState::Installing => {
                    ui.horizontal(|ui| {
                        theme::spinner(ui, 16.0, palette.accent);
                        theme::text(
                            ui,
                            gettext(locale, "Preparing to restart…"),
                            theme::regular(14.0),
                            palette.text,
                        );
                    });
                }
                DownloadState::Idle | DownloadState::Failed(_) | _ => {
                    if let DownloadState::Failed(error) = &app.update_download {
                        ui.add(
                            egui::Label::new(
                                RichText::new(error)
                                    .font(theme::regular(14.0))
                                    .color(palette.danger),
                            )
                            .wrap(),
                        );
                        ui.add_space(8.0);
                    }
                    if let Progress::Failed(failure) = &app.homebrew_update {
                        let failure = match failure {
                            // Translators: {version} is a version number such as 1.4.0.
                            Failure::NotYet => gettext(
                                locale,
                                "Homebrew doesn't have version {version} yet. Try again later.",
                            )
                            .replace("{version}", &release.version),
                            // Translators: {error} is an error message.
                            Failure::Error(error) => {
                                gettext(locale, "Homebrew couldn't update Spotifast: {error}")
                                    .replace("{error}", error)
                            }
                        };
                        ui.add(
                            egui::Label::new(
                                RichText::new(failure)
                                    .font(theme::regular(14.0))
                                    .color(palette.danger),
                            )
                            .wrap(),
                        );
                        ui.add_space(8.0);
                    }
                    match &app.update_support {
                        None => {
                            theme::spinner(ui, 16.0, palette.accent);
                        }
                        Some(Err(_)) if app.homebrew_update == Progress::Running => {
                            ui.horizontal(|ui| {
                                theme::spinner(ui, 16.0, palette.accent);
                                theme::text(
                                    ui,
                                    gettext(locale, "Updating with Homebrew…"),
                                    theme::medium(14.0),
                                    palette.text,
                                );
                            });
                            ui.add_space(6.0);
                            restart_warning(ui, locale, palette.secondary);
                        }
                        Some(Err(notice)) => {
                            let how = notice
                                .route
                                .as_ref()
                                .and_then(|route| how(route, locale))
                                .unwrap_or_else(|| notice.reason.clone().into());
                            ui.add(
                                egui::Label::new(
                                    RichText::new(how.as_ref())
                                        .font(theme::regular(14.0))
                                        .color(palette.secondary),
                                )
                                .wrap(),
                            );
                            let command = notice.route.as_ref().and_then(Route::command);
                            if let Some(command) = command {
                                ui.add_space(8.0);
                                crate::ui::widgets::copyable_text(
                                    ui,
                                    &palette,
                                    locale,
                                    egui::Id::unique("spotifast-update-command"),
                                    command,
                                    12.5,
                                    crate::ui::widgets::CopyFit::OneLine,
                                );
                            }
                            if notice.route.as_ref().is_some_and(Route::runs_here) {
                                ui.add_space(8.0);
                                restart_warning(ui, locale, palette.secondary);
                                action = Some((
                                    gettext(locale, "Update with Homebrew"),
                                    Action::UpdateWithHomebrew,
                                ));
                            }
                            // A package manager's copy reads the notes; one
                            // that needs a file, or says only why it can't
                            // update, downloads it from GitHub.
                            match notice.route.as_ref().and_then(Route::download) {
                                Some(file) => {
                                    release_link = gettext(locale, "Download from GitHub");
                                    release_url = file.to_owned();
                                }
                                None if notice.route.is_none() => {
                                    release_link = gettext(locale, "Download from GitHub");
                                }
                                None => {}
                            }
                        }
                        Some(Ok(_)) => {
                            action = Some((
                                if matches!(app.update_download, DownloadState::Failed(_)) {
                                    gettext(locale, "Retry download")
                                } else {
                                    gettext(locale, "Download update")
                                },
                                Action::DownloadUpdate,
                            ));
                        }
                    }
                }
            }
            ui.add_space(16.0);
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if let Some((label, action)) = action
                        && theme::pill_button(ui, &palette, &label, true).clicked()
                    {
                        app.actions.push(action);
                    }
                    ui.add_space(8.0);
                    ui.add(egui::Hyperlink::from_label_and_url(
                        RichText::new(release_link)
                            .font(theme::medium(13.0))
                            .color(palette.secondary),
                        &release_url,
                    ));
                });
            });
        });
    if close {
        app.show_update = false;
    }
}

fn restart_warning(ui: &mut egui::Ui, locale: Locale, color: egui::Color32) {
    ui.add(
        egui::Label::new(
            RichText::new(gettext(
                locale,
                "Music playing on this computer will stop when Spotifast restarts.",
            ))
            .font(theme::regular(14.0))
            .color(color),
        )
        .wrap(),
    );
}

/// How a copy that can't update itself was installed, and what to do with
/// the command below it. `None` for a package manager this window has no
/// words for: it shows fastframe-update's reason instead.
fn how(route: &Route, locale: Locale) -> Option<Cow<'static, str>> {
    let managed = |name: &str, command: bool| {
        if command {
            gettext(
                locale,
                // Translators: {manager} is a package manager such as Homebrew, dnf or Nix. A command to copy follows.
                "Installed with {manager}. Update it with this command:",
            )
        } else {
            gettext(
                locale,
                // Translators: {manager} is a package manager such as Nix.
                "Installed with {manager}. Update it the way you installed it.",
            )
        }
        .replace("{manager}", name)
        .into()
    };
    Some(match route {
        Route::Managed { manager, command } => {
            let name = match manager {
                Manager::Aur if command.is_some() => {
                    return Some(gettext(
                        locale,
                        // Translators: the AUR is the Arch User Repository. A command to copy follows.
                        "Installed from the AUR. Update it with this command:",
                    ));
                }
                Manager::Aur | Manager::Pacman => "pacman",
                Manager::Apt => "apt",
                Manager::Dnf => "dnf",
                Manager::Zypper => "zypper",
                Manager::HomebrewCask => {
                    return Some(gettext(
                        locale,
                        // Translators: a button that updates, "Update with Homebrew", and a command to copy follow.
                        "Installed with Homebrew. Update it here, or with this command:",
                    ));
                }
                Manager::Homebrew => "Homebrew",
                Manager::Snap => "Snap",
                Manager::Nix => "Nix",
                Manager::Cargo => "Cargo",
                _ => return None,
            };
            managed(name, command.is_some())
        }
        Route::Repository { from: Origin::Copr } => gettext(
            locale,
            // Translators: COPR is Fedora's community package service. A command to copy follows.
            "Installed from the Fedora COPR, which no longer gets new versions. Move to Spotifast's package repository with this command:",
        ),
        Route::Repository {
            from: Origin::Download,
        } => gettext(
            locale,
            // Translators: a command to copy follows.
            "Installed from a downloaded package. Add Spotifast's package repository, which updates it with the rest of your system, with this command:",
        ),
        Route::FlatpakBundle { .. } => gettext(
            locale,
            // Translators: a command to copy follows.
            "Installed from a Flatpak bundle. Download the new one, then install it with this command:",
        ),
    })
}
