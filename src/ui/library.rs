//! the library as a page: everything saved, one kind at a time.

use egui::{Align, Layout};

use crate::api::models::{join_names, pick_image};
use crate::app::App;
use crate::model::{Action, Dialog, Loadable, Page, SortColumn, TableSort};
use crate::theme::{self, Icon};

use super::widgets;

/// How the library is being looked through: what is typed in its filter,
/// lowercased, and the order it is in.
struct Look {
    needle: String,
    sort: Option<TableSort>,
}

impl Look {
    fn active(&self) -> bool {
        !self.needle.is_empty() || self.sort.is_some()
    }

    /// Keeps what matches the filter, in the chosen order. `words` gives the
    /// name to sort by and what else the filter reads.
    fn arrange<T>(&self, items: &mut Vec<T>, words: impl Fn(&T) -> (String, String)) {
        if !self.needle.is_empty() {
            items.retain(|item| {
                let (name, more) = words(item);
                name.to_lowercase().contains(&self.needle)
                    || more.to_lowercase().contains(&self.needle)
            });
        }
        let Some(sort) = self.sort else { return };
        if sort.column == SortColumn::Title {
            items.sort_by_cached_key(|item| words(item).0.to_lowercase());
        }
        if !sort.ascending {
            items.reverse();
        }
    }
}

/// The order and the filter, laid out from the right.
fn look_through(app: &mut App, ui: &mut egui::Ui, page: &Page) {
    let palette = app.palette;
    let id = filter_id(page);
    let mut text = ui.data(|data| data.get_temp::<String>(id).unwrap_or_default());
    let width = (ui.available_width() - 160.0).clamp(110.0, 190.0);
    widgets::search_field(ui, &palette, id, &mut text, "Filter", width);
    ui.data_mut(|data| data.insert_temp(id, text));
    let own = match page {
        Page::Library => "Recently played",
        Page::Artists => "Spotify's order",
        _ => "Recently saved",
    };
    let sorts = [(SortColumn::Index, own), (SortColumn::Title, "Name")];
    let sort = app.table_sorts.get(page).copied();
    if let Some(column) = widgets::sort_menu(ui, &palette, &sorts, sort) {
        super::collection::choose_sort(app, page, column);
    }
}

fn filter_id(page: &Page) -> egui::Id {
    egui::Id::new(("library-filter", page))
}

