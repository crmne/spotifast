//! A newer release: the dialog that tells about it, and the quiet signs
//! that lead there.

use egui::{Align, Color32, CornerRadius, Frame, Layout, Margin, Rect, Sense, Stroke, pos2, vec2};

use super::widgets;
use crate::app::App;
use crate::model::{Action, Dialog};
use crate::theme::{self, Icon, Palette};
use crate::updates::install::Stage;
use crate::updates::{Install, Note, Release};

/// Runs the banner out to the dialog's own edge.
const MARGIN: f32 = 24.0;

/// The dialog's contents. Its size holds while the update goes through its
/// stages; only the foot changes.
pub fn dialog(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let Some(release) = app.update.clone() else {
        app.actions.push(Action::CloseDialog);
        return;
    };
    banner(ui, &palette, &release);
    ui.add_space(16.0);
    let lines = crate::updates::notes(&release.notes);
    let room = (ui.ctx().content_rect().height() - 390.0).clamp(80.0, 300.0);
    let list = egui::ScrollArea::vertical()
        .max_height(room)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.set_width(ui.available_width() - 10.0);
            if lines.is_empty() {
                paragraph(ui, &palette, "The release page has the details.");
            }
            for line in &lines {
                note(ui, &palette, line);
            }
        });
    // what goes on below dissolves at the edge until the end is reached.
    let left = list.content_size.y - list.inner_rect.height() - list.state.offset.y;
    let ground = palette
        .overlay
        .gamma_multiply((left / 24.0).clamp(0.0, 1.0));
    let mut edge = list.inner_rect;
    edge.min.y = edge.max.y - 28.0;
    // clear of the scroll bar.
    edge.max.x -= 10.0;
    widgets::paint_melt(ui.painter(), edge, ground, widgets::Melt::Down);
    ui.add_space(18.0);
    foot(app, ui, &release);
}

/// The version over a print drawn from its number, so no two releases look
/// the same.
fn banner(ui: &mut egui::Ui, palette: &Palette, release: &Release) {
    let (slot, _) = ui.allocate_exact_size(vec2(ui.available_width(), 92.0), Sense::hover());
    let face = Rect::from_min_max(
        slot.min - vec2(MARGIN, MARGIN),
        pos2(slot.right() + MARGIN, slot.bottom()),
    );
    // the dialog clips to its own padding, which the print runs through.
    let painter = ui
        .painter()
        .with_clip_rect(face.intersect(ui.ctx().content_rect()));
    theme::paint_print(
        &painter,
        face.shrink2(vec2(1.0, 1.0)),
        f32::from(theme::RADIUS_PANE + 3),
        &release.version,
        palette.print_ink().gamma_multiply(1.6),
        8.0,
        |_, y| 1.15 - y * 1.25,
    );
    let title = format!("Woofer {}", release.version);
    let title = theme::title_galley(&painter, &title, 34.0, palette.text, slot.width(), 1);
    let at = pos2(slot.left(), slot.bottom() - 22.0 - title.size().y);
    painter.galley(at, title, palette.text);
    painter.text(
        slot.left_bottom(),
        egui::Align2::LEFT_BOTTOM,
        format!("You have {}", crate::updates::CURRENT),
        theme::regular(14.0),
        palette.secondary,
    );
}

fn note(ui: &mut egui::Ui, palette: &Palette, line: &Note) {
    match line {
        Note::Heading(text) => {
            ui.add_space(8.0);
            theme::text(ui, text, theme::semibold(15.5), palette.text);
            ui.add_space(2.0);
        }
        Note::Bullet(text) => {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                let (dot, _) = ui.allocate_exact_size(vec2(16.0, 19.0), Sense::hover());
                let center = pos2(dot.left() + 4.0, dot.center().y);
                ui.painter().circle_filled(center, 2.0, palette.accent);
                paragraph(ui, palette, text);
            });
            ui.add_space(3.0);
        }
        Note::Text(text) => {
            paragraph(ui, palette, text);
            ui.add_space(6.0);
        }
    }
}

