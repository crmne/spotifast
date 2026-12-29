//! The Info tab beside Lyrics: the playing song, a few of its words, its
//! first artist, and what comes next.

use std::time::Duration;

use egui::accesskit::Role;
use egui::{Align, Layout, Margin, Rect, Sense, UiBuilder, WidgetInfo, pos2, vec2};

use crate::api::models::pick_image;
use crate::app::{App, NowPlaying};
use crate::i18n::gettext;
use crate::lyrics::Lyrics;
use crate::model::{Action, Loadable, Page, QueueTab, SongTab};
use crate::theme::{self, Icon};

use super::artist::{follow_label, monthly_listeners_label};
use super::widgets;

/// How many lines of the words the preview shows.
const PREVIEW_LINES: usize = 3;
/// How many lines of a biography show before "See more".
const BIOGRAPHY_LINES: usize = 4;
const SECTION_GAP: f32 = 20.0;
const PICTURE: f32 = 72.0;

pub(super) fn contents(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let Some(now) = app.now_playing() else {
        widgets::empty_state(
            ui,
            &palette,
            Icon::Info,
            &gettext(app.locale, "Nothing playing"),
            &gettext(app.locale, "Play something to see details about it."),
        );
        return;
    };
    crate::autoscroll::show(
        ui,
        "info-scroll",
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            // Keep the cover and rows clear of the scroll bar.
            .content_margin(Margin {
                left: 0,
                right: 12,
                top: 0,
                bottom: 0,
            }),
        egui::Vec2b::new(false, true),
        |ui| {
            cover(app, ui, &now);
            ui.add_space(12.0);
            heading(app, ui, &now);
            if !now.is_episode {
                lyrics_card(app, ui, &now);
                about_artist(app, ui, &now);
            }
            next_in_queue(app, ui);
            ui.add_space(12.0);
        },
    );
}

