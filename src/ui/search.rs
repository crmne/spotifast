//! The Search page.

use egui::vec2;

use crate::api::models::{Artist, PlayableItem, SearchResults, pick_image};
use crate::app::App;
use crate::model::{Action, Loadable, Page, RowContext, SearchFilter};
use crate::theme::{self, Icon};

use super::widgets::{self, TrackRow};

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    if app.search.committed.is_empty() && app.search.typed_at.is_none() {
        recent(app, ui);
        return;
    }
    let options: Vec<(SearchFilter, &str)> =
        SearchFilter::ALL.iter().map(|f| (*f, f.label())).collect();
    if let Some(filter) = widgets::tabs(ui, &palette, &options, app.search.filter) {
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
            ui.add_space(8.0);
            if theme::soft_button(ui, &palette, Some(Icon::Refresh), "Try again", false).clicked() {
                let query = app.search.committed.clone();
                app.actions.push(Action::Search(query));
            }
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

/// Before anything is typed: recent searches, and your artists.
fn recent(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    theme::page_title(ui, &palette, "Search");
    ui.add_space(26.0);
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
            if theme::soft_button(ui, &palette, Some(Icon::X), "Clear", false)
                .on_hover_text("Forget these searches")
                .clicked()
            {
                app.actions.push(Action::ClearSearchHistory);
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
    widgets::grid(ui, |ui| {
        for artist in &artists {
            artist_card(app, ui, artist);
        }
    });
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
            (ui.available_width() * 0.46).clamp(300.0, 560.0)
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
                    pick_image(&artist.images, 640),
                    &artist.name,
                    &artist.uri,
                )
                .menu(app, &artist.uri, &artist.name);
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
                    track.image(640),
                    &track.name,
                    &format!("Song, {}", track.artist_names()),
                    &track.uri,
                    page,
                    Some(track),
                );
            } else if let Some(album) = results.albums.as_ref().and_then(|page| page.items.first())
            {
                top_result(
                    app,
                    ui,
                    pick_image(&album.images, 640),
                    &album.name,
                    &format!(
                        "Album, {}",
                        crate::api::models::join_names(
                            album.artists.iter().map(|a| a.name.as_str())
                        )
                    ),
                    &album.uri,
                    Page::Album(album.id.clone()),
                    None,
                );
            } else if let Some(playlist) = results
                .playlists
                .as_ref()
                .and_then(|page| page.items.first())
            {
                top_result(
                    app,
                    ui,
                    pick_image(&playlist.images, 640),
                    &playlist.name,
                    &format!("Playlist, {}", playlist.owner_name()),
                    &playlist.uri,
                    Page::Playlist(playlist.id.clone()),
                    None,
                );
            } else if let Some(show) = results.shows.as_ref().and_then(|page| page.items.first()) {
                top_result(
                    app,
                    ui,
                    pick_image(&show.images, 640),
                    &show.name,
                    &format!("Podcast, {}", show.publisher),
                    &show.uri,
                    Page::Show(show.id.clone()),
                    None,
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

/// The best match as a wide sleeve, with a play button of its own.
#[allow(clippy::too_many_arguments)]
fn top_result(
    app: &mut App,
    ui: &mut egui::Ui,
    image: Option<&str>,
    title: &str,
    subtitle: &str,
    uri: &str,
    page: Page,
    song: Option<&crate::api::models::Track>,
) {
    let size = vec2(ui.available_width(), 248.0);
    let card = widgets::feature(ui, app, image, title, subtitle, uri, size);
    let card = match song {
        Some(track) => card.song_menu(app, track),
        None => card.menu(app, uri, title),
    };
    if card.play {
        app.actions.push(if uri.starts_with("spotify:track:") {
            Action::PlayUris {
                uris: vec![uri.to_string()],
                index: 0,
            }
        } else {
            Action::PlayContext {
                uri: uri.to_string(),
                offset_uri: None,
                offset_index: None,
            }
        });
    }
    if card.clicked && page != Page::Search {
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
        Some(&artist.uri),
    )
    .menu(app, &artist.uri, &artist.name);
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
        "{} · {}",
        album.year().unwrap_or(""),
        crate::api::models::join_names(album.artists.iter().map(|a| a.name.as_str()))
    );
    let card = widgets::card(
        ui,
        app,
        pick_image(&album.images, 300),
        &album.name,
        subtitle.trim_start_matches(" · "),
        false,
        Some(&album.uri),
    )
    .menu(app, &album.uri, &album.name);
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
        Some(&playlist.uri),
    )
    .menu(app, &playlist.uri, &playlist.name);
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
        None,
    )
    .menu(app, &show.uri, &show.name);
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
