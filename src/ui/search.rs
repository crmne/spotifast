//! The Search page.

use egui::{Align, CornerRadius, Layout, Rect, Sense, Vec2, pos2, vec2};

use crate::api::models::{Artist, PlayableItem, SearchResults, pick_image};
use crate::app::App;
use crate::model::{Action, Loadable, Page, RowContext, SearchFilter};
use crate::theme::{self, Icon};

use super::widgets::{self, ON_ART, ON_ART_QUIET, TrackRow};

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    if app.search.committed.is_empty() && app.search.typed_at.is_none() {
        recent(app, ui);
        return;
    }
    ui.add_space(6.0);
    let options: Vec<(SearchFilter, &str)> =
        SearchFilter::ALL.iter().map(|f| (*f, f.label())).collect();
    if let Some(filter) = widgets::chips(ui, &palette, &options, app.search.filter) {
        app.actions.push(Action::SetSearchFilter(filter));
    }
    ui.add_space(20.0);
    let results = match &app.search.results {
        Loadable::Loaded(results) => results.clone(),
        Loadable::Loading | Loadable::NotLoaded => {
            widgets::loading_row(ui, &palette);
            return;
        }
        Loadable::Failed(error) => {
            let error = error.clone();
            widgets::error_row(ui, app, &error, None);
            return;
        }
    };
    if results.is_empty() {
        widgets::empty_state(
            ui,
            &palette,
            Icon::Search,
            &format!("No results for “{}”", app.search.committed),
            "Check the spelling, or try fewer words.",
        );
        return;
    }
    match app.search.filter {
        SearchFilter::All => all(app, ui, &results),
        SearchFilter::Songs => songs(app, ui, &results, usize::MAX),
        SearchFilter::Artists => artists_grid(app, ui, &results),
        SearchFilter::Albums => albums_grid(app, ui, &results),
        SearchFilter::Playlists => playlists_grid(app, ui, &results),
        SearchFilter::Podcasts => shows_grid(app, ui, &results),
        SearchFilter::Episodes => episodes(app, ui, &results, usize::MAX),
    }
}

/// Before anything is typed: a title, recent searches, and a wall of your
/// artists as posters, each portrait filling its tile with the name set on
/// a shade along its foot.
fn recent(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    ui.add_space(4.0);
    theme::page_title(ui, &palette, "Search");
    theme::text(
        ui,
        "Songs, artists, albums, playlists, and podcasts.",
        theme::regular(14.0),
        palette.secondary,
    );
    ui.add_space(24.0);
    let history = app.settings.search_history.clone();
    if !history.is_empty() {
        widgets::section_header(ui, &palette, "Recent", None);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            for query in &history {
                if theme::soft_button(ui, &palette, Some(Icon::Clock), query, false).clicked() {
                    app.actions.push(Action::Search(query.clone()));
                }
            }
        });
        ui.add_space(28.0);
    }
    let Loadable::Loaded(artists) = app.home.top_artists.clone() else {
        return;
    };
    if artists.is_empty() {
        return;
    }
    widgets::section_header(ui, &palette, "Your artists", None);
    const RADIUS: u8 = 20;
    let width = ui.available_width();
    let gap = 16.0;
    let columns = (((width + gap) / (190.0 + gap)).floor() as usize).clamp(2, 6);
    let tile_width = (width - gap * (columns as f32 - 1.0)) / columns as f32;
    let tile_height = (tile_width * 1.2).min(300.0);
    let shown = artists.len().min(columns * 2);
    let rows = shown.div_ceil(columns);
    let (grid, _) = ui.allocate_exact_size(
        vec2(width, rows as f32 * (tile_height + gap) - gap),
        Sense::hover(),
    );
    for (index, artist) in artists.iter().take(shown).enumerate() {
        let (row, column) = (index / columns, index % columns);
        let tile = Rect::from_min_size(
            pos2(
                grid.left() + column as f32 * (tile_width + gap),
                grid.top() + row as f32 * (tile_height + gap),
            ),
            vec2(tile_width, tile_height),
        );
        if !ui.is_rect_visible(tile) {
            continue;
        }
        let response = ui
            .interact(tile, ui.id().with(("artist-tile", index)), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let lit = ui.ctx().animate_bool_with_time(
            response.id.with("lit"),
            response.hovered() || response.has_focus(),
            0.14,
        );
        // the poster rises a little under the pointer.
        let poster = tile.translate(vec2(0.0, -3.0 * lit));
        ui.painter().add(
            egui::epaint::Shadow {
                offset: [0, 10],
                blur: 26,
                spread: 0,
                color: egui::Color32::from_black_alpha((40.0 + 60.0 * lit) as u8),
            }
            .as_shape(poster, CornerRadius::same(RADIUS)),
        );
        widgets::paint_cover(
            ui,
            &palette,
            pick_image(&artist.images, 640),
            poster,
            f32::from(RADIUS),
            Icon::User,
        );
        widgets::paint_foot_shade(ui, poster, RADIUS, 0.45, 190);
        let painter = ui.painter().with_clip_rect(poster);
        crate::bidi::paint_line(
            &painter,
            poster.left() + 16.0,
            poster.right() - 16.0,
            poster.bottom() - 26.0,
            &artist.name,
            theme::bold(17.0),
            ON_ART,
        );
        if response.clicked() {
            app.actions
                .push(Action::Open(Page::Artist(artist.id.clone())));
        }
    }
}

