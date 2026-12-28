//! The artist page.

use std::sync::Arc;

use crate::api::models::{Artist, PlayableItem, pick_image};
use crate::app::App;
use crate::i18n::{Locale, gettext, ngettext, pgettext};
use crate::model::{Action, DiscographyFilter, Loadable, Page, RowContext};
use crate::theme::{self, Icon, Palette};
use crate::util;

use super::collection::{
    Actions, Hero, HeroArt, Table, ViewOptions, actions_row, disabled_actions_row, hero,
    hero_images, hero_with_note, liked_row, prepare_table_view, remember_table_items,
    songs_and_duration, table, table_items_hit, total_duration,
};
use super::widgets::{self, TrackRow};

/// Draws the artist page and keeps discography loading placeholders in place.
pub fn show(app: &mut App, ui: &mut egui::Ui, id: &str) {
    if !app.artist_pages.contains_key(id) {
        app.ensure_loaded(Page::Artist(id.to_string()));
    }
    let Some(page) = app.artist_pages.remove(id) else {
        return;
    };
    let preview =
        super::loading_preview(ui.ctx(), id, &page.artist, || app.known_artist(id).cloned());
    let palette = app.palette;
    let locale = app.locale;
    match &page.artist {
        Loadable::Loaded(artist) => {
            // The ban is a paint effect only: every control stays enabled,
            // and the More button below restores full opacity for itself.
            let banned = app.artist_page_dimmed(&artist.uri);
            if banned {
                ui.set_opacity(theme::banned_page_dim(&palette));
            }
            artist_hero(app, ui, artist, preview.as_deref());
            artist_actions(app, ui, artist);
            // A popular song known to be liked tells of the list before the
            // liked songs it is in have loaded.
            let liked = app.liked_song_count_for_artist(&artist.id);
            let counted = app.liked_songs_counted();
            if liked > 0
                || (!counted
                    && page.top_tracks.get().is_some_and(|tracks| {
                        tracks
                            .iter()
                            .any(|track| app.is_saved(&track.uri) == Some(true))
                    }))
            {
                liked_songs_row(app, ui, artist, counted.then_some(liked));
                ui.add_space(20.0);
            }
            // The same overview supplies both play counts and the upcoming release.
            app.actions
                .push(Action::RequestPlayCounts(artist.uri.clone()));
            // Popular.
            theme::section_title(ui, &palette, &gettext(locale, "Popular"));
            ui.add_space(4.0);
            match &page.top_tracks {
                Loadable::Loaded(tracks) if !tracks.is_empty() => {
                    let hide_in = app.local_ready.then_some(artist.uri.as_str());
                    let originals: Vec<PlayableItem> = tracks
                        .iter()
                        .map(|track| PlayableItem::Track(track.clone()))
                        .collect();
                    // A hidden song keeps its number but leaves the played
                    // list, and its row is greyed: the artist page is its
                    // own hide context, so the ban is stored under its URI.
                    let items: Vec<PlayableItem> = originals
                        .iter()
                        .map(|item| match hide_in {
                            Some(uri) => app.hidden_item(uri, item),
                            None => item.clone(),
                        })
                        .collect();
                    let mut uris: Vec<String> = Vec::with_capacity(items.len());
                    let play_index: Vec<usize> = items
                        .iter()
                        .map(|item| {
                            let at = uris.len();
                            if !hide_in.is_some_and(|uri| app.hidden_in(uri, item.uri())) {
                                uris.push(item.uri().to_string());
                            }
                            at
                        })
                        .collect();
                    // A named context, not a loose list: starting a song
                    // here leaves the artist as the playing context, so
                    // hiding the playing song can skip it.
                    let context = RowContext::View {
                        uris: uris.into(),
                        context_uri: artist.uri.clone(),
                        editable_playlist: None,
                    };
                    let limit = if page.show_all_top { items.len() } else { 5 };
                    let show_plays = app.has_play_counts(&artist.uri);
                    let render_top = |ui: &mut egui::Ui, app: &mut App| {
                        for (index, item) in items.iter().take(limit).enumerate() {
                            widgets::track_row(
                                ui,
                                app,
                                TrackRow {
                                    index: play_index[index],
                                    number: Some(index + 1),
                                    item,
                                    original_item: Some(&originals[index]),
                                    context: &context,
                                    show_cover: !app.settings.tracklist_compact,
                                    show_album: false,
                                    added_at: None,
                                    added_by: None,
                                    added_by_id: None,
                                    show_added_by: false,
                                    show_plays,
                                    compact: false,
                                    thin: app.settings.tracklist_compact,
                                    shift: 0.0,
                                    picked: false,
                                    picked_songs: &[],
                                    picked_positions: &[],
                                    position: None,
                                    hide_in,
                                },
                            );
                        }
                    };
                    if !app.network_reachable {
                        ui.add_enabled_ui(false, |ui| {
                            ui.multiply_opacity(0.55);
                            render_top(ui, app);
                        });
                    } else {
                        render_top(ui, app);
                    }
                    if items.len() > 5 {
                        ui.add_space(6.0);
                        if theme::soft_button(
                            ui,
                            &palette,
                            None,
                            &if page.show_all_top {
                                gettext(locale, "Show less")
                            } else {
                                gettext(locale, "See more")
                            },
                            false,
                        )
                        .clicked()
                        {
                            app.actions.push(Action::ToggleShowAllTop(id.to_string()));
                        }
                    }
                }
                Loadable::Loaded(_) => {
                    theme::subtle(ui, &palette, &gettext(locale, "No popular songs to show."));
                }
                Loadable::Loading | Loadable::NotLoaded => {
                    widgets::skeleton_rows(ui, &palette, app.locale, 5)
                }
                Loadable::Failed(error) => {
                    let error = error.clone();
                    widgets::error_row(ui, app, &error, None);
                }
            }
            ui.add_space(20.0);

            if let Some(upcoming) = app.artist_prereleases.get(&artist.uri).cloned()
                && upcoming.is_upcoming(jiff::Timestamp::now().as_second())
            {
                upcoming_release(app, ui, &upcoming);
                ui.add_space(32.0);
            }

            // Discography.
            theme::section_title(ui, &palette, &gettext(locale, "Discography"));
            ui.add_space(6.0);
            let labels: Vec<_> = DiscographyFilter::ALL
                .iter()
                .map(|f| (*f, f.label(locale)))
                .collect();
            let options: Vec<(DiscographyFilter, &str)> = labels
                .iter()
                .map(|(filter, label)| (*filter, label.as_ref()))
                .collect();
            if let Some(filter) = widgets::chips(ui, &palette, &options, page.filter) {
                app.actions.push(Action::SetDiscographyFilter {
                    artist_id: id.to_string(),
                    filter,
                });
            }
            ui.add_space(10.0);
            // Reserve the previous list's height while a new category loads.
            // Its cards disappear immediately so they always match the chip.
            let height_id = ui.make_persistent_id(("discography-height", id));
            let list = page.albums.get(page.filter.groups());
            let loading = list.is_none_or(|list| !list.loaded_once && list.error.is_none());
            let previous = ui
                .ctx()
                .data(|data| data.get_temp::<(f32, usize)>(height_id));
            let discography = ui.scope(|ui| {
                if loading {
                    ui.set_min_height(previous.map_or(0.0, |(height, _)| height));
                }
                match list {
                    Some(list) if !loading => {
                        let mut seen = std::collections::HashSet::new();
                        let albums: Vec<_> = list
                            .items
                            .iter()
                            .filter(|album| seen.insert(album.name.to_lowercase()))
                            .collect();
                        widgets::grid(ui, |ui| {
                            for album in &albums {
                                let subtitle = format!(
                                    "{} • {}",
                                    album.year().unwrap_or(""),
                                    app.album_kind_label(album)
                                );
                                let context_here = app.playing_context_uri().as_deref()
                                    == Some(album.uri.as_str());
                                let playing_here = context_here && app.believed_playing();
                                let card_art = app.art_px(widgets::CARD_ART);
                                let card = widgets::card(
                                    ui,
                                    app,
                                    pick_image(&album.images, card_art),
                                    &album.name,
                                    subtitle.trim_start_matches(" • "),
                                    widgets::CardCover::square(playing_here),
                                );
                                widgets::set_album_drag(
                                    ui.ctx(),
                                    &card.response,
                                    &album.uri,
                                    &album.name,
                                    pick_image(&album.images, card_art),
                                );
                                if card.play {
                                    if context_here {
                                        app.actions.push(Action::TogglePlay);
                                    } else {
                                        app.actions.push(Action::PlayContext {
                                            uri: album.uri.clone(),
                                            offset_uri: None,
                                            offset_index: None,
                                        });
                                    }
                                }
                                if card.clicked {
                                    app.actions
                                        .push(Action::Open(Page::Album(album.id.clone())));
                                }
                                fastframe_ui::Menu::new()
                                    .id(ui.make_persistent_id(("discography-menu", &album.uri)))
                                    .show_context(&card.response, |ui| {
                                        widgets::context_menu_items(
                                            ui,
                                            app,
                                            &album.uri,
                                            &album.name,
                                            None,
                                        )
                                    });
                            }
                        });
                        if list.loading {
                            widgets::loading_row(ui, &palette, app.locale);
                        } else if let Some(error) = &list.error {
                            let error = error.clone();
                            widgets::error_row(ui, app, &error, None);
                        } else if list.items.is_empty() {
                            theme::subtle(
                                ui,
                                &palette,
                                &gettext(locale, "Nothing in this category."),
                            );
                        } else if list.can_load_more() {
                            ui.add_space(8.0);
                            if theme::soft_button(
                                ui,
                                &palette,
                                None,
                                &gettext(locale, "Load more"),
                                false,
                            )
                            .clicked()
                            {
                                app.actions
                                    .push(Action::LoadMoreArtistAlbums(id.to_string()));
                            }
                        }
                        albums.len()
                    }
                    _ => {
                        let count = previous.map_or(6, |(_, count)| count.max(1));
                        widgets::grid(ui, |ui| {
                            widgets::skeleton_cards_filling(
                                ui,
                                &palette,
                                app.locale,
                                count,
                                false,
                                previous.map_or(0.0, |(height, _)| height),
                            )
                        });
                        count
                    }
                }
            });
            if !loading {
                ui.ctx().data_mut(|data| {
                    data.insert_temp(
                        height_id,
                        (discography.response.rect.height(), discography.inner),
                    );
                });
            }
            ui.add_space(20.0);

            // Related.
            if let Loadable::Loaded(related) = &page.related
                && !related.is_empty()
            {
                let artist_label = gettext(locale, "Artist");
                let title = gettext(locale, "Fans also like");
                widgets::shelf(ui, &palette, locale, "related", &title, |ui| {
                    for artist in related {
                        let context_here =
                            app.playing_context_uri().as_deref() == Some(artist.uri.as_str());
                        let playing_here = context_here && app.believed_playing();
                        let card_art = app.art_px(widgets::CARD_ART);
                        let card = widgets::card(
                            ui,
                            app,
                            pick_image(&artist.images, card_art),
                            &artist.name,
                            &artist_label,
                            widgets::CardCover::portrait(playing_here),
                        );
                        if card.play {
                            if context_here {
                                app.actions.push(Action::TogglePlay);
                            } else {
                                app.actions.push(Action::PlayContext {
                                    uri: artist.uri.clone(),
                                    offset_uri: None,
                                    offset_index: None,
                                });
                            }
                        }
                        if card.clicked {
                            app.actions
                                .push(Action::Open(Page::Artist(artist.id.clone())));
                        }
                        fastframe_ui::Menu::new()
                            .id(ui.make_persistent_id(("related-artist-menu", &artist.uri)))
                            .show_context(&card.response, |ui| {
                                widgets::context_menu_items(
                                    ui,
                                    app,
                                    &artist.uri,
                                    &artist.name,
                                    None,
                                )
                            });
                    }
                });
            }
        }
        Loadable::Loading | Loadable::NotLoaded => {
            if let Some(artist) = &preview {
                artist_hero(app, ui, artist, None);
            } else {
                ui.add_space(40.0);
            }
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
                if let Some(artist) = &preview {
                    ui.add_enabled_ui(false, |ui| artist_actions(app, ui, artist));
                }
                widgets::skeleton_rows(ui, &palette, app.locale, 5);
            }
        }
        Loadable::Failed(error) => {
            let error = error.clone();
            if let Some(artist) = &preview {
                artist_hero(app, ui, artist, None);
            } else {
                ui.add_space(40.0);
            }
            if !app.network_reachable
                || error.contains("network error")
                || error.contains("Network connection error")
            {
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
                if let Some(artist) = &preview {
                    ui.add_enabled_ui(false, |ui| artist_actions(app, ui, artist));
                }
                widgets::error_row(ui, app, &error, Some(Page::Artist(id.to_string())));
            }
        }
    }
    app.artist_pages.insert(id.to_string(), page);
}

