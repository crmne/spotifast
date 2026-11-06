//! The words of the playing track, in a side panel that follows the song.

use egui::{Align, Color32, Frame, Layout, Margin, Rect, Sense, UiBuilder, pos2, vec2};

use crate::app::App;
use crate::i18n::{gettext, pgettext};
use crate::model::{Action, Loadable};
use crate::theme::{self, Icon};

use super::widgets;

const LINE_SIZE: f32 = 19.0;
const LINE_GAP: f32 = 10.0;
/// Where the line being sung sits, as a fraction of the visible lyrics from
/// the top: high up, so the lines to come fill most of the view.
const SUNG_LINE_AT: f32 = 0.2;

/// How much bigger the line being sung is in full screen.
const SUNG_LINE_GROWTH: f32 = 1.15;

/// Scrolls so the middle of `line` sits `SUNG_LINE_AT` of the way down the
/// visible lyrics.
fn show_sung_line(ui: &egui::Ui, line: Rect, animation: Option<egui::style::ScrollAnimation>) {
    let above = (ui.clip_rect().height() * SUNG_LINE_AT - line.height() / 2.0).max(0.0);
    let target = Rect::from_min_max(pos2(line.left(), line.top() - above), line.max);
    match animation {
        Some(animation) => ui.scroll_to_rect_animation(target, Some(Align::Min), animation),
        None => ui.scroll_to_rect(target, Some(Align::Min)),
    }
}
/// How long a line takes to light up or fade.
const LIGHT_UP_SECONDS: f32 = 0.22;

fn blend(from: egui::Color32, to: egui::Color32, t: f32) -> egui::Color32 {
    let t = t.clamp(0.0, 1.0);
    egui::Color32::from(egui::Rgba::from(from) * (1.0 - t) + egui::Rgba::from(to) * t)
}

/// What a line `grown` times its quiet size is drawn from: the size its
/// letters are laid out at, as a multiple of the quiet size, and how far
/// that picture is then scaled. Letters are only ever drawn at the quiet
/// and the sung size. The font atlas keeps every letter at every size it
/// was asked for until it is full, so a line growing through a size of its
/// own each frame fills it with letters used once, up to a gigabyte (#954).
fn drawn_from(grown: f32) -> (f32, f32) {
    if grown < (1.0 + SUNG_LINE_GROWTH) / 2.0 {
        (1.0, grown)
    } else {
        (SUNG_LINE_GROWTH, grown / SUNG_LINE_GROWTH)
    }
}

/// `galley` drawn `scale` times as large, from the letters it already has
/// in the font atlas.
fn scaled(galley: std::sync::Arc<egui::Galley>, scale: f32) -> std::sync::Arc<egui::Galley> {
    if scale == 1.0 {
        return galley;
    }
    let mut shape = egui::epaint::TextShape::new(pos2(0.0, 0.0), galley, Color32::TRANSPARENT);
    shape.transform(egui::emath::TSTransform::from_scaling(scale));
    // That scales the rows and their letters, and leaves each glyph where
    // and as large as it was laid out. The emoji plugin paints its pictures
    // from the glyphs, so they go along.
    for placed in &mut std::sync::Arc::make_mut(&mut shape.galley).rows {
        for glyph in &mut std::sync::Arc::make_mut(&mut placed.row).glyphs {
            glyph.pos *= scale;
            glyph.advance_width *= scale;
            glyph.line_height *= scale;
            glyph.font_ascent *= scale;
            glyph.font_height *= scale;
            glyph.font_face_ascent *= scale;
            glyph.font_face_height *= scale;
            glyph.uv_rect.offset *= scale;
            glyph.uv_rect.size *= scale;
        }
    }
    shape.galley
}

pub fn side_panel(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let fit = super::yielding_panel(
        ui.ctx(),
        "lyrics-panel",
        theme::SIDE_PANEL_MIN_WIDTH..=640.0,
        app.settings.lyrics_width,
        ui.available_width() - super::topbar::least_width(ui.ctx()),
    );
    let panel = super::docked_panel("lyrics-panel", super::panels_on_left(app))
        .resizable(true)
        .default_size(app.settings.lyrics_width)
        .size_range(fit.range.clone())
        .show_separator_line(false)
        .frame(
            Frame::new()
                .fill(palette.panel)
                .inner_margin(Margin::symmetric(12, 12)),
        );
    let response = panel.show(ui, |ui| {
        let window_controls =
            super::window_controls_reservation(ui.ctx(), app, ui.available_width());
        ui.add_space(
            window_controls.lyrics_top
                + super::left_corner_inset(ui.ctx(), app, super::Header::Lyrics),
        );
        ui.horizontal(|ui| {
            ui.add_space(4.0);
            theme::text(
                ui,
                gettext(app.locale, "Lyrics"),
                theme::bold(18.0),
                palette.text,
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if theme::icon_button(
                    ui,
                    Icon::X,
                    18.0,
                    palette.secondary,
                    palette.text,
                    &gettext(app.locale, "Close"),
                )
                .clicked()
                {
                    app.actions.push(Action::ToggleLyricsPanel);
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
                let loaded = matches!(&app.lyrics, Loadable::Loaded(Some(_)));
                if loaded
                    && !app.lyrics_following
                    && theme::pill_button(
                        ui,
                        &palette,
                        &pgettext(app.locale, "lyrics", "Follow"),
                        false,
                    )
                    .clicked()
                {
                    app.lyrics_following = true;
                    app.lyrics_line_shown = None;
                }
            });
        });
        ui.add_space(8.0);
        contents(app, ui);
    });
    let current_width = response.response.rect.width();
    if (app.settings.lyrics_width - current_width).abs() > 1.0
        && super::panel_width_chosen(ui.ctx(), "lyrics-panel", &fit)
    {
        app.settings.lyrics_width = current_width;
        app.actions.push(Action::SettingsChanged);
    }
}

