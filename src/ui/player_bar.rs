//! The dock: the player, floating over the foot of the page. One pane of
//! glass carries the playing record on the left, the transport at its
//! centre with the times either side, and volume and panels on the right;
//! the song's progress runs along its floor.

use egui::{Align, Color32, Layout, Rect, Sense, UiBuilder, Vec2, pos2, vec2};

use crate::app::{App, NowPlaying};
use crate::model::{Action, Page};
use crate::player::RepeatMode;
use crate::theme::{self, Icon};
use crate::util;

use super::widgets::{self, SliderEvent, thin_slider};

const DOCK_RADIUS: u8 = 24;
const DOCK_MAX_WIDTH: f32 = 1040.0;
const COVER: f32 = 44.0;
/// The space between two controls of the transport.
const TRANSPORT_GAP: f32 = 6.0;

/// Where the dock floats over a page: centred along its foot.
pub fn dock_rect(page: Rect) -> Rect {
    let width = (page.width() - 2.0 * theme::DOCK_GAP).clamp(0.0, DOCK_MAX_WIDTH);
    Rect::from_center_size(
        pos2(
            page.center().x,
            page.bottom() - theme::DOCK_GAP - theme::DOCK_HEIGHT / 2.0,
        ),
        vec2(width, theme::DOCK_HEIGHT),
    )
}

pub fn show(app: &mut App, ui: &mut egui::Ui, dock: Rect) {
    if dock.width() < 100.0 {
        return;
    }
    let palette = app.palette;
    // the dock swallows clicks, so none falls through to the page beneath.
    ui.interact(dock, egui::Id::new("dock"), Sense::click());
    theme::paint_glass(ui, &palette, dock, DOCK_RADIUS);
    let now = app.now_playing();

    // the dock sheds controls as the page narrows: the times and volume
    // first, then the modes and panels, then everything but play and next.
    let tier = match dock.width() {
        width if width >= 860.0 => 3,
        width if width >= 620.0 => 2,
        width if width >= 400.0 => 1,
        _ => 0,
    };
    // everything but the progress line centres on this.
    let cy = dock.top() + 31.0;

    let extras_width = [0.0, 64.0, 126.0, 252.0][tier];
    let extras_rect = Rect::from_min_max(
        pos2(dock.right() - 14.0 - extras_width, cy - 15.0),
        pos2(dock.right() - 14.0, cy + 15.0),
    );
    if tier > 0 {
        let mut extras_ui = ui.new_child(
            UiBuilder::new()
                .id_salt("dock-extras")
                .max_rect(extras_rect)
                .layout(Layout::right_to_left(Align::Center)),
        );
        extras(app, &mut extras_ui, now.as_ref(), tier);
    }

    // the transport centres on the dock, then gives way to either side.
    let transport_width = [86.0, 128.0, 200.0, 296.0][tier];
    let cramped = dock.width() < 200.0;
    let floor = if cramped {
        dock.left() + 12.0
    } else {
        dock.left() + 12.0 + COVER + if tier == 0 { 10.0 } else { 150.0 }
    };
    let ceiling = extras_rect.left() - 10.0 - transport_width;
    let x = (dock.center().x - transport_width / 2.0)
        .min(ceiling)
        .max(floor.min(ceiling));
    let transport_rect = Rect::from_min_size(pos2(x, cy - 18.0), vec2(transport_width, 36.0));
    transport(app, ui, now.as_ref(), transport_rect, tier);

    if !cramped {
        let zone = Rect::from_min_max(
            pos2(dock.left() + 12.0, cy - COVER / 2.0),
            pos2(transport_rect.left() - 12.0, cy + COVER / 2.0),
        );
        info(app, ui, now.as_ref(), zone);
    }
    progress(app, ui, now.as_ref(), dock);
}

