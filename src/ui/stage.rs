//! The stage: a full-window now-playing view. The lights go down whatever
//! the theme: the cover's blur fills the room under a dark veil, the
//! artwork stands large with the controls beneath it, and the words follow
//! the song beside it. It rises into place, the cover swells while the song
//! plays and settles back when it pauses, and Esc, F, or the chevron put
//! it away.

use egui::{Align, Color32, CornerRadius, Layout, Rect, Sense, UiBuilder, Vec2, pos2, vec2};

use crate::app::App;
use crate::model::{Action, Loadable, Page};
use crate::player::RepeatMode;
use crate::theme::{self, Icon};
use crate::util;

use super::widgets::{self, SliderEvent, thin_slider};

const FADE_SECONDS: f32 = 0.34;
/// The space between the cover and the column of words.
const GAP: f32 = 96.0;
/// The widest the column of words grows; beyond it a line is hard to read.
const WORDS_MAX_WIDTH: f32 = 760.0;
/// The row of lyric toggles above the words.
const TOGGLES_HEIGHT: f32 = 34.0;
/// Title, artist, progress, times, and transport, stacked under the cover.
const CONTROLS_HEIGHT: f32 = 212.0;
const COVER_RADIUS: f32 = 20.0;

pub fn show(app: &mut App, ctx: &egui::Context) {
    let t = ctx.animate_bool_with_time(egui::Id::new("stage-open"), app.stage_open, FADE_SECONDS);
    if t <= 0.0 {
        return;
    }
    // ease out: quick to arrive, gentle to settle.
    let eased = 1.0 - (1.0 - t).powi(3);
    let rect = ctx.content_rect();
    // the stage is dark in either theme, so everything on it, the words
    // included, is drawn with the dark inks for as long as it is laid out.
    let stage_palette = theme::Palette::dark().lit_by(app.now_playing_tint());
    let house_palette = std::mem::replace(&mut app.palette, stage_palette);
    egui::Area::new(egui::Id::new("stage"))
        // middle: above the panels, under menus, toasts, and the caption buttons.
        .order(egui::Order::Middle)
        .fixed_pos(rect.min)
        .show(ctx, |ui| {
            ui.set_opacity(eased);
            ui.set_min_size(rect.size());
            // the stage swallows every click that lands on it.
            ui.interact(rect, egui::Id::new("stage-backdrop"), Sense::click());
            contents(app, ui, rect, eased);
        });
    app.palette = house_palette;
}

