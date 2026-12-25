//! the stage: the full player. the artwork bleeds off the window's corner
//! and melts into one deep field of its own colour, the song and its
//! controls stand at the foot of it, and the words run beside them. it
//! rises into place, and Esc, F, or the chevron put it away.

use egui::{Align, Color32, CornerRadius, Layout, Rect, Sense, UiBuilder, Vec2, pos2, vec2};

use crate::app::{App, NowPlaying};
use crate::model::{Action, Loadable, Page};
use crate::player::RepeatMode;
use crate::theme::{self, Depth, Icon};
use crate::util;
use crate::vis;

use super::widgets::{self, Melt};

const FADE_SECONDS: f32 = 0.34;
/// The narrowest window with room for the words beside the song.
const WORDS_FROM: f32 = 980.0;
/// Title, artist, the seek line with its times, the transport, and the meter.
const CONTROLS_HEIGHT: f32 = 236.0 + METER_ROW;
/// The meter and the air above it.
const METER_ROW: f32 = 62.0;
/// How often the meter is redrawn while there is sound.
const METER_FRAME: std::time::Duration = std::time::Duration::from_millis(33);
const PLAY: Vec2 = Vec2::new(116.0, 72.0);
/// From one round control beside the title to the next.
const BESIDE: f32 = 52.0;

/// How far the player has opened, from 0 to 1.
fn openness(app: &App, ctx: &egui::Context) -> f32 {
    ctx.animate_bool_with_time(egui::Id::new("stage-open"), app.stage_open, FADE_SECONDS)
}

/// Whether the player hides the window behind it entirely.
pub fn covers(app: &App, ctx: &egui::Context) -> bool {
    openness(app, ctx) >= 1.0
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    let t = openness(app, ctx);
    if t <= 0.0 {
        return;
    }
    // ease out: quick to arrive, gentle to settle.
    let eased = 1.0 - (1.0 - t).powi(3);
    let rect = ctx.content_rect();
    let palette = palette(app, ctx);
    let house_palette = std::mem::replace(&mut app.palette, palette);
    egui::Area::new(egui::Id::new("stage"))
        // middle: above the panels, under menus, toasts, and the caption buttons.
        .order(egui::Order::Middle)
        .fixed_pos(rect.min)
        .show(ctx, |ui| {
            ui.set_opacity(eased);
            ui.set_min_size(rect.size());
            // the stage swallows every click that lands on it.
            ui.interact(rect, egui::Id::new("stage-backdrop"), Sense::click());
            contents(app, ui, rect, (1.0 - eased) * 28.0);
        });
    app.palette = house_palette;
}

/// The song's own colour. The lights go down in either theme.
pub fn palette(app: &mut App, ctx: &egui::Context) -> theme::Palette {
    let hue = app.playing_hue();
    let hue = theme::ease_color(ctx, egui::Id::new("stage-hue"), hue);
    theme::Palette::dark().toned(hue, Depth::Room)
}