/// The cover across the panel, which opens the album or show.
fn cover(app: &mut App, ui: &mut egui::Ui, now: &NowPlaying) {
    let palette = app.palette;
    let side = ui.available_width();
    let page = now
        .album_id
        .as_ref()
        .map(|id| Page::Album(id.clone()))
        .or_else(|| now.show_id.as_ref().map(|id| Page::Show(id.clone())));
    let sense = if page.is_some() {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(vec2(side, side), sense);
    widgets::playing_cover(
        ui,
        &palette,
        app.backend.art(),
        "song-info",
        now.art_url.as_deref().or(now.art_small.as_deref()),
        rect,
        10.0,
    );
    let Some(page) = page else {
        return;
    };
    let name = if now.album_name.is_empty() {
        &now.subtitle
    } else {
        &now.album_name
    };
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    theme::focus_ring(ui, &response);
    if response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
    {
        app.actions.push(Action::Open(page));
    }
}

/// The title and artists, with the Like button at the right of the title.
fn heading(app: &mut App, ui: &mut egui::Ui, now: &NowPlaying) {
    let palette = app.palette;
    let heart = if now.is_episode { 0.0 } else { 36.0 };
    let top = ui.cursor().min;
    let width = ui.available_width();
    let mut text = ui.new_child(
        UiBuilder::new()
            .max_rect(Rect::from_min_size(top, vec2(width - heart, f32::INFINITY)))
            .layout(Layout::top_down(Align::Min)),
    );
    text.spacing_mut().item_spacing.y = 4.0;
    super::lyrics::clickable_track_text(
        app,
        &mut text,
        now,
        (theme::semibold(20.0), palette.text),
        theme::regular(14.0),
        palette.secondary,
        Align::Min,
    );
    let used = text.min_rect();
    if !now.is_episode {
        let saved = app.is_saved(&now.uri);
        let (icon, color, hover, tooltip) = widgets::heart_look(app, saved);
        let mut cell = ui.new_child(
            UiBuilder::new()
                .max_rect(Rect::from_min_size(
                    pos2(top.x + width - 30.0, top.y),
                    vec2(30.0, 30.0),
                ))
                .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
        );
        if theme::icon_button(&mut cell, icon, 18.0, color, hover, &tooltip).clicked() {
            app.actions.push(Action::ToggleSaved(now.uri.clone()));
        }
    }
    ui.advance_cursor_after_rect(Rect::from_min_size(
        top,
        vec2(width, used.height().max(30.0)),
    ));
}

/// The words the preview shows at `position_ms`, each with whether it is
/// being sung: from the sung line on for timed words, the first ones before
/// it starts and for words without timing. Nothing for an instrumental.
fn preview_lines(lyrics: &Lyrics, position_ms: u32) -> Vec<(&str, bool)> {
    if lyrics.instrumental {
        return Vec::new();
    }
    if lyrics.synced {
        let active = lyrics.active_line(position_ms);
        return lyrics
            .lines
            .iter()
            .enumerate()
            .skip(active.unwrap_or(0))
            .take(PREVIEW_LINES)
            .map(|(index, line)| {
                // A timed line with no words is the band playing on.
                let text = if line.text.is_empty() {
                    "\u{266a}"
                } else {
                    line.text.as_str()
                };
                (text, active == Some(index))
            })
            .collect();
    }
    lyrics
        .lines
        .iter()
        .map(|line| line.text.trim())
        .filter(|text| !text.is_empty())
        .take(PREVIEW_LINES)
        .map(|text| (text, false))
        .collect()
}

/// How long until the preview changes: when the next timed line starts.
fn next_line_in(lyrics: &Lyrics, position_ms: u32) -> Option<Duration> {
    let next = lyrics.active_line(position_ms).map_or(0, |index| index + 1);
    if !lyrics.synced {
        return None;
    }
    let at = lyrics.lines.get(next)?.at_ms?;
    Some(Duration::from_millis(
        u64::from(at.saturating_sub(position_ms)) + 1,
    ))
}

/// A few of the song's words; choosing the card shows them all.
fn lyrics_card(app: &mut App, ui: &mut egui::Ui, now: &NowPlaying) {
    // Only the playing song's words, never the last one's while they load.
    if app.lyrics_uri.as_deref() != Some(now.uri.as_str()) {
        return;
    }
    let Loadable::Loaded(Some(lyrics)) = &app.lyrics else {
        return;
    };
    let lines = preview_lines(lyrics, now.position_ms);
    if lines.is_empty() {
        return;
    }
    let palette = app.palette;
    let title = gettext(app.locale, "Lyrics");
    // Nobody to repaint for while paused or while the window is out of sight.
    if now.playing
        && app.visualiser_fps().is_some()
        && let Some(wait) = next_line_in(lyrics, now.position_ms)
    {
        ui.ctx().request_repaint_after(wait);
    }

    const PADDING: f32 = 14.0;
    const GAP: f32 = 6.0;
    ui.add_space(SECTION_GAP);
    let width = ui.available_width();
    let inner = width - 2.0 * PADDING;
    let mut galleys = vec![widgets::ellipsized(
        ui,
        &title,
        theme::semibold(13.0),
        palette.secondary,
        inner,
        1,
    )];
    galleys.extend(lines.iter().map(|(text, sung)| {
        let color = if *sung { palette.accent } else { palette.text };
        widgets::ellipsized(ui, text, theme::bold(16.0), color, inner, 2)
    }));
    let height = galleys.iter().map(|galley| galley.size().y).sum::<f32>()
        + GAP * (galleys.len() - 1) as f32
        + 2.0 * PADDING;
    let name = std::iter::once(&*title)
        .chain(lines.iter().map(|(text, _)| *text))
        .collect::<Vec<_>>()
        .join("\n");
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, &name));
    let fill = if response.hovered() {
        palette.surface_hover
    } else {
        palette.surface
    };
    ui.painter().rect_filled(rect, 10.0, fill);
    theme::focus_ring(ui, &response);
    let mut y = rect.top() + PADDING;
    for galley in galleys {
        // Right-to-left words are laid out against the right edge.
        let x = if galley.job.halign == Align::RIGHT {
            rect.right() - PADDING
        } else {
            rect.left() + PADDING
        };
        let below = galley.size().y + GAP;
        ui.painter().galley(pos2(x, y), galley, palette.text);
        y += below;
    }
    if response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
    {
        app.actions.push(Action::SetSongTab(SongTab::Lyrics));
    }
}

/// The first artist of the song. Whatever Spotify has not said is left out.
fn about_artist(app: &mut App, ui: &mut egui::Ui, now: &NowPlaying) {
    let Some((id, name)) = now
        .artists
        .first()
        .and_then(|artist| Some((artist.id.clone()?, artist.name.clone())))
    else {
        return;
    };
    let palette = app.palette;
    let locale = app.locale;
    app.actions.push(Action::RequestArtistInfo(id.clone()));
    // Everything below is looked up by this song's artist, so the last
    // song's picture or words can never show under this one.
    let uri = format!("spotify:artist:{id}");
    let picture = app
        .info_artist(&id)
        .and_then(|artist| pick_image(&artist.images, 160))
        .map(str::to_string);
    let listeners = app.play_counts.get(&uri).copied();
    let biography = app.artist_biographies.get(&uri).cloned();
    let following = app.is_saved(&uri).unwrap_or(false);

    ui.add_space(SECTION_GAP);
    theme::text(
        ui,
        gettext(locale, "About the artist"),
        theme::semibold(14.0),
        palette.text,
    );
    ui.add_space(8.0);
    ui.horizontal_top(|ui| {
        if let Some(url) = &picture {
            let (rect, _) = ui.allocate_exact_size(vec2(PICTURE, PICTURE), Sense::hover());
            widgets::paint_cover(
                ui,
                &palette,
                Some(url),
                rect,
                PICTURE / 2.0,
                Icon::User,
                Some(app.backend.art()),
            );
            ui.add_space(4.0);
        }
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            if theme::link(ui, &name, theme::semibold(16.0), palette.text).clicked() {
                app.actions.push(Action::Open(Page::Artist(id.clone())));
            }
            if let Some(listeners) = listeners {
                let text = monthly_listeners_label(locale, listeners);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(text)
                            .font(theme::regular(12.5))
                            .color(palette.secondary),
                    )
                    .wrap(),
                );
            }
            let label = follow_label(locale, following);
            if theme::pill_button(ui, &palette, &label, false).clicked() {
                app.actions.push(Action::ToggleSaved(uri.clone()));
            }
        });
    });
    if let Some(biography) = biography {
        ui.add_space(10.0);
        about_text(app, ui, &id, &biography);
    }
}