/// Draws the Liked Songs sub-page for a single artist: their liked tracks in
/// liked order, playable and shuffleable like an ordinary track list.
pub fn liked_songs(app: &mut App, ui: &mut egui::Ui, id: &str) {
    let key = Page::ArtistLikedSongs(id.to_string());
    let palette = app.palette;
    let locale = app.locale;
    let revision = app.library.liked.revision;
    let names = app.user_names_revision;
    let items = if let Some(items) = table_items_hit(app, &key, revision, revision, names) {
        items
    } else {
        let rows = app
            .library
            .liked
            .items
            .iter()
            .filter(|saved| {
                saved
                    .track
                    .artists
                    .iter()
                    .any(|artist| artist.id.as_deref() == Some(id))
            })
            .map(liked_row)
            .collect();
        remember_table_items(app, key.clone(), revision, revision, names, rows)
    };
    let artist = app
        .artist_pages
        .get(id)
        .and_then(|page| page.artist.get())
        .or_else(|| app.known_artist(id))
        .cloned();
    let artist_name = artist
        .as_ref()
        .map(|a| a.name.clone())
        .or_else(|| {
            items.first().and_then(|(item, _, _)| match item {
                PlayableItem::Track(track) => track
                    .artists
                    .iter()
                    .find(|a| a.id.as_deref() == Some(id))
                    .map(|a| a.name.clone()),
                _ => None,
            })
        })
        .unwrap_or_default();
    let liked_title = if artist_name.is_empty() {
        gettext(locale, "Liked Songs").into_owned()
    } else {
        gettext(locale, "Liked songs by {artist}").replace("{artist}", &artist_name)
    };
    let mut byline = Vec::new();
    if !artist_name.is_empty() {
        byline.push((artist_name, Some(Page::Artist(id.to_string()))));
    }
    // More of them may be waiting in the songs not loaded yet.
    if app.liked_songs_counted() {
        let count = u32::try_from(items.len()).unwrap_or(u32::MAX);
        byline.push((
            songs_and_duration(locale, count, total_duration(&items)),
            None,
        ));
    }
    let images = artist
        .as_ref()
        .map(|a| hero_images(&a.images, None, false, HeroArt::of(app)))
        .unwrap_or_default();
    hero(
        app,
        ui,
        Hero {
            images,
            album_uri: None,
            liked: artist.as_ref().is_none_or(|a| a.images.is_empty()),
            kind: gettext(locale, "Liked Songs"),
            title: &liked_title,
            description: None,
            byline,
            byline_tooltip: None,
            avatar: None,
            round: artist.as_ref().is_some_and(|a| !a.images.is_empty()),
        },
    );
    let context_uri = format!("spotifast:artist-liked:{id}");
    let filter_id = ui.make_persistent_id(("artist-liked-filter", id));
    let mut filter = ui
        .data(|data| data.get_temp::<String>(filter_id))
        .unwrap_or_default();
    let needle = filter.trim().to_lowercase();
    let sort = app.table_sorts.get(&key).copied();
    let table_view = prepare_table_view(
        ui,
        app,
        &key,
        &items,
        ViewOptions {
            needle: &needle,
            sort,
            plays_shown_rows: true,
        },
        revision,
    );
    let view_uris = table_view.view_uris.as_ref().map(Arc::clone);
    let actions = Actions {
        play_uri: Some(context_uri.clone()),
        view: view_uris,
        saved: None,
        saved_icons: (Icon::Heart, Icon::HeartFilled),
        saved_tooltips: Default::default(),
        owned_playlist: None,
        reload: None,
        name: &liked_title,
        save_radio: None,
        plays_shown_rows: true,
        view_loading: false,
    };
    if !app.network_reachable {
        disabled_actions_row(app, ui, actions, Some(&mut filter));
    } else {
        actions_row(app, ui, actions, Some(&mut filter));
    }
    ui.data_mut(|data| data.insert_temp(filter_id, filter.clone()));
    if items.is_empty() && !app.network_reachable && !app.liked_songs_counted() {
        widgets::empty_state(
            ui,
            &palette,
            Icon::WifiOff,
            &gettext(locale, "You're offline"),
            &gettext(
                locale,
                "Spotifast will reconnect automatically when your connection returns.",
            ),
        );
        return;
    }
    if items.is_empty() && app.liked_songs_counted() && !app.library.liked.loading {
        theme::subtle(
            ui,
            &palette,
            &gettext(locale, "No liked songs by this artist."),
        );
        return;
    }
    let uris: Arc<[String]> = items
        .iter()
        .map(|(item, _, _)| item.uri().to_string())
        .collect::<Vec<_>>()
        .into();
    let error = app.library.liked.error.clone();
    let can_load_more = app.library.liked.can_load_more() && app.network_reachable;
    // With no song of theirs yet the table has no end to scroll to, so ask
    // for the next songs here until one turns up.
    let searching = items.is_empty() && can_load_more && error.is_none();
    if searching {
        app.actions.push(Action::LoadMore(key.clone()));
    }
    let loading = app.library.liked.loading || searching;
    table(
        app,
        ui,
        Table {
            items: &items,
            row_offset: 0,
            pagination: None,
            context: RowContext::View {
                uris,
                context_uri,
                editable_playlist: None,
            },
            editable_playlist_name: None,
            show_album: true,
            show_cover: true,
            show_added: true,
            show_added_by: false,
            show_plays: false,
            page: key,
            loading,
            error: error.as_deref(),
            can_load_more,
            filter: &filter,
            items_revision: revision,
            plays_shown_rows: true,
            can_hide: false,
        },
    );
}