fn contents(app: &mut App, ui: &mut egui::Ui, rect: Rect, rise: f32) {
    let palette = app.palette;
    ui.painter().rect_filled(rect, 0.0, palette.window);
    let Some(now) = app.now_playing() else {
        theme::paint_print(
            ui.painter(),
            rect,
            0.0,
            "Nothing playing",
            palette.print_ink(),
            14.0,
            |_, y| 1.2 - y,
        );
        let ink = palette.accent;
        let message =
            theme::title_galley(ui.painter(), "Nothing playing", 44.0, ink, rect.width(), 1);
        ui.painter()
            .galley(rect.center() - message.size() / 2.0, message, ink);
        close(app, ui, rect);
        return;
    };

    // the words leave when there are none, and the song glides to the
    // middle rather than jumping there.
    let has_words = match &app.lyrics {
        Loadable::Loaded(Some(lyrics)) => !lyrics.instrumental,
        Loadable::Loaded(None) | Loadable::Failed(_) => false,
        Loadable::Loading | Loadable::NotLoaded => true,
    };
    let beside = rect.width() >= WORDS_FROM && has_words;
    let split = ui
        .ctx()
        .animate_bool_with_time(egui::Id::new("stage-split"), beside, 0.36);
    let split = 1.0 - (1.0 - split).powi(3);

    let side = widgets::page_side(rect.width()) + 8.0;
    let column = (rect.width() * 0.42).clamp(260.0, 620.0);
    let alone = (rect.width() - side * 2.0).min(480.0);
    let width = egui::lerp(alone..=column, split);
    let left = egui::lerp(rect.center().x - width / 2.0..=rect.left() + side, split);
    let controls = Rect::from_min_size(
        pos2(left, rect.bottom() - side - CONTROLS_HEIGHT + rise),
        vec2(width, CONTROLS_HEIGHT),
    );

    // the artwork: off the top left corner beside the words, centred over
    // its own song without them. it is square until the window is too low.
    let art = now.art_url.as_deref().or(now.art_small.as_deref());
    let size = (controls.top() + 34.0 - rect.top()).max(80.0);
    let across = (width + side + 90.0).max(size).min(rect.width());
    let frame = Rect::from_min_size(
        pos2(
            egui::lerp(rect.center().x - across / 2.0..=rect.left(), split),
            rect.top(),
        ),
        vec2(across, size),
    );
    // it swells a little while the song plays and settles when it pauses.
    let swell = ui
        .ctx()
        .animate_bool_with_time(egui::Id::new("stage-playing"), now.playing, 0.6);
    let zoom = 1.0 + 0.04 * (1.0 - (1.0 - swell).powi(3));
    if widgets::paint_art(ui, art, frame, CornerRadius::ZERO, zoom) {
        melt(ui, frame, palette.window, split);
    } else {
        theme::paint_print(
            ui.painter(),
            rect,
            0.0,
            &now.uri,
            palette.print_ink(),
            14.0,
            |x, y| (1.3 - y * 1.3) * (1.2 - x),
        );
    }

    song(app, ui, &now, controls);
    close(app, ui, rect);

    let words = Rect::from_min_max(
        pos2(controls.right() + 72.0, rect.top()),
        pos2(rect.right() - side, rect.bottom()),
    );
    if split > 0.0 && words.width() > 200.0 {
        lyrics(app, ui, words, split);
    }
}

/// Dissolves the artwork's foot and its free edges into the field.
fn melt(ui: &egui::Ui, art: Rect, ground: Color32, split: f32) {
    let painter = ui.painter();
    let mut foot = art;
    foot.min.y += art.height() * 0.5;
    foot.max.y += 0.5;
    widgets::paint_melt(painter, foot, ground, Melt::Down);
    let mut right = art;
    right.min.x += art.width() * 0.6;
    right.max.x += 0.5;
    widgets::paint_melt(painter, right, ground, Melt::Right);
    if split < 1.0 {
        let mut left = art;
        left.max.x -= art.width() * 0.6;
        left.min.x -= 0.5;
        let ground = ground.gamma_multiply(1.0 - split);
        widgets::paint_melt(painter, left, ground, Melt::Left);
    }
}

fn close(app: &mut App, ui: &mut egui::Ui, rect: Rect) {
    let palette = app.palette;
    let at = Rect::from_min_size(
        rect.min + vec2(24.0, 13.0 + theme::titlebar_inset(ui.ctx())),
        Vec2::splat(46.0),
    );
    let mut ui = ui.new_child(
        UiBuilder::new()
            .id_salt("stage-close")
            .max_rect(at)
            .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
    );
    let icon = Icon::ChevronDown;
    if theme::overlay_button(&mut ui, &palette, icon, 46.0, true, "Close (Esc)").clicked() {
        app.actions.push(Action::ToggleStage);
    }
}