pub fn show(app: &mut App, ui: &mut egui::Ui, page: Page) {
    let palette = app.palette;
    // beside the title where there is room, on a line of their own otherwise.
    let roomy = ui.available_width() >= 600.0;
    // one height for the whole line, so its controls share a centre.
    let line = egui::vec2(ui.available_width(), 46.0);
    ui.allocate_ui_with_layout(line, Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let new = theme::soft_button(ui, &palette, Some(Icon::Plus), "New playlist", false);
        if new.clicked() {
            app.actions.push(Action::ShowDialog(Dialog::CreatePlaylist {
                name: String::new(),
                public: false,
                add_uris: Vec::new(),
            }));
        }
        if roomy {
            look_through(app, ui, &page);
        }
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            theme::page_title(ui, &palette, "Library");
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
    if !roomy {
        ui.add_space(12.0);
        ui.horizontal(|ui| look_through(app, ui, &page));
    }
    ui.add_space(20.0);
    let typed = ui.data(|data| data.get_temp::<String>(filter_id(&page)));
    let look = Look {
        needle: typed.unwrap_or_default().trim().to_lowercase(),
        sort: app.table_sorts.get(&page).copied(),
    };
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
        Page::Library => playlists(app, ui, &look),
        Page::Albums => {
            let mut albums: Vec<_> = app
                .library
                .albums
                .items
                .iter()
                .map(|saved| saved.album.clone())
                .collect();
            look.arrange(&mut albums, |album| {
                let artists = album.artists.iter().map(|artist| artist.name.as_str());
                (album.name.clone(), join_names(artists))
            });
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
                &look,
                albums.len(),
            );
        }
        Page::Artists => {
            let mut artists = app.library.artists.items.clone();
            look.arrange(&mut artists, |artist| (artist.name.clone(), String::new()));
            widgets::grid(ui, |ui| {
                for artist in &artists {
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
                &look,
                artists.len(),
            );
        }
        Page::Podcasts => {
            let mut shows: Vec<_> = app
                .library
                .shows
                .items
                .iter()
                .map(|saved| saved.show.clone())
                .collect();
            look.arrange(&mut shows, |show| {
                (show.name.clone(), show.publisher.clone())
            });
            widgets::grid(ui, |ui| {
                for show in &shows {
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
                &look,
                shows.len(),
            );
        }
        _ => {
            let mut episodes: Vec<_> = app
                .library
                .episodes
                .items
                .iter()
                .map(|saved| saved.episode.clone())
                .collect();
            look.arrange(&mut episodes, |episode| {
                let show = episode.show.as_ref().map(|show| show.name.clone());
                (episode.name.clone(), show.unwrap_or_default())
            });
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
                &look,
                episodes.len(),
            );
        }
    }
}

/// Liked Songs first, then every playlist, the recently played ahead.
fn playlists(app: &mut App, ui: &mut egui::Ui, look: &Look) {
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
    // Liked Songs keeps its place at the front, whatever the order.
    look.arrange(&mut list, |playlist| {
        (playlist.name.clone(), playlist.owner_name().to_string())
    });
    let mut entries = vec![(
        None,
        widgets::LIKED_SONGS.to_string(),
        liked,
        Page::LikedSongs,
        collection,
    )];
    if !widgets::LIKED_SONGS.to_lowercase().contains(&look.needle) {
        entries.clear();
    }
    entries.extend(list.into_iter().map(|playlist| {
        (
            pick_image(&playlist.images, 300).map(str::to_string),
            playlist.name.clone(),
            playlist.owner_name().to_string(),
            Page::Playlist(playlist.id.clone()),
            Some(playlist.uri),
        )
    }));
    if entries.is_empty() {
        no_matches(ui, &palette);
    }
    widgets::grid(ui, |ui| {
        for (image, name, subtitle, page, uri) in entries {
            let image = image.as_deref();
            let card = widgets::card(ui, app, image, &name, &subtitle, false, uri.as_deref());
            let card = match &uri {
                Some(uri) => card.menu(app, uri, &name),
                None => card,
            };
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

fn no_matches(ui: &mut egui::Ui, palette: &theme::Palette) {
    let body = "Try another name, or clear the filter.";
    widgets::empty_state(ui, palette, Icon::Search, "No matches", body);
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
    look: &Look,
    shown: usize,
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
    let more = can_load && !loading;
    if look.active() && more {
        // a filter or an order covers the whole library, so the rest loads.
        app.actions.push(Action::LoadMore(page));
        return;
    }
    if shown == 0 && !empty && !look.needle.is_empty() && !loading {
        no_matches(ui, &palette);
    }
    widgets::load_more_when_near_end(ui, app, page, more);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arranged(needle: &str, sort: Option<(SortColumn, bool)>) -> Vec<&'static str> {
        let mut items = vec!["Moon Safari", "Immunity", "Fragments"];
        let look = Look {
            needle: needle.into(),
            sort: sort.map(|(column, ascending)| TableSort { column, ascending }),
        };
        look.arrange(&mut items, |name| {
            let artist = if *name == "Immunity" {
                "Jon Hopkins"
            } else {
                ""
            };
            (name.to_string(), artist.to_string())
        });
        items
    }

    #[test]
    fn the_library_filters_by_name_and_artist_and_sorts_by_name() {
        assert_eq!(arranged("", None), ["Moon Safari", "Immunity", "Fragments"]);
        assert_eq!(arranged("frag", None), ["Fragments"]);
        assert_eq!(arranged("hopkins", None), ["Immunity"]);
        assert!(arranged("zzz", None).is_empty());
        assert_eq!(
            arranged("", Some((SortColumn::Title, true))),
            ["Fragments", "Immunity", "Moon Safari"]
        );
        assert_eq!(
            arranged("", Some((SortColumn::Index, false))),
            ["Fragments", "Immunity", "Moon Safari"]
        );
    }
}