fn artist_liked_count_label(locale: Locale, count: usize) -> String {
    let n = u32::try_from(count).unwrap_or(u32::MAX);
    ngettext(
        locale,
        // Translators: {count} is the number of liked songs by this artist.
        "You've liked {count} song",
        "You've liked {count} songs",
        n,
    )
    .replace("{count}", &util::format_count(count as u64))
}

/// The way to the artist's liked songs. `count` is `None` while more of them
/// may be waiting in Liked Songs that are not loaded.
fn liked_songs_row(app: &mut App, ui: &mut egui::Ui, artist: &Artist, count: Option<usize>) {
    let palette = app.palette;
    let locale = app.locale;
    let title = gettext(locale, "Liked Songs");
    let subtitle = count.map(|count| artist_liked_count_label(locale, count));
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width().min(440.0), 64.0),
        egui::Sense::click(),
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Button,
            ui.is_enabled(),
            match &subtitle {
                Some(subtitle) => format!("{title}: {subtitle}"),
                None => title.to_string(),
            },
        )
    });
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    ui.painter().rect_filled(
        rect,
        theme::RADIUS as f32,
        if response.hovered() || response.has_focus() {
            palette.surface_hover
        } else {
            egui::Color32::TRANSPARENT
        },
    );
    let avatar =
        egui::Rect::from_min_size(rect.min + egui::vec2(8.0, 8.0), egui::Vec2::splat(48.0));
    widgets::paint_cover(
        ui,
        &palette,
        pick_image(&artist.images, app.art_px(48.0)),
        avatar,
        24.0,
        Icon::User,
        Some(app.backend.art()),
    );
    // Small heart badge in the avatar's bottom-right corner.
    let badge_center = avatar.right_bottom() - egui::vec2(6.0, 6.0);
    ui.painter()
        .circle_filled(badge_center, 10.0, palette.accent);
    theme::paint_icon(
        ui,
        Icon::HeartFilled,
        egui::Rect::from_center_size(badge_center, egui::Vec2::splat(16.0)),
        11.0,
        palette.on_accent,
    );
    let left = avatar.right() + 14.0;
    let right = rect.right() - 12.0;
    let title_top = if subtitle.is_some() { 14.0 } else { 23.0 };
    let lines = [
        Some((
            title.as_ref(),
            title_top,
            theme::semibold(15.0),
            palette.text,
        )),
        subtitle
            .as_deref()
            .map(|text| (text, 36.0, theme::regular(13.0), palette.secondary)),
    ];
    for (text, y, font, color) in lines.into_iter().flatten() {
        let galley = widgets::ellipsized(ui, text, font, color, (right - left).max(1.0), 1);
        let x = if galley.job.halign == egui::Align::RIGHT {
            right
        } else {
            left
        };
        ui.painter()
            .galley(egui::pos2(x, rect.top() + y), galley, color);
    }
    if response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
    {
        app.actions
            .push(Action::Open(Page::ArtistLikedSongs(artist.id.clone())));
    }
}

