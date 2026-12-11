//! The words of the playing track, in a side panel that follows the song.

use egui::{Align, Color32, Frame, Layout, Margin, Rect, Sense, UiBuilder, pos2, vec2};

use crate::app::{App, NowPlaying};
use crate::i18n::gettext;
use crate::model::{Action, Loadable, Page};
use crate::theme::{self, Icon};

use super::widgets;

const LINE_SIZE: f32 = 19.0;
const LINE_GAP: f32 = 10.0;
/// The gap between lines in full screen, wider than the panel's.
const FULLSCREEN_LINE_GAP: f32 = 27.0;
/// Where the line being sung sits, as a fraction of the visible lyrics from
/// the top: high up, so the lines to come fill most of the view.
const SUNG_LINE_AT: f32 = 0.2;

/// How much bigger the line being sung is in full screen.
const SUNG_LINE_GROWTH: f32 = 1.15;

/// How far the top of a `line_height` row sits from the top of the view when
/// it is scrolled to where a sung line sits. A row too tall to rise that far
/// sits at the top instead.
fn above_sung_line(viewport: f32, line_height: f32) -> f32 {
    (viewport * SUNG_LINE_AT - line_height / 2.0).max(0.0)
}

/// Scrolls so the middle of `line` sits `SUNG_LINE_AT` of the way down the
/// visible lyrics.
fn show_sung_line(ui: &egui::Ui, line: Rect, animation: Option<egui::style::ScrollAnimation>) {
    let above = above_sung_line(ui.clip_rect().height(), line.height());
    let target = Rect::from_min_max(pos2(line.left(), line.top() - above), line.max);
    match animation {
        Some(animation) => ui.scroll_to_rect_animation(target, Some(Align::Min), animation),
        None => ui.scroll_to_rect(target, Some(Align::Min)),
    }
}

/// The empty room to leave past the last line so the line being sung can
/// rise to where a sung line sits. `content_below` runs from that line's
/// centre to the last line's bottom plus the gap after it: once it already
/// reaches that far, no room is needed, and none is needed when no line is
/// being sung. A row too tall to rise to that position uses the same clamped
/// target as `show_sung_line`.
fn room_after_sung_line(viewport: f32, line_height: f32, content_below: Option<f32>) -> f32 {
    content_below.map_or(0.0, |below| {
        (viewport - above_sung_line(viewport, line_height) - line_height / 2.0 - below).max(0.0)
    })
}

/// The room from the sung line's centre to the last line's bottom, plus the
/// gap the drawing loop leaves after the last line.
fn content_below_sung_line(
    sung_center: Option<f32>,
    last_bottom: f32,
    trailing_gap: f32,
) -> Option<f32> {
    sung_center.map(|center| (last_bottom - center).max(0.0) + trailing_gap)
}

/// The room to leave past the last lyric line. Timed words leave only what
/// the sung line still needs to rise; words without timing have no line to
/// raise, so they keep just this small floor.
const UNSYNCED_END_ROOM: f32 = 60.0;

fn end_room(viewport: f32, synced: bool, line_height: f32, content_below: Option<f32>) -> f32 {
    if synced {
        room_after_sung_line(viewport, line_height, content_below)
    } else {
        UNSYNCED_END_ROOM
    }
}

/// How long a line takes to light up or fade.
const LIGHT_UP_SECONDS: f32 = 0.22;

/// A music note's row, in multiples of the line's font size.
const MUSIC_NOTE_HEIGHT: f32 = 1.2;

