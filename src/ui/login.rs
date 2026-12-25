//! spotify sign-in, including browser handoff and recovery.

use egui::{Align, Align2, Frame, Layout, Rect, Ui, UiBuilder, pos2, vec2};

use crate::app::App;
use crate::backend::AuthStatus;
use crate::model::Action;
use crate::theme::{self, Icon};

pub fn show(app: &mut App, ui: &mut Ui, connecting: bool) {
    let palette = app.palette;
    egui::CentralPanel::default()
        .frame(Frame::new().fill(palette.window))
        .show(ui, |ui| {
            let rect = ui.max_rect();
            super::titlebar_drag(ui, rect);
            let mut form = rect;
            if rect.width() >= 680.0 {
                form.min.x += (rect.width() * 0.50).min(rect.width() - 374.0);
                let poster = Rect::from_min_max(rect.min, pos2(form.left(), rect.bottom()));
                poster_art(ui, poster);
            }
            let center = form.center();
            let column_width = 324.0_f32.min(form.width() - 48.0);
            let x = center.x - column_width / 2.0;
            let panel = Rect::from_min_max(
                pos2(x, (center.y - 104.0).max(rect.top() + 60.0)),
                pos2(
                    x + column_width,
                    (center.y + 178.0).min(rect.bottom() - 46.0),
                ),
            );
            let mut column = ui.new_child(
                UiBuilder::new()
                    .max_rect(panel)
                    .layout(Layout::top_down(Align::Min)),
            );
            egui::ScrollArea::vertical().show(&mut column, |ui| sign_in(app, ui, connecting));
            ui.add_space(theme::titlebar_inset(ui.ctx()) + 16.0);
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                ui.add_space(20.0 + super::caption_width(ui.ctx()));
                if theme::soft_button(ui, &palette, Some(Icon::Puzzle), "Plugins", false).clicked()
                {
                    app.actions.push(Action::Open(crate::model::Page::Plugins));
                }
                super::update::button(app, ui);
            });
            ui.painter().text(
                pos2(center.x, rect.bottom() - 24.0),
                Align2::CENTER_BOTTOM,
                format!(
                    "Woofer {}  ·  Independent of Spotify",
                    env!("CARGO_PKG_VERSION")
                ),
                theme::regular(12.0),
                palette.dim,
            );
        });
}

// stack fine sine curves like the grooves of a pressed record. drawing in
// window coordinates keeps the print sharp at every display scale.
fn poster_art(ui: &Ui, rect: Rect) {
    let painter = ui.painter().with_clip_rect(rect);
    let ink = egui::Color32::from_rgb(7, 29, 20);
    painter.rect_filled(rect, 0, theme::SIGNATURE);
    let scale = rect.width().min(rect.height());
    let inset = scale * 0.085;
    let label = rect.min + vec2(inset, inset + theme::titlebar_inset(ui.ctx()));
    let size = (scale * 0.067).clamp(25.0, 52.0);
    theme::logo(ui, label + vec2(size * 0.5, size * 0.52), size, ink);
    let title = theme::title_galley_bold(&painter, "Woofer", size, ink, rect.width(), 1);
    painter.galley(label + vec2(size * 1.26, -size * 0.1), title, ink);
    for row in 0..96 {
        let t = row as f32 / 95.0;
        let points = (0..=128)
            .map(|i| {
                let x = i as f32 / 128.0;
                let wave = (x * 6.4 + t * 3.5).sin() * 0.17 + (x * 3.8 - t * 4.0).cos() * 0.09;
                pos2(
                    rect.left() + x * rect.width(),
                    rect.top() + (0.46 + 0.55 * t + wave) * rect.height(),
                )
            })
            .collect();
        painter.add(egui::Shape::line(
            points,
            egui::Stroke::new((scale * 0.0045).max(1.2), ink),
        ));
    }
}

fn sign_in(app: &mut App, ui: &mut Ui, connecting: bool) {
    let palette = app.palette;
    theme::title_bold(ui, "Welcome to Woofer", 34.0, palette.text);
    ui.add_space(5.0);
    theme::text(
        ui,
        "Your Spotify library on desktop.",
        theme::regular(15.0),
        palette.secondary,
    );
    ui.add_space(26.0);
    match &app.auth {
        AuthStatus::WaitingForBrowser { url } => {
            status(ui, app, "Finish signing in with Spotify");
            if theme::link(
                ui,
                "Open the browser again",
                theme::medium(14.0),
                palette.accent,
            )
            .clicked()
            {
                app.actions.push(Action::OpenUrl(url.clone()));
            }
            ui.add_space(8.0);
            if theme::pill_button(ui, &palette, "Cancel", false).clicked() {
                app.actions.push(Action::CancelSignIn);
            }
        }
        _ if connecting => status(ui, app, "Connecting to Spotify…"),
        auth => {
            let failure = if let AuthStatus::Failed(message) = auth {
                Some(message)
            } else {
                None
            };
            let label = if failure.is_some() {
                "Try again"
            } else {
                "Sign in with Spotify"
            };
            if theme::icon_pill(ui, &palette, Icon::ArrowRight, label, true, false).clicked() {
                app.actions.push(Action::SignIn);
            }
            ui.add_space(10.0);
            let (message, ink) = match failure {
                Some(error) => (error.as_str(), palette.danger),
                None => (
                    "Sign in through your browser. Playback on this computer requires Spotify Premium.",
                    palette.secondary,
                ),
            };
            ui.add(
                egui::Label::new(
                    egui::RichText::new(message)
                        .font(theme::regular(13.0))
                        .color(ink),
                )
                .wrap(),
            );
            if app.settings.web_client_id.is_some()
                && theme::link(
                    ui,
                    "Use the shared Spotify app instead",
                    theme::medium(13.0),
                    palette.accent,
                )
                .clicked()
            {
                app.settings.web_client_id = None;
                app.mark_settings_dirty();
                app.actions.push(Action::ConfigurePersonalWebApp);
            }
        }
    }
}

fn status(ui: &mut Ui, app: &App, message: &str) {
    ui.horizontal(|ui| {
        theme::spinner(ui, 18.0, app.palette.accent);
        theme::text(ui, message, theme::medium(14.0), app.palette.text);
    });
}