fn upcoming_release(
    app: &mut App,
    ui: &mut egui::Ui,
    release: &crate::prerelease::UpcomingRelease,
) {
    let palette = app.palette;
    let heading = gettext(app.locale, "Release countdown");
    theme::section_title(ui, &palette, &heading);
    ui.add_space(12.0);
    let album_label = gettext(app.locale, "Album");
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width().min(440.0), 96.0),
        egui::Sense::click_and_drag(),
    );
    widgets::set_album_drag(
        ui.ctx(),
        &response,
        &release.uri,
        &release.name,
        pick_image(&release.images, app.art_px(88.0)),
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Button,
            ui.is_enabled(),
            format!("{heading}: {}", release.name),
        )
    });
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    ui.painter().rect_filled(
        rect,
        theme::RADIUS as f32,
        if response.hovered() || response.has_focus() {
            palette.surface_hover
        } else {
            egui::Color32::TRANSPARENT
        },
    );
    let cover = egui::Rect::from_min_size(rect.min + egui::vec2(0.0, 4.0), egui::Vec2::splat(88.0));
    widgets::paint_cover(
        ui,
        &palette,
        pick_image(&release.images, app.art_px(88.0)),
        cover,
        4.0,
        Icon::Music,
        Some(app.backend.art()),
    );
    let left = cover.right() + 12.0;
    let right = rect.right() - 12.0;
    for (text, y, font, color) in [
        (
            release.name.as_str(),
            28.0,
            theme::semibold(16.0),
            palette.text,
        ),
        (
            album_label.as_ref(),
            52.0,
            theme::regular(13.0),
            palette.secondary,
        ),
    ] {
        let galley = widgets::ellipsized(ui, text, font, color, (right - left).max(1.0), 1);
        let x = if galley.job.halign == egui::Align::RIGHT {
            right
        } else {
            left
        };
        ui.painter()
            .galley(egui::pos2(x, rect.top() + y), galley, color);
    }
    if response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(&release.name)
        .clicked()
    {
        app.actions.push(Action::OpenLink(release.uri.clone()));
    }
}