/// The song and everything you can do to it, down one column.
fn song(app: &mut App, ui: &mut egui::Ui, now: &NowPlaying, rect: Rect) {
    let palette = app.palette;
    let text_width = rect.width() - 56.0 - BESIDE;
    let painter = ui.painter();
    // a long title steps down before it is cut.
    let mut size = 40.0;
    let set = |size: f32, width: f32| {
        theme::title_galley(painter, &now.title, size, palette.text, width, 1)
    };
    while size > 24.0 && set(size, f32::INFINITY).size().x > text_width {
        size -= 2.0;
    }
    let title = set(size, text_width);
    let line = Rect::from_min_size(
        pos2(rect.left(), rect.top() + 50.0 - title.size().y),
        vec2(text_width, title.size().y),
    );
    painter.galley(crate::bidi::galley_pos(line, &title), title, palette.text);

    let artist = Rect::from_min_size(pos2(rect.left(), rect.top() + 54.0), vec2(text_width, 26.0));
    let mut artist_ui = ui.new_child(
        UiBuilder::new()
            .id_salt("stage-artist")
            .max_rect(artist)
            .layout(Layout::left_to_right(Align::Center)),
    );
    artist_ui.set_clip_rect(artist);
    let font = theme::medium(18.0);
    if theme::link(&mut artist_ui, &now.subtitle, font, palette.secondary).clicked()
        && let Some(id) = now.artists.first().and_then(|artist| artist.id.clone())
    {
        app.actions.push(Action::Open(Page::Artist(id)));
    }
    if !now.is_episode {
        let saved = app.is_saved(&now.uri).unwrap_or(false);
        let (icon, tooltip) = super::player_bar::heart_look(saved);
        let color = if saved {
            palette.accent
        } else {
            palette.secondary
        };
        let at = pos2(rect.right() - 22.0 - BESIDE, rect.top() + 46.0);
        if round(ui, &palette, at, icon, color, tooltip).clicked() {
            app.actions.push(Action::ToggleSaved(now.uri.clone()));
        }
    }

    if let Some(item) = app.now_playing_item() {
        let at = pos2(rect.right() - 22.0, rect.top() + 46.0);
        let more = round(ui, &palette, at, Icon::Ellipsis, palette.secondary, "More");
        egui::Popup::menu(&more)
            .frame(widgets::menu_frame(&palette))
            .show(|ui| widgets::item_menu(ui, app, &item, None, None));
    }

    let rail = Rect::from_min_size(
        pos2(rect.left(), rect.top() + 98.0),
        vec2(rect.width(), widgets::SLIDER_HEIGHT),
    );
    let shown = super::player_bar::seek(app, ui, now, rail, egui::Id::new("stage-seek"));
    let left = now.duration_ms.saturating_sub(shown);
    for (x, align, text) in [
        (
            rail.left(),
            egui::Align2::LEFT_CENTER,
            util::format_duration_ms(shown),
        ),
        (
            rail.right(),
            egui::Align2::RIGHT_CENTER,
            format!("-{}", util::format_duration_ms(left)),
        ),
    ] {
        let at = pos2(x, rail.bottom() + 12.0);
        ui.painter()
            .text(at, align, text, theme::medium(13.0), palette.secondary);
    }

    // a wide play pill, its neighbours stepping down on either side.
    let center = pos2(rect.center().x, rect.bottom() - METER_ROW - PLAY.y / 2.0);
    let pill = Rect::from_center_size(center, PLAY);
    let id = egui::Id::new("stage-play");
    let (icon, tooltip) = if now.playing {
        (Icon::PauseFilled, "Pause (Space)")
    } else {
        (Icon::PlayFilled, "Play (Space)")
    };
    if now.loading || app.any_play_pending() {
        ui.painter()
            .rect_filled(pill, PLAY.y / 2.0, palette.surface_active);
        theme::paint_spinner(ui, center, 30.0, palette.text);
    } else if theme::play_pill(ui, &palette, pill, id, icon, tooltip).clicked() {
        app.actions.push(Action::TogglePlay);
    }
    let lit = |on: bool| if on { palette.accent } else { palette.dim };
    let again = now.repeat != RepeatMode::Off;
    let (repeat, repeat_tip) = super::player_bar::repeat_look(now.repeat);
    let near = PLAY.x / 2.0 + 40.0;
    let far = (rect.width() / 2.0 - 22.0).clamp(near + 48.0, near + 72.0);
    let text = palette.text;
    let shuffle = lit(now.shuffle);
    for (x, icon, color, tooltip, action) in [
        (
            -far,
            Icon::Shuffle,
            shuffle,
            super::player_bar::shuffle_tip(now.shuffle),
            Action::ToggleShuffle,
        ),
        (
            -near,
            Icon::SkipBackFilled,
            text,
            super::player_bar::PREVIOUS_TIP,
            Action::Previous,
        ),
        (
            near,
            Icon::SkipForwardFilled,
            text,
            super::player_bar::NEXT_TIP,
            Action::Next,
        ),
        (far, repeat, lit(again), repeat_tip, Action::CycleRepeat),
    ] {
        if round(ui, &palette, center + vec2(x, 0.0), icon, color, tooltip).clicked() {
            app.actions.push(action);
        }
    }
    let row = rect.with_min_y(rect.bottom() - widgets::METER_HEIGHT);
    meter(app, ui, now, row);
}