fn contents(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let Some(now) = app.now_playing() else {
        widgets::empty_state(
            ui,
            &palette,
            Icon::Mic,
            &gettext(app.locale, "Nothing playing"),
            &gettext(app.locale, "Play a song to see its lyrics."),
        );
        return;
    };
    let lyrics = match &app.lyrics {
        Loadable::NotLoaded | Loadable::Loading => {
            if !app.network_reachable {
                widgets::empty_state(
                    ui,
                    &palette,
                    Icon::WifiOff,
                    &gettext(app.locale, "You're offline"),
                    &gettext(
                        app.locale,
                        "Spotifast will reconnect automatically when your connection returns.",
                    ),
                );
            } else {
                widgets::loading_row(ui, &palette, app.locale);
            }
            return;
        }
        Loadable::Failed(error) => {
            if !app.network_reachable {
                widgets::empty_state(
                    ui,
                    &palette,
                    Icon::WifiOff,
                    &gettext(app.locale, "You're offline"),
                    &gettext(
                        app.locale,
                        "Spotifast will reconnect automatically when your connection returns.",
                    ),
                );
                return;
            }
            let message = gettext(
                app.locale,
                // Translators: Keep {error} unchanged. It is the original failure detail.
                "Couldn't fetch the lyrics: {error}",
            )
            .replace("{error}", error);
            ui.add_space(8.0);
            theme::text(ui, message, theme::regular(13.0), palette.secondary);
            ui.add_space(8.0);
            if theme::pill_button(ui, &palette, &gettext(app.locale, "Try again"), false).clicked()
            {
                app.request_lyrics();
            }
            return;
        }
        Loadable::Loaded(None) => {
            widgets::empty_state(
                ui,
                &palette,
                Icon::Mic,
                &gettext(app.locale, "No lyrics"),
                &gettext(app.locale, "No lyrics found for this track."),
            );
            return;
        }
        Loadable::Loaded(Some(lyrics)) if lyrics.instrumental => {
            widgets::empty_state(
                ui,
                &palette,
                Icon::Music,
                &gettext(app.locale, "Instrumental"),
                &gettext(app.locale, "No timed lyrics for this track."),
            );
            return;
        }
        Loadable::Loaded(Some(lyrics)) => lyrics.clone(),
    };

    let active = lyrics.active_line(now.position_ms);
    let follow = app.lyrics_following && app.lyrics_line_shown != Some(active);
    // The line being sung is bold and in the accent colour; every other
    // line is quiet, regular text, the same before and after it has been
    // sung. A line takes 220 ms to light up or fade, as in omarchy-lyrics.
    let quiet = palette.text.gamma_multiply(0.45);
    let scroll = crate::autoscroll::show(
        ui,
        egui::ScrollArea::vertical()
            .id_salt("lyrics-scroll")
            .auto_shrink([false, false]),
        egui::Vec2b::new(false, true),
        |ui| {
            // Before the first line there is nothing to highlight, so the
            // panel sits at the top rather than wherever it was left.
            if follow && lyrics.synced && active.is_none() {
                let top = ui.cursor().min;
                ui.scroll_to_rect(
                    egui::Rect::from_min_size(top, egui::vec2(1.0, 1.0)),
                    Some(Align::Min),
                );
            }
            ui.add_space(12.0);
            for (index, line) in lyrics.lines.iter().enumerate() {
                let is_active = active == Some(index);
                let lit = ui.ctx().animate_bool_with_time(
                    egui::Id::new("lyric-line").with(index),
                    is_active,
                    crate::motion::seconds(ui.ctx(), LIGHT_UP_SECONDS),
                );
                let color = blend(quiet, palette.accent, lit);
                let font = if lit > 0.5 {
                    theme::bold(LINE_SIZE)
                } else {
                    theme::regular(LINE_SIZE)
                };
                // A timed line with no words is the band playing on.
                let text = if line.text.is_empty() && lyrics.synced {
                    "\u{266a}"
                } else {
                    line.text.as_str()
                };
                let sense = if lyrics.synced {
                    Sense::click()
                } else {
                    Sense::hover()
                };
                let response = if crate::bidi::is_rtl(text) {
                    let galley = crate::bidi::layout(
                        ui.painter(),
                        text,
                        font,
                        color,
                        ui.available_width(),
                        usize::MAX,
                        None,
                    );
                    ui.add(egui::Label::new(galley).sense(sense))
                } else {
                    ui.add(
                        egui::Label::new(egui::RichText::new(text).font(font).color(color))
                            .sense(sense),
                    )
                };
                crate::autoscroll::row(ui, &response);
                let rect = response.rect;
                if lyrics.synced
                    && response.clicked()
                    && let Some(at_ms) = line.at_ms
                {
                    app.actions.push(Action::Seek(at_ms));
                    app.lyrics_following = true;
                }
                if is_active && follow {
                    show_sung_line(ui, rect, None);
                }
                ui.add_space(LINE_GAP);
            }
            if let Some(credit) = credit(app.locale, &lyrics) {
                ui.add_space(LINE_GAP);
                theme::text(ui, credit, theme::regular(12.0), palette.dim);
            }
            // Words without timing can only be followed by the clock: sit
            // at the part of the text the song is probably at.
            if app.lyrics_following && !lyrics.synced && now.duration_ms > 0 {
                let fraction =
                    (f64::from(now.position_ms) / f64::from(now.duration_ms)).clamp(0.0, 1.0);
                let content = ui.min_rect();
                let y = content.top() + content.height() * fraction as f32;
                ui.scroll_to_rect(
                    egui::Rect::from_min_max(
                        egui::pos2(content.left(), y),
                        egui::pos2(content.right(), y + 1.0),
                    ),
                    Some(Align::Center),
                );
            }
            // Room for the last line to rise to where a sung line sits.
            ui.add_space((ui.clip_rect().height() * (1.0 - SUNG_LINE_AT)).max(60.0));
        },
    );
    crate::autoscroll::lyrics(ui, scroll.id);
    // Scrolling by hand means the reader wants to look elsewhere; the
    // Follow button in the header picks the song back up.
    if ui.rect_contains_pointer(scroll.inner_rect)
        && ui.input(|input| input.smooth_scroll_delta.y != 0.0)
    {
        app.lyrics_following = false;
    }
    app.lyrics_line_shown = Some(active);
}

/// Who the words come from, as Spotify's own apps credit them: the
/// provider Spotify names, or the service or file Spotifast read them from.
/// Words whose source was never kept get no credit rather than a guess.
fn credit(locale: crate::i18n::Locale, lyrics: &crate::lyrics::Lyrics) -> Option<String> {
    use crate::lyrics::Source;
    Some(match lyrics.source.as_ref()? {
        Source::Spotify {
            provider: Some(provider),
        } => {
            // Translators: {provider} is the company Spotify licenses the
            // lyrics from, such as Musixmatch.
            gettext(locale, "Lyrics provided by {provider}").replace("{provider}", provider)
        }
        Source::Spotify { provider: None } => gettext(locale, "Lyrics from Spotify").into_owned(),
        Source::Lrclib => gettext(locale, "Lyrics from LRCLIB").into_owned(),
        Source::File => gettext(locale, "Lyrics from the song's file").into_owned(),
    })
}

pub fn fullscreen(app: &mut App, ui: &mut egui::Ui) {
    egui::CentralPanel::default()
        .frame(Frame::new())
        .show(ui, |ui| {
            let rect = ui.max_rect();
            theme::apply_local(ui, &theme::Palette::dark());
            // The empty space is the backdrop's switch, as the player bar's
            // is its visualizer's. Everything drawn after this takes its own
            // clicks, and a drag is no click.
            #[cfg(feature = "milkdrop")]
            if ui
                .interact(rect, ui.id().with("lyrics-backdrop"), Sense::click())
                .clicked()
            {
                app.actions.push(Action::ToggleLyricsMilkdrop);
            }
            let top = theme::titlebar_inset(ui.ctx()) + 24.0;
            if app.now_playing().is_some()
                && rect.width() >= COVER_BESIDE_MIN_WIDTH
                && rect.height() >= 480.0
            {
                with_cover(app, ui, rect, top);
                return;
            }
            let show_queue = app.show_queue_panel && rect.width() >= COVER_BESIDE_MIN_WIDTH;
            let width = if show_queue {
                (rect.width() - 48.0).max(0.0)
            } else {
                fullscreen_content_width(rect.width())
            };
            let region = Rect::from_min_max(
                pos2(rect.center().x - width / 2.0, rect.top() + top),
                pos2(rect.center().x + width / 2.0, rect.bottom()),
            );
            let mut content = ui.new_child(UiBuilder::new().max_rect(region));
            fullscreen_header(app, &mut content);
            let compact = rect.height() < 420.0;
            content.add_space(if compact { 8.0 } else { 20.0 });
            if show_queue {
                // The queue belongs to full screen, not to the large cover.
                // Wide, short windows keep it beside the small heading.
                let below =
                    Rect::from_min_max(pos2(region.left(), content.cursor().top()), region.max);
                let queue_width = app.settings.queue_width.clamp(
                    super::queue::FULLSCREEN_COLUMN_MIN,
                    super::queue::FULLSCREEN_COLUMN_MAX,
                );
                let queue_rect =
                    Rect::from_min_max(pos2(below.right() - queue_width, below.top()), below.max);
                let mut queue = ui.new_child(UiBuilder::new().max_rect(queue_rect));
                super::queue::fullscreen_column(app, &mut queue);
                let room =
                    Rect::from_min_max(below.min, pos2(queue_rect.left() - 32.0, below.bottom()));
                let words_width = fullscreen_content_width(room.width());
                let words = Rect::from_min_max(
                    pos2(room.center().x - words_width / 2.0, room.top()),
                    pos2(room.center().x + words_width / 2.0, room.bottom()),
                );
                let mut words = ui.new_child(UiBuilder::new().max_rect(words));
                track_heading(app, &mut words);
                words.add_space(if compact { 8.0 } else { 16.0 });
                fullscreen_contents(app, &mut words);
                return;
            }
            track_heading(app, &mut content);
            content.add_space(if compact { 8.0 } else { 16.0 });
            fullscreen_contents(app, &mut content);
        });
}