fn artist_hero(app: &mut App, ui: &mut egui::Ui, artist: &Artist, preview: Option<&Artist>) {
    let locale = app.locale;
    let palette = app.palette;
    let banned = app.artist_page_dimmed(&artist.uri);
    let byline = artist_byline(locale, artist, app.play_counts.get(&artist.uri).copied());
    let images = hero_images(
        &artist.images,
        preview.map(|artist| artist.images.as_slice()),
        false,
        HeroArt::of(app),
    );
    // The status pill is chrome: the dimmed page leaves it at full
    // opacity, right under the description or the monthly listeners.
    let mut note = |ui: &mut egui::Ui| {
        ui.scope(|ui| {
            ui.set_opacity(1.0);
            banned_badge(&palette, locale, ui);
        });
    };
    let note: Option<&mut dyn FnMut(&mut egui::Ui)> =
        banned.then_some(&mut note as &mut dyn FnMut(&mut egui::Ui));
    hero_with_note(
        app,
        ui,
        Hero {
            images,
            album_uri: None,
            liked: false,
            kind: gettext(locale, "Artist"),
            title: &artist.name,
            description: None,
            byline,
            byline_tooltip: None,
            avatar: None,
            round: true,
        },
        note,
    );
}

/// Monthly listeners, which Spotify's playback session reads with the
/// popular songs' play counts, then followers and genres.
fn artist_byline(
    locale: Locale,
    artist: &Artist,
    monthly_listeners: Option<u64>,
) -> Vec<(String, Option<Page>)> {
    let mut byline = Vec::new();
    if let Some(listeners) = monthly_listeners {
        byline.push((
            ngettext(
                locale,
                // Translators: {count} is the number of people who listened
                // to an artist in the last 28 days, as Spotify counts them.
                "{count} monthly listener",
                "{count} monthly listeners",
                u32::try_from(listeners).unwrap_or(u32::MAX),
            )
            .replace("{count}", &util::format_count(listeners)),
            None,
        ));
    }
    if let Some(followers) = &artist.followers {
        byline.push((
            ngettext(
                locale,
                // Translators: {count} is the number of people who follow an artist.
                "{count} follower",
                "{count} followers",
                u32::try_from(followers.total).unwrap_or(u32::MAX),
            )
            .replace("{count}", &util::format_count(followers.total)),
            None,
        ));
    }
    if !artist.genres.is_empty() {
        byline.push((
            artist
                .genres
                .iter()
                .take(3)
                .cloned()
                .collect::<Vec<_>>()
                .join(", "),
            None,
        ));
    }
    byline
}