/// The audio meter, which is also the volume: the bars move with the sound,
/// and as many of them are lit as the volume lets through. Only this
/// computer's sound can be measured, so for another device they lie still.
fn meter(app: &mut App, ui: &mut egui::Ui, now: &NowPlaying, rect: Rect) {
    let palette = app.palette;
    let samples = if now.local && now.playing {
        app.winamp.tap.window(vis::FFT_SAMPLES, vis::LAG)
    } else {
        vec![0.0; vis::FFT_SAMPLES]
    };
    let levels = app.meter.step(&samples, ui.input(|input| input.stable_dt));
    if now.local && now.playing || !app.meter.settled() {
        ui.ctx().request_repaint_after(METER_FRAME);
    }
    let shown = super::player_bar::shown_volume(app, Some(now));
    let icon = super::player_bar::volume_icon(shown);
    let tip = if shown == 0 { "Unmute (M)" } else { "Mute (M)" };
    let mut row = ui.new_child(
        UiBuilder::new()
            .id_salt("stage-meter")
            .max_rect(rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    row.spacing_mut().item_spacing.x = 10.0;
    let button = theme::icon_button(&mut row, icon, 20.0, palette.secondary, palette.text, tip);
    if button.clicked() {
        app.actions.push(Action::ToggleMute);
    }
    // the percentage keeps its own lane, so the bars never shift.
    let doors = 2.0 * 32.0 + 8.0;
    let width = (row.available_width() - 42.0 - doors).max(60.0);
    let id = egui::Id::new("stage-volume");
    let kind = widgets::SliderKind::Meter { levels: &levels };
    super::player_bar::volume_slider(app, &mut row, Some(now), id, width, kind);
    row.painter().text(
        rect.right_center() - vec2(doors, 0.0),
        egui::Align2::RIGHT_CENTER,
        format!("{shown}%"),
        theme::medium(13.0),
        palette.secondary,
    );
    // where the sound comes out, and what follows it.
    let ends = Rect::from_min_max(pos2(rect.right() - doors + 8.0, rect.top()), rect.max);
    let mut ends = ui.new_child(
        UiBuilder::new()
            .id_salt("stage-doors")
            .max_rect(ends)
            .layout(Layout::left_to_right(Align::Center)),
    );
    ends.spacing_mut().item_spacing.x = 0.0;
    let (ink, tip) = super::player_bar::devices_look(app, Some(now));
    let devices = theme::icon_button(&mut ends, Icon::Speaker, 20.0, ink, palette.text, &tip);
    super::player_bar::devices_door(app, &devices);
    let (icon, ink) = (Icon::ListMusic, palette.secondary);
    if theme::icon_button(&mut ends, icon, 20.0, ink, palette.text, "Queue (Q)").clicked() {
        app.actions.push(Action::ToggleQueuePanel);
    }
}

fn round(
    ui: &mut egui::Ui,
    palette: &theme::Palette,
    at: egui::Pos2,
    icon: Icon,
    color: Color32,
    tooltip: &str,
) -> egui::Response {
    let mut ui = ui.new_child(
        UiBuilder::new()
            .id_salt(("stage-control", tooltip))
            .max_rect(Rect::from_center_size(at, Vec2::splat(44.0))),
    );
    theme::round_icon(&mut ui, palette, icon, color, tooltip)
}

/// The words, large, dissolving at the top and foot of the window.
fn lyrics(app: &mut App, ui: &mut egui::Ui, rect: Rect, split: f32) {
    let ground = app.palette.window;
    let top = 13.0 + theme::titlebar_inset(ui.ctx());
    let caption = super::caption_width(ui.ctx());
    let mut words = ui.new_child(
        UiBuilder::new()
            .id_salt("stage-words")
            .max_rect(rect.with_min_y(rect.top() + top + 60.0))
            .layout(Layout::top_down(Align::Min)),
    );
    words.multiply_opacity(split);
    // the type grows with the window.
    let size = (rect.height() / 22.0).clamp(28.0, 46.0);
    super::lyrics::contents(app, &mut words, size);
    let head = rect.with_min_y(rect.top() + top + 60.0);
    let head = head.with_max_y(head.top() + 34.0);
    widgets::paint_melt(ui.painter(), head, ground, Melt::Up);
    let mut foot = rect;
    foot.min.y = rect.bottom() - 150.0;
    widgets::paint_melt(ui.painter(), foot, ground, Melt::Down);

    let toggles = Rect::from_min_size(
        rect.min + vec2(0.0, top),
        vec2(rect.width() - caption, 46.0),
    );
    let mut toggles = ui.new_child(
        UiBuilder::new()
            .id_salt("stage-toggles")
            .max_rect(toggles)
            .layout(Layout::left_to_right(Align::Center)),
    );
    toggles.multiply_opacity(split);
    super::lyrics::toggles(app, &mut toggles);
}