fn all(app: &mut App, ui: &mut egui::Ui, results: &SearchResults) {
    let palette = app.palette;
    let query = app.search.committed.to_lowercase();
    let top_artist = results
        .artists
        .as_ref()
        .and_then(|page| page.items.first())
        .filter(|artist| {
            artist.name.to_lowercase() == query
                || results.tracks.as_ref().is_none_or(|t| t.items.is_empty())
        });
    let wide = ui.available_width() > 720.0;
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 24.0;
        let top_width = if wide {
            (ui.available_width() * 0.36).clamp(240.0, 380.0)
        } else {
            ui.available_width()
        };
        ui.vertical(|ui| {
            ui.set_width(top_width);
            widgets::section_header(ui, &palette, "Top result", None);
            if let Some(artist) = top_artist {
                let card = widgets::artist_search_result(
                    ui,
                    app,
                    pick_image(&artist.images, 300),
                    None,
                    &artist.name,
                );
                if card.play {
                    app.actions.push(Action::PlayContext {
                        uri: artist.uri.clone(),
                        offset_uri: None,
                        offset_index: None,
                    });
                }
                if card.clicked {
                    app.actions
                        .push(Action::Open(Page::Artist(artist.id.clone())));
                }
            } else if let Some(track) = results.tracks.as_ref().and_then(|page| page.items.first())
            {
                let page = track
                    .album
                    .as_ref()
                    .map(|album| Page::Album(album.id.clone()))
                    .unwrap_or(Page::Search);
                top_result(
                    app,
                    ui,
                    track.image(300),
                    &track.name,
                    &format!("Song • {}", track.artist_names()),
                    false,
                    Some(track.uri.clone()),
                    page,
                );
            } else if let Some(album) = results.albums.as_ref().and_then(|page| page.items.first())
            {
                top_result(
                    app,
                    ui,
                    pick_image(&album.images, 300),
                    &album.name,
                    &format!(
                        "Album • {}",
                        crate::api::models::join_names(
                            album.artists.iter().map(|a| a.name.as_str())
                        )
                    ),
                    false,
                    Some(album.uri.clone()),
                    Page::Album(album.id.clone()),
                );
            } else if let Some(playlist) = results
                .playlists
                .as_ref()
                .and_then(|page| page.items.first())
            {
                top_result(
                    app,
                    ui,
                    pick_image(&playlist.images, 300),
                    &playlist.name,
                    &format!("Playlist • {}", playlist.owner_name()),
                    false,
                    Some(playlist.uri.clone()),
                    Page::Playlist(playlist.id.clone()),
                );
            } else if let Some(show) = results.shows.as_ref().and_then(|page| page.items.first()) {
                top_result(
                    app,
                    ui,
                    pick_image(&show.images, 300),
                    &show.name,
                    &format!("Podcast • {}", show.publisher),
                    false,
                    Some(show.uri.clone()),
                    Page::Show(show.id.clone()),
                );
            }
        });
        if wide {
            ui.vertical(|ui| {
                ui.set_width(ui.available_width());
                songs(app, ui, results, 4);
            });
        }
    });
    if !wide {
        ui.add_space(12.0);
        songs(app, ui, results, 4);
    }
    ui.add_space(8.0);
    shelf_artists(app, ui, results);
    shelf_albums(app, ui, results);
    shelf_playlists(app, ui, results);
    shelf_shows(app, ui, results);
    if results
        .episodes
        .as_ref()
        .is_some_and(|page| !page.items.is_empty())
    {
        ui.add_space(20.0);
        widgets::section_header(ui, &palette, "Episodes", None);
        episodes(app, ui, results, 4);
    }
}