/// The widest the lyrics get beside the cover, so lines stay easy to read.
const LYRICS_BESIDE_WIDTH: f32 = 640.0;

/// The narrowest window that shows the cover beside the lyrics; narrower
/// ones keep a single column with a small cover in the heading.
const COVER_BESIDE_MIN_WIDTH: f32 = 900.0;

/// Full screen with the cover large: beside the lyrics when there are
/// words to follow, and alone in the middle when there are none, a calm
/// view of what is playing.
fn with_cover(app: &mut App, ui: &mut egui::Ui, rect: Rect, top: f32) {
    let outer = Rect::from_min_max(
        pos2(rect.left() + 48.0, rect.top() + top),
        pos2(rect.right() - 48.0, rect.bottom() - 40.0),
    );
    let mut header = ui.new_child(UiBuilder::new().max_rect(outer));
    fullscreen_header(app, &mut header);
    let below = Rect::from_min_max(
        pos2(outer.left(), header.min_rect().bottom() + 24.0),
        outer.max,
    );
    // The cover moves aside only for words to read. While they load it
    // stays in the middle, so a song that turns out to have none never
    // moves at all.
    let words = matches!(&app.lyrics, Loadable::Loaded(Some(lyrics)) if !lyrics.instrumental);
    // The queue docks right while its flag is on, in both arrangements.
    // Without it the room below is untouched, preserving the stock layout.
    let gap = 64.0;
    let queue_width = if app.show_queue_panel {
        // Shared with the side panel's persisted width; the column's drag
        // strip below writes the same field.
        app.settings.queue_width.clamp(
            super::queue::FULLSCREEN_COLUMN_MIN,
            super::queue::FULLSCREEN_COLUMN_MAX,
        )
    } else {
        0.0
    };
    let queue_gap = if app.show_queue_panel { gap } else { 0.0 };
    let lyrics_end = below.right() - queue_width - queue_gap;
    if app.show_queue_panel {
        let queue_rect = Rect::from_min_max(
            pos2(below.right() - queue_width, below.top()),
            pos2(below.right(), below.bottom()),
        );
        let mut queue_ui = ui.new_child(UiBuilder::new().max_rect(queue_rect));
        super::queue::fullscreen_column(app, &mut queue_ui);
    }
    if words {
        if app.show_queue_panel {
            // The cover docks left; the lyrics take the middle that remains.
            let room = lyrics_end - below.left();
            let side = (room * 0.42).min(below.height() - 90.0).clamp(160.0, 520.0);
            let column = Rect::from_min_size(
                pos2(below.left(), below.center().y - (side + 90.0) / 2.0),
                vec2(side, side + 90.0),
            );
            big_cover(app, ui, column, Align::Min);
            let lyrics_avail = lyrics_end - column.right() - gap;
            let lyrics_width = lyrics_avail.clamp(80.0, LYRICS_BESIDE_WIDTH);
            // Centre the block between the cover and the queue when there is
            // room to spare; it hugs the cover on narrow windows.
            let lyrics_x = column.right() + gap + (lyrics_avail - lyrics_width).max(0.0) / 2.0;
            let lyrics = Rect::from_min_max(
                pos2(lyrics_x, below.top()),
                pos2(lyrics_x + lyrics_width, below.bottom()),
            );
            let mut content = ui.new_child(UiBuilder::new().max_rect(lyrics));
            fullscreen_contents(app, &mut content);
        } else {
            // The cover and the lyrics are one group, centred in the window.
            let side = (below.width() * 0.38)
                .min(below.height() - 90.0)
                .clamp(200.0, 520.0);
            let lyrics_width = (below.width() - side - gap).min(LYRICS_BESIDE_WIDTH);
            let left = below.center().x - (side + gap + lyrics_width) / 2.0;
            let column = Rect::from_min_size(
                pos2(left, below.center().y - (side + 90.0) / 2.0),
                vec2(side, side + 90.0),
            );
            big_cover(app, ui, column, Align::Min);
            let lyrics = Rect::from_min_max(
                pos2(column.right() + gap, below.top()),
                pos2(column.right() + gap + lyrics_width, below.bottom()),
            );
            let mut content = ui.new_child(UiBuilder::new().max_rect(lyrics));
            fullscreen_contents(app, &mut content);
        }
    } else {
        let span = Rect::from_min_max(
            pos2(below.left(), below.top()),
            pos2(lyrics_end, below.bottom()),
        );
        // Without the queue the span is the whole room, matching the stock
        // centred cover exactly.
        let min_side = if app.show_queue_panel { 160.0 } else { 200.0 };
        let side = (span.height() - 140.0)
            .min(span.width() * 0.5)
            .clamp(min_side, 560.0);
        let column = Rect::from_center_size(span.center(), vec2(side, side + 90.0));
        big_cover(app, ui, column, Align::Center);
        // Why there are no words, quietly, under the song, or that they
        // are still being fetched.
        let (heading, detail) = match &app.lyrics {
            Loadable::Loaded(Some(_)) => (
                gettext(app.locale, "Instrumental"),
                gettext(app.locale, "No timed lyrics for this track."),
            ),
            Loadable::Loaded(None) => (
                gettext(app.locale, "No lyrics"),
                gettext(app.locale, "No lyrics found for this track."),
            ),
            Loadable::Failed(error) => (
                gettext(
                    app.locale,
                    // Translators: Keep {error} unchanged. It is the original failure detail.
                    "Couldn't fetch the lyrics: {error}",
                )
                .replace("{error}", error)
                .into(),
                Default::default(),
            ),
            Loadable::NotLoaded | Loadable::Loading => {
                (gettext(app.locale, "Loading…"), Default::default())
            }
        };
        let heading = ui.painter().text(
            pos2(column.center().x, column.bottom() + 8.0),
            egui::Align2::CENTER_TOP,
            heading,
            theme::semibold(13.0),
            Color32::from_gray(200),
        );
        if matches!(app.lyrics, Loadable::Failed(_)) {
            let retry = Rect::from_center_size(
                pos2(column.center().x, heading.bottom() + 24.0),
                vec2(column.width(), 32.0),
            );
            let mut retry_ui = ui.new_child(
                UiBuilder::new()
                    .max_rect(retry)
                    .layout(Layout::top_down(Align::Center)),
            );
            let label = gettext(app.locale, "Try again");
            if theme::pill_button(&mut retry_ui, &theme::Palette::dark(), &label, false).clicked() {
                app.actions.push(Action::RetryLyrics);
            }
            return;
        }
        ui.painter().text(
            pos2(column.center().x, heading.bottom() + 4.0),
            egui::Align2::CENTER_TOP,
            detail,
            theme::regular(13.0),
            Color32::from_gray(170),
        );
    }
}