fn artist_actions(app: &mut App, ui: &mut egui::Ui, artist: &Artist) {
    let palette = app.palette;
    let locale = app.locale;
    let following = app.is_saved(&artist.uri).unwrap_or(false);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 18.0;
        if app.play_pending(&artist.uri) {
            theme::circle_spinner(
                ui,
                56.0,
                palette.accent,
                palette.on_accent,
                &gettext(locale, "Starting…"),
            );
        } else if theme::circle_button(
            ui,
            Icon::PlayFilled,
            56.0,
            palette.accent,
            palette.accent_hover,
            palette.on_accent,
            &gettext(locale, "Play"),
        )
        .clicked()
        {
            app.actions.push(Action::PlayContext {
                uri: artist.uri.clone(),
                offset_uri: None,
                offset_index: None,
            });
        }
        if theme::pill_button(
            ui,
            &palette,
            &if following {
                pgettext(locale, "artist", "Following")
            } else {
                pgettext(locale, "artist", "Follow")
            },
            false,
        )
        .clicked()
        {
            app.actions.push(Action::ToggleSaved(artist.uri.clone()));
        }
        let more = ui
            .scope(|ui| {
                // The one path out of the banned state stays fully bright,
                // whatever the page around it is painted at.
                ui.set_opacity(1.0);
                theme::icon_button(
                    ui,
                    Icon::Ellipsis,
                    26.0,
                    palette.secondary,
                    palette.text,
                    &gettext(locale, "More"),
                )
            })
            .inner;
        fastframe_ui::Menu::new().show(&more, |ui| {
            widgets::context_menu_items(ui, app, &artist.uri, &artist.name, None)
        });
    });
    ui.add_space(20.0);
}