/// A timed line with no words is the band playing on, which Spotify marks
/// with a music note. It is the icon rather than a "\u{266a}" in the text,
/// because the interface fonts may have no such glyph. Its size stays put
/// while it lights up, so the icon is drawn at one size only.
fn music_note(ui: &mut egui::Ui, size: f32, color: Color32, sense: Sense) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(size, size * MUSIC_NOTE_HEIGHT), sense);
    theme::paint_icon(ui, Icon::Music, rect, size * 0.9, color);
    response
}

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
        ui,
        "lyrics-panel",
        theme::SIDE_PANEL_MIN_WIDTH..=640.0,
        app.settings.lyrics_width,
        ui.available_width() - super::topbar::least_width(ui.ctx()),
    );
    let panel = egui::Panel::right("lyrics-panel")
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
        let window_controls = super::window_controls_reservation(
            ui.ctx(),
            app.show_queue_panel,
            app.show_lyrics_panel,
            ui.available_width(),
        );
        ui.add_space(window_controls.lyrics_top);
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
            });
        });
        ui.add_space(8.0);
        let room = ui.available_rect_before_wrap();
        contents(app, ui);
        sync_button(app, ui, room, &palette);
    });
    let current_width = response.response.rect.width();
    if (app.settings.lyrics_width - current_width).abs() > 1.0
        && super::panel_width_chosen(ui, "lyrics-panel", &fit)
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
    let gesture = scroll_gesture(ui, ui.available_rect_before_wrap());
    let following = app.lyrics_following && !gesture;
    let follow = following && app.lyrics_line_shown != Some(active);
    // The line being sung is bold and in the accent colour; every other
    // line is quiet, regular text, the same before and after it has been
    // sung. A line takes 220 ms to light up or fade, as in omarchy-lyrics.
    let quiet = palette.text.gamma_multiply(0.45);
    let scroll = crate::autoscroll::show(
        ui,
        "lyrics-scroll",
        egui::ScrollArea::vertical().auto_shrink([false, false]),
        egui::Vec2b::new(false, true),
        |ui| {
            let top = ui.cursor().top();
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
            // Where the line being sung and the last line end, for the room
            // the last line needs below it.
            let mut sung_center = None;
            let mut sung_height = 0.0;
            let mut last_bottom = 0.0;
            for (index, line) in lyrics.lines.iter().enumerate() {
                snap_to_pixel(ui, top);
                let is_active = active == Some(index);
                let lit = ui.ctx().animate_bool_with_time(
                    egui::Id::unique("lyric-line").with(index),
                    is_active,
                    crate::motion::seconds(ui.ctx(), LIGHT_UP_SECONDS),
                );
                let color = blend(quiet, palette.accent, lit);
                let font = if lit > 0.5 {
                    theme::bold(LINE_SIZE)
                } else {
                    theme::regular(LINE_SIZE)
                };
                let text = line.text.as_str();
                let sense = if lyrics.synced {
                    Sense::click()
                } else {
                    Sense::hover()
                };
                let response = if text.is_empty() && lyrics.synced {
                    music_note(ui, LINE_SIZE, color, sense)
                } else if crate::bidi::is_rtl(text) {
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
                if is_active {
                    sung_center = Some(rect.center().y);
                    sung_height = rect.height();
                }
                last_bottom = rect.bottom();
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
            // Words without timing can only be followed by the clock: sit
            // at the part of the text the song is probably at.
            if following && !lyrics.synced && now.duration_ms > 0 {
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
            // Room for the last line to rise to where a sung line sits, only
            // as far as the line being sung still has to rise.
            ui.add_space(end_room(
                ui.clip_rect().height(),
                lyrics.synced,
                sung_height,
                content_below_sung_line(sung_center, last_bottom, LINE_GAP),
            ));
        },
    );
    crate::autoscroll::lyrics(ui, scroll.id);
    if scrolled_by_hand(ui, &scroll, gesture) && app.lyrics_following {
        app.actions.push(Action::PauseLyricsFollow);
    }
    // A scroll that moved nothing leaves the line for the next quiet frame
    // to scroll to, and a Sync lyrics click resets it after drawing.
    if !gesture
        && !app
            .actions
            .iter()
            .any(|action| matches!(action, Action::FollowLyrics))
    {
        app.actions.push(Action::LyricsLineShown {
            line: active,
            fullscreen: false,
        });
    }
}

/// Moves the cursor down to the next whole pixel below `top`, the top of
/// the scrolled lines. egui puts that top on a whole pixel and then nudges
/// it by up to 1/64 point, and snaps each line of text to a pixel on its
/// own. A line that sat half a pixel off the grid flipped between two
/// pixels with that nudge as the panel scrolled, and wiggled against its
/// neighbours. A line on a whole pixel moves with the others.
fn snap_to_pixel(ui: &mut egui::Ui, top: f32) {
    let pixels_per_point = ui.pixels_per_point();
    let at = ui.cursor().top() - top;
    // The hundredth of a pixel absorbs float error, so a line already on
    // the grid stays where it is.
    let snapped = (at * pixels_per_point - 0.01).ceil() / pixels_per_point;
    ui.add_space((snapped - at).max(0.0));
}

/// How long full screen lyrics keep their controls, the player bar and the
/// scroll bar, after the last input.
const CONTROLS_LINGER_SECONDS: f64 = 3.0;
/// How long the player bar takes to slide away or back.
const CONTROLS_SLIDE_SECONDS: f32 = 0.3;

fn controls_id() -> egui::Id {
    egui::Id::unique("fullscreen-lyrics-last-input")
}

/// How much of full screen lyrics' controls shows: 1 while there has been
/// input in the last three seconds, the pointer rests on the player bar, or
/// a menu or popup is open; 0 once they have gone. In between they are
/// sliding or fading. `typed` is [`typed`], read before the shortcuts took
/// their keys.
pub fn fullscreen_controls(app: &App, ctx: &egui::Context, typed: bool) -> f32 {
    let open = egui::Popup::is_any_open(ctx) || app.show_devices;
    controls_shown(ctx, open, typed)
}

/// Whether this frame carries a key or typed text. A shortcut takes its key
/// out of the frame, so this is read before the shortcuts run. Media and
/// volume keys do not count: they work the music through the system's media
/// controls, and pressing one is not reaching for the window.
pub fn typed(ctx: &egui::Context) -> bool {
    ctx.input(|input| {
        input.events.iter().any(|event| match event {
            egui::Event::Key { key, .. } => !media_key(*key),
            egui::Event::Text(_) => true,
            _ => false,
        })
    })
}

/// The keys that play, skip and set the volume. Windows hands them to the
/// focused window as well as to the media controls.
fn media_key(key: egui::Key) -> bool {
    use egui::Key;
    matches!(
        key,
        Key::MediaPlayPause
            | Key::MediaTrackNext
            | Key::MediaTrackPrevious
            | Key::MediaStop
            | Key::AudioVolumeMute
            | Key::AudioVolumeDown
            | Key::AudioVolumeUp
    )
}

/// [`fullscreen_controls`], where `open` says a menu or the device list
/// holds the controls.
fn controls_shown(ctx: &egui::Context, open: bool, typed: bool) -> f32 {
    let now = ctx.input(|input| input.time);
    let moved = ctx.input(|input| {
        input.pointer.delta() != egui::Vec2::ZERO
            || input.pointer.any_down()
            || input.pointer.any_released()
            || input.smooth_scroll_delta != egui::Vec2::ZERO
    });
    let input = typed || moved;
    let viewport = ctx.viewport_rect();
    let bar = Rect::from_min_max(
        pos2(
            viewport.left(),
            viewport.bottom() - theme::PLAYER_BAR_HEIGHT,
        ),
        viewport.max,
    );
    let over_bar = ctx
        .input(|input| input.pointer.hover_pos())
        .is_some_and(|pointer| bar.contains(pointer));
    // The last input and whether the controls showed on the last frame.
    let previous = ctx.data(|data| data.get_temp::<(f64, bool)>(controls_id()));
    // The pointer holds the bar only once it is there to hold: resting where
    // a hidden bar would be does not bring it back.
    let was_shown = previous.is_none_or(|(_, shown)| shown);
    let held = (was_shown && over_bar) || open;
    let last = match previous {
        Some((last, _)) if !input && !held => last,
        _ => now,
    };
    let left = CONTROLS_LINGER_SECONDS - (now - last);
    let shown = left > 0.0;
    ctx.data_mut(|data| data.insert_temp(controls_id(), (last, shown)));
    if shown {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(left));
    }
    ctx.animate_bool_with_time(
        controls_id().with("shown"),
        shown,
        crate::motion::seconds(ctx, CONTROLS_SLIDE_SECONDS),
    )
}

/// How deep full screen lyric lines fade by the view's edges, for words
/// `size` points tall.
fn edge_fade(size: f32) -> f32 {
    size * 2.0
}

/// The room above the first line of full screen lyrics, and the least room
/// below the last, in a view `height` points tall with words `size` points
/// tall. Timed lyrics leave room for the first line to sit where a sung line
/// sits; the room the last line needs to rise to it is `end_room`'s. Either
/// way the first and last lines stay clear of the edge fades: untimed lyrics
/// have no lit line that shows whole through them.
fn room_around_lyrics(synced: bool, height: f32, size: f32) -> (f32, f32) {
    let fade = edge_fade(size);
    if synced {
        ((height * SUNG_LINE_AT - size).max(fade), fade)
    } else {
        (fade, fade)
    }
}

/// Forget the last input once full screen lyrics close, so they open with
/// their controls showing.
pub fn forget_fullscreen_controls(ctx: &egui::Context) {
    ctx.data_mut(|data| data.remove::<(f64, bool)>(controls_id()));
}

/// Whether full screen lyrics' controls have started to go. The pointer
/// hides from then on, as in a video player: the system's pointer cannot
/// fade, and a drawn one never matches its size.
pub fn fullscreen_controls_idle(ctx: &egui::Context) -> bool {
    ctx.data(|data| data.get_temp::<(f64, bool)>(controls_id()))
        .is_some_and(|(_, shown)| !shown)
}

/// Full screen lyrics over the whole window. The player bar comes and goes
/// over the bottom of it, so the room the layout uses stops above the bar
/// and never moves; `controls` is how much of the bar and the scroll bar
/// shows (see [`fullscreen_controls`]).
pub fn fullscreen(app: &mut App, ui: &mut egui::Ui, controls: f32) {
    egui::CentralPanel::default()
        .frame(Frame::new().fill(theme::Palette::dark().window))
        .show(ui, |ui| {
            // The whole window, edges included, is the view's own.
            let rect = ui.ctx().viewport_rect().union(ui.max_rect());
            background(app, ui, rect);
            let room = Rect::from_min_max(
                rect.min,
                pos2(rect.right(), rect.bottom() - theme::PLAYER_BAR_HEIGHT),
            );
            let top = theme::titlebar_inset(ui.ctx()) + 24.0;
            if app.now_playing().is_some() && room.width() >= COVER_BESIDE_MIN_WIDTH {
                with_cover(app, ui, room, top, controls);
                sync_button(app, ui, room, &theme::Palette::dark());
                return;
            }
            let width = fullscreen_content_width(room.width());
            let region = Rect::from_min_max(
                pos2(room.center().x - width / 2.0, room.top() + top),
                pos2(room.center().x + width / 2.0, room.bottom()),
            );
            let mut content = ui.new_child(UiBuilder::new().max_rect(region));
            fullscreen_header(app, &mut content, controls);
            content.add_space(20.0);
            track_heading(app, &mut content);
            content.add_space(16.0);
            fullscreen_contents(app, &mut content, room.right(), controls);
            sync_button(app, ui, room, &theme::Palette::dark());
        });
}

/// The key of the large cover in full screen, for [`widgets::playing_cover`].
const COVER_KEY: &str = "fullscreen-lyrics";

/// Whether the large cover sits beside the lyrics: when there are `words`,
/// except that while the last song's cover `stands_in` for the new one's it
/// keeps the place it `held`.
fn cover_beside(words: bool, held: Option<bool>, stands_in: bool) -> bool {
    match held {
        Some(held) if stands_in => held,
        _ => words,
    }
}

/// The widest the lyrics get beside the cover, so lines stay easy to read:
/// at the largest size, about forty characters.
const LYRICS_BESIDE_WIDTH: f32 = 960.0;

/// The narrowest window that shows the cover beside the lyrics; narrower
/// ones keep a single column with a small cover in the heading.
const COVER_BESIDE_MIN_WIDTH: f32 = 900.0;

/// Full screen with the cover large: beside the lyrics when there are
/// words to follow, and alone in the middle when there are none, a calm
/// view of what is playing.
fn with_cover(app: &mut App, ui: &mut egui::Ui, rect: Rect, top: f32, controls: f32) {
    let outer = Rect::from_min_max(
        pos2(rect.left() + 48.0, rect.top() + top),
        pos2(rect.right() - 48.0, rect.bottom() - 40.0),
    );
    let mut header = ui.new_child(UiBuilder::new().max_rect(outer));
    fullscreen_header(app, &mut header, controls);
    let below = Rect::from_min_max(
        pos2(outer.left(), header.min_rect().bottom() + 24.0),
        outer.max,
    );
    // The cover moves aside only for words to read. While they load it
    // stays in the middle, so a song that turns out to have none never
    // moves at all.
    let words = matches!(&app.lyrics, Loadable::Loaded(Some(lyrics)) if !lyrics.instrumental);
    // On a change of song the last song's cover stands in until the new
    // one's is made. It keeps the last song's place meanwhile, so the cover
    // moves only once the new song's own is there.
    let url = app
        .now_playing()
        .and_then(|now| now.art_url.or(now.art_small));
    let stands_in =
        widgets::playing_cover_stands_in(ui, app.backend.art(), COVER_KEY, url.as_deref());
    let held_id = egui::Id::unique("fullscreen-lyrics-cover-beside");
    let held = ui.ctx().data(|data| data.get_temp::<bool>(held_id));
    let words = cover_beside(words, held, stands_in);
    ui.ctx().data_mut(|data| data.insert_temp(held_id, words));
    // The cover keeps to the middle of what shows: as the player bar slides
    // away it glides down by half the bar, and back as the bar returns. The
    // lyrics keep their place.
    let glide = theme::PLAYER_BAR_HEIGHT * (1.0 - controls.clamp(0.0, 1.0)) / 2.0;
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
        super::queue::fullscreen_column(app, &mut queue_ui, controls);
    }
    if words {
        if app.show_queue_panel {
            // The cover docks left; the lyrics take the middle that remains.
            let room = lyrics_end - below.left();
            let side = (room * 0.42).min(below.height() - 90.0).clamp(160.0, 520.0);
            let column = Rect::from_min_size(
                pos2(below.left(), below.center().y + glide - (side + 90.0) / 2.0),
                vec2(side, side + 90.0),
            );
            big_cover(app, ui, column, Align::Min, stands_in);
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
            fullscreen_contents(app, &mut content, lyrics_end, controls);
        } else {
            // The cover and the lyrics are one group, centred in the window.
            let side = (below.width() * 0.38)
                .min(below.height() - 90.0)
                .clamp(200.0, 520.0);
            let lyrics_width = (below.width() - side - gap).min(LYRICS_BESIDE_WIDTH);
            let left = below.center().x - (side + gap + lyrics_width) / 2.0;
            let column = Rect::from_min_size(
                pos2(left, below.center().y + glide - (side + 90.0) / 2.0),
                vec2(side, side + 90.0),
            );
            big_cover(app, ui, column, Align::Min, stands_in);
            let lyrics = Rect::from_min_max(
                pos2(column.right() + gap, below.top()),
                pos2(column.right() + gap + lyrics_width, below.bottom()),
            );
            let mut content = ui.new_child(UiBuilder::new().max_rect(lyrics));
            fullscreen_contents(app, &mut content, rect.right(), controls);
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
        let column =
            Rect::from_center_size(span.center() + vec2(0.0, glide), vec2(side, side + 90.0));
        big_cover(app, ui, column, Align::Center, stands_in);
        // Why there are no words, quietly, under the song, or that they
        // are still being fetched. It fades with the player bar, leaving
        // the song alone; a failure keeps its Try again in view.
        let fade = if matches!(app.lyrics, Loadable::Failed(_)) {
            1.0
        } else {
            controls.clamp(0.0, 1.0)
        };
        let (heading, detail) = match &app.lyrics {
            Loadable::Loaded(Some(lyrics)) if lyrics.instrumental => (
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
            // Words held back while the last song's cover stands in are
            // still on their way to the view.
            Loadable::NotLoaded | Loadable::Loading | Loadable::Loaded(Some(_)) => {
                (gettext(app.locale, "Loading…"), Default::default())
            }
        };
        let heading = ui.painter().text(
            pos2(column.center().x, column.bottom() + 8.0),
            egui::Align2::CENTER_TOP,
            heading,
            theme::semibold(13.0),
            Color32::from_gray(200).gamma_multiply(fade),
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
            Color32::from_gray(170).gamma_multiply(fade),
        );
    }
}

/// The playing song's cover filling the top of `column`, with its title and
/// artists beneath, aligned to its left edge or centred. `stands_in` says
/// `column` was placed for the last song's cover standing in for this one's.
fn big_cover(app: &mut App, ui: &mut egui::Ui, column: Rect, align: Align, stands_in: bool) {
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
    let url = now.art_url.as_deref().or(now.art_small.as_deref());
    widgets::playing_cover(
        ui,
        &theme::Palette::dark(),
        app.backend.art(),
        COVER_KEY,
        url,
        cover,
        radius,
    );
    widgets::settle_playing_cover(ui, app.backend.art(), url, stands_in);
    let words = Rect::from_min_max(pos2(column.left(), cover.bottom() + 18.0), column.max);
    let mut text = ui.new_child(
        UiBuilder::new()
            .max_rect(words)
            .layout(Layout::top_down(align)),
    );
    text.spacing_mut().item_spacing.y = 4.0;
    song_links(
        app,
        &mut text,
        &now,
        theme::semibold(22.0),
        theme::regular(14.0),
        Color32::from_gray(225),
    );
}

/// The playing song's title and artists, as the player bar has them: the
/// title opens its album (or the show), each artist their page. Opening a
/// page leaves full screen.
fn song_links(
    app: &mut App,
    ui: &mut egui::Ui,
    now: &NowPlaying,
    title_font: egui::FontId,
    artist_font: egui::FontId,
    artist_colour: Color32,
) {
    let opens = now
        .album_id
        .clone()
        .map(Page::Album)
        .or_else(|| now.show_id.clone().map(Page::Show));
    match opens {
        Some(page) => {
            if theme::link(ui, &now.title, title_font, Color32::WHITE).clicked() {
                app.actions.push(Action::Open(page));
            }
        }
        None => {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(&now.title)
                        .font(title_font)
                        .color(Color32::WHITE),
                )
                .truncate(),
            );
        }
    }
    // The row is only as wide as its words, so a centred column centres it.
    let words = if now.artists.is_empty() {
        now.subtitle.clone()
    } else {
        now.artists
            .iter()
            .map(|artist| artist.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    let size = ui
        .painter()
        .layout_no_wrap(words, artist_font.clone(), artist_colour)
        .size();
    ui.allocate_ui_with_layout(
        vec2((size.x + 1.0).min(ui.available_width()), size.y),
        Layout::left_to_right(Align::Center),
        |ui| {
            if !now.artists.is_empty() {
                widgets::artist_links(ui, app, &now.artists, artist_font, artist_colour);
            } else if let Some(id) = &now.show_id {
                if theme::link(ui, &now.subtitle, artist_font, artist_colour).clicked() {
                    app.actions.push(Action::Open(Page::Show(id.clone())));
                }
            } else {
                theme::text(ui, &now.subtitle, artist_font, artist_colour);
            }
        },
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
        egui::Id::unique("lyrics-backdrop-dim"),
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
                .interact(rect, ui.scope_id().with("immersive"), Sense::click())
                .clicked()
            {
                app.actions.push(Action::LeaveImmersive);
            }
        });
}

fn background(app: &mut App, ui: &mut egui::Ui, rect: Rect) {
    theme::apply_local(ui, &theme::Palette::dark());
    #[cfg(feature = "milkdrop")]
    if milkdrop_backdrop(app, ui, rect) {
        return;
    }
    let art = app
        .now_playing()
        .and_then(|now| preferred_backdrop_art(now.art_small, now.art_url));
    let painter = ui.painter().with_clip_rect(rect);
    let image = app
        .lyrics_backdrop
        .texture(ui.ctx(), app.backend.art(), art.as_deref())
        .map(|texture| (texture.id(), texture.resolution_vec2()));
    // Art that fills its picture is one layer the size of the window, already
    // as dark as it ends up. The art, a veil and a gradient were three, and
    // every frame draws them all again, whatever small thing moved.
    let (tint, veil) = backdrop_layers(image.map(|_| app.lyrics_backdrop.is_opaque()));
    if let (Some((texture, size)), Some(tint)) = (image, tint) {
        let uv = cover_uv(rect.size(), size);
        let tint = tint.map(Color32::from_gray);
        painter.add(shaded_image(texture, rect, uv, tint));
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

/// The view's title and its buttons. The title and the button that leaves
/// full screen fade with the player bar (`controls`, see
/// [`fullscreen_controls`]), so only the words stay once the controls have
/// gone.
fn fullscreen_header(app: &mut App, ui: &mut egui::Ui, controls: f32) {
    let palette = theme::Palette::dark();
    let faded = palette.text.gamma_multiply(controls.clamp(0.0, 1.0));
    ui.horizontal(|ui| {
        theme::text(ui, gettext(app.locale, "Lyrics"), theme::bold(18.0), faded);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if theme::icon_button(
                ui,
                Icon::Shrink,
                18.0,
                faded,
                faded,
                &gettext(app.locale, "Leave full screen (Esc)"),
            )
            .clicked()
            {
                app.actions.push(Action::SetLyricsFullscreen(false));
            }
            #[cfg(feature = "milkdrop")]
            let lit = if app.milkdrop_behind_lyrics() {
                palette.accent.gamma_multiply(controls.clamp(0.0, 1.0))
            } else {
                faded
            };
            #[cfg(feature = "milkdrop")]
            if app.visualizers_available()
                && theme::icon_button(
                    ui,
                    Icon::AudioLines,
                    18.0,
                    lit,
                    lit,
                    &gettext(app.locale, "Toggle MilkDrop background (V)"),
                )
                .clicked()
            {
                app.actions.push(Action::ToggleLyricsMilkdrop);
            }
        });
    });
}

/// Sync lyrics picks timed lyrics back up after scrolling by hand. Untimed
/// lyrics have no playing line to return to, so they get no button.
fn sync_button(app: &mut App, ui: &mut egui::Ui, room: Rect, palette: &theme::Palette) {
    if app.lyrics_following
        || !matches!(
            &app.lyrics,
            Loadable::Loaded(Some(lyrics)) if lyrics.synced && !lyrics.instrumental
        )
    {
        return;
    }
    let mut button = ui.new_child(
        UiBuilder::new()
            .max_rect(room.shrink2(vec2(0.0, 8.0)))
            .layout(Layout::bottom_up(Align::Center)),
    );
    if theme::pill_button(
        &mut button,
        palette,
        &gettext(app.locale, "Sync lyrics"),
        true,
    )
    .clicked()
    {
        app.actions.push(Action::FollowLyrics);
    }
}

fn scroll_gesture(ui: &egui::Ui, viewport: Rect) -> bool {
    ui.rect_contains_pointer(viewport)
        && ui.input(|input| {
            input.smooth_scroll_delta.y != 0.0
                || (input.pointer.primary_down() && input.pointer.delta().y != 0.0)
        })
}

/// A press beside the words lands on the scrollbar or its clearance. A
/// press on the scrollbar's track moves the view before the pointer moves.
fn pressed_beside_text(ui: &egui::Ui, viewport: Rect, text_right: f32) -> bool {
    ui.rect_contains_pointer(viewport)
        && ui.input(|input| {
            input.pointer.primary_pressed()
                && input
                    .pointer
                    .interact_pos()
                    .is_some_and(|pos| pos.x > text_right)
        })
}

/// `area`, laid out at `offset` when there is one.
fn starting_at(area: egui::ScrollArea, offset: Option<egui::Vec2>) -> egui::ScrollArea {
    match offset {
        Some(offset) => area.scroll_offset(offset),
        None => area,
    }
}

fn scrolled_by_hand(
    ui: &egui::Ui,
    scroll: &egui::scroll_area::ScrollAreaOutput<()>,
    gesture: bool,
) -> bool {
    let offset = scroll.state.clamped_offset().y;
    let previous = ui.data_mut(|data| {
        let last = data.get_temp_mut_or_default::<f32>(scroll.id.with("last-offset"));
        std::mem::replace(last, offset)
    });
    gesture && (offset - previous).abs() > f32::EPSILON
}

fn track_heading(app: &mut App, ui: &mut egui::Ui) {
    if let Some(now) = app.now_playing() {
        ui.horizontal(|ui| {
            let size = 52.0;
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
            ui.vertical(|ui| {
                song_links(
                    app,
                    ui,
                    &now,
                    theme::semibold(22.0),
                    theme::regular(13.0),
                    Color32::from_gray(235),
                );
            });
        });
    }
}

/// The words in `ui`'s column. Their scroll area runs on to `scroll_right`,
/// so its bar sits at the window's edge, or the queue's, rather than in the
/// space beside the words; it shows as much as the player bar does.
fn fullscreen_contents(app: &mut App, ui: &mut egui::Ui, scroll_right: f32, controls: f32) {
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
        // Saying there are no words fades with the player bar, as the
        // cover's note does.
        Loadable::Loaded(None) => {
            ui.multiply_opacity(controls.clamp(0.0, 1.0));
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
            ui.multiply_opacity(controls.clamp(0.0, 1.0));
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
    let column_rect = ui.available_rect_before_wrap();
    let viewport = Rect::from_min_max(
        column_rect.min,
        pos2(scroll_right.max(column_rect.right()), column_rect.bottom()),
    );
    // Keep the text clear of the scrollbar even when it expands on hover.
    // The full viewport still takes scroll input all the way to its edge.
    let scroll = ui.spacing().scroll;
    let scrollbar_gutter =
        scroll.bar_width.max(scroll.floating_width) + scroll.bar_outer_margin + 6.0;
    let scrollbar_right = viewport.right().min(ui.clip_rect().right());
    let text_right = column_rect.right().min(scrollbar_right - scrollbar_gutter);
    let column = text_right - column_rect.left();
    if column <= 0.0 {
        return;
    }
    let mut ui = ui.new_child(UiBuilder::new().max_rect(viewport));
    let ui = &mut ui;
    let manual_scroll =
        scroll_gesture(ui, viewport) || pressed_beside_text(ui, viewport, text_right);
    let layout = vec2(column, viewport.height());
    let layout_changed = !manual_scroll
        && ui.data_mut(|data| {
            let previous = data.get_temp_mut_or_insert_with(
                ui.make_persistent_id("fullscreen-lyrics-layout"),
                || layout,
            );
            std::mem::replace(previous, layout) != layout
        });
    // A Follow click resets the remembered line after drawing. Other frames
    // record the shown line before any line-click action restores following,
    // except a scroll that moved nothing: the next quiet frame scrolls to it.
    if !manual_scroll
        && !app
            .actions
            .iter()
            .any(|action| matches!(action, Action::FollowLyrics))
    {
        app.actions.push(Action::LyricsLineShown {
            line: active,
            fullscreen: true,
        });
    }
    let following = app.lyrics_following && !manual_scroll;
    // The same song line can move by several rows when the queue changes
    // the wrap width. Reposition it before presenting the new layout: the
    // line being sung stays where it was last drawn, even part way through
    // a scroll, and the next pass lets it glide to where it belongs. Its
    // middle is kept, as that is what rests at the sung position, so a
    // line that rewraps onto fewer rows does not hop.
    let realign = following && layout_changed;
    let sung_id = ui.make_persistent_id(("fullscreen-lyrics-sung", &now.uri));
    let refollow_id = ui.make_persistent_id("fullscreen-lyrics-refollow");
    // Only a line already on show has a place to keep; entering full
    // screen forgets the shown line, so an old place is never reused.
    let anchor = ui
        .data(|data| data.get_temp::<(usize, f32)>(sung_id))
        .filter(|(line, _)| {
            realign && active == Some(*line) && app.lyrics_line_shown == Some(active)
        })
        .map(|(_, middle)| middle);
    let refollow = ui
        .data_mut(|data| data.remove_temp::<bool>(refollow_id))
        .unwrap_or(false);
    let follow = following
        && anchor.is_none()
        && (realign || refollow || app.lyrics_line_shown != Some(active));
    let mut sung = None;
    // The offset the lines are laid out at this pass. egui may clamp the
    // offset it hands back to content that got shorter, so realigning
    // works from this one.
    let mut laid_out_at = 0.0;
    // The offset a realignment on the pass before keeps.
    let realigned_id = ui.make_persistent_id(("fullscreen-lyrics-realigned", &now.uri));
    let realigned = ui.data_mut(|data| data.remove_temp::<egui::Vec2>(realigned_id));
    let animation = crate::motion::scroll(ui.ctx(), 0.45);
    let size = (column * 0.046).clamp(28.0, 44.0);
    // The line being sung takes the theme's accent, though the view is
    // always dark, and grows; each line keeps the rows it takes at its full
    // size all along, so growing can't rewrap its words.
    // A line takes 300 ms to light up or fade.
    // A moving picture asks more of the quiet lines than a still one.
    let quiet = palette
        .text
        .gamma_multiply(if app.milkdrop_behind_lyrics() {
            0.62
        } else {
            0.42
        });
    let scroll = &mut ui.spacing_mut().scroll;
    scroll.fade.strength = 0.0;
    // The bar shows with the player bar, still lighting up under the pointer.
    scroll.dormant_handle_opacity = scroll.active_handle_opacity * controls;
    scroll.active_handle_opacity *= controls;
    scroll.interact_handle_opacity *= controls;
    let output = starting_at(egui::ScrollArea::vertical(), realigned)
        .id_salt(("fullscreen-lyrics-scroll", &now.uri))
        .auto_shrink([false, false])
        .animated(!realign)
        .show_viewport(ui, |ui, shown| {
            laid_out_at = shown.top();
            ui.set_max_width(column);
            let top = ui.cursor().top();
            // Before the first line there is nothing to highlight, so the
            // panel sits at the top rather than wherever it was left.
            if follow && lyrics.synced && active.is_none() {
                let top = ui.cursor().min;
                ui.scroll_to_rect_animation(
                    egui::Rect::from_min_size(top, egui::vec2(1.0, 1.0)),
                    Some(Align::Min),
                    animation,
                );
            }
            let (padding, below) = room_around_lyrics(lyrics.synced, viewport.height(), size);
            ui.add_space(padding);
            // Where the line being sung and the last line end, for the room
            // the last line needs below it.
            let mut sung_center = None;
            let mut sung_height = 0.0;
            let mut last_bottom = 0.0;
            for (index, line) in lyrics.lines.iter().enumerate() {
                snap_to_pixel(ui, top);
                let is_active = active == Some(index);
                let lit = ui.ctx().animate_bool_with_time(
                    egui::Id::unique("lyric-line").with(("fullscreen", &now.uri, index)),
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
                // On its way between quiet and sung, a line is the nearer
                // size's letters scaled, never a size of its own.
                let (drawn, scale) = drawn_from(grown);
                let font = theme::bold(size * drawn);
                let full = theme::bold(size * SUNG_LINE_GROWTH);
                // Untimed words have nowhere to jump to, but a click on them
                // is still on a line, so it must not reach the backdrop.
                let sense = Sense::click();
                let note = line.text.is_empty() && lyrics.synced;
                let galley = (!note).then(|| {
                    let galley = crate::bidi::layout_on_rows_of(
                        ui.painter(),
                        &line.text,
                        font,
                        full,
                        color,
                        column,
                    );
                    scaled(galley, scale)
                });
                let height = galley
                    .as_ref()
                    .map_or(size * MUSIC_NOTE_HEIGHT, |galley| galley.size().y);
                let line_rect =
                    Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), height));
                // The line being sung stays whole: in a short window it can
                // sit nearer the top than the fade reaches.
                let edge = widgets::edge_opacity(line_rect, viewport, edge_fade(size));
                let opacity = edge.max(lit);
                let response = ui
                    .scope(|ui| {
                        ui.multiply_opacity(opacity);
                        match galley {
                            Some(galley) => ui.add(egui::Label::new(galley).sense(sense)),
                            None => music_note(ui, size, color, sense),
                        }
                    })
                    .inner;
                let rect = response.rect;
                if is_active {
                    sung_center = Some(rect.center().y);
                    sung_height = rect.height();
                }
                last_bottom = rect.bottom();
                if lyrics.synced
                    && response.clicked()
                    && let Some(at_ms) = line.at_ms
                {
                    app.actions.push(Action::Seek(at_ms));
                    app.actions.push(Action::FollowLyrics);
                }
                if is_active {
                    sung = Some(rect);
                    if follow {
                        show_sung_line(ui, rect, Some(animation));
                    }
                }
                ui.add_space(FULLSCREEN_LINE_GAP);
            }
            // Words without timing can only be followed by the clock: sit
            // at the part of the text the song is probably at.
            if following && !lyrics.synced && now.duration_ms > 0 {
                let fraction =
                    (f64::from(now.position_ms) / f64::from(now.duration_ms)).clamp(0.0, 1.0);
                let content = ui.min_rect();
                let y = content.top() + content.height() * fraction as f32;
                ui.scroll_to_rect_animation(
                    egui::Rect::from_min_max(
                        egui::pos2(content.left(), y),
                        egui::pos2(content.right(), y + 1.0),
                    ),
                    Some(Align::Center),
                    animation,
                );
            }
            // Room for the last line to rise to where a sung line sits, only
            // as far as the line being sung still has to rise, and never
            // less than keeps the last line clear of the bottom fade.
            ui.add_space(
                end_room(
                    viewport.height(),
                    lyrics.synced,
                    sung_height,
                    content_below_sung_line(sung_center, last_bottom, FULLSCREEN_LINE_GAP),
                )
                .max(below),
            );
        });
    if let (Some(line), Some(rect)) = (active, sung) {
        ui.data_mut(|data| data.insert_temp(sung_id, (line, rect.center().y)));
    }
    if realign {
        // Keep the new offset and cancel any line-scroll animation that
        // started at the old width. The scroll area lays out at that offset
        // on the next pass, before egui presents this frame.
        let mut offset = output.state.clamped_offset();
        if let Some(was) = anchor {
            if let Some(rect) = sung {
                let most = (output.content_size.y - output.inner_rect.height()).max(0.0);
                offset.y = (laid_out_at + rect.center().y - was).clamp(0.0, most);
            }
            ui.data_mut(|data| data.insert_temp(refollow_id, true));
        }
        egui::scroll_area::State::default().store(ui.ctx(), output.id);
        ui.data_mut(|data| data.insert_temp(realigned_id, offset));
        ui.ctx().request_discard("the lyrics column changed size");
    }
    if scrolled_by_hand(ui, &output, manual_scroll) && app.lyrics_following {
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
    use super::{
        edge_fade, fullscreen_content_width, preferred_backdrop_art, room_around_lyrics,
        snap_to_pixel, widgets::edge_opacity,
    };
    use egui::{Rect, pos2};

    /// Scrolls eight lines of `size` points, laid out as a lyrics view lays
    /// them out, a seventh of a point at a time, and checks that the gaps
    /// between the drawn lines never change.
    fn lines_scroll_as_one(padding: f32, gaps: &[f32], size: f32) {
        for scale in [1.25_f32, 1.5, 1.75] {
            for &gap in gaps {
                let ctx = egui::Context::default();
                ctx.set_pixels_per_point(scale);
                let mut first = None;
                for step in 0..40 {
                    let mut tops = Vec::new();
                    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                        let area =
                            egui::ScrollArea::vertical().vertical_scroll_offset(step as f32 / 7.0);
                        area.show(ui, |ui| {
                            let top = ui.cursor().top();
                            ui.add_space(padding);
                            for _ in 0..8 {
                                snap_to_pixel(ui, top);
                                let line = egui::RichText::new("Your missing signal").size(size);
                                tops.push(ui.label(line).rect.top());
                                ui.add_space(gap);
                            }
                        });
                    });
                    output.textures_delta.clear();
                    let gaps: Vec<f32> = tops
                        .windows(2)
                        .map(|pair| (pair[1] * scale).round() - (pair[0] * scale).round())
                        .collect();
                    let first = first.get_or_insert_with(|| gaps.clone());
                    assert_eq!(*first, gaps, "scale {scale}, gap {gap}, step {step}");
                }
            }
        }
    }

    /// egui snaps the scrolled lines' top to a pixel and then nudges it by a
    /// hair, so a line half a pixel off the grid flipped between two pixels
    /// as the side panel scrolled. Every line starts on a whole pixel below
    /// the top, so the gaps between the drawn lines never change.
    #[test]
    fn side_lines_scroll_as_one() {
        lines_scroll_as_one(12.0, &[1.0, 2.0, 10.0 / 3.0], 14.0);
    }

    /// Full screen lyrics scroll their bigger lines the same way, below
    /// room that follows the window's height.
    #[test]
    fn fullscreen_lines_scroll_as_one() {
        let (padding, _) = room_around_lyrics(true, 701.3, 37.7);
        lines_scroll_as_one(padding, &[27.0, 27.0 + 1.0 / 3.0], 37.7);
        lines_scroll_as_one(room_around_lyrics(false, 701.3, 37.7).0, &[27.0], 37.7);
    }

    /// A sentence wrapped over two lines is gone by the time its top line
    /// reaches the top of the view, so the clip never cuts it in half.
    #[test]
    fn a_line_is_gone_before_the_view_cuts_it() {
        let view = Rect::from_min_max(pos2(0.0, 100.0), pos2(600.0, 700.0));
        let line = |top: f32| Rect::from_min_size(pos2(0.0, top), egui::vec2(600.0, 110.0));
        assert_eq!(edge_opacity(line(100.0), view, 80.0), 0.0, "at the top");
        assert_eq!(edge_opacity(line(590.0), view, 80.0), 0.0, "at the bottom");
        assert!(edge_opacity(line(140.0), view, 80.0) < 1.0, "fading");
        assert_eq!(edge_opacity(line(300.0), view, 80.0), 1.0, "in the middle");
    }

    /// Untimed lyrics have no lit line to show whole, so their first line
    /// starts below the top fade and their last ends above the bottom one.
    /// So does the first line of timed lyrics in a short window.
    #[test]
    fn the_first_and_last_lines_start_clear_of_the_fades() {
        let view = Rect::from_min_max(pos2(0.0, 100.0), pos2(960.0, 1000.0));
        let short = Rect::from_min_max(pos2(0.0, 100.0), pos2(960.0, 400.0));
        let line = |top: f32| Rect::from_min_size(pos2(0.0, top), egui::vec2(960.0, 60.0));
        for size in [28.0, 44.0] {
            let fade = edge_fade(size);
            let (above, below) = room_around_lyrics(false, view.height(), size);
            let first = line(view.top() + above);
            let last = line(view.bottom() - below - 60.0);
            assert_eq!(edge_opacity(first, view, fade), 1.0, "first, {size}");
            assert_eq!(edge_opacity(last, view, fade), 1.0, "last, {size}");
            let (above, _) = room_around_lyrics(true, short.height(), size);
            let timed = line(short.top() + above);
            assert_eq!(edge_opacity(timed, short, fade), 1.0, "timed, {size}");
        }
    }

    /// A line wrapped over so many rows that it cannot clear the fade at
    /// both ends still shows whole once it is in the middle of the view.
    #[test]
    fn a_line_too_tall_for_the_fades_still_shows_whole() {
        let view = Rect::from_min_max(pos2(0.0, 100.0), pos2(600.0, 700.0));
        let tall = |top: f32| Rect::from_min_size(pos2(0.0, top), egui::vec2(600.0, 500.0));
        assert_eq!(edge_opacity(tall(150.0), view, 80.0), 1.0, "in the middle");
        assert_eq!(edge_opacity(tall(100.0), view, 80.0), 0.0, "at the top");
        let taller = Rect::from_min_size(pos2(0.0, 0.0), egui::vec2(600.0, 900.0));
        assert_eq!(edge_opacity(taller, view, 80.0), 1.0, "never gone");
    }

    /// The room past the last line is only what the centre of the line being
    /// sung still needs to reach its place: none when the lines below already
    /// fill the view, and more as they run out.
    #[test]
    fn room_after_the_sung_line_is_only_what_it_still_needs() {
        let h = 1000.0;
        assert_eq!(super::room_after_sung_line(h, 100.0, None), 0.0);
        assert_eq!(super::room_after_sung_line(h, 100.0, Some(5000.0)), 0.0);
        // From a centre 400 to a last bottom 900, plus the 27 gap, the
        // room left under a 100-tall row is 273.
        let below = super::content_below_sung_line(Some(400.0), 900.0, 27.0);
        assert_eq!(below, Some(527.0));
        assert_eq!(super::room_after_sung_line(h, 100.0, below), 273.0);
    }

    /// A row too tall for the follow position to let it rise is clamped to
    /// the top, so its room is measured from there rather than 20% down.
    #[test]
    fn a_tall_sung_row_does_not_need_room_above_its_clamped_follow() {
        let h = 1000.0;
        // A 600-tall final row: above clamps to zero, so only the 300 below
        // its centre and the 27 gap need room.
        let below = super::content_below_sung_line(Some(300.0), 600.0, 27.0);
        assert_eq!(super::above_sung_line(h, 600.0), 0.0);
        assert_eq!(below, Some(327.0));
        assert_eq!(super::room_after_sung_line(h, 600.0, below), 373.0);
        // A short row still rises to SUNG_LINE_AT.
        assert_eq!(super::above_sung_line(h, 100.0), 150.0);
    }

    /// Words without timing have no sung line to raise, so both views keep a
    /// small floor at the end instead of 80% of the view.
    #[test]
    fn untimed_lyrics_leave_only_the_small_end_floor() {
        let h = 1000.0;
        assert_eq!(super::end_room(h, false, 0.0, None), 60.0);
        assert_eq!(super::end_room(h, false, 0.0, Some(900.0)), 60.0);
        assert_ne!(
            super::end_room(h, false, 0.0, None),
            h * (1.0 - super::SUNG_LINE_AT)
        );
        // The timed path still returns what the sung line needs.
        assert_eq!(super::end_room(h, true, 100.0, Some(527.0)), 273.0);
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

    /// A change of song moves the large cover together with the new song's
    /// own cover, never the last song's while it stands in.
    #[test]
    fn the_last_songs_cover_keeps_its_place_while_it_stands_in() {
        use super::cover_beside;

        // #given a song with words, then one without
        assert!(cover_beside(false, Some(true), true), "last cover stays");
        assert!(!cover_beside(false, Some(true), false), "new one centres");
        // #given a song without words, then one with
        assert!(!cover_beside(true, Some(false), true), "last cover stays");
        assert!(cover_beside(true, Some(false), false), "new one moves");
        // #then the first frame follows the words
        assert!(cover_beside(true, None, true));
        assert!(!cover_beside(false, None, true));
    }

    /// A held seek key keeps full screen lyrics' player bar up, though its
    /// shortcut takes the key out of the frame before the bar looks.
    #[test]
    fn a_held_seek_key_keeps_the_player_bar() {
        use crate::app::{App, AppOptions};

        let root =
            std::env::temp_dir().join(format!("spotifast-held-seek-test-{}", std::process::id()));
        let dirs = crate::paths::AppDirs {
            config: root.join("config"),
            state: root.join("state"),
            cache: root.join("cache"),
        };
        let mut app = App::new(
            &crate::backend::Waker::default(),
            dirs,
            crate::settings::Settings::default(),
            AppOptions {
                media_controls: false,
                restore_sign_in: false,
                tray: false,
                autostart: false,
            },
        );
        let ctx = egui::Context::default();
        app.attach(&ctx);
        crate::demo::populate(&mut app);
        app.lyrics_fullscreen = Some(false);
        let seek = |repeat| egui::Event::Key {
            key: egui::Key::ArrowLeft,
            physical_key: None,
            pressed: true,
            repeat,
            modifiers: egui::Modifiers::SHIFT,
        };
        let screen = Rect::from_min_size(pos2(0.0, 0.0), egui::vec2(1280.0, 800.0));
        // A whole frame at `time` with no pointer over the bar, answering
        // whether the bar shows.
        let frame = |app: &mut App, time: f64, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(screen),
                time: Some(time),
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| app.frame_ui(ui));
            output.textures_delta.clear();
            ctx.data(|data| data.get_temp::<(f64, bool)>(super::controls_id()))
                .is_some_and(|(_, shown)| shown)
        };
        // #given the seek key goes down
        assert!(frame(&mut app, 0.0, vec![seek(false)]));
        // #when it is held for longer than the bar lingers #then it stays
        for step in 1_u8..=10 {
            let time = f64::from(step) * 0.5;
            assert!(frame(&mut app, time, vec![seek(true)]), "at {time} s");
        }
        // #when the key is let go #then the bar goes three seconds later
        assert!(!frame(&mut app, 8.6, Vec::new()));
        app.backend.shutdown();
    }

    /// One frame at `time` of a window 800 points wide and `height` high,
    /// answering how much of the full screen controls shows.
    fn controls_at(
        ctx: &egui::Context,
        time: f64,
        height: f32,
        events: Vec<egui::Event>,
        open: bool,
    ) -> f32 {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                pos2(0.0, 0.0),
                egui::vec2(800.0, height),
            )),
            time: Some(time),
            events,
            ..Default::default()
        };
        let mut shown = f32::NAN;
        let mut output = ctx.run_ui(input, |ui| {
            let typed = super::typed(ui.ctx());
            shown = super::controls_shown(ui.ctx(), open, typed);
        });
        output.textures_delta.clear();
        shown
    }

    #[test]
    fn the_fullscreen_pointer_hides_as_the_controls_start_to_go() {
        let ctx = egui::Context::default();
        let at = |time, events| controls_at(&ctx, time, 600.0, events, false);
        let moved = |to| vec![egui::Event::PointerMoved(to)];
        // #given full screen lyrics just opened #then the pointer shows
        at(0.0, moved(pos2(400.0, 300.0)));
        assert!(!super::fullscreen_controls_idle(&ctx));
        // egui follows input with two immediate frames, and an immediate
        // frame advances an animation by the real gap, which would finish the
        // whole slide at once. Two quiet frames let it settle.
        at(1.0, Vec::new());
        at(2.0, Vec::new());
        // #when three quiet seconds pass #then it hides while the bar still shows
        at(3.1, Vec::new());
        assert!(at(3.2, Vec::new()) > 0.0);
        assert!(super::fullscreen_controls_idle(&ctx));
        // #when the pointer moves #then it is back at once
        at(3.3, moved(pos2(410.0, 300.0)));
        assert!(!super::fullscreen_controls_idle(&ctx));
    }

    #[test]
    fn the_player_bar_goes_after_three_quiet_seconds_and_comes_back_with_input() {
        let ctx = egui::Context::default();
        let at = |time, events, open| controls_at(&ctx, time, 600.0, events, open);
        let key = || vec![egui::Event::Text("a".into())];
        // #given full screen lyrics just opened
        assert_eq!(at(0.0, Vec::new(), false), 1.0);
        assert_eq!(at(2.9, Vec::new(), false), 1.0);
        // #when nothing happens for three seconds #then the bar slides away
        at(3.1, Vec::new(), false);
        assert_eq!(at(3.6, Vec::new(), false), 0.0);
        // #when a key is pressed #then it slides back for three seconds
        at(4.0, key(), false);
        assert_eq!(at(4.5, Vec::new(), false), 1.0);
        assert_eq!(at(6.9, Vec::new(), false), 1.0);
        // #when a menu stays open #then the bar stays with it
        assert_eq!(at(8.0, Vec::new(), true), 1.0);
        assert_eq!(at(10.9, Vec::new(), false), 1.0);
        at(11.1, Vec::new(), false);
        assert_eq!(at(11.6, Vec::new(), false), 0.0);
    }

    #[test]
    fn media_keys_leave_the_player_bar_away() {
        use egui::Key;

        let ctx = egui::Context::default();
        let at = |time, events| controls_at(&ctx, time, 600.0, events, false);
        let press = |key| {
            vec![egui::Event::Key {
                key,
                physical_key: Some(key),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]
        };
        // #given the bar has slid away
        at(0.0, Vec::new());
        at(3.1, Vec::new());
        assert_eq!(at(3.6, Vec::new()), 0.0);
        // #when a media or volume key is pressed #then it stays away
        for (time, key) in [
            (4.0, Key::MediaPlayPause),
            (5.0, Key::MediaTrackNext),
            (6.0, Key::MediaTrackPrevious),
            (7.0, Key::MediaStop),
            (8.0, Key::AudioVolumeMute),
            (9.0, Key::AudioVolumeDown),
            (10.0, Key::AudioVolumeUp),
        ] {
            at(time, press(key));
            assert_eq!(at(time + 0.5, Vec::new()), 0.0, "{key:?}");
        }
        // #when any other key is pressed #then the bar comes back
        at(11.0, press(Key::G));
        assert_eq!(at(11.5, Vec::new()), 1.0);
    }

    #[test]
    fn the_pointer_holds_the_bar_only_where_it_shows() {
        let ctx = egui::Context::default();
        let at = |time, height, events| controls_at(&ctx, time, height, events, false);
        let moved = |to| vec![egui::Event::PointerMoved(to)];
        let middle = pos2(400.0, 300.0);
        // #given the pointer comes to rest on the bar while it shows
        at(0.0, 600.0, moved(middle));
        at(0.1, 600.0, moved(pos2(400.0, 580.0)));
        // #then the bar stays, also on the frame its three seconds run out
        assert_eq!(at(3.1, 600.0, Vec::new()), 1.0);
        assert_eq!(at(9.0, 600.0, Vec::new()), 1.0);
        // #given the pointer leaves and the bar slides away
        at(9.1, 600.0, moved(middle));
        at(12.2, 600.0, Vec::new());
        assert_eq!(at(12.7, 600.0, Vec::new()), 0.0);
        // #when the window shrinks until the bar's place is under the pointer
        // #then the bar stays away
        assert_eq!(at(13.0, 320.0, Vec::new()), 0.0);
        assert_eq!(at(20.0, 320.0, Vec::new()), 0.0);
    }
}