/// The playing record: its cover, which opens the stage, the title and
/// artist, and the heart.
fn info(app: &mut App, ui: &mut egui::Ui, now: Option<&NowPlaying>, zone: Rect) {
    let palette = app.palette;
    let cy = zone.center().y;
    let cover_rect = Rect::from_min_size(zone.min, Vec2::splat(COVER));
    // concentric: the cover sits 12 in from the dock's edge.
    let cover_radius = f32::from(DOCK_RADIUS) - 12.0;
    let text_left = cover_rect.right() + 12.0;
    let room = zone.right() - text_left;

    let Some(now) = now else {
        widgets::paint_cover(ui, &palette, None, cover_rect, cover_radius, Icon::Music);
        if room > 60.0 {
            ui.painter()
                .with_clip_rect(Rect::from_min_max(
                    pos2(text_left, zone.top()),
                    pos2(zone.right(), zone.bottom()),
                ))
                .text(
                    pos2(text_left, cy),
                    egui::Align2::LEFT_CENTER,
                    "Nothing playing",
                    theme::medium(13.5),
                    palette.secondary,
                );
        }
        return;
    };

    widgets::paint_cover(
        ui,
        &palette,
        now.art_small.as_deref().or(now.art_url.as_deref()),
        cover_rect,
        cover_radius,
        Icon::Music,
    );
    let cover_response = ui
        .interact(
            cover_rect,
            egui::Id::new("now-playing-cover"),
            Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("Full-screen player (F)");
    // under the pointer the cover says what a click will do.
    let reveal = ui.ctx().animate_bool_with_time(
        cover_response.id.with("reveal"),
        cover_response.hovered(),
        0.12,
    );
    if reveal > 0.0 {
        ui.painter().rect_filled(
            cover_rect,
            cover_radius,
            Color32::from_black_alpha((120.0 * reveal) as u8),
        );
        theme::paint_icon(
            ui,
            Icon::Expand,
            cover_rect,
            16.0,
            Color32::WHITE.gamma_multiply(reveal),
        );
    }
    if cover_response.clicked() {
        app.actions.push(Action::ToggleStage);
    }
    if room < 48.0 {
        return;
    }

    let heart = !now.is_episode && room > 150.0;
    let text_right = zone.right() - if heart { 34.0 } else { 0.0 };
    let text_rect = Rect::from_min_max(pos2(text_left, cy - 18.0), pos2(text_right, cy + 18.0));
    let info_response = ui.interact(text_rect, egui::Id::new("now-playing-info"), Sense::click());
    let mut text_ui = ui.new_child(
        UiBuilder::new()
            .id_salt("dock-info")
            .max_rect(text_rect)
            .layout(Layout::top_down(Align::Min)),
    );
    text_ui.set_clip_rect(text_rect.intersect(ui.clip_rect()));
    text_ui.spacing_mut().item_spacing.y = 1.0;
    let title_response = theme::link(
        &mut text_ui,
        &now.title,
        theme::semibold(13.5),
        palette.text,
    );
    if title_response.clicked() {
        if let Some(id) = &now.album_id {
            app.actions.push(Action::Open(Page::Album(id.clone())));
        } else if let Some(id) = &now.show_id {
            app.actions.push(Action::Open(Page::Show(id.clone())));
        }
    }
    let subtitle_response = theme::link(
        &mut text_ui,
        &now.subtitle,
        theme::regular(12.5),
        palette.secondary,
    );
    if subtitle_response.clicked() {
        if let Some(id) = now.artists.first().and_then(|artist| artist.id.clone()) {
            app.actions.push(Action::Open(Page::Artist(id)));
        } else if let Some(id) = &now.show_id {
            app.actions.push(Action::Open(Page::Show(id.clone())));
        }
    }
    // the playing thing answers the same right-click menu as a table row.
    if let Some(item) = app.now_playing_item() {
        for response in [
            &cover_response,
            &info_response,
            &title_response,
            &subtitle_response,
        ] {
            egui::Popup::context_menu(response)
                .frame(widgets::menu_frame(&palette))
                .show(|ui| widgets::item_menu(ui, app, &item, None, None));
        }
    }

    if heart {
        let saved = app.is_saved(&now.uri).unwrap_or(false);
        let (icon, color, tooltip) = if saved {
            (Icon::HeartFilled, palette.accent, "Remove from Liked Songs")
        } else {
            (Icon::Heart, palette.secondary, "Save to Liked Songs")
        };
        let heart_rect = Rect::from_center_size(pos2(zone.right() - 15.0, cy), Vec2::splat(28.0));
        let mut heart_ui = ui.new_child(
            UiBuilder::new()
                .id_salt("dock-heart")
                .max_rect(heart_rect)
                .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
        );
        if theme::icon_button(&mut heart_ui, icon, 16.0, color, palette.text, tooltip).clicked() {
            app.actions.push(Action::ToggleSaved(now.uri.clone()));
        }
    }
}

/// Shuffle, previous, play, next, repeat: plain filled glyphs, no discs,
/// with the elapsed and remaining time at either end when there is room.
fn transport(
    app: &mut App,
    ui: &mut egui::Ui,
    now: Option<&NowPlaying>,
    region: Rect,
    tier: usize,
) {
    let palette = app.palette;
    let enabled = now.is_some_and(|now| now.can_control) || app.is_connected();
    let playing = now.is_some_and(|now| now.playing);
    let loading = now.is_some_and(|now| now.loading);
    let shuffle = now.is_some_and(|now| now.shuffle);
    let repeat = now.map(|now| now.repeat).unwrap_or_default();
    let ink = if enabled { palette.text } else { palette.dim };
    let quiet = if enabled {
        palette.secondary
    } else {
        palette.dim
    };
    let hover = if palette.dark {
        Color32::WHITE
    } else {
        Color32::BLACK
    };
    let (times, modes, previous) = (tier == 3, tier >= 2, tier >= 1);

    let cy = region.center().y;
    let mut x = region.left();
    let mut slot = |width: f32| {
        let rect = Rect::from_center_size(pos2(x + width / 2.0, cy), vec2(width, 36.0));
        x += width + TRANSPORT_GAP;
        rect
    };
    let centered = |ui: &mut egui::Ui, rect: Rect, salt: &str| {
        ui.new_child(
            UiBuilder::new()
                .id_salt(("dock-transport", salt))
                .max_rect(rect)
                .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
        )
    };
    let (shown, duration) = now.map_or((0, 0), |now| {
        let shown = match app.seek_preview {
            Some(fraction) => (fraction * now.duration_ms as f32) as u32,
            None => now.position_ms,
        };
        (shown, now.duration_ms)
    });
    let time_font = theme::medium(11.5);

    if times {
        let cell = slot(42.0);
        if now.is_some() {
            ui.painter().text(
                pos2(cell.right() - 2.0, cy),
                egui::Align2::RIGHT_CENTER,
                util::format_duration_ms(shown),
                time_font.clone(),
                palette.dim,
            );
        }
    }
    if modes {
        let mut cell = centered(ui, slot(30.0), "shuffle");
        let (color, over) = if shuffle {
            (palette.accent, palette.accent_hover)
        } else {
            (quiet, palette.text)
        };
        if theme::icon_button(&mut cell, Icon::Shuffle, 16.0, color, over, "Shuffle").clicked() {
            app.actions.push(Action::ToggleShuffle);
        }
    }
    if previous {
        let mut cell = centered(ui, slot(36.0), "previous");
        if theme::icon_button(
            &mut cell,
            Icon::SkipBackFilled,
            20.0,
            ink,
            hover,
            "Previous",
        )
        .clicked()
        {
            app.actions.push(Action::Previous);
        }
    }

    let mut cell = centered(ui, slot(44.0), "play");
    if loading || app.any_play_pending() {
        theme::spinner(&mut cell, 22.0, ink);
    } else {
        let (icon, tooltip) = if playing {
            (Icon::PauseFilled, "Pause")
        } else {
            (Icon::PlayFilled, "Play")
        };
        if theme::icon_button(&mut cell, icon, 26.0, ink, hover, tooltip).clicked() {
            app.actions.push(Action::TogglePlay);
        }
    }

    let mut cell = centered(ui, slot(36.0), "next");
    if theme::icon_button(&mut cell, Icon::SkipForwardFilled, 20.0, ink, hover, "Next").clicked() {
        app.actions.push(Action::Next);
    }

    if modes {
        let (repeat_icon, color, tooltip) = match repeat {
            RepeatMode::Off => (Icon::Repeat, quiet, "Repeat"),
            RepeatMode::Context => (Icon::Repeat, palette.accent, "Repeat one"),
            RepeatMode::Track => (Icon::Repeat1, palette.accent, "Repeat off"),
        };
        let over = if repeat == RepeatMode::Off {
            palette.text
        } else {
            palette.accent_hover
        };
        let mut cell = centered(ui, slot(30.0), "repeat");
        if theme::icon_button(&mut cell, repeat_icon, 16.0, color, over, tooltip).clicked() {
            app.actions.push(Action::CycleRepeat);
        }
    }
    if times {
        let cell = slot(42.0);
        if now.is_some() {
            ui.painter().text(
                pos2(cell.left() + 2.0, cy),
                egui::Align2::LEFT_CENTER,
                format!(
                    "-{}",
                    util::format_duration_ms(duration.saturating_sub(shown))
                ),
                time_font,
                palette.dim,
            );
        }
    }
}

/// The song's progress, a line along the dock's floor that swells under
/// the pointer and seeks where it is pressed.
fn progress(app: &mut App, ui: &mut egui::Ui, now: Option<&NowPlaying>, dock: Rect) {
    let Some(now) = now else {
        return;
    };
    let palette = app.palette;
    let rail = Rect::from_min_size(
        pos2(dock.left() + 22.0, dock.bottom() - 19.0),
        vec2(dock.width() - 44.0, 16.0),
    );
    let mut rail_ui = ui.new_child(
        UiBuilder::new()
            .id_salt("dock-progress")
            .max_rect(rail)
            .layout(Layout::left_to_right(Align::Center)),
    );
    let (position, duration) = (now.position_ms, now.duration_ms);
    let fraction = if duration > 0 {
        position as f32 / duration as f32
    } else {
        0.0
    };
    match thin_slider(
        &mut rail_ui,
        &palette,
        egui::Id::new("seek-slider"),
        fraction,
        rail.width(),
        palette.text,
        None,
    ) {
        SliderEvent::Dragging(value) => app.seek_preview = Some(value),
        SliderEvent::Committed(value) => {
            app.seek_preview = None;
            if duration > 0 {
                app.actions
                    .push(Action::Seek((value * duration as f32) as u32));
            }
        }
        SliderEvent::None => {}
    }
}

/// The stage, lyrics, queue, devices, and volume, laid out right to left.
/// A narrower dock keeps the stage and the queue and lets the rest go.
fn extras(app: &mut App, ui: &mut egui::Ui, now: Option<&NowPlaying>, tier: usize) {
    let palette = app.palette;
    ui.spacing_mut().item_spacing.x = 2.0;
    let toggle = |on: bool| {
        if on {
            palette.accent
        } else {
            palette.secondary
        }
    };
    if theme::icon_button(
        ui,
        Icon::Expand,
        16.0,
        toggle(app.stage_open),
        palette.text,
        "Full-screen player (F)",
    )
    .clicked()
    {
        app.actions.push(Action::ToggleStage);
    }
    if tier >= 2
        && theme::icon_button(
            ui,
            Icon::Mic,
            17.0,
            toggle(app.show_lyrics_panel),
            palette.text,
            "Lyrics",
        )
        .clicked()
    {
        app.actions.push(Action::ToggleLyricsPanel);
    }
    let queue_open = app.show_queue_panel || matches!(app.page(), Page::Queue);
    if theme::icon_button(
        ui,
        Icon::ListMusic,
        17.0,
        toggle(queue_open),
        palette.text,
        "Queue",
    )
    .clicked()
    {
        app.actions.push(Action::ToggleQueuePanel);
    }
    if tier < 2 {
        return;
    }
    let remote = now.is_some_and(|now| !now.local);
    let devices = theme::icon_button(
        ui,
        Icon::Speaker,
        17.0,
        toggle(remote),
        palette.text,
        "Connect to a device",
    );
    ui.ctx().data_mut(|data| {
        data.insert_temp(egui::Id::new(super::devices::BUTTON_RECT_ID), devices.rect)
    });
    if devices.clicked() {
        app.actions.push(Action::ToggleDevicesPopup);
    }
    if tier < 3 {
        return;
    }
    ui.add_space(8.0);

    let volume = now
        .map(|now| now.volume_percent)
        .unwrap_or_else(|| crate::app::volume_to_percent(app.local.volume));
    let shown = match app.volume_preview {
        Some(fraction) => (fraction * 100.0).round() as u8,
        None => volume,
    };
    match thin_slider(
        ui,
        &palette,
        egui::Id::new("volume-slider"),
        shown as f32 / 100.0,
        84.0,
        palette.text,
        Some(0.05),
    ) {
        SliderEvent::Dragging(value) => {
            app.volume_preview = Some(value);
            // local volume is cheap to apply continuously; remote goes on release.
            if now.is_none_or(|now| now.local) {
                app.actions
                    .push(Action::PreviewVolume((value * 100.0).round() as u8));
            }
        }
        SliderEvent::Committed(value) => {
            app.volume_preview = None;
            app.actions
                .push(Action::SetVolume((value * 100.0).round() as u8));
        }
        SliderEvent::None => {}
    }
    let volume_icon = match shown {
        0 => Icon::VolumeX,
        1..=33 => Icon::Volume,
        34..=66 => Icon::Volume1,
        _ => Icon::Volume2,
    };
    if theme::icon_button(
        ui,
        volume_icon,
        17.0,
        palette.secondary,
        palette.text,
        if shown == 0 { "Unmute" } else { "Mute" },
    )
    .clicked()
    {
        app.actions.push(Action::ToggleMute);
    }
}
