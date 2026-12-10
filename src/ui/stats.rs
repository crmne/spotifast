//! The listening statistics page: what was played most in the last week,
//! month or year, or ever, from [`crate::stats`].

use std::sync::Arc;

use egui::{Align2, Id, Sense, pos2, vec2};

use crate::app::App;
use crate::i18n::{Locale, gettext};
use crate::model::{Action, Page};
use crate::stats::{Period, Ranked, Summary, TOP};
use crate::theme::{self, Icon, Palette};

use super::widgets;

const ROW_HEIGHT: f32 = 48.0;
const COVER: f32 = 38.0;
const CHART_HEIGHT: f32 = 90.0;

pub fn page(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let locale = app.locale;
    ui.add_space(12.0);
    theme::text(
        ui,
        gettext(locale, "Listening statistics").to_string(),
        theme::bold(30.0),
        palette.text,
    );
    ui.add_space(4.0);
    theme::text(
        ui,
        gettext(
            locale,
            "Songs played in Spotifast. Counting started when this page first appeared.",
        )
        .to_string(),
        theme::regular(13.5),
        palette.secondary,
    );
    ui.add_space(18.0);

    let period = period_chips(ui, &palette, locale);
    ui.add_space(18.0);

    // Counted again when the log grows or a few minutes pass, not every frame.
    let now = jiff::Timestamp::now().as_second();
    let key = (period, app.stats.len(), now / 300);
    let cache_id = Id::new("stats-summary");
    let cached = ui
        .data(|data| data.get_temp::<((Period, usize, i64), Arc<Summary>)>(cache_id))
        .filter(|(cached_key, _)| *cached_key == key)
        .map(|(_, summary)| summary);
    let summary = match cached {
        Some(summary) => summary,
        None => {
            let summary = Arc::new(app.stats.summary(period, now));
            let stored = (key, Arc::clone(&summary));
            ui.data_mut(|data| data.insert_temp(cache_id, stored));
            summary
        }
    };

    if summary.plays == 0 {
        widgets::empty_state(
            ui,
            &palette,
            Icon::Clock,
            &gettext(locale, "No plays yet"),
            &gettext(
                locale,
                "Songs you play here are counted after about 30 seconds.",
            ),
        );
    } else {
        let minutes = summary.listened_ms / 60_000;
        let listened = if minutes >= 60 {
            gettext(locale, "{hours} h {minutes} min")
                .replace("{hours}", &(minutes / 60).to_string())
                .replace("{minutes}", &(minutes % 60).to_string())
        } else {
            gettext(locale, "{minutes} min").replace("{minutes}", &minutes.to_string())
        };
        theme::text(
            ui,
            gettext(locale, "Plays: {count}").replace("{count}", &summary.plays.to_string()),
            theme::semibold(18.0),
            palette.text,
        );
        ui.add_space(2.0);
        theme::text(
            ui,
            gettext(locale, "Listened for about {time}").replace("{time}", &listened),
            theme::regular(14.0),
            palette.secondary,
        );
        ui.add_space(2.0);
        theme::text(
            ui,
            gettext(locale, "Longest streak: {days} days in a row")
                .replace("{days}", &summary.longest_streak.to_string()),
            theme::regular(14.0),
            palette.secondary,
        );
        if summary.current_streak > 0 {
            ui.add_space(2.0);
            theme::text(
                ui,
                gettext(locale, "Current streak: {days} days")
                    .replace("{days}", &summary.current_streak.to_string()),
                theme::regular(14.0),
                palette.secondary,
            );
        }
        ui.add_space(2.0);
        if let Some((artists, songs)) = summary.discoveries {
            theme::text(
                ui,
                gettext(locale, "New to you: {artists} artists, {songs} songs")
                    .replace("{artists}", &artists.to_string())
                    .replace("{songs}", &songs.to_string()),
                theme::regular(14.0),
                palette.secondary,
            );
        } else if period != Period::All {
            theme::text(
                ui,
                gettext(
                    locale,
                    "New artists and songs show once the statistics are older than the period.",
                )
                .to_string(),
                theme::regular(13.0),
                palette.dim,
            );
        }
        ui.add_space(24.0);
        ranking(ui, app, Kind::Song, &summary.songs);
        ranking(ui, app, Kind::Artist, &summary.artists);
        ranking(ui, app, Kind::Album, &summary.albums);
        genres(ui, app, &summary.artists);
        let hours: Vec<String> = (0..24)
            .map(|hour| {
                if hour % 6 == 0 {
                    hour.to_string()
                } else {
                    String::new()
                }
            })
            .collect();
        let local_now = jiff::Zoned::now();
        bars(
            ui,
            app,
            &gettext(locale, "By hour of day"),
            &summary.hours,
            &hours,
            Some(local_now.hour() as usize),
            |hour| format!("{hour}:00"),
        );
        // The chips again, so the period can be changed down here too.
        ui.push_id("stats-period-low", |ui| {
            period_chips(ui, &palette, locale);
        });
        ui.add_space(14.0);
        let bucket_values: Vec<u32> = summary.activity.iter().map(|bar| bar.plays).collect();
        let every = bucket_values.len().div_ceil(8).max(1);
        let ticks: Vec<String> = summary
            .activity
            .iter()
            .enumerate()
            .map(|(index, bar)| {
                if index % every == 0 {
                    bar.short.clone()
                } else {
                    String::new()
                }
            })
            .collect();
        bars(
            ui,
            app,
            &gettext(locale, "Over time"),
            &bucket_values,
            &ticks,
            bucket_values.len().checked_sub(1),
            |index| summary.activity[index].label.clone(),
        );
        let days = [
            gettext(locale, "Mon"),
            gettext(locale, "Tue"),
            gettext(locale, "Wed"),
            gettext(locale, "Thu"),
            gettext(locale, "Fri"),
            gettext(locale, "Sat"),
            gettext(locale, "Sun"),
        ]
        .map(|day| day.to_string());
        bars(
            ui,
            app,
            &gettext(locale, "By day of week"),
            &summary.weekdays,
            &days,
            Some(local_now.weekday().to_monday_zero_offset() as usize),
            |day| days[day].clone(),
        );
    }

    if !app.stats.is_empty() {
        ui.add_space(8.0);
        if theme::soft_button(
            ui,
            &palette,
            None,
            &gettext(locale, "Reset statistics"),
            false,
        )
        .clicked()
        {
            app.actions.push(Action::ClearStats);
        }
    }
    ui.add_space(24.0);
}

