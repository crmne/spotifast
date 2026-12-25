//! the library as a page: everything saved, one kind at a time.

use egui::{Align, Layout};

use crate::api::models::{join_names, pick_image};
use crate::app::App;
use crate::model::{Action, Dialog, Loadable, Page};
use crate::theme::{self, Icon};

use super::widgets;

pub fn show(app: &mut App, ui: &mut egui::Ui, page: Page) {
    let palette = app.palette;
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let new = theme::soft_button(ui, &palette, Some(Icon::Plus), "New playlist", false);
            if new.clicked() {
                app.actions.push(Action::ShowDialog(Dialog::CreatePlaylist {
                    name: String::new(),
                    public: false,
                    add_uris: Vec::new(),
                }));
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                theme::page_title(ui, &palette, "Library");
            });
        });
    });
    ui.add_space(12.0);
    let kinds = [
        (0, "Playlists", Page::Library),
        (1, "Albums", Page::Albums),
        (2, "Artists", Page::Artists),
        (3, "Podcasts", Page::Podcasts),
        (4, "Episodes", Page::Episodes),
    ];
    let here = kinds.iter().position(|(.., kind)| *kind == page);
    let options = kinds.each_ref().map(|(index, label, _)| (*index, *label));
    if let Some(chosen) = widgets::tabs(ui, &palette, &options, here.unwrap_or(0)) {
        app.actions.push(Action::Open(kinds[chosen].2.clone()));
    }
    ui.add_space(20.0);
    let (empty_title, empty_body) = match page {
        Page::Library => ("", ""),
        Page::Albums => ("No saved albums", "Albums you save will appear here."),
        Page::Artists => (
            "No followed artists",
            "Artists you follow will appear here.",
        ),
        Page::Podcasts => ("No podcasts yet", "Podcasts you follow will appear here."),
        _ => ("No saved episodes", "Episodes you save will appear here."),
    };
    match page {
        Page::Library => playlists(app, ui),
        Page::Albums => {
            let albums: Vec<_> = app
                .library
                .albums
                .items
                .iter()
                .map(|saved| saved.album.clone())
                .collect();
            widgets::grid(ui, |ui| {
                for album in &albums {
                    let subtitle =
                        join_names(album.artists.iter().map(|artist| artist.name.as_str()));
                    let card = widgets::card(
                        ui,
                        app,
                        pick_image(&album.images, 300),
                        &album.name,
                        &subtitle,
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
            });
            let list = &app.library.albums;
            let (loading, error, can_load, empty) = (
                list.loading,
                list.error.clone(),
                list.can_load_more(),
                list.items.is_empty() && list.loaded_once,
            );
            footer(
                app,
                ui,
                page,
                loading,
                error,
                can_load,
                empty,
                empty_title,
                empty_body,
                Icon::Disc,
            );
        }
        Page::Artists => {
            let artists = app.library.artists.items.clone();
            widgets::grid(ui, |ui| {
                for artist in &artists {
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
            });
            let list = &app.library.artists;
            let (loading, error, can_load, empty) = (
                list.loading,
                list.error.clone(),
                list.can_load_more(),
                list.items.is_empty() && list.loaded_once,
            );
            footer(
                app,
                ui,
                page,
                loading,
                error,
                can_load,
                empty,
                empty_title,
                empty_body,
                Icon::Users,
            );
        }
        Page::Podcasts => {
            let shows: Vec<_> = app
                .library
                .shows
                .items
                .iter()
                .map(|saved| saved.show.clone())
                .collect();
            widgets::grid(ui, |ui| {
                for show in &shows {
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
            });
            let list = &app.library.shows;
            let (loading, error, can_load, empty) = (
                list.loading,
                list.error.clone(),
                list.can_load_more(),
                list.items.is_empty() && list.loaded_once,
            );
            footer(
                app,
                ui,
                page,
                loading,
                error,
                can_load,
                empty,
                empty_title,
                empty_body,
                Icon::Mic,
            );
        }
        _ => {
            let episodes: Vec<_> = app
                .library
                .episodes
                .items
                .iter()
                .map(|saved| saved.episode.clone())
                .collect();
            widgets::virtual_rows(
                ui,
                episodes.len(),
                super::show::EPISODE_ROW_HEIGHT,
                |ui, index| {
                    super::show::episode_row(app, ui, &episodes[index], None);
                },
            );
            let list = &app.library.episodes;
            let (loading, error, can_load, empty) = (
                list.loading,
                list.error.clone(),
                list.can_load_more(),
                list.items.is_empty() && list.loaded_once,
            );
            footer(
                app,
                ui,
                page,
                loading,
                error,
                can_load,
                empty,
                empty_title,
                empty_body,
                Icon::Bookmark,
            );
        }
    }
}

/// Liked Songs first, then every playlist, the recently played ahead.
fn playlists(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let liked = match app.library.liked.total {
        Some(total) => format!("{total} songs"),
        None => "Your collection".to_string(),
    };
    let collection = app
        .user
        .as_ref()
        .map(|user| format!("spotify:user:{}:collection", user.id));
    let mut list = app.library.playlists.get().cloned().unwrap_or_default();
    list.sort_by_key(|playlist| {
        app.recent_contexts
            .iter()
            .position(|uri| *uri == playlist.uri)
            .unwrap_or(usize::MAX)
    });
    let mut entries = vec![(
        None,
        widgets::LIKED_SONGS.to_string(),
        liked,
        Page::LikedSongs,
        collection,
    )];
    entries.extend(list.into_iter().map(|playlist| {
        (
            pick_image(&playlist.images, 300).map(str::to_string),
            playlist.name.clone(),
            playlist.owner_name().to_string(),
            Page::Playlist(playlist.id.clone()),
            Some(playlist.uri),
        )
    }));
    widgets::grid(ui, |ui| {
        for (image, name, subtitle, page, uri) in entries {
            let image = image.as_deref();
            let card = widgets::card(ui, app, image, &name, &subtitle, false, uri.is_some());
            if card.play
                && let Some(uri) = uri
            {
                app.actions.push(Action::PlayContext {
                    uri,
                    offset_uri: None,
                    offset_index: None,
                });
            }
            if card.clicked {
                app.actions.push(Action::Open(page));
            }
        }
    });
    let (loading, error) = match &app.library.playlists {
        Loadable::Loading | Loadable::NotLoaded => (true, None),
        Loadable::Failed(error) => (false, Some(error.clone())),
        Loadable::Loaded(_) => (false, None),
    };
    if loading {
        ui.add_space(12.0);
        widgets::loading_row(ui, &palette);
    }
    if let Some(error) = error {
        widgets::error_row(ui, app, &error, Some(Page::Home));
    }
}

#[allow(clippy::too_many_arguments)]
fn footer(
    app: &mut App,
    ui: &mut egui::Ui,
    page: Page,
    loading: bool,
    error: Option<String>,
    can_load: bool,
    empty: bool,
    empty_title: &str,
    empty_body: &str,
    icon: Icon,
) {
    let palette = app.palette;
    if loading {
        ui.add_space(8.0);
        widgets::loading_row(ui, &palette);
    }
    if let Some(error) = error {
        widgets::error_row(ui, app, &error, Some(page.clone()));
    }
    if empty && !loading {
        widgets::empty_state(ui, &palette, icon, empty_title, empty_body);
    }
    widgets::load_more_when_near_end(ui, app, page, can_load && !loading);
}