/// The playing song's cover filling the top of `column`, with its title and
/// artists beneath, aligned to its left edge or centred.
fn big_cover(app: &mut App, ui: &mut egui::Ui, column: Rect, align: Align) {
    let Some(now) = app.now_playing() else {
        return;
    };
    let side = column.width();
    let cover = Rect::from_min_size(column.min, vec2(side, side));
    let radius = 10.0;
    ui.painter().add(
        egui::epaint::Shadow {
            offset: [0, 18],
            blur: 48,
            spread: 0,
            color: Color32::from_black_alpha(140),
        }
        .as_shape(cover, radius),
    );
    widgets::playing_cover(
        ui,
        &theme::Palette::dark(),
        app.backend.art(),
        "fullscreen-lyrics",
        now.art_url.as_deref().or(now.art_small.as_deref()),
        cover,
        radius,
    );
    let art = now.art_url.is_some() || now.art_small.is_some();
    cover_opens_immersive(app, ui, cover, art);
    let words = Rect::from_min_max(pos2(column.left(), cover.bottom() + 18.0), column.max);
    let mut text = ui.new_child(
        UiBuilder::new()
            .max_rect(words)
            .layout(Layout::top_down(align)),
    );
    text.spacing_mut().item_spacing.y = 4.0;
    text.add(
        egui::Label::new(
            egui::RichText::new(&now.title)
                .font(theme::semibold(22.0))
                .color(Color32::WHITE),
        )
        .truncate(),
    );
    text.add(
        egui::Label::new(
            egui::RichText::new(&now.subtitle)
                .font(theme::regular(14.0))
                .color(Color32::from_gray(225)),
        )
        .truncate(),
    );
}

fn fullscreen_content_width(viewport_width: f32) -> f32 {
    let available = (viewport_width - 48.0).max(0.0);
    (viewport_width * 0.72).clamp(400.0, 960.0).min(available)
}

fn preferred_backdrop_art(small: Option<String>, large: Option<String>) -> Option<String> {
    small.or(large)
}

/// How bright the brightest of the picture may stay behind the words, so a
/// white preset reads like the dimmed art does.
const BACKDROP_GLOW: f32 = 0.2;
/// The dimming's limits: even a dark preset's sparks stay this far under the
/// white of the words, and a bright one is never lost altogether.
const BACKDROP_DIM: std::ops::RangeInclusive<f32> = 0.2..=0.32;

/// How much of the picture's brightness to keep, for one this bright.
fn backdrop_dim(glow: f32) -> f32 {
    (BACKDROP_GLOW / glow.max(0.01)).clamp(*BACKDROP_DIM.start(), *BACKDROP_DIM.end())
}

/// MilkDrop filling `rect`, dimmed so the words stay clear whatever it draws.
/// `false` leaves the art: there is no picture yet, or none to be had.
#[cfg(feature = "milkdrop")]
fn milkdrop_backdrop(app: &mut App, ui: &mut egui::Ui, rect: Rect) -> bool {
    use crate::milkdrop::pane::{Picture, UV};
    if !app.milkdrop_behind_lyrics() {
        return false;
    }
    let ctx = ui.ctx().clone();
    let pixels = rect.size() * ctx.pixels_per_point();
    let picture = app.milkdrop_picture(&ctx, [pixels.x, pixels.y]);
    let Picture::Frame(texture) = picture else {
        if picture == Picture::Waiting {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        } else {
            // No MilkDrop to be had: as if the art was never clicked.
            app.actions.push(Action::LeaveImmersive);
        }
        return false;
    };
    app.immersive_arrived();
    let dim = ctx.animate_value_with_time(
        egui::Id::new("lyrics-backdrop-dim"),
        backdrop_dim(app.milkdrop_glow()),
        crate::motion::seconds(&ctx, 0.5),
    );
    let tint = Color32::from_gray((dim * 255.0).round() as u8);
    ui.painter()
        .with_clip_rect(rect)
        .image(texture, rect, UV, tint);
    if app.now_playing().is_some_and(|now| now.playing) {
        theme::visualiser_frame(&ctx, Some(app.milkdrop_pane_fps()));
    }
    true
}

/// MilkDrop alone, edge to edge and at full brightness, under the root of the
/// window so that the player bar comes and goes over it without resizing it.
/// Returns whether the controls show.
#[cfg(feature = "milkdrop")]
pub fn immersive(app: &mut App, ui: &mut egui::Ui) -> bool {
    use crate::milkdrop::pane::{Picture, UV};
    let ctx = ui.ctx().clone();
    let rect = ctx.viewport_rect();
    ui.painter().rect_filled(rect, 0.0, Color32::BLACK);
    let pixels = rect.size() * ctx.pixels_per_point();
    match app.milkdrop_picture(&ctx, [pixels.x, pixels.y]) {
        Picture::Frame(texture) => {
            ui.painter().image(texture, rect, UV, Color32::WHITE);
        }
        Picture::Waiting => ctx.request_repaint_after(std::time::Duration::from_millis(100)),
        Picture::None => app.actions.push(Action::LeaveImmersive),
    }
    if app.now_playing().is_some_and(|now| now.playing) {
        theme::visualiser_frame(&ctx, Some(app.milkdrop_pane_fps()));
    }
    let moved = ctx.input(|input| input.pointer.delta() != egui::Vec2::ZERO);
    let now = ctx.input(|input| input.time);
    let left = app.immersive_controls(moved, now);
    match left {
        Some(left) => ctx.request_repaint_after(std::time::Duration::from_secs_f64(left)),
        None => ctx.set_cursor_icon(egui::CursorIcon::None),
    }
    left.is_some()
}

/// Everything in immersive mode that is not a control: any click there brings
/// the view back.
#[cfg(feature = "milkdrop")]
pub fn immersive_click(app: &mut App, ui: &mut egui::Ui) {
    egui::CentralPanel::default()
        .frame(Frame::new())
        .show(ui, |ui| {
            let rect = ui.max_rect();
            if ui
                .interact(rect, ui.id().with("immersive"), Sense::click())
                .clicked()
            {
                app.actions.push(Action::LeaveImmersive);
            }
        });
}

