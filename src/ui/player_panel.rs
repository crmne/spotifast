//! One side player: content sections above a persistent transport.

use egui::{Align, Frame, Layout, Margin, Rect, UiBuilder, pos2, vec2};

use crate::app::{App, NowPlaying};
use crate::i18n::gettext;
use crate::model::{Action, DragTrack, PlayerPanelTab};
use crate::theme::{self, Icon};

use super::player_bar::{self, Surface};

pub(crate) const PANEL_ID: &str = "now-playing-panel";
const SONG_HEIGHT: f32 = 64.0;
const CONTROLS_HEIGHT: f32 = 132.0;
const SONG_REVEAL_SECONDS: f32 = 0.18;

/// The occupied rectangle from this frame also keeps notifications off the controls.
pub(crate) fn show(app: &mut App, ui: &mut egui::Ui) -> Rect {
    let palette = app.palette;
    let fill = player_bar::eased_fill(ui.ctx(), palette.panel, app.now_playing_tint());
    let fit = super::yielding_panel(
        ui.ctx(),
        PANEL_ID,
        theme::SIDE_PANEL_MIN_WIDTH..=560.0,
        app.settings.queue_width,
        ui.available_width() - super::topbar::least_width(ui.ctx()),
    );
    let response = super::docked_panel(PANEL_ID, super::panels_on_left(app))
        .resizable(true)
        .default_size(app.settings.queue_width)
        .size_range(fit.range.clone())
        .show_separator_line(false)
        .frame(Frame::new().fill(fill).inner_margin(Margin::same(12)))
        .show(ui, |ui| {
            let reservation =
                super::window_controls_reservation(ui.ctx(), app, ui.available_width());
            ui.add_space(
                reservation.queue_top
                    + super::left_corner_inset(ui.ctx(), app, super::Header::Queue),
            );
            header(app, ui);
            ui.add_space(10.0);
            let tab = app.player_panel_tab().unwrap_or(PlayerPanelTab::NowPlaying);
            let now = app.now_playing();
            let reveal_id = ui.make_persistent_id("side-player-compact-song");
            let was_past_heading = ui.data(|data| data.get_temp(reveal_id)).unwrap_or(false);
            let reveal = if tab == PlayerPanelTab::NowPlaying {
                // Reserve space using the last scroll pass. The cover keeps the
                // same size as the row opens, so the scroll threshold stays put.
                ui.ctx().animate_bool_with_time(
                    reveal_id,
                    was_past_heading,
                    crate::motion::seconds(ui.ctx(), SONG_REVEAL_SECONDS),
                )
            } else {
                1.0
            };
            let song_height = SONG_HEIGHT * reveal;
            let unreserved_song_height = SONG_HEIGHT - song_height;
            let footer = egui::Panel::bottom("side-player-controls")
                .exact_size(CONTROLS_HEIGHT + song_height)
                .resizable(false)
                .show_separator_line(false)
                .frame(Frame::new())
                .show(ui, |ui| controls(app, ui, now.as_ref()));
            // The short window keeps its transport; the artwork and details yield.
            if app.settings.player_bar_vis != crate::settings::PlayerBarVis::Off
                && app.visualizers_available()
                && ui.available_height() - unreserved_song_height >= 280.0
            {
                egui::Panel::bottom("side-player-visualizer")
                    .exact_size(64.0)
                    .resizable(false)
                    .show_separator_line(false)
                    .frame(Frame::new())
                    .show(ui, |ui| {
                        player_bar::panel_visualizer(app, ui, ui.max_rect())
                    });
            }
            let show_song = match tab {
                PlayerPanelTab::NowPlaying => {
                    let past_heading =
                        super::now_playing::section(app, ui, now.as_ref(), unreserved_song_height);
                    if past_heading != was_past_heading {
                        ui.data_mut(|data| data.insert_temp(reveal_id, past_heading));
                        ui.ctx().request_repaint();
                    }
                    past_heading
                }
                PlayerPanelTab::Queue => {
                    super::queue::section(app, ui);
                    true
                }
                PlayerPanelTab::Lyrics => {
                    super::lyrics::section(app, ui);
                    true
                }
                PlayerPanelTab::Friends => {
                    super::friends::section(app, ui);
                    true
                }
            };
            if show_song && song_height > 0.0 {
                let footer = footer.response.rect;
                let song = Rect::from_min_size(footer.min, vec2(footer.width(), SONG_HEIGHT));
                let clip = Rect::from_min_size(footer.min, vec2(footer.width(), song_height));
                let mut row =
                    ui.new_child(UiBuilder::new().id_salt("side-player-song").max_rect(song));
                row.shrink_clip_rect(clip);
                row.multiply_opacity(reveal);
                player_bar::now_playing_block(app, &mut row, song, now.as_ref(), Surface::Panel);
            }
        });
    let width = response.response.rect.width();
    if (width - app.settings.queue_width).abs() > 1.0 && super::panel_dragged(ui.ctx(), PANEL_ID) {
        app.settings.queue_width = width;
        app.actions.push(Action::SettingsChanged);
    }
    response.response.rect
}

