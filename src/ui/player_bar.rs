//! the player: one pill floating at the foot of the window, always in the
//! colour of what is playing. it reads left to right as a sentence would:
//! what you can do, what is on, what goes with it.

use std::ops::RangeInclusive;

use egui::{Align, Color32, Layout, Rect, Sense, UiBuilder, Vec2, pos2, vec2};

use crate::app::{App, NowPlaying};
use crate::model::{Action, Page};
use crate::player::RepeatMode;
use crate::theme::{self, Icon, Palette};
use crate::util;

use super::widgets::{self, SliderEvent, SliderKind, slider};

const HEIGHT: f32 = 68.0;
const FOOT: f32 = 14.0;
const COVER: f32 = 48.0;
const MAX_WIDTH: f32 = 860.0;

/// Paints the player over the pages spanning `span`, after they have laid
/// out, so it sits above them and takes the clicks that land on it.
pub fn show(app: &mut App, root: &mut egui::Ui, span: RangeInclusive<f32>) {
    let screen = root.ctx().content_rect();
    let room = span.end() - span.start();
    let width = (room - 28.0).clamp(0.0, MAX_WIDTH);
    let center = (span.start() + span.end()) / 2.0;
    let body = Rect::from_min_size(
        pos2(center - width / 2.0, screen.bottom() - FOOT - HEIGHT),
        vec2(width, HEIGHT),
    );
    let mut ui = root.new_child(
        UiBuilder::new()
            .id_salt("player")
            .max_rect(body)
            .layout(Layout::left_to_right(Align::Center)),
    );
    ui.set_clip_rect(body.expand(60.0));
    let ui = &mut ui;
    // claim the whole pill first, so a click between its controls never
    // reaches the row underneath.
    ui.interact(body, ui.id().with("ground"), Sense::click());

    let house = app.palette;
    app.palette = super::playing_palette(app, ui.ctx());
    let palette = app.palette;
    ui.painter().add(
        egui::epaint::Shadow {
            offset: [0, 10],
            blur: 32,
            spread: 0,
            color: palette.shadow,
        }
        .as_shape(body, HEIGHT / 2.0),
    );
    ui.painter().rect_filled(body, HEIGHT / 2.0, palette.window);

    let now = app.now_playing();
    // the ends drop their quieter tools as the pill narrows; the song in
    // the middle takes whatever is left.
    let modes = width >= 760.0;
    let tools = match width {
        w if w >= 700.0 => 5,
        w if w >= 520.0 => 4,
        _ => 2,
    };
    let left = body.left() + 14.0;
    let after = transport(app, ui, now.as_ref(), pos2(left, body.center().y), modes);
    let tools_width = tools as f32 * TOOL;
    let tools_rect = Rect::from_min_max(
        pos2(body.right() - 16.0 - tools_width, body.top()),
        pos2(body.right() - 16.0, body.bottom()),
    );
    let song = Rect::from_min_max(
        pos2(after + 16.0, body.top()),
        pos2(tools_rect.left() - 14.0, body.bottom()),
    );
    playing(app, ui, now.as_ref(), song);
    let mut tools_ui = ui.new_child(
        UiBuilder::new()
            .id_salt("playback-tools")
            .max_rect(tools_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    extras(app, &mut tools_ui, now.as_ref(), tools);
    app.palette = house;
}

const TOOL: f32 = 34.0;

/// One glyph of the player in a cell of fixed width, so nothing beside it
/// moves when it changes.
fn glyph(
    ui: &mut egui::Ui,
    palette: &Palette,
    rect: Rect,
    icon: Icon,
    size: f32,
    color: Color32,
    tooltip: &str,
) -> egui::Response {
    let mut cell = ui.new_child(
        UiBuilder::new()
            .id_salt(("glyph", rect.left() as i32))
            .max_rect(rect)
            .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
    );
    theme::icon_button(&mut cell, icon, size, color, palette.text, tooltip)
}

pub(super) const PREVIOUS_TIP: &str =
    super::keys::platform_shortcut("Previous (Ctrl+←)", "Previous (Cmd+←)");
pub(super) const NEXT_TIP: &str = super::keys::platform_shortcut("Next (Ctrl+→)", "Next (Cmd+→)");

/// The modes say how they stand, since a tint alone is easy to miss.
pub(super) fn shuffle_tip(on: bool) -> &'static str {
    if on {
        "Shuffle is on (S)"
    } else {
        "Shuffle is off (S)"
    }
}

pub(super) fn repeat_look(mode: RepeatMode) -> (Icon, &'static str) {
    match mode {
        RepeatMode::Off => (Icon::Repeat, "Repeat is off (R)"),
        RepeatMode::Context => (Icon::Repeat, "Repeating all (R)"),
        RepeatMode::Track => (Icon::Repeat1, "Repeating this song (R)"),
    }
}

pub(super) fn heart_look(saved: bool) -> (Icon, &'static str) {
    if saved {
        (Icon::HeartFilled, "Remove from Liked Songs (B)")
    } else {
        (Icon::Heart, "Save to Liked Songs (B)")
    }
}

/// The door to the device picker, which opens over whichever of the two
/// players drew it last. The tooltip names where the sound is.
pub(super) fn devices_look(app: &App, now: Option<&NowPlaying>) -> (Color32, String) {
    let elsewhere = now.is_some_and(|now| !now.local);
    let tip = match now.and_then(|now| now.device_name.as_ref()) {
        Some(name) => format!("Playing on {name}"),
        None => "Choose where to play".to_string(),
    };
    let ink = if elsewhere {
        app.palette.accent
    } else {
        app.palette.secondary
    };
    (ink, tip)
}

pub(super) fn devices_door(app: &mut App, button: &egui::Response) {
    button.ctx.data_mut(|data| {
        data.insert_temp(egui::Id::new(super::devices::BUTTON_RECT_ID), button.rect)
    });
    if button.clicked() {
        app.actions.push(Action::ToggleDevicesPopup);
    }
}

/// Previous, play, next, between shuffle and repeat. Answers where it ends.
fn transport(
    app: &mut App,
    ui: &mut egui::Ui,
    now: Option<&NowPlaying>,
    from: egui::Pos2,
    modes: bool,
) -> f32 {
    let palette = app.palette;
    let enabled = now.is_some_and(|now| now.can_control) || app.is_connected();
    let ink = if enabled { palette.text } else { palette.dim };
    let mut x = from.x;
    let mut cell = |width: f32| {
        let rect = Rect::from_min_size(pos2(x, from.y - 20.0), vec2(width, 40.0));
        x += width;
        rect
    };
    let mode = |on: bool| if on { palette.accent } else { palette.dim };
    if modes {
        let on = now.is_some_and(|now| now.shuffle);
        let icon = Icon::Shuffle;
        let tip = shuffle_tip(on);
        if glyph(ui, &palette, cell(32.0), icon, 17.0, mode(on), tip).clicked() {
            app.actions.push(Action::ToggleShuffle);
        }
    }
    let back = Icon::SkipBackFilled;
    if glyph(ui, &palette, cell(38.0), back, 19.0, ink, PREVIOUS_TIP).clicked() {
        app.actions.push(Action::Previous);
    }
    let middle = cell(widgets::PLAY_PILL.x + 8.0);
    let pill = Rect::from_center_size(middle.center(), widgets::PLAY_PILL);
    if now.is_some_and(|now| now.loading) || app.any_play_pending() {
        ui.painter()
            .rect_filled(pill, pill.height() / 2.0, palette.surface_active);
        theme::paint_spinner(ui, pill.center(), 22.0, palette.text);
    } else {
        let (icon, tooltip) = if now.is_some_and(|now| now.playing) {
            (Icon::PauseFilled, "Pause (Space)")
        } else {
            (Icon::PlayFilled, "Play (Space)")
        };
        let id = egui::Id::new("player-play");
        if theme::play_pill(ui, &palette, pill, id, icon, tooltip).clicked() {
            app.actions.push(Action::TogglePlay);
        }
    }
    let next = Icon::SkipForwardFilled;
    if glyph(ui, &palette, cell(38.0), next, 19.0, ink, NEXT_TIP).clicked() {
        app.actions.push(Action::Next);
    }
    if modes {
        let repeat = now.map(|now| now.repeat).unwrap_or_default();
        let (icon, tooltip) = repeat_look(repeat);
        let ink = mode(repeat != RepeatMode::Off);
        if glyph(ui, &palette, cell(32.0), icon, 17.0, ink, tooltip).clicked() {
            app.actions.push(Action::CycleRepeat);
        }
    }
    x
}

/// The song: its cover, which opens the full player, its name and artist on
/// one line, and beneath them the line it draws as it goes by.
fn playing(app: &mut App, ui: &mut egui::Ui, now: Option<&NowPlaying>, zone: Rect) {
    let palette = app.palette;
    let cover = Rect::from_min_size(
        pos2(zone.left(), zone.center().y - COVER / 2.0),
        Vec2::splat(COVER),
    );
    let Some(now) = now else {
        ui.painter().with_clip_rect(zone).text(
            pos2(zone.left() + 4.0, zone.center().y),
            egui::Align2::LEFT_CENTER,
            "Nothing playing",
            theme::medium(14.5),
            palette.secondary,
        );
        return;
    };
    widgets::paint_cover(
        ui,
        &palette,
        now.art_small.as_deref().or(now.art_url.as_deref()),
        cover,
        12.0,
        Icon::Music,
    );
    let cover_response = ui
        .interact(cover, egui::Id::new("now-playing-cover"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("Open the full player (F)");
    // under the pointer the cover says what a click will do.
    let reveal = ui.ctx().animate_bool_with_time(
        cover_response.id.with("reveal"),
        cover_response.hovered(),
        0.12,
    );
    if reveal > 0.0 {
        ui.painter().rect_filled(
            cover,
            12.0,
            Color32::from_black_alpha((130.0 * reveal) as u8),
        );
        theme::paint_icon(
            ui,
            Icon::ChevronUp,
            cover,
            20.0,
            Color32::WHITE.gamma_multiply(reveal),
        );
    }
    if cover_response.clicked() {
        app.actions.push(Action::ToggleStage);
    }
    let left = cover.right() + 14.0;
    if zone.right() - left < 60.0 {
        return;
    }

    let line = Rect::from_min_max(
        pos2(left, zone.center().y - 22.0),
        pos2(zone.right(), zone.center().y),
    );
    let line_response = ui.interact(line, egui::Id::new("now-playing-info"), Sense::click());
    let mut text = ui.new_child(
        UiBuilder::new()
            .id_salt("player-song")
            .max_rect(line)
            .layout(Layout::left_to_right(Align::Center)),
    );
    text.set_clip_rect(line.intersect(ui.clip_rect()));
    text.spacing_mut().item_spacing.x = 8.0;
    // the title may use most of the line, but never pushes the artist out.
    let title_response = text
        .scope(|ui| {
            ui.set_max_width(line.width() * 0.68);
            theme::link(ui, &now.title, theme::semibold(14.5), palette.text)
        })
        .inner;
    if title_response.clicked() {
        if let Some(id) = &now.album_id {
            app.actions.push(Action::Open(Page::Album(id.clone())));
        } else if let Some(id) = &now.show_id {
            app.actions.push(Action::Open(Page::Show(id.clone())));
        }
    }
    let artist_response = theme::link(
        &mut text,
        &now.subtitle,
        theme::regular(14.0),
        palette.secondary,
    );
    if artist_response.clicked() {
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
            &line_response,
            &title_response,
            &artist_response,
        ] {
            egui::Popup::context_menu(response)
                .frame(widgets::menu_frame(&palette))
                .show(|ui| widgets::item_menu(ui, app, &item, None, None));
        }
    }

    // what is left of the song hangs at the end of its line.
    const TIME: f32 = 42.0;
    let rail = Rect::from_min_max(
        pos2(left, zone.center().y + 2.0),
        pos2(zone.right() - TIME, zone.center().y + 22.0),
    );
    let shown = seek(app, ui, now, rail, egui::Id::new("seek-slider"));
    ui.painter().text(
        pos2(zone.right(), rail.center().y),
        egui::Align2::RIGHT_CENTER,
        format!(
            "-{}",
            util::format_duration_ms(now.duration_ms.saturating_sub(shown))
        ),
        theme::medium(12.0),
        palette.secondary,
    );
}

/// The seek line in `rect`, shared with the stage. Answers the position to
/// show, which follows the pointer while the line is held.
pub(super) fn seek(
    app: &mut App,
    ui: &mut egui::Ui,
    now: &NowPlaying,
    rect: Rect,
    id: egui::Id,
) -> u32 {
    let palette = app.palette;
    let duration = now.duration_ms;
    let fraction = if duration > 0 {
        now.position_ms as f32 / duration as f32
    } else {
        0.0
    };
    let mut child = ui.new_child(UiBuilder::new().id_salt(id).max_rect(rect));
    let kind = SliderKind::Seek { live: now.playing };
    match slider(&mut child, &palette, id, fraction, rect.width(), kind) {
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
    app.seek_preview.map_or(now.position_ms, |fraction| {
        (fraction * duration as f32) as u32
    })
}

/// Save, lyrics, queue, devices, and volume, `count` of them.
fn extras(app: &mut App, ui: &mut egui::Ui, now: Option<&NowPlaying>, count: usize) {
    let palette = app.palette;
    let origin = ui.max_rect().left();
    let cy = ui.max_rect().center().y;
    let mut index = 0;
    let mut cell = || {
        let rect = Rect::from_center_size(
            pos2(origin + TOOL * (index as f32 + 0.5), cy),
            Vec2::splat(TOOL),
        );
        index += 1;
        rect
    };
    let ink = |on: bool| {
        if on {
            palette.accent
        } else {
            palette.secondary
        }
    };
    if count >= 4 {
        let rect = cell();
        if let Some(now) = now.filter(|now| !now.is_episode) {
            let saved = app.is_saved(&now.uri).unwrap_or(false);
            let (icon, tooltip) = heart_look(saved);
            if glyph(ui, &palette, rect, icon, 18.0, ink(saved), tooltip).clicked() {
                app.actions.push(Action::ToggleSaved(now.uri.clone()));
            }
        }
    }
    let on = ink(app.show_lyrics_panel);
    if glyph(ui, &palette, cell(), Icon::Mic, 18.0, on, "Lyrics (L)").clicked() {
        app.actions.push(Action::ToggleLyricsPanel);
    }
    let on = ink(app.show_queue_panel || matches!(app.page(), Page::Queue));
    if glyph(ui, &palette, cell(), Icon::ListMusic, 18.0, on, "Queue (Q)").clicked() {
        app.actions.push(Action::ToggleQueuePanel);
    }
    if count >= 4 {
        let (on, tip) = devices_look(app, now);
        let devices = glyph(ui, &palette, cell(), Icon::Speaker, 18.0, on, &tip);
        devices_door(app, &devices);
    }
    if count >= 5 {
        volume(app, ui, now, cell());
    }
}

/// The volume in percent, following a drag before it is let go.
pub fn shown_volume(app: &App, now: Option<&NowPlaying>) -> u8 {
    match app.volume_preview {
        Some(fraction) => (fraction * 100.0).round() as u8,
        None => now
            .map(|now| now.volume_percent)
            .unwrap_or_else(|| crate::app::volume_to_percent(app.local.volume)),
    }
}

pub fn volume_icon(level: u8) -> Icon {
    match level {
        0 => Icon::VolumeX,
        1..=33 => Icon::Volume,
        34..=66 => Icon::Volume1,
        _ => Icon::Volume2,
    }
}

/// A slider that sets the volume, drawn as `kind`.
pub fn volume_slider(
    app: &mut App,
    ui: &mut egui::Ui,
    now: Option<&NowPlaying>,
    id: egui::Id,
    width: f32,
    kind: SliderKind<'_>,
) {
    let level = f32::from(shown_volume(app, now)) / 100.0;
    match slider(ui, &app.palette, id, level, width, kind) {
        SliderEvent::Dragging(value) => {
            app.volume_preview = Some(value);
            // local volume is cheap to apply continuously; remote goes on
            // release.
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
}

/// The volume: a glyph that shows the level, turns with the wheel, and
/// opens a slider when pressed.
fn volume(app: &mut App, ui: &mut egui::Ui, now: Option<&NowPlaying>, rect: Rect) {
    let palette = app.palette;
    let shown = shown_volume(app, now);
    let tip = format!("Volume {shown}%");
    let button = glyph(
        ui,
        &palette,
        rect,
        volume_icon(shown),
        18.0,
        palette.secondary,
        &tip,
    );
    let notches = widgets::wheel_notches(ui, &button);
    if notches != 0 {
        let level = (i32::from(shown) + 5 * notches).clamp(0, 100);
        app.actions.push(Action::SetVolume(level as u8));
    }
    egui::Popup::menu(&button)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .align(egui::RectAlign::TOP_END)
        .gap(22.0)
        .frame(widgets::menu_frame(&palette).corner_radius(26))
        .show(|ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let tip = if shown == 0 { "Unmute (M)" } else { "Mute (M)" };
                let ink = palette.secondary;
                if theme::icon_button(ui, volume_icon(shown), 18.0, ink, palette.text, tip)
                    .clicked()
                {
                    app.actions.push(Action::ToggleMute);
                }
                let id = egui::Id::new("volume-slider");
                volume_slider(app, ui, now, id, 150.0, SliderKind::Volume);
                ui.add_sized(
                    vec2(30.0, 20.0),
                    egui::Label::new(
                        egui::RichText::new(shown.to_string())
                            .font(theme::semibold(13.0))
                            .color(palette.text),
                    )
                    .selectable(false),
                );
            });
        });
}