/// The cover is the way into immersive mode, if there is MilkDrop to go to.
fn cover_opens_immersive(app: &mut App, ui: &egui::Ui, cover: Rect, art: bool) {
    #[cfg(feature = "milkdrop")]
    if art
        && ui
            .interact(cover, ui.id().with("lyrics-cover"), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
    {
        app.actions.push(Action::EnterImmersive);
    }
    #[cfg(not(feature = "milkdrop"))]
    let _ = (app, ui, cover, art);
}

pub(super) fn fullscreen_background(app: &mut App, ui: &mut egui::Ui) {
    let rect = ui.ctx().viewport_rect();
    ui.painter()
        .rect_filled(rect, 0.0, theme::Palette::dark().window);
    #[cfg(feature = "milkdrop")]
    if milkdrop_backdrop(app, ui, rect) {
        return;
    }
    let art = app
        .now_playing()
        .and_then(|now| preferred_backdrop_art(now.art_small, now.art_url));
    let painter = ui.painter().with_clip_rect(rect);
    let cover = app
        .lyrics_backdrop
        .texture(ui.ctx(), app.backend.art(), art.as_deref())
        .map(|texture| (texture.id(), texture.size_vec2()));
    let artist = (app.settings.lyrics_presentation.background
        == crate::settings::LyricsBackground::Artist)
        .then(|| app.lyrics_artist_image())
        .flatten();
    let portrait = if app.settings.lyrics_presentation.background
        == crate::settings::LyricsBackground::Artist
    {
        app.lyrics_artist_backdrop
            .portrait_texture(
                ui.ctx(),
                app.backend.art(),
                artist
                    .as_ref()
                    .map(|(uri, url)| (uri.as_str(), url.as_str())),
            )
            .map(|texture| (texture.id(), texture.size_vec2()))
    } else {
        None
    };
    // Reset the fade per identity; a late portrait never enters another
    // artist's presentation. The current cover is always the loading fallback.
    let identity = artist.as_ref().map(|(uri, url)| (uri, url));
    let fade = ui.ctx().animate_bool_with_time(
        egui::Id::new("lyrics-portrait-fade").with(identity),
        portrait.is_some(),
        crate::motion::seconds(ui.ctx(), 0.45),
    );
    let animate =
        app.now_playing().is_some_and(|now| now.playing) && !crate::motion::reduced(ui.ctx());
    let time = ui.input(|input| input.time);
    let clock_id = egui::Id::new("lyrics-artwork-clock");
    let mut clock = ui
        .ctx()
        .data(|data| data.get_temp::<BackdropMotion>(clock_id))
        .unwrap_or_default();
    let phase = clock.step(time, animate && (portrait.is_none() || fade < 1.0));
    ui.ctx().data_mut(|data| data.insert_temp(clock_id, clock));
    let portrait_fills_view =
        portrait.is_some() && fade >= 1.0 && app.lyrics_artist_backdrop.is_opaque();
    let opaque = portrait_fills_view || (cover.is_some() && app.lyrics_backdrop.is_opaque());
    let (tint, veil) = backdrop_layers(cover.or(portrait).map(|_| opaque));
    if let Some(tint) = tint {
        let colors = tint.map(Color32::from_gray);
        if !portrait_fills_view && let Some((texture, size)) = cover {
            painter.add(shaded_image(
                texture,
                rect,
                backdrop_uv(rect.size(), size, phase),
                colors,
            ));
        }
        if let Some((texture, size)) = portrait {
            painter.add(shaded_image(
                texture,
                rect,
                cover_uv(rect.size(), size),
                colors.map(|color| color.gamma_multiply(fade)),
            ));
        }
    }
    if animate && portrait.is_none() {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(33));
    }
    if let Some(veil) = veil {
        let [top, bottom] = veil.map(Color32::from_black_alpha);
        painter.add(widgets::vertical_gradient(rect, top, bottom));
    }
}

/// How much of its light the backdrop keeps at the top of the view and at
/// the bottom. It darkens downwards, so the words and the player bar read
/// over any cover.
const BACKDROP_LIGHT: [f32; 2] = [135.0 / 255.0, 135.0 / 255.0 * 160.0 / 255.0];

/// The tint of the blurred art before anything darkens it.
const BACKDROP_ART: u8 = 180;

/// What the backdrop paints, each as its shade at the top and at the bottom
/// of the view: the tint of the blurred art, and black over the whole view.
///
/// `art` is whether the art fills its whole picture, `None` while there is
/// no art. Art that does is tinted as dark as the black would make it and
/// needs no black: one layer the size of the window instead of two. A cover
/// with see-through parts shows the window through them, which only the
/// black darkens, so it keeps its own tint and the black over it. Without
/// art the black lies over the bare window.
fn backdrop_layers(art: Option<bool>) -> (Option<[u8; 2]>, Option<[u8; 2]>) {
    let black = BACKDROP_LIGHT.map(|light| (255.0 * (1.0 - light)).round() as u8);
    match art {
        Some(true) => {
            let tint = |light: f32| (f32::from(BACKDROP_ART) * light).round() as u8;
            (Some(BACKDROP_LIGHT.map(tint)), None)
        }
        Some(false) => (Some([BACKDROP_ART; 2]), Some(black)),
        None => (None, Some(black)),
    }
}

/// `texture` over `rect`, cut to `uv` and tinted from `top` down to `bottom`.
fn shaded_image(
    texture: egui::TextureId,
    rect: Rect,
    uv: Rect,
    [top, bottom]: [Color32; 2],
) -> egui::Shape {
    let mut mesh = egui::Mesh::with_texture(texture);
    for (pos, uv, color) in [
        (rect.left_top(), uv.left_top(), top),
        (rect.right_top(), uv.right_top(), top),
        (rect.right_bottom(), uv.right_bottom(), bottom),
        (rect.left_bottom(), uv.left_bottom(), bottom),
    ] {
        mesh.vertices.push(egui::epaint::Vertex { pos, uv, color });
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    egui::Shape::mesh(mesh)
}

fn cover_uv(view: egui::Vec2, image: egui::Vec2) -> Rect {
    let ratio = (view.x / view.y.max(1.0)) / (image.x / image.y.max(1.0));
    let size = if ratio > 1.0 {
        vec2(1.0, 1.0 / ratio)
    } else {
        vec2(ratio, 1.0)
    };
    Rect::from_center_size(pos2(0.5, 0.5), size)
}

/// A paused picture retains both its zoom and phase. Re-entering motion
/// starts at that exact frame, rather than including time spent paused or
/// with reduced motion. A new reduced-motion session starts at phase zero.
#[derive(Clone, Copy, Default)]
struct BackdropMotion {
    phase: f64,
    last: Option<f64>,
    advancing: bool,
}

impl BackdropMotion {
    fn step(&mut self, now: f64, advancing: bool) -> f64 {
        if advancing
            && self.advancing
            && let Some(last) = self.last
        {
            // A hidden/restored window must not catch up a long interval.
            self.phase += (now - last).clamp(0.0, 0.1);
        }
        self.last = Some(now);
        self.advancing = advancing;
        self.phase
    }
}

/// Move the crop inside a zoomed image, never revealing its outside edge.
fn backdrop_uv(view: egui::Vec2, image: egui::Vec2, phase: f64) -> Rect {
    let crop = cover_uv(view, image);
    let size = crop.size() / 1.12;
    let room = (egui::Vec2::splat(1.0) - size) * 0.5;
    let phase = (phase * 0.075) as f32;
    let center = pos2(
        0.5 + room.x * 0.45 * phase.sin(),
        0.5 + room.y * 0.45 * (phase * 0.7).cos(),
    );
    Rect::from_center_size(center, size)
}

/// Before the first timestamp, reserve the first entry without inventing a
/// sung line. Empty timed entries count, and original indices remain stable.
fn context_range(
    len: usize,
    active: Option<usize>,
    previous: u8,
    next: u8,
) -> std::ops::Range<usize> {
    if len == 0 {
        return 0..0;
    }
    let after = usize::from(next.min(5));
    let Some(active) = active else {
        return 0..len.min(1 + after);
    };
    let active = active.min(len - 1);
    active.saturating_sub(usize::from(previous.min(3)))..len.min(active.saturating_add(1 + after))
}

fn fullscreen_header(app: &mut App, ui: &mut egui::Ui) {
    let palette = theme::Palette::dark();
    ui.horizontal(|ui| {
        theme::text(
            ui,
            gettext(app.locale, "Lyrics"),
            theme::bold(18.0),
            palette.text,
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if theme::icon_button(
                ui,
                Icon::Shrink,
                18.0,
                palette.text,
                palette.text,
                &gettext(app.locale, "Leave full screen (Esc)"),
            )
            .clicked()
            {
                app.actions.push(Action::SetLyricsFullscreen(false));
            }
            let loaded = matches!(&app.lyrics, Loadable::Loaded(Some(_)));
            if loaded
                && !app.lyrics_following
                && theme::pill_button(
                    ui,
                    &palette,
                    &pgettext(app.locale, "lyrics", "Follow"),
                    false,
                )
                .clicked()
            {
                app.actions.push(Action::FollowLyrics);
            }
        });
    });
}