/// The best match as a wide card on a blur of its own artwork, with a
/// play button of its own. The type on it is white in either theme.
#[allow(clippy::too_many_arguments)]
fn top_result(
    app: &mut App,
    ui: &mut egui::Ui,
    image: Option<&str>,
    title: &str,
    subtitle: &str,
    round: bool,
    play_uri: Option<String>,
    page: Page,
) {
    let palette = app.palette;
    const RADIUS: u8 = 24;
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), 232.0), Sense::click());
    if ui.is_rect_visible(rect) {
        widgets::art_panel(ui, rect, image, RADIUS);
        if response.hovered() {
            ui.painter().rect_filled(
                rect,
                CornerRadius::same(RADIUS),
                egui::Color32::from_white_alpha(10),
            );
        }
        let radius = if round { 52.0 } else { 14.0 };
        let image_rect = Rect::from_min_size(rect.min + vec2(24.0, 24.0), Vec2::splat(104.0));
        widgets::paint_shadow(ui, &palette, image_rect, radius);
        widgets::paint_cover(
            ui,
            &palette,
            image,
            image_rect,
            radius,
            if round { Icon::User } else { Icon::Music },
        );
        let left = rect.left() + 24.0;
        let right = rect.right() - 24.0 - if play_uri.is_some() { 60.0 } else { 0.0 };
        let name = theme::title_galley(ui.painter(), title, 30.0, ON_ART, right - left, 1);
        let top = image_rect.bottom() + 18.0;
        let name_height = name.size().y;
        let x = match name.job.halign {
            Align::RIGHT => right,
            Align::Center => (left + right) / 2.0,
            _ => left,
        };
        ui.painter().galley(pos2(x, top), name, ON_ART);
        let painter = ui.painter().with_clip_rect(rect);
        crate::bidi::paint_line(
            &painter,
            left,
            right,
            top + name_height + 12.0,
            subtitle,
            theme::medium(13.5),
            ON_ART_QUIET,
        );
        if let Some(uri) = &play_uri {
            let button = Rect::from_center_size(
                pos2(rect.right() - 48.0, rect.bottom() - 48.0),
                Vec2::splat(48.0),
            );
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt("top-result-play")
                    .max_rect(button)
                    .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
            );
            if theme::circle_button(
                &mut child,
                Icon::PlayFilled,
                48.0,
                ON_ART,
                egui::Color32::WHITE,
                egui::Color32::from_rgb(0x0b, 0x0b, 0x0f),
                "Play",
            )
            .clicked()
            {
                if uri.starts_with("spotify:track:") {
                    app.actions.push(Action::PlayUris {
                        uris: vec![uri.clone()],
                        index: 0,
                    });
                } else {
                    app.actions.push(Action::PlayContext {
                        uri: uri.clone(),
                        offset_uri: None,
                        offset_index: None,
                    });
                }
                return;
            }
        }
    }
    if response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
        && page != Page::Search
    {
        app.actions.push(Action::Open(page));
    }
}

fn songs(app: &mut App, ui: &mut egui::Ui, results: &SearchResults, limit: usize) {
    let palette = app.palette;
    let Some(page) = &results.tracks else {
        return;
    };
    if page.items.is_empty() {
        return;
    }
    widgets::section_header(ui, &palette, "Songs", None);
    let uris: Vec<String> = page.items.iter().map(|track| track.uri.clone()).collect();
    let context = RowContext::Uris(uris);
    let items: Vec<PlayableItem> = page
        .items
        .iter()
        .cloned()
        .map(PlayableItem::Track)
        .collect();
    for (index, item) in items.iter().take(limit).enumerate() {
        widgets::track_row(
            ui,
            app,
            TrackRow {
                index,
                number: None,
                item,
                context: &context,
                show_cover: true,
                show_album: limit == usize::MAX,
                added_at: None,
                added_by: None,
                show_added_by: false,
                compact: limit != usize::MAX,
                thin: false,
                shift: 0.0,
            },
        );
    }
}

fn artist_card(app: &mut App, ui: &mut egui::Ui, artist: &Artist) {
    let card = widgets::card(
        ui,
        app,
        pick_image(&artist.images, 300),
        &artist.name,
        "Artist",
        true,
        true,
    );
    if card.play {
        app.actions.push(Action::PlayContext {
            uri: artist.uri.clone(),
            offset_uri: None,
            offset_index: None,
        });
    }
    if card.clicked {
        app.actions
            .push(Action::Open(Page::Artist(artist.id.clone())));
    }
}

fn shelf_artists(app: &mut App, ui: &mut egui::Ui, results: &SearchResults) {
    let palette = app.palette;
    let Some(page) = &results.artists else { return };
    if page.items.is_empty() {
        return;
    }
    widgets::shelf(ui, &palette, "search-artists", "Artists", |ui| {
        for artist in &page.items {
            artist_card(app, ui, artist);
        }
    });
}