/// A bar chart of plays: one bar per value, the busiest in the accent colour,
/// `labels` under the bars, and the play count of the bar under the pointer
/// shown beside its name from `name`.
fn bars(
    ui: &mut egui::Ui,
    app: &App,
    title: &str,
    values: &[u32],
    labels: &[String],
    // The bar for now (this hour, today, this weekday), lit in the accent.
    now: Option<usize>,
    name: impl Fn(usize) -> String,
) {
    let palette = app.palette;
    let locale = app.locale;
    theme::text(ui, title.to_string(), theme::bold(20.0), palette.text);
    ui.add_space(8.0);
    let (rect, response) = ui.allocate_exact_size(
        vec2(ui.available_width().min(720.0), CHART_HEIGHT + 22.0),
        Sense::hover(),
    );
    let max = values.iter().copied().max().unwrap_or(0).max(1);
    let slot = rect.width() / values.len() as f32;
    let painter = ui.painter();
    let hovered = response
        .hover_pos()
        .map(|pos| ((pos.x - rect.left()) / slot) as usize)
        .filter(|index| *index < values.len());
    for (index, value) in values.iter().enumerate() {
        let height = (*value as f32 / max as f32 * CHART_HEIGHT).max(2.0);
        let x = rect.left() + index as f32 * slot;
        let bar = egui::Rect::from_min_max(
            pos2(x + slot * 0.15, rect.top() + CHART_HEIGHT - height),
            pos2(x + slot * 0.85, rect.top() + CHART_HEIGHT),
        );
        let color = if now == Some(index) {
            palette.accent
        } else if hovered == Some(index) {
            palette.outline
        } else if *value == max && *value > 0 {
            // The busiest, a little lighter than the rest.
            palette.surface_active.lerp_to_gamma(palette.dim, 0.1)
        } else {
            palette.surface_active
        };
        painter.rect_filled(bar, 3.0, color);
        if let Some(label) = labels.get(index).filter(|label| !label.is_empty()) {
            painter.text(
                pos2(x + slot / 2.0, rect.bottom() - 8.0),
                Align2::CENTER_CENTER,
                label,
                theme::regular(12.0),
                palette.dim,
            );
        }
    }
    if let Some(index) = hovered {
        // Beside the pointer, not fixed where the first bar's tip appeared.
        let text = gettext(locale, "{when}: {count} plays")
            .replace("{when}", &name(index))
            .replace("{count}", &values[index].to_string());
        egui::Tooltip::for_widget(&response)
            .at_pointer()
            .show(|ui| ui.label(text));
    }
    ui.add_space(22.0);
}