fn track_heading(app: &mut App, ui: &mut egui::Ui) {
    if let Some(now) = app.now_playing() {
        ui.horizontal(|ui| {
            let size = if ui.available_height() < 350.0 {
                44.0
            } else {
                52.0
            };
            let (rect, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
            widgets::playing_cover(
                ui,
                &theme::Palette::dark(),
                app.backend.art(),
                "lyrics-heading",
                app.small_art(&now, size),
                rect,
                4.0,
            );
            let art = now.art_url.is_some() || now.art_small.is_some();
            cover_opens_immersive(app, ui, rect, art);
            ui.vertical(|ui| {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(&now.title)
                            .font(theme::semibold(22.0))
                            .color(Color32::WHITE),
                    )
                    .truncate(),
                );
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(&now.subtitle)
                            .font(theme::regular(13.0))
                            .color(Color32::from_gray(235)),
                    )
                    .truncate(),
                );
            });
        });
    }
}

fn fullscreen_contents(app: &mut App, ui: &mut egui::Ui) {
    let palette = theme::Palette::dark();
    let Some(now) = app.now_playing() else {
        widgets::empty_state(
            ui,
            &palette,
            Icon::Mic,
            &gettext(app.locale, "Nothing playing"),
            &gettext(app.locale, "Play a song to see its lyrics."),
        );
        return;
    };
    let lyrics = match &app.lyrics {
        Loadable::NotLoaded | Loadable::Loading => {
            widgets::loading_row(ui, &palette, app.locale);
            return;
        }
        Loadable::Failed(error) => {
            let message = gettext(
                app.locale,
                // Translators: Keep {error} unchanged. It is the original failure detail.
                "Couldn't fetch the lyrics: {error}",
            )
            .replace("{error}", error);
            ui.add_space(8.0);
            theme::text(ui, message, theme::regular(13.0), palette.text);
            ui.add_space(8.0);
            if theme::pill_button(ui, &palette, &gettext(app.locale, "Try again"), false).clicked()
            {
                app.actions.push(Action::RetryLyrics);
            }
            return;
        }
        Loadable::Loaded(None) => {
            widgets::empty_state(
                ui,
                &palette,
                Icon::Mic,
                &gettext(app.locale, "No lyrics"),
                &gettext(app.locale, "No lyrics found for this track."),
            );
            return;
        }
        Loadable::Loaded(Some(lyrics)) if lyrics.instrumental => {
            widgets::empty_state(
                ui,
                &palette,
                Icon::Music,
                &gettext(app.locale, "Instrumental"),
                &gettext(app.locale, "No timed lyrics for this track."),
            );
            return;
        }
        Loadable::Loaded(Some(lyrics)) => lyrics.clone(),
    };

    let active = lyrics.active_line(now.position_ms);
    if !app
        .actions
        .iter()
        .any(|action| matches!(action, Action::FollowLyrics))
    {
        app.actions.push(Action::LyricsLineShown(active));
    }
    let viewport = ui.available_rect_before_wrap();
    let manual_scroll = ui.rect_contains_pointer(viewport)
        && ui.input(|input| {
            input.smooth_scroll_delta.y != 0.0
                || (input.pointer.primary_down() && input.pointer.delta().y != 0.0)
        });
    let following = app.lyrics_following && !manual_scroll;
    let context = following && lyrics.synced;
    let range = if context {
        let settings = app.settings.lyrics_presentation;
        context_range(lyrics.lines.len(), active, settings.previous, settings.next)
    } else {
        0..lyrics.lines.len()
    };
    let context_gap = if viewport.height() < 260.0 { 8.0 } else { 18.0 };
    let size = if context {
        let settings = app.settings.lyrics_presentation;
        let slots = (usize::from(settings.previous.min(3)) + 1 + usize::from(settings.next.min(5)))
            .min(lyrics.lines.len())
            .max(1);
        let base = (ui.available_width() * 0.046)
            .min(viewport.height() / (slots as f32 * 1.7))
            .clamp(22.0, 42.0);
        let measured: f32 = range
            .clone()
            .map(|index| {
                let text = &lyrics.lines[index].text;
                crate::bidi::layout(
                    ui.painter(),
                    if text.is_empty() { "\u{266a}" } else { text },
                    theme::bold(base * SUNG_LINE_GROWTH),
                    palette.text,
                    ui.available_width() / SUNG_LINE_GROWTH,
                    usize::MAX,
                    None,
                )
                .size()
                .y + context_gap
            })
            .sum();
        (base * ((viewport.height() - 18.0).max(1.0) / measured.max(1.0)).min(1.0))
            .clamp(22.0, base)
    } else {
        (ui.available_width() * 0.046).clamp(28.0, 42.0)
    };
    let shift = if context {
        let start = range.start as f32;
        let animated = ui.ctx().animate_value_with_time(
            egui::Id::new("lyrics-context-position").with(&now.uri),
            start,
            crate::motion::seconds(ui.ctx(), 0.3),
        );
        (start - animated).clamp(-1.0, 1.0) * (size * 1.5 + context_gap)
    } else {
        0.0
    };
    let quiet = palette
        .text
        .gamma_multiply(if app.milkdrop_behind_lyrics() {
            0.62
        } else {
            0.48
        });
    let animation = crate::motion::scroll(ui.ctx(), 0.35);
    let follow = following && app.lyrics_line_shown != Some(active);
    let entering_manual = manual_scroll && app.lyrics_following && lyrics.synced;
    ui.spacing_mut().scroll.fade.strength = 0.0;
    let mut scroll = egui::ScrollArea::vertical()
        .id_salt(("fullscreen-lyrics-scroll", &now.uri, context))
        .auto_shrink([false, false]);
    if context && follow {
        scroll = scroll.vertical_scroll_offset(0.0);
    }
    scroll.show(ui, |ui| {
        if context {
            ui.add_space(shift);
        }
        if !context {
            ui.add_space(if lyrics.synced {
                (viewport.height() * SUNG_LINE_AT - size).max(12.0)
            } else {
                12.0
            });
        }
        for index in range.clone() {
            let line = &lyrics.lines[index];
            let is_active = active == Some(index);
            let lit = ui.ctx().animate_bool_with_time(
                egui::Id::new("lyric-line").with(("fullscreen", &now.uri, index)),
                is_active,
                crate::motion::seconds(ui.ctx(), 0.3),
            );
            let color = if lyrics.synced {
                blend(quiet, app.palette.accent, lit)
            } else {
                palette.text
            };
            let grown = if lyrics.synced {
                1.0 + (SUNG_LINE_GROWTH - 1.0) * lit
            } else {
                1.0
            };
            let text = if line.text.is_empty() && lyrics.synced {
                "\u{266a}"
            } else {
                line.text.as_str()
            };
            // Scale the two cached glyph sizes through the animation.
            let (drawn, scale) = drawn_from(grown);
            let galley = crate::bidi::layout(
                ui.painter(),
                text,
                theme::bold(size * drawn),
                color,
                ui.available_width() / SUNG_LINE_GROWTH * drawn,
                usize::MAX,
                None,
            );
            let response = ui.add(egui::Label::new(scaled(galley, scale)).sense(Sense::click()));
            if lyrics.synced
                && response.clicked()
                && let Some(at_ms) = line.at_ms
            {
                app.actions.push(Action::Seek(at_ms));
                app.actions.push(Action::FollowLyrics);
            }
            if is_active && (entering_manual || (!context && follow)) {
                show_sung_line(
                    ui,
                    response.rect,
                    if entering_manual {
                        Some(egui::style::ScrollAnimation::none())
                    } else {
                        Some(animation)
                    },
                );
            }
            // A long previous line must not push the current one outside the
            // context viewport. Scroll only if the current line cannot fit.
            if context && is_active && follow && response.rect.bottom() > viewport.bottom() {
                ui.scroll_to_rect(response.rect, Some(Align::Center));
            }
            ui.add_space(if context { context_gap } else { 27.0 });
        }
        if let Some(source) = credit(app.locale, &lyrics) {
            theme::text(ui, source, theme::regular(12.0), palette.dim);
        }
        if !context && following && !lyrics.synced && now.duration_ms > 0 {
            let fraction =
                (f64::from(now.position_ms) / f64::from(now.duration_ms)).clamp(0.0, 1.0);
            let content = ui.min_rect();
            let y = content.top() + content.height() * fraction as f32;
            ui.scroll_to_rect_animation(
                Rect::from_min_max(pos2(content.left(), y), pos2(content.right(), y + 1.0)),
                Some(Align::Center),
                animation,
            );
        }
        if !context {
            ui.add_space((viewport.height() * (1.0 - SUNG_LINE_AT)).max(60.0));
        }
    });
    if manual_scroll && app.lyrics_following {
        app.actions.push(Action::PauseLyricsFollow);
    }
    if now.playing
        && lyrics.synced
        && let Some(next) = lyrics
            .lines
            .iter()
            .filter_map(|line| line.at_ms)
            .find(|at| *at > now.position_ms)
    {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(u64::from(
                next - now.position_ms,
            )));
    }
}