/// The banned-artist status pill: chrome, not a control. Built to the
/// soft chip's metrics, never clickable, always drawn at full opacity.
fn banned_badge(palette: &Palette, locale: crate::i18n::Locale, ui: &mut egui::Ui) {
    let text = gettext(locale, "Artist hidden from mixes");
    let font = theme::medium(13.0);
    let galley = crate::bidi::layout(
        ui.painter(),
        &text,
        font,
        palette.secondary,
        (ui.available_width() - 24.0 - 21.0).max(80.0),
        1,
        Some(crate::bidi::ELLIPSIS),
    );
    let size = egui::vec2(galley.size().x + 21.0 + 24.0, galley.size().y + 14.0);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::hover());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &text));
    ui.painter()
        .rect_filled(rect, rect.height() / 2.0, palette.surface);
    Icon::EyeOff.image(palette.secondary, 15.0).paint_at(
        ui,
        egui::Rect::from_center_size(
            egui::pos2(rect.left() + 12.0 + 7.5, rect.center().y),
            egui::Vec2::splat(15.0),
        ),
    );
    ui.painter().galley(
        egui::pos2(
            rect.left() + 12.0 + 21.0,
            rect.center().y - galley.size().y / 2.0,
        ),
        galley,
        palette.secondary,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::models::Followers;

    #[test]
    fn the_byline_leads_with_monthly_listeners_once_spotify_gives_them() {
        let artist = Artist {
            followers: Some(Followers { total: 1_200 }),
            genres: vec!["indie".into()],
            ..Artist::default()
        };
        let texts = |listeners| {
            artist_byline(Locale::English, &artist, listeners)
                .into_iter()
                .map(|(text, _)| text)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            texts(Some(8_123_456)),
            ["8,123,456 monthly listeners", "1,200 followers", "indie"]
        );
        assert_eq!(texts(None), ["1,200 followers", "indie"]);
    }

    #[test]
    fn artist_liked_count_label_handles_singular_and_plural() {
        assert_eq!(
            artist_liked_count_label(Locale::English, 1),
            "You've liked 1 song"
        );
        assert_eq!(
            artist_liked_count_label(Locale::English, 12),
            "You've liked 12 songs"
        );
    }

    #[test]
    fn artist_liked_page_round_trips_encoding() {
        let page = Page::ArtistLikedSongs("art123".into());
        assert_eq!(page.encode(), "artist-liked:art123");
        assert_eq!(Page::decode("artist-liked:art123"), Some(page));
    }

    /// The badge is a labelled widget: its accessible name is the whole
    /// message, so an icon-only regression cannot slip in.
    #[test]
    fn the_banned_badge_carries_the_whole_message_as_its_name() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        theme::install(&ctx);
        let palette = Palette::dark();
        let locale = Locale::English;
        let expected: String = gettext(locale, "Artist hidden from mixes").into();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            banned_badge(&palette, locale, ui);
        });
        output.textures_delta.clear();
        let tree = output
            .platform_output
            .accesskit_update
            .expect("the badge registers a widget");
        let found = tree
            .nodes
            .iter()
            .map(|(_, node)| format!("{:?} {:?}", node.role(), node.label()))
            .collect::<Vec<_>>();
        eprintln!("BADGE TREE: {found:?}");
        // egui maps Role::Label to accesskit Role::Label and stores
        // its text in value(), not label() (response.rs:976-981).
        assert!(
            tree.nodes.iter().any(|(_, node)| {
                node.value() == Some(expected.as_str()) || node.label() == Some(expected.as_str())
            }),
            "the badge must announce its text, not just draw its icon"
        );
    }
}