/// How many of the most played artists the genres are counted from.
const GENRE_ARTISTS: usize = 15;
/// How many genres are listed.
const GENRES_SHOWN: usize = 8;

/// The genres of the most played artists, weighted by how often each artist
/// was played, as bars. Spotify gives the genres per artist, so they are asked
/// for the top artists only; the section shows once some have arrived.
fn genres(ui: &mut egui::Ui, app: &mut App, artists: &[Ranked]) {
    let top: Vec<&Ranked> = artists
        .iter()
        .take(GENRE_ARTISTS)
        .filter(|artist| !artist.id.is_empty())
        .collect();
    let ids: Vec<String> = top.iter().map(|artist| artist.id.clone()).collect();
    app.request_artist_genres(&ids);
    let mut tally: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for artist in &top {
        if let Some(Some(list)) = app.artist_genres.get(&artist.id) {
            for genre in list {
                *tally.entry(genre.as_str()).or_default() += artist.plays;
            }
        }
    }
    if tally.is_empty() {
        // Say why there is nothing, rather than leaving the section out.
        if artists.is_empty() {
            return;
        }
        let waiting = top
            .iter()
            .any(|artist| matches!(app.artist_genres.get(&artist.id), Some(None)));
        let failed = app.artist_genres_error.clone();
        let why = if top.is_empty() {
            "Genres show for artists played since their ids began to be kept; there are none yet."
        } else if waiting {
            "Loading genres\u{2026}"
        } else if failed.is_some() {
            "Couldn't ask Spotify for genres: {error}"
        } else {
            "Spotify gave no genres for your most played artists."
        };
        let palette = app.palette;
        let locale = app.locale;
        theme::text(
            ui,
            gettext(locale, "Genres").to_string(),
            theme::bold(20.0),
            palette.text,
        );
        ui.add_space(4.0);
        theme::text(
            ui,
            gettext(locale, why).replace("{error}", failed.as_deref().unwrap_or_default()),
            theme::regular(13.0),
            palette.dim,
        );
        ui.add_space(22.0);
        return;
    }
    let mut list: Vec<(&str, usize)> = tally.into_iter().collect();
    list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    list.truncate(GENRES_SHOWN);
    let palette = app.palette;
    let locale = app.locale;
    let most = list.first().map_or(1, |(_, plays)| *plays).max(1);
    theme::text(
        ui,
        gettext(locale, "Genres").to_string(),
        theme::bold(20.0),
        palette.text,
    );
    ui.add_space(2.0);
    theme::text(
        ui,
        gettext(
            locale,
            "From your most played artists, as Spotify lists them.",
        )
        .to_string(),
        theme::regular(13.0),
        palette.dim,
    );
    ui.add_space(8.0);
    let width = ui.available_width().min(720.0);
    for (genre, plays) in list {
        let (rect, _) = ui.allocate_exact_size(vec2(width, 30.0), Sense::hover());
        let painter = ui.painter();
        let middle = rect.center().y;
        let mut name = genre.to_string();
        if let Some(first) = name.get(..1) {
            name = first.to_uppercase() + &name[1..];
        }
        painter.text(
            pos2(rect.left() + 8.0, middle),
            Align2::LEFT_CENTER,
            name,
            theme::medium(14.0),
            palette.text,
        );
        let track = egui::Rect::from_min_max(
            pos2(rect.left() + 200.0, middle - 5.0),
            pos2(rect.right() - 8.0, middle + 5.0),
        );
        painter.rect_filled(track, 5.0, palette.surface);
        let fill = egui::Rect::from_min_size(
            track.min,
            vec2(
                (track.width() * plays as f32 / most as f32).max(6.0),
                track.height(),
            ),
        );
        painter.rect_filled(fill, 5.0, palette.accent);
    }
    ui.add_space(22.0);
}