#[cfg(test)]
mod tests {
    use super::{credit, fullscreen_content_width, preferred_backdrop_art};

    #[test]
    fn lyrics_context_keeps_indices_and_handles_the_edges() {
        use super::context_range;
        assert_eq!(context_range(0, Some(0), 1, 2), 0..0);
        assert_eq!(context_range(10, None, 1, 2), 0..3);
        assert_eq!(context_range(10, Some(0), 1, 2), 0..3);
        assert_eq!(context_range(10, Some(5), 1, 2), 4..8);
        assert_eq!(context_range(10, Some(9), 1, 2), 8..10);
        assert_eq!(context_range(2, Some(1), 3, 5), 0..2);
        assert_eq!(context_range(10, Some(5), 0, 0), 5..6);
        assert_eq!(context_range(10, Some(5), 255, 255), 2..10);
    }

    #[test]
    fn moving_background_never_exposes_an_edge() {
        use super::backdrop_uv;
        for view in [egui::vec2(760.0, 520.0), egui::vec2(1920.0, 1080.0)] {
            for image in [egui::vec2(640.0, 640.0), egui::vec2(1200.0, 500.0)] {
                for phase in [0.0, 1.0, 60.0, 120.0, 9999.0] {
                    let uv = backdrop_uv(view, image, phase);
                    assert!(
                        uv.left() >= 0.0
                            && uv.right() <= 1.0
                            && uv.top() >= 0.0
                            && uv.bottom() <= 1.0
                    );
                }
            }
        }
    }

    #[test]
    fn background_pause_resume_and_reduced_motion_preserve_the_exact_crop() {
        use super::{BackdropMotion, backdrop_uv};
        let view = egui::vec2(1280.0, 800.0);
        let image = egui::vec2(640.0, 640.0);
        let crop = |phase| backdrop_uv(view, image, phase);
        let mut clock = BackdropMotion::default();
        let initial = crop(clock.step(10.0, true));
        let playing = crop(clock.step(10.033, true));
        assert_ne!(playing, initial);
        for time in [10.066, 12.0, 20.0] {
            assert_eq!(
                crop(clock.step(time, false)),
                playing,
                "pause freezes the last frame"
            );
        }
        assert_eq!(
            crop(clock.step(60.0, true)),
            playing,
            "resume begins at the paused frame"
        );
        let resumed = crop(clock.step(60.033, true));
        assert_ne!(resumed, playing);
        for time in [60.066, 70.0, 120.0] {
            assert_eq!(
                crop(clock.step(time, false)),
                resumed,
                "reduced motion freezes the last frame"
            );
        }
        assert_eq!(crop(clock.step(121.0, true)), resumed);
        let mut still = BackdropMotion::default();
        assert_eq!(crop(still.step(500.0, false)), initial);
        assert_eq!(crop(still.step(9999.0, false)), initial);
    }

    #[test]
    fn the_words_credit_who_they_come_from() {
        use crate::lyrics::{Lyrics, Source};
        let locale = crate::i18n::Locale::English;
        let from = |source| Lyrics {
            source,
            ..Lyrics::default()
        };
        assert_eq!(
            credit(
                locale,
                &from(Some(Source::Spotify {
                    provider: Some("Musixmatch".into())
                }))
            )
            .as_deref(),
            Some("Lyrics provided by Musixmatch")
        );
        assert_eq!(
            credit(locale, &from(Some(Source::Spotify { provider: None }))).as_deref(),
            Some("Lyrics from Spotify"),
            "no provider is claimed when Spotify names none"
        );
        assert_eq!(
            credit(locale, &from(Some(Source::Lrclib))).as_deref(),
            Some("Lyrics from LRCLIB")
        );
        assert_eq!(credit(locale, &from(None)), None);
    }