fn paragraph(ui: &mut egui::Ui, palette: &Palette, text: &str) {
    let text = egui::RichText::new(text)
        .font(theme::regular(14.0))
        .color(palette.secondary);
    ui.add(egui::Label::new(text).wrap());
}

/// What there is to do, or how far it has come.
fn foot(app: &mut App, ui: &mut egui::Ui, release: &Release) {
    let palette = app.palette;
    let install = app.updater.install().clone();
    match app.updater.stage() {
        Stage::Idle if release.package.is_none() => by_hand(app, ui, &install, release),
        Stage::Idle => {
            let hint = "Your music plays on until Woofer restarts.";
            actions(app, ui, hint, palette.secondary, |app, ui| {
                if theme::pill_button(ui, &palette, "Update and restart", true).clicked() {
                    app.actions.push(Action::InstallUpdate);
                }
                not_now(app, ui, "Not now");
            });
        }
        Stage::Downloading(received) => {
            let size = release.package.as_ref().map_or(0, |package| package.size);
            progress(ui, &palette, received as f32 / size.max(1) as f32);
            let status = format!("{} of {} MB", megabytes(received), megabytes(size));
            actions(app, ui, "", palette.secondary, |app, ui| {
                if theme::pill_button(ui, &palette, "Cancel", false).clicked() {
                    app.actions.push(Action::CancelUpdate);
                }
                beside(ui, &palette, &status);
            });
        }
        Stage::Installing | Stage::Ready => {
            progress(ui, &palette, 1.0);
            actions(app, ui, "", palette.secondary, |_, ui| {
                theme::spinner(ui, 18.0, palette.accent);
                beside(ui, &palette, "Installing. Woofer restarts in a moment.");
            });
        }
        Stage::Failed(why) => {
            let hint = format!("{why} This version still works.");
            actions(app, ui, &hint, palette.danger, |app, ui| {
                if theme::pill_button(ui, &palette, "Try again", true).clicked() {
                    app.actions.push(Action::InstallUpdate);
                }
                if theme::pill_button(ui, &palette, "Release page", false).clicked() {
                    app.actions.push(Action::OpenUrl(release.url.clone()));
                }
            });
        }
    }
}

/// A copy something else looks after: say what does, and help with that.
fn by_hand(app: &mut App, ui: &mut egui::Ui, install: &Install, release: &Release) {
    const BREW: &str = "brew upgrade --cask woofer";
    let palette = app.palette;
    let hint = match install {
        Install::Homebrew => "Homebrew installed this copy. Update it in a terminal:",
        Install::PackageManager => {
            "Your package manager installed this copy, so update it from there."
        }
        // the release has no file for this copy, or not yet.
        _ => "Download it from the release page and put it in place of this copy.",
    };
    let brewed = *install == Install::Homebrew;
    if brewed {
        paragraph(ui, &palette, hint);
        ui.add_space(8.0);
        Frame::new()
            .fill(palette.surface)
            .corner_radius(CornerRadius::same(theme::RADIUS))
            .inner_margin(Margin::symmetric(14, 11))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let text = egui::RichText::new(BREW)
                    .monospace()
                    .size(13.0)
                    .color(palette.text);
                ui.add(egui::Label::new(text).selectable(true));
            });
        ui.add_space(14.0);
    }
    let hint = if brewed { "" } else { hint };
    actions(app, ui, hint, palette.secondary, |app, ui| {
        if brewed {
            if theme::pill_button(ui, &palette, "Copy command", true).clicked() {
                ui.ctx().copy_text(BREW.into());
                app.toast("Copied");
            }
        } else if theme::pill_button(ui, &palette, "Open release page", true).clicked() {
            app.actions.push(Action::OpenUrl(release.url.clone()));
        }
        not_now(app, ui, "Close");
    });
}

fn not_now(app: &mut App, ui: &mut egui::Ui, label: &str) {
    if theme::pill_button(ui, &app.palette, label, false).clicked() {
        app.actions.push(Action::CloseDialog);
    }
}