/// The biography's first lines, and the whole of it on request.
fn about_text(app: &App, ui: &mut egui::Ui, artist: &str, biography: &str) {
    let palette = app.palette;
    let key = egui::Id::unique(("song-info-biography", artist));
    let expanded = ui.data(|data| data.get_temp::<bool>(key).unwrap_or(false));
    let rows = if expanded {
        usize::MAX
    } else {
        BIOGRAPHY_LINES
    };
    let galley = widgets::ellipsized(
        ui,
        biography,
        theme::regular(13.0),
        palette.secondary,
        ui.available_width(),
        rows,
    );
    let longer = expanded || galley.elided;
    ui.add(egui::Label::new(galley));
    let label = if expanded {
        gettext(app.locale, "Show less")
    } else {
        gettext(app.locale, "See more")
    };
    if longer && theme::soft_button(ui, &palette, None, &label, false).clicked() {
        ui.data_mut(|data| data.insert_temp(key, !expanded));
    }
}

/// The song that plays next, as the queue shows it.
fn next_in_queue(app: &mut App, ui: &mut egui::Ui) {
    if app.queue.get().is_none_or(|queue| queue.queue.is_empty()) {
        return;
    }
    let palette = app.palette;
    let locale = app.locale;
    ui.add_space(SECTION_GAP);
    let mut open = false;
    egui::Sides::new().shrink_left().show(
        ui,
        |ui| {
            theme::text(
                ui,
                gettext(locale, "Next in queue"),
                theme::semibold(14.0),
                palette.text,
            );
        },
        |ui| {
            open = theme::link(
                ui,
                gettext(locale, "Open queue"),
                theme::semibold(12.5),
                palette.secondary,
            )
            .clicked();
        },
    );
    if open {
        app.actions.push(Action::SetQueueTab(QueueTab::Queue));
        app.actions.push(Action::ToggleQueuePanel);
    }
    ui.add_space(4.0);
    super::queue::queue_row(app, ui, 0, true, 0.0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lyrics::Line;

    fn lyrics(synced: bool, lines: &[(u32, &str)]) -> Lyrics {
        Lyrics {
            lines: lines
                .iter()
                .map(|(at, text)| Line {
                    at_ms: synced.then_some(*at),
                    text: text.to_string(),
                    words: Vec::new(),
                })
                .collect(),
            synced,
            instrumental: false,
        }
    }

    const WORDS: &[(u32, &str)] = &[
        (1_000, "one"),
        (2_000, ""),
        (3_000, "three"),
        (4_000, "four"),
    ];

    #[test]
    fn the_preview_follows_timed_words() {
        let words = lyrics(true, WORDS);
        assert_eq!(
            preview_lines(&words, 0),
            [("one", false), ("\u{266a}", false), ("three", false)]
        );
        assert_eq!(
            preview_lines(&words, 2_500),
            [("\u{266a}", true), ("three", false), ("four", false)]
        );
        assert_eq!(preview_lines(&words, 9_000), [("four", true)]);
        assert_eq!(next_line_in(&words, 0), Some(Duration::from_millis(1_001)));
        assert_eq!(
            next_line_in(&words, 2_500),
            Some(Duration::from_millis(501))
        );
        assert_eq!(next_line_in(&words, 9_000), None);
    }

    #[test]
    fn the_preview_of_untimed_words_is_their_first_lines() {
        let words = lyrics(false, WORDS);
        assert_eq!(
            preview_lines(&words, 9_000),
            [("one", false), ("three", false), ("four", false)]
        );
        assert_eq!(next_line_in(&words, 0), None);
    }

    #[test]
    fn there_is_no_preview_without_words() {
        assert!(preview_lines(&lyrics(true, &[]), 0).is_empty());
        let mut instrumental = lyrics(true, WORDS);
        instrumental.instrumental = true;
        assert!(preview_lines(&instrumental, 1_500).is_empty());
    }
}