    /// A line growing into the sung line is laid out at one of two sizes all
    /// the way, and scaled to the rest, so the font atlas is asked for two
    /// sizes however long the songs go on.
    #[test]
    fn a_growing_line_is_drawn_from_the_quiet_or_the_sung_letters() {
        let sung = super::SUNG_LINE_GROWTH;
        for step in 0..=300 {
            let grown = 1.0 + (sung - 1.0) * step as f32 / 300.0;
            let (drawn, scale) = super::drawn_from(grown);
            assert!(drawn == 1.0 || drawn == sung, "step {step}");
            assert!((drawn * scale - grown).abs() < 1e-6, "step {step}");
        }
        // At rest a line is its letters as they were drawn.
        assert_eq!(super::drawn_from(1.0), (1.0, 1.0));
        assert_eq!(super::drawn_from(sung), (sung, 1.0));
    }

    /// A lyric line laid out at `size` points.
    fn line(ui: &egui::Ui, size: f32) -> std::sync::Arc<egui::Galley> {
        line_of(ui, "Words of a song", size)
    }

    /// `text` as a lyric line laid out at `size` points.
    fn line_of(ui: &egui::Ui, text: &str, size: f32) -> std::sync::Arc<egui::Galley> {
        crate::bidi::layout(
            ui.painter(),
            text,
            crate::theme::bold(size),
            egui::Color32::WHITE,
            f32::INFINITY,
            usize::MAX,
            None,
        )
    }

    /// What the font atlas holds after a pass that draws `pass`.
    fn atlas_after(ctx: &egui::Context, pass: impl Fn(&egui::Ui)) -> egui::ColorImage {
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| pass(ui));
        output.textures_delta.clear();
        ctx.fonts(|fonts| fonts.image())
    }

    /// A scaled line takes the room of its size and is made of the letters
    /// already in the font atlas, where a line laid out at a size of its own
    /// adds its letters to it.
    #[test]
    fn a_scaled_line_adds_no_letters_to_the_font_atlas() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        // Fonts set on a context take effect from its next pass.
        ctx.run_ui(egui::RawInput::default(), |_| {})
            .textures_delta
            .clear();
        let before = atlas_after(&ctx, |ui| {
            let _galley = line(ui, 30.0);
        });
        let after = atlas_after(&ctx, |ui| {
            let size = line(ui, 30.0).size();
            for step in 1..=20 {
                let scale = 1.0 + 0.15 * step as f32 / 20.0;
                let grown = super::scaled(line(ui, 30.0), scale).size();
                assert!((grown.x - size.x * scale).abs() < 0.01, "step {step}");
                assert!((grown.y - size.y * scale).abs() < 0.01, "step {step}");
            }
        });
        assert!(before == after, "a scaled line added letters");
        let resized = atlas_after(&ctx, |ui| {
            let _galley = line(ui, 31.5);
        });
        assert!(after != resized, "a size of its own adds its letters");
    }

    /// Whether every letter `galley` draws has its middle inside the span
    /// its glyph says it takes.
    fn letters_in_place(galley: &egui::Galley) -> bool {
        galley.rows.iter().all(|placed| {
            let row = &placed.row;
            row.glyphs.iter().all(|glyph| {
                if glyph.uv_rect.is_nothing() {
                    return true;
                }
                let first = glyph.first_vertex as usize;
                let quad = &row.visuals.mesh.vertices[first..first + 4];
                let middle = quad.iter().map(|vertex| vertex.pos.x).sum::<f32>() / 4.0;
                (glyph.pos.x..=glyph.max_x()).contains(&middle)
            })
        })
    }

    /// A scaled line's glyphs say where its letters now are. An emoji's
    /// picture is painted from its glyph, so on a growing line it would
    /// otherwise stay where the emoji was laid out, off its place by more
    /// the further along the line it is.
    #[test]
    fn a_scaled_line_keeps_each_glyph_under_its_letter() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        // Fonts set on a context take effect from its next pass.
        ctx.run_ui(egui::RawInput::default(), |_| {})
            .textures_delta
            .clear();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let text = "Words of a song that goes on \u{1F600} and on";
            let laid_out = line_of(ui, text, 30.0);
            assert!(letters_in_place(&laid_out), "as laid out");
            for scale in [0.935, 1.05, 1.075] {
                let scaled = super::scaled(laid_out.clone(), scale);
                assert!(letters_in_place(&scaled), "scaled by {scale}");
            }
        });
        output.textures_delta.clear();
    }

    /// The backdrop is one layer as dark as the three it was: the art at 180
    /// of 255, under black at 120, under a gradient to black that reached 95
    /// at the bottom. Without art the same black lies over the bare window.
    #[test]
    fn the_backdrop_is_one_layer_as_dark_as_the_three_it_was() {
        let veiled = 1.0 - 120.0 / 255.0;
        let shaded = veiled * (1.0 - 95.0 / 255.0);
        let (tint, veil) = super::backdrop_layers(Some(true));
        let art = |light: f32| (180.0 * light).round() as u8;
        assert_eq!(tint, Some([art(veiled), art(shaded)]));
        assert_eq!(tint, Some([95, 60]));
        assert_eq!(veil, None, "art that fills its picture needs no black");
        assert_eq!(super::backdrop_layers(None), (None, Some([120, 170])));
    }

    /// A cover with see-through parts shows the window through them, and
    /// only black over the whole view darkens that. So it is the art at 180
    /// under the two blacks as one, which leaves the art as dark as before.
    #[test]
    fn a_see_through_cover_keeps_the_black_over_it() {
        let (tint, veil) = super::backdrop_layers(Some(false));
        assert_eq!(tint, Some([180, 180]));
        assert_eq!(veil, Some([120, 170]));
        let under = |veil: u8| (180.0 * (1.0 - f32::from(veil) / 255.0)).round() as u8;
        let (whole, _) = super::backdrop_layers(Some(true));
        assert_eq!(whole, Some([under(120), under(170)]));
    }

    #[test]
    fn fullscreen_backdrop_prefers_small_art_with_large_art_as_fallback() {
        let small = "small".to_string();
        let large = "large".to_string();
        assert_eq!(
            preferred_backdrop_art(Some(small.clone()), Some(large.clone())),
            Some(small)
        );
        assert_eq!(
            preferred_backdrop_art(None, Some(large.clone())),
            Some(large)
        );
        assert_eq!(preferred_backdrop_art(None, None), None);
    }

    #[test]
    fn fullscreen_content_width_never_inverts_a_narrow_viewport() {
        for viewport_width in [0.0, 24.0, 47.0, 48.0, 64.0, 760.0, 2_000.0] {
            let width = fullscreen_content_width(viewport_width);
            assert!(width >= 0.0);
            assert!(width <= (viewport_width - 48.0).max(0.0));
        }
        assert_eq!(fullscreen_content_width(47.0), 0.0);
        assert_eq!(fullscreen_content_width(2_000.0), 960.0);
    }

    /// A white picture ends up as dark as the dimmed art, and full white
    /// words on it above WCAG's 7:1.
    #[test]
    fn white_is_dimmed_until_the_words_read_on_it() {
        let dim = super::backdrop_dim(1.0);
        let linear = |value: f32| ((value + 0.055) / 1.055).powf(2.4);
        let contrast = 1.05 / (linear(dim) + 0.05);
        assert!(contrast >= 7.0, "{contrast}");
    }

    #[test]
    fn a_dark_picture_is_dimmed_less_but_never_left_alone() {
        assert!(super::backdrop_dim(0.1) > super::backdrop_dim(1.0));
        assert!(super::backdrop_dim(0.0) <= 0.32);
    }
}