/// A line of explanation with the buttons under it, from the right.
fn actions(
    app: &mut App,
    ui: &mut egui::Ui,
    hint: &str,
    ink: Color32,
    buttons: impl FnOnce(&mut App, &mut egui::Ui),
) {
    if !hint.is_empty() {
        let text = egui::RichText::new(hint)
            .font(theme::regular(13.0))
            .color(ink);
        ui.add(egui::Label::new(text).wrap());
        ui.add_space(14.0);
    }
    let row = vec2(ui.available_width(), 36.0);
    ui.allocate_ui_with_layout(row, Layout::right_to_left(Align::Center), |ui| {
        buttons(app, ui);
    });
}

/// A status at the left end of the button row.
fn beside(ui: &mut egui::Ui, palette: &Palette, status: &str) {
    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
        theme::text(ui, status, theme::regular(13.0), palette.secondary);
    });
}

/// The player's own line: a wave as far as the download has come, a flat
/// rail after it. As tall as the line of text it stands in for.
fn progress(ui: &mut egui::Ui, palette: &Palette, share: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 17.0), Sense::hover());
    let share = ui
        .ctx()
        .animate_value_with_time(ui.id().with("share"), share.clamp(0.0, 1.0), 0.2);
    let (y, head) = (rect.center().y, rect.left() + rect.width() * share);
    let rail = Rect::from_min_max(
        pos2((head + 5.0).min(rect.right()), y - 1.5),
        pos2(rect.right(), y + 1.5),
    );
    let painter = ui.painter();
    painter.rect_filled(rail, 1.5, palette.accent.gamma_multiply(0.24));
    let done = head - rect.left();
    if done > 1.0 {
        let steps = (done / 2.0).ceil() as usize;
        let points = (0..=steps)
            .map(|step| {
                let along = done * step as f32 / steps as f32;
                let ease = (along.min(done - along) / 12.0).min(1.0);
                let turn = along / 17.0 * std::f32::consts::TAU;
                pos2(rect.left() + along, y + turn.sin() * 3.4 * ease)
            })
            .collect();
        painter.add(egui::Shape::line(points, Stroke::new(3.0, palette.accent)));
    }
    ui.add_space(14.0);
}

fn megabytes(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / 1e6)
}

/// The mark on the account button: a dot while a release waits, an arc that
/// closes while it downloads.
pub fn badge(app: &App, ui: &egui::Ui, face: Rect) {
    let palette = app.palette;
    let Some(release) = &app.update else {
        return;
    };
    if let Stage::Downloading(received) = app.updater.stage() {
        let size = release.package.as_ref().map_or(1, |package| package.size);
        let share = received as f32 / size.max(1) as f32;
        let points = (0..=48)
            .map(|step| {
                let turn = std::f32::consts::TAU * (share * step as f32 / 48.0 - 0.25);
                face.center() + vec2(turn.cos(), turn.sin()) * (face.width() / 2.0 + 2.5)
            })
            .collect();
        ui.painter()
            .add(egui::Shape::line(points, Stroke::new(2.5, palette.accent)));
        return;
    }
    let at = face.center() + vec2(1.0, -1.0) * face.width() * 0.36;
    ui.painter().circle_filled(at, 7.0, palette.window);
    ui.painter().circle_filled(at, 5.0, palette.accent);
}

/// The account menu's line, there only while a release waits.
pub fn menu_item(app: &mut App, ui: &mut egui::Ui) {
    let Some(label) = label(app) else {
        return;
    };
    if widgets::menu_item(ui, &app.palette, Some(Icon::Sparkles), &label) {
        app.actions.push(Action::ShowDialog(Dialog::Update));
    }
}

/// The way to the release from Settings and from the sign-in screen, which
/// have no account menu.
pub fn button(app: &mut App, ui: &mut egui::Ui) {
    if let Some(label) = label(app)
        && theme::soft_button(ui, &app.palette, Some(Icon::Sparkles), &label, true).clicked()
    {
        app.actions.push(Action::ShowDialog(Dialog::Update));
    }
}

fn label(app: &App) -> Option<String> {
    let release = app.update.as_ref()?;
    Some(if app.updater.busy() {
        format!("Updating to {}", release.version)
    } else {
        format!("Update to {}", release.version)
    })
}