fn header(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let active = app.player_panel_tab().unwrap_or(PlayerPanelTab::NowPlaying);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (tab, icon, label) in [
            (
                PlayerPanelTab::NowPlaying,
                Icon::SquarePlay,
                gettext(app.locale, "Now playing"),
            ),
            (
                PlayerPanelTab::Queue,
                Icon::ListVideo,
                gettext(app.locale, "Queue"),
            ),
            (
                PlayerPanelTab::Lyrics,
                Icon::Mic,
                gettext(app.locale, "Lyrics"),
            ),
            (
                PlayerPanelTab::Friends,
                Icon::Users,
                gettext(app.locale, "Listening activity"),
            ),
        ] {
            let selected = active == tab;
            let response = theme::icon_button(
                ui,
                icon,
                18.0,
                if selected {
                    palette.accent
                } else {
                    palette.secondary
                },
                palette.text,
                &label,
            );
            response.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::WidgetType::SelectableLabel,
                    ui.is_enabled(),
                    selected,
                    label.as_ref(),
                )
            });
            if response.clicked() {
                app.actions.push(Action::SelectPlayerPanelTab(tab));
            }
            if tab == PlayerPanelTab::Queue
                && let Some(track) = response.dnd_release_payload::<DragTrack>()
            {
                app.actions.push(Action::QueueMany {
                    songs: track
                        .items
                        .iter()
                        .map(|item| (item.uri().to_string(), item.name().to_string()))
                        .collect(),
                });
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if theme::icon_button(
                ui,
                Icon::ChevronDown,
                18.0,
                palette.secondary,
                palette.text,
                &gettext(app.locale, "Collapse player"),
            )
            .clicked()
            {
                app.actions.push(Action::ClosePlayerPanel);
            }
            if theme::icon_button(
                ui,
                Icon::Expand,
                18.0,
                palette.secondary,
                palette.text,
                &gettext(app.locale, "Full screen lyrics"),
            )
            .clicked()
            {
                app.actions.push(Action::SetLyricsFullscreen(true));
            }
        });
    });
}

fn controls(app: &mut App, ui: &mut egui::Ui, now: Option<&NowPlaying>) {
    let rect = ui.max_rect();
    ui.painter().hline(
        rect.x_range(),
        rect.top() + 0.5,
        egui::Stroke::new(1.0, app.palette.outline),
    );
    let top = rect.bottom() - CONTROLS_HEIGHT;
    let transport = Rect::from_min_size(pos2(rect.left(), top), vec2(rect.width(), 88.0));
    player_bar::panel_transport(app, ui, transport);
    let band = Rect::from_min_size(pos2(rect.left(), top + 100.0), vec2(rect.width(), 30.0));
    let mut row = ui.new_child(
        UiBuilder::new()
            .max_rect(band)
            .layout(Layout::left_to_right(Align::Center)),
    );
    player_bar::devices_button(app, &mut row, now);
    let volume = Rect::from_min_max(pos2(band.left() + 38.0, band.top()), band.max);
    let mut row = ui.new_child(
        UiBuilder::new()
            .max_rect(volume)
            .layout(Layout::right_to_left(Align::Center)),
    );
    row.spacing_mut().item_spacing.x = 6.0;
    player_bar::volume_controls(
        app,
        &mut row,
        now,
        (volume.width() - 36.0).max(1.0),
        Surface::Panel,
    );
}