fn artists_grid(app: &mut App, ui: &mut egui::Ui, results: &SearchResults) {
    let Some(page) = &results.artists else { return };
    widgets::grid(ui, |ui| {
        for artist in &page.items {
            artist_card(app, ui, artist);
        }
    });
}

fn album_card(app: &mut App, ui: &mut egui::Ui, album: &crate::api::models::Album) {
    let subtitle = format!(
        "{} • {}",
        album.year().unwrap_or(""),
        crate::api::models::join_names(album.artists.iter().map(|a| a.name.as_str()))
    );
    let card = widgets::card(
        ui,
        app,
        pick_image(&album.images, 300),
        &album.name,
        subtitle.trim_start_matches(" • "),
        false,
        true,
    );
    if card.play {
        app.actions.push(Action::PlayContext {
            uri: album.uri.clone(),
            offset_uri: None,
            offset_index: None,
        });
    }
    if card.clicked {
        app.actions
            .push(Action::Open(Page::Album(album.id.clone())));
    }
}

fn shelf_albums(app: &mut App, ui: &mut egui::Ui, results: &SearchResults) {
    let palette = app.palette;
    let Some(page) = &results.albums else { return };
    if page.items.is_empty() {
        return;
    }
    widgets::shelf(ui, &palette, "search-albums", "Albums", |ui| {
        for album in &page.items {
            album_card(app, ui, album);
        }
    });
}

fn albums_grid(app: &mut App, ui: &mut egui::Ui, results: &SearchResults) {
    let Some(page) = &results.albums else { return };
    widgets::grid(ui, |ui| {
        for album in &page.items {
            album_card(app, ui, album);
        }
    });
}

fn playlist_card(app: &mut App, ui: &mut egui::Ui, playlist: &crate::api::models::Playlist) {
    let card = widgets::card(
        ui,
        app,
        pick_image(&playlist.images, 300),
        &playlist.name,
        &format!("By {}", playlist.owner_name()),
        false,
        true,
    );
    if card.play {
        app.actions.push(Action::PlayContext {
            uri: playlist.uri.clone(),
            offset_uri: None,
            offset_index: None,
        });
    }
    if card.clicked {
        app.actions
            .push(Action::Open(Page::Playlist(playlist.id.clone())));
    }
}

fn shelf_playlists(app: &mut App, ui: &mut egui::Ui, results: &SearchResults) {
    let palette = app.palette;
    let Some(page) = &results.playlists else {
        return;
    };
    if page.items.is_empty() {
        return;
    }
    widgets::shelf(ui, &palette, "search-playlists", "Playlists", |ui| {
        for playlist in &page.items {
            playlist_card(app, ui, playlist);
        }
    });
}

fn playlists_grid(app: &mut App, ui: &mut egui::Ui, results: &SearchResults) {
    let Some(page) = &results.playlists else {
        return;
    };
    widgets::grid(ui, |ui| {
        for playlist in &page.items {
            playlist_card(app, ui, playlist);
        }
    });
}

fn show_card(app: &mut App, ui: &mut egui::Ui, show: &crate::api::models::Show) {
    let card = widgets::card(
        ui,
        app,
        pick_image(&show.images, 300),
        &show.name,
        &show.publisher,
        false,
        false,
    );
    if card.clicked {
        app.actions.push(Action::Open(Page::Show(show.id.clone())));
    }
}

fn shelf_shows(app: &mut App, ui: &mut egui::Ui, results: &SearchResults) {
    let palette = app.palette;
    let Some(page) = &results.shows else { return };
    if page.items.is_empty() {
        return;
    }
    widgets::shelf(ui, &palette, "search-shows", "Podcasts", |ui| {
        for show in &page.items {
            show_card(app, ui, show);
        }
    });
}

fn shows_grid(app: &mut App, ui: &mut egui::Ui, results: &SearchResults) {
    let Some(page) = &results.shows else { return };
    widgets::grid(ui, |ui| {
        for show in &page.items {
            show_card(app, ui, show);
        }
    });
}

fn episodes(app: &mut App, ui: &mut egui::Ui, results: &SearchResults, limit: usize) {
    let Some(page) = &results.episodes else {
        return;
    };
    for episode in page.items.iter().take(limit) {
        super::show::episode_row(app, ui, episode, None);
    }
}

#[allow(dead_code)]
fn align_right(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    ui.with_layout(Layout::right_to_left(Align::Center), add);
}
