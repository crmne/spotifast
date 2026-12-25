//! the playback queue, as a page or as a sheet beside one.

use egui::{Align, CornerRadius, Layout, Margin, Rect, Sense, UiBuilder, Vec2, pos2};

use crate::app::{App, NowPlaying};
use crate::model::{Action, Loadable, Page, RowContext};
use crate::theme::{self, Icon};

use super::collection::{Hero, room};
use super::widgets::{self, TrackRow};

/// The queue as a page: a room around what is playing, with what follows
/// it in the list.
pub fn page(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let now = app.now_playing();
    let hero = Hero {
        image: now
            .as_ref()
            .and_then(|now| now.art_url.as_deref().or(now.art_small.as_deref())),
        kind: if now.is_some() { "Playing now" } else { "" },
        title: now.as_ref().map_or("Queue", |now| &now.title),
        description: None,
        byline: now.iter().map(|now| (now.subtitle.clone(), None)).collect(),
    };
    room(
        app,
        ui,
        &Page::Queue,
        hero,
        |app, ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if theme::icon_pill(ui, &palette, Icon::ChevronUp, "Open player", false, false)
                    .clicked()
                {
                    app.actions.push(Action::ToggleStage);
                }
                let ink = palette.secondary;
                if theme::round_icon(ui, &palette, Icon::Refresh, ink, "Refresh").clicked() {
                    app.actions.push(Action::RefreshQueue);
                }
            });
        },
        |app, ui| contents(app, ui, false),
    );
}