/// The week, month, year and all-time chips; the one chosen is kept in the
/// context, so every copy of the row on the page shows and sets the same.
fn period_chips(ui: &mut egui::Ui, palette: &Palette, locale: Locale) -> Period {
    let period_id = Id::new("stats-period");
    let mut period = ui
        .data(|data| data.get_temp::<Period>(period_id))
        .unwrap_or(Period::Week);
    let week = gettext(locale, "Week").to_string();
    let month = gettext(locale, "Month").to_string();
    let year = gettext(locale, "Year").to_string();
    let all = gettext(locale, "All time").to_string();
    let options = [
        (Period::Week, week.as_str()),
        (Period::Month, month.as_str()),
        (Period::Year, year.as_str()),
        (Period::All, all.as_str()),
    ];
    if let Some(chosen) = widgets::chips(ui, palette, &options, period) {
        period = chosen;
        ui.data_mut(|data| data.insert_temp(period_id, period));
    }
    period
}

/// What a ranking lists, which decides what a click on a row does.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Artist,
    Song,
    Album,
}

/// One ranking: a heading and its rows, numbered, with the play count at the
/// end. A click opens the artist or album, or plays the song. Only the first
/// few rows show until the ranking is asked to show them all.
fn ranking(ui: &mut egui::Ui, app: &mut App, kind: Kind, rows: &[Ranked]) {
    if rows.is_empty() {
        return;
    }
    let palette = app.palette;
    let locale = app.locale;
    let title = match kind {
        Kind::Artist => gettext(locale, "Top artists"),
        Kind::Song => gettext(locale, "Top songs"),
        Kind::Album => gettext(locale, "Top albums"),
    }
    .to_string();
    theme::text(ui, title.clone(), theme::bold(20.0), palette.text);
    ui.add_space(8.0);
    let all_id = Id::new(("stats-all", title.as_str()));
    let all = ui
        .data(|data| data.get_temp::<bool>(all_id))
        .unwrap_or(false);
    let shown = if all { rows.len() } else { rows.len().min(TOP) };
    for (index, row) in rows.iter().take(shown).enumerate() {
        let (rect, response) =
            ui.allocate_exact_size(vec2(ui.available_width(), ROW_HEIGHT), Sense::click());
        // A long ranking paints only the rows in view.
        if !ui.is_rect_visible(rect) {
            continue;
        }
        let clickable = !row.id.is_empty();
        if clickable && response.hovered() {
            ui.painter().rect_filled(rect, 8.0, palette.surface_hover);
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let painter = ui.painter().clone();
        let middle = rect.center().y;
        painter.text(
            pos2(rect.left() + 8.0, middle),
            Align2::LEFT_CENTER,
            (index + 1).to_string(),
            theme::regular(14.0),
            palette.dim,
        );
        let count = painter.text(
            pos2(rect.right() - 8.0, middle),
            Align2::RIGHT_CENTER,
            format!("{}\u{d7}", row.plays),
            theme::regular(14.0),
            palette.secondary,
        );
        let cover = egui::Rect::from_min_size(
            pos2(rect.left() + 38.0, middle - COVER / 2.0),
            vec2(COVER, COVER),
        );
        widgets::paint_cover(
            ui,
            &palette,
            (!row.art.is_empty()).then_some(row.art.as_str()),
            cover,
            6.0,
            Icon::Music,
            Some(app.backend.art()),
        );
        // The name and what goes beside it stay left of the count.
        let text_rect = egui::Rect::from_min_max(
            pos2(cover.right() + 12.0, rect.top()),
            pos2(count.left() - 12.0, rect.bottom()),
        );
        let clipped = painter.with_clip_rect(text_rect);
        let name = clipped.text(
            pos2(text_rect.left(), middle),
            Align2::LEFT_CENTER,
            &row.name,
            theme::medium(14.5),
            palette.text,
        );
        if !row.detail.is_empty() {
            clipped.text(
                pos2(name.right() + 10.0, middle),
                Align2::LEFT_CENTER,
                &row.detail,
                theme::regular(13.0),
                palette.dim,
            );
        }
        if clickable && response.clicked() {
            app.actions.push(match kind {
                Kind::Artist => Action::Open(Page::Artist(row.id.clone())),
                Kind::Album => Action::Open(Page::Album(row.id.clone())),
                Kind::Song => Action::PlayUris {
                    uris: vec![row.id.clone()],
                    index: 0,
                },
            });
        }
    }
    if rows.len() > TOP {
        let label = if all {
            gettext(locale, "Show fewer").to_string()
        } else {
            gettext(locale, "Show all ({count})").replace("{count}", &rows.len().to_string())
        };
        ui.add_space(4.0);
        if theme::soft_button(ui, &palette, None, &label, false).clicked() {
            ui.data_mut(|data| data.insert_temp(all_id, !all));
        }
    }
    ui.add_space(22.0);
}