fn contents(app: &mut App, ui: &mut egui::Ui, rect: Rect, eased: f32) {
    let palette = app.palette;
    let now = app.now_playing();
    let art = now
        .as_ref()
        .and_then(|now| now.art_url.clone().or(now.art_small.clone()));

    // the room: the cover's blur stretched over the window, a veil, and a
    // deeper shade toward the foot, where the controls sit.
    ui.painter().rect_filled(rect, 0.0, palette.window);
    let blur = art
        .as_deref()
        .and_then(|url| widgets::texture(ui, &crate::images::blurred_art_uri(url), rect.size()));
    if let Some(blur) = blur {
        // cover the window without distorting the blur.
        let side = rect.width().max(rect.height()) * 1.12;
        egui::Image::new(blur)
            .paint_at(ui, Rect::from_center_size(rect.center(), Vec2::splat(side)));
    }
    ui.painter()
        .rect_filled(rect, 0.0, Color32::from_black_alpha(112));
    widgets::paint_vertical_gradient(
        ui,
        Rect::from_min_max(pos2(rect.left(), rect.center().y), rect.max),
        Color32::TRANSPARENT,
        Color32::from_black_alpha(90),
    );

    // put away, top left.
    let close = Rect::from_min_size(
        rect.min + vec2(20.0, 16.0 + theme::titlebar_inset(ui.ctx())),
        Vec2::splat(40.0),
    );
    let mut close_ui = ui.new_child(
        UiBuilder::new()
            .id_salt("stage-close")
            .max_rect(close)
            .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
    );
    if theme::glass_button(
        &mut close_ui,
        &palette,
        Icon::ChevronDown,
        40.0,
        true,
        "Close (Esc)",
    )
    .clicked()
    {
        app.actions.push(Action::ToggleStage);
    }

    let Some(now) = now else {
        let message = theme::title_galley(
            ui.painter(),
            "Nothing playing",
            30.0,
            palette.secondary,
            rect.width(),
            1,
        );
        ui.painter().galley(
            rect.center() - message.size() / 2.0,
            message,
            palette.secondary,
        );
        return;
    };

    // the cover with its controls, and the words beside it, sit as one
    // composition in the middle of the room: the column of words is as wide
    // as reading allows, the gap between the two is fixed, and whatever
    // width is left over goes to the margins. with no words to show, the
    // cover takes the middle alone, and it glides there rather than jumps.
    let has_words = match &app.lyrics {
        Loadable::Loaded(Some(lyrics)) => !lyrics.instrumental,
        Loadable::Loaded(None) | Loadable::Failed(_) => false,
        Loadable::Loading | Loadable::NotLoaded => true,
    };
    let room_for_words = rect.width() >= 980.0;
    let split = ui.ctx().animate_bool_with_time(
        egui::Id::new("stage-split"),
        room_for_words && has_words,
        0.36,
    );
    let split = 1.0 - (1.0 - split).powi(3);
    let body = rect.shrink2(vec2(72.0, 64.0));
    let full_side = (body.height() - CONTROLS_HEIGHT)
        .min(if room_for_words {
            body.width() * 0.42
        } else {
            body.width()
        })
        .clamp(160.0, 520.0);
    let words_width = (body.width() - full_side - GAP).clamp(0.0, WORDS_MAX_WIDTH);
    let composition = full_side + split * (GAP + words_width);
    let left_x = body.center().x - composition / 2.0;
    // the whole composition rises 28 points into place as the stage opens.
    let rise = (1.0 - eased) * 28.0;
    let top = body.top() + ((body.height() - full_side - CONTROLS_HEIGHT) / 2.0).max(0.0) + rise;
    // the frame the cover fills at full size; text and controls align to it.
    let frame = Rect::from_min_size(pos2(left_x, top), Vec2::splat(full_side));
    // the cover swells while the song plays and settles back when it pauses.
    let swell = ui
        .ctx()
        .animate_bool_with_time(egui::Id::new("stage-playing"), now.playing, 0.42);
    let swell = 1.0 - (1.0 - swell).powi(3);
    let cover = Rect::from_center_size(frame.center(), frame.size() * (0.84 + 0.16 * swell));
    ui.painter().add(
        egui::epaint::Shadow {
            offset: [0, 26],
            blur: 64,
            spread: 0,
            color: Color32::from_black_alpha((90.0 + 70.0 * swell) as u8),
        }
        .as_shape(cover, CornerRadius::same(COVER_RADIUS as u8)),
    );
    widgets::paint_cover(
        ui,
        &palette,
        art.as_deref(),
        cover,
        COVER_RADIUS,
        Icon::Music,
    );

    // title, artist, and the heart, aligned to the frame's edges.
    let row = frame.width();
    let title_top = frame.bottom() + 26.0;
    let text_width = row - 48.0;
    let title = theme::title_galley(ui.painter(), &now.title, 26.0, palette.text, text_width, 1);
    let title_x = match title.job.halign {
        Align::RIGHT => frame.left() + text_width,
        Align::Center => frame.left() + text_width / 2.0,
        _ => frame.left(),
    };
    ui.painter()
        .galley(pos2(title_x, title_top), title, palette.text);
    let artist_rect =
        Rect::from_min_size(pos2(frame.left(), title_top + 36.0), vec2(text_width, 22.0));
    let mut artist_ui = ui.new_child(
        UiBuilder::new()
            .id_salt("stage-artist")
            .max_rect(artist_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    artist_ui.set_clip_rect(artist_rect);
    if theme::link(
        &mut artist_ui,
        &now.subtitle,
        theme::medium(16.0),
        palette.secondary,
    )
    .clicked()
        && let Some(id) = now.artists.first().and_then(|artist| artist.id.clone())
    {
        app.actions.push(Action::Open(Page::Artist(id)));
        app.actions.push(Action::ToggleStage);
    }
    if !now.is_episode {
        let saved = app.is_saved(&now.uri).unwrap_or(false);
        let heart = Rect::from_center_size(
            pos2(frame.right() - 18.0, title_top + 28.0),
            Vec2::splat(36.0),
        );
        let mut heart_ui = ui.new_child(
            UiBuilder::new()
                .id_salt("stage-heart")
                .max_rect(heart)
                .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
        );
        let (icon, color, tooltip) = if saved {
            (Icon::HeartFilled, palette.accent, "Remove from Liked Songs")
        } else {
            (Icon::Heart, palette.secondary, "Save to Liked Songs")
        };
        if theme::icon_button(&mut heart_ui, icon, 22.0, color, palette.text, tooltip).clicked() {
            app.actions.push(Action::ToggleSaved(now.uri.clone()));
        }
    }

    // progress, the full width of the frame, with times beneath.
    let (position, duration) = (now.position_ms, now.duration_ms);
    let shown = match app.seek_preview {
        Some(fraction) => (fraction * duration as f32) as u32,
        None => position,
    };
    let progress_y = title_top + 88.0;
    let slider_rect = Rect::from_min_size(pos2(frame.left(), progress_y - 8.0), vec2(row, 16.0));
    let mut slider_ui = ui.new_child(
        UiBuilder::new()
            .id_salt("stage-progress")
            .max_rect(slider_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    let fraction = if duration > 0 {
        position as f32 / duration as f32
    } else {
        0.0
    };
    match thin_slider(
        &mut slider_ui,
        &palette,
        egui::Id::new("stage-seek"),
        fraction,
        row,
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
    let times_y = progress_y + 18.0;
    ui.painter().text(
        pos2(frame.left(), times_y),
        egui::Align2::LEFT_CENTER,
        util::format_duration_ms(shown),
        theme::medium(11.5),
        palette.dim,
    );
    ui.painter().text(
        pos2(frame.right(), times_y),
        egui::Align2::RIGHT_CENTER,
        format!(
            "-{}",
            util::format_duration_ms(duration.saturating_sub(shown))
        ),
        theme::medium(11.5),
        palette.dim,
    );

    // transport, centred under the frame.
    let transport_y = times_y + 46.0;
    let quiet = palette.secondary;
    let repeat = now.repeat;
    let buttons: [(Icon, f32, Color32, &str, Action); 5] = [
        (
            Icon::Shuffle,
            19.0,
            if now.shuffle { palette.accent } else { quiet },
            "Shuffle",
            Action::ToggleShuffle,
        ),
        (
            Icon::SkipBackFilled,
            32.0,
            palette.text,
            "Previous",
            Action::Previous,
        ),
        (
            if now.playing {
                Icon::PauseFilled
            } else {
                Icon::PlayFilled
            },
            48.0,
            palette.text,
            if now.playing { "Pause" } else { "Play" },
            Action::TogglePlay,
        ),
        (
            Icon::SkipForwardFilled,
            32.0,
            palette.text,
            "Next",
            Action::Next,
        ),
        (
            if repeat == RepeatMode::Track {
                Icon::Repeat1
            } else {
                Icon::Repeat
            },
            19.0,
            if repeat == RepeatMode::Off {
                quiet
            } else {
                palette.accent
            },
            "Repeat",
            Action::CycleRepeat,
        ),
    ];
    let spacing = (row / 5.0).min(92.0);
    for (index, (icon, size, color, tooltip, action)) in buttons.into_iter().enumerate() {
        let x = frame.center().x + (index as f32 - 2.0) * spacing;
        let cell = Rect::from_center_size(pos2(x, transport_y), Vec2::splat(size + 16.0));
        let mut cell_ui = ui.new_child(
            UiBuilder::new()
                .id_salt(("stage-transport", index))
                .max_rect(cell)
                .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
        );
        if theme::icon_button(&mut cell_ui, icon, size, color, Color32::WHITE, tooltip).clicked() {
            app.actions.push(action);
        }
    }

    // the words, beside the cover, large: Translate, Romanize, and Follow
    // on a row level with the frame's top, the lines beneath them. the type
    // grows with the window, from 28 on a small screen to 42 on a tall one.
    if split > 0.0 && words_width > 200.0 {
        let column_left = left_x + full_side + GAP;
        let column = Rect::from_min_max(
            pos2(column_left, top),
            pos2(column_left + words_width, rect.bottom() - 40.0),
        );
        let toggles = Rect::from_min_size(column.min, vec2(column.width(), TOGGLES_HEIGHT));
        let mut toggles_ui = ui.new_child(
            UiBuilder::new()
                .id_salt("stage-toggles")
                .max_rect(toggles)
                .layout(Layout::left_to_right(Align::Center)),
        );
        toggles_ui.multiply_opacity(split);
        super::lyrics::toggles(app, &mut toggles_ui);
        let lyrics = Rect::from_min_max(pos2(column.left(), toggles.bottom() + 12.0), column.max);
        let mut lyrics_ui = ui.new_child(
            UiBuilder::new()
                .id_salt("stage-words")
                .max_rect(lyrics)
                .layout(Layout::top_down(Align::Min)),
        );
        lyrics_ui.set_clip_rect(lyrics);
        lyrics_ui.multiply_opacity(split);
        let size = (rect.height() / 24.0).clamp(28.0, 42.0);
        super::lyrics::contents(app, &mut lyrics_ui, size);
    }
}