/// What is playing, across the top of the sheet: its artwork runs to the
/// sheet's own edges and melts into the colour the list is set on. The
/// whole of it opens the full player.
fn crown(app: &mut App, ui: &mut egui::Ui, now: &NowPlaying, rect: Rect) {
    let palette = app.palette;
    let response = ui
        .interact(rect, egui::Id::new("queue-crown"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("Open the full player (F)");
    let lift = ui
        .ctx()
        .animate_bool_with_time(response.id.with("lift"), response.hovered(), 0.24);
    let round = theme::RADIUS_PANE + 4;
    let corner = CornerRadius {
        nw: round,
        ne: round,
        sw: 0,
        se: 0,
    };
    let art = now.art_url.as_deref().or(now.art_small.as_deref());
    if widgets::paint_art(ui, art, rect, corner, 1.0 + 0.04 * lift) {
        let mut foot = rect;
        foot.min.y += rect.height() * 0.22;
        foot.max.y = rect.bottom() - 26.0;
        widgets::paint_melt(ui.painter(), foot, palette.window, widgets::Melt::Down);
        let solid = rect.with_min_y(foot.bottom());
        ui.painter().rect_filled(solid, 0, palette.window);
    } else {
        theme::paint_print(
            ui.painter(),
            rect.shrink(1.0),
            f32::from(round - 1),
            &now.title,
            palette.print_ink(),
            9.0,
            |_, y| 1.2 - y * 1.4,
        );
    }
    if response.clicked() {
        app.actions.push(Action::ToggleStage);
    }
    let words = Rect::from_min_max(
        pos2(rect.left() + 22.0, rect.bottom() - 58.0),
        pos2(rect.right() - 22.0, rect.bottom() - 4.0),
    );
    let mut ui = ui.new_child(
        UiBuilder::new()
            .id_salt("queue-crown-words")
            .max_rect(words)
            .layout(Layout::top_down(Align::Min)),
    );
    ui.spacing_mut().item_spacing.y = 2.0;
    theme::title(&mut ui, &now.title, 24.0, palette.text);
    let artist = theme::link(
        &mut ui,
        &now.subtitle,
        theme::medium(14.5),
        palette.secondary,
    );
    if artist.clicked()
        && let Some(id) = now.artists.first().and_then(|artist| artist.id.clone())
    {
        app.actions.push(Action::Open(Page::Artist(id)));
    }
}

pub fn side_panel(app: &mut App, ui: &mut egui::Ui) {
    const INSET: Margin = Margin {
        left: 12,
        right: 3,
        top: 10,
        bottom: 12,
    };
    let house = app.palette;
    app.palette = super::sheet_palette(app, ui.ctx());
    let palette = app.palette;
    let mut frame = super::sheet(ui.ctx(), &palette, INSET);
    frame.outer_margin.left = 0;
    let panel = egui::Panel::right("queue-panel")
        .resizable(true)
        .default_size(app.settings.queue_width)
        .size_range(280.0..=(ui.available_width() - 420.0).clamp(280.0, 560.0))
        .show_separator_line(false)
        .frame(frame);
    let response = panel.show(ui, |ui| {
        let sheet = ui.max_rect() + INSET;
        // the queue is the outermost right sheet, under the caption buttons.
        let caption = super::caption_height(ui.ctx());
        if let Some(now) = app.now_playing() {
            let height = (sheet.width() * 0.64).min(sheet.height() * 0.3);
            let rect = sheet.with_max_y(sheet.top() + height);
            crown(app, ui, &now, rect);
            ui.add_space(height - f32::from(INSET.top) + 8.0);
        } else {
            ui.add_space((caption - 14.0).max(0.0));
        }
        let (count, length) = match &app.queue {
            Loadable::Loaded(queue) => (
                queue.queue.len(),
                queue
                    .queue
                    .iter()
                    .map(|item| u64::from(item.duration_ms()))
                    .sum(),
            ),
            _ => (0, 0),
        };
        let crowned = app.now_playing().is_some();
        super::sheet_head(ui, &palette, "Queue", |ui| {
            let (rest, hover) = (palette.secondary, palette.text);
            if !crowned {
                close(app, ui, false);
            }
            if theme::icon_button(ui, Icon::Refresh, 17.0, rest, hover, "Refresh").clicked() {
                app.actions.push(Action::RefreshQueue);
            }
            if count > 0 {
                let length = crate::util::format_total_ms(length);
                let songs = if count == 1 { "song" } else { "songs" };
                theme::text(
                    ui,
                    format!("{count} {songs}"),
                    theme::medium(13.5),
                    palette.secondary,
                )
                .on_hover_text(length);
            }
        });
        if crowned {
            // over the artwork, so it brings its own ground.
            let at = pos2(sheet.right() - 12.0 - 36.0, sheet.top() + 12.0 + caption);
            let mut over = ui.new_child(
                UiBuilder::new()
                    .id_salt("queue-close")
                    .max_rect(Rect::from_min_size(at, Vec2::splat(36.0))),
            );
            close(app, &mut over, true);
        }
        ui.add_space(2.0);
        let list = ui.available_rect_before_wrap();
        let scroll = egui::ScrollArea::vertical()
            .id_salt("queue-panel-scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_max_width(ui.available_width() - super::SHEET_GUTTER);
                contents(app, ui, true);
                ui.add_space(super::collection::PLAYER_CLEARANCE);
            });
        let foot = super::collection::PLAYER_CLEARANCE;
        super::sheet_melt(ui, list, palette.window, scroll.state.offset.y, foot);
    });
    let width = response.response.rect.width();
    if (width - app.settings.queue_width).abs() > 1.0 {
        app.settings.queue_width = width;
        app.actions.push(Action::SettingsChanged);
    }
    app.palette = house;
}

fn close(app: &mut App, ui: &mut egui::Ui, over_art: bool) {
    let palette = app.palette;
    let button = if over_art {
        theme::overlay_button(ui, &palette, Icon::X, 36.0, true, "Close")
    } else {
        let (rest, hover) = (palette.secondary, palette.text);
        theme::icon_button(ui, Icon::X, 17.0, rest, hover, "Close")
    };
    if button.clicked() {
        app.actions.push(Action::ToggleQueuePanel);
    }
}

/// The quiet label over a part of the queue.
fn part(ui: &mut egui::Ui, palette: &theme::Palette, label: &str) {
    ui.horizontal(|ui| {
        ui.add_space(6.0);
        theme::text(ui, label, theme::semibold(14.0), palette.secondary);
    });
    ui.add_space(4.0);
}

fn contents(app: &mut App, ui: &mut egui::Ui, compact: bool) {
    let palette = app.palette;
    let queue = match &app.queue {
        Loadable::Loaded(queue) => queue.clone(),
        Loadable::Loading | Loadable::NotLoaded => {
            widgets::loading_row(ui, &palette);
            return;
        }
        Loadable::Failed(error) => {
            let error = error.clone();
            widgets::error_row(ui, app, &error, Some(crate::model::Page::Queue));
            return;
        }
    };
    if queue.queue.is_empty() {
        widgets::empty_state(
            ui,
            &palette,
            Icon::ListVideo,
            "Nothing queued",
            "Add songs to your queue and they'll show up here.",
        );
        return;
    }
    // the sheet's own head already counts them.
    if !compact {
        let count = queue.queue.len();
        let songs = if count == 1 { "song" } else { "songs" };
        let label = format!("Next up, {count} {songs}");
        part(ui, &palette, &label);
    }
    let uris: Vec<String> = queue
        .queue
        .iter()
        .map(|item| item.uri().to_string())
        .collect();
    let context = RowContext::Uris(uris);
    let row_height = if compact {
        theme::COMPACT_ROW_HEIGHT
    } else {
        theme::ROW_HEIGHT
    };
    let items = &queue.queue;
    widgets::virtual_rows(ui, items.len(), row_height, |ui, index| {
        widgets::track_row(
            ui,
            app,
            TrackRow {
                index,
                number: Some(index + 1),
                item: &items[index],
                context: &context,
                show_cover: true,
                show_album: !compact,
                added_at: None,
                added_by: None,
                show_added_by: false,
                compact,
                thin: false,
                shift: 0.0,
            },
        );
    });
}
