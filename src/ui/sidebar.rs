//! the library as a sheet beside the page, and where dragged songs land.

use egui::{CornerRadius, Margin, Rect, Sense, Vec2, pos2, vec2};

use crate::api::models::pick_image;
use crate::app::App;
use crate::model::{Action, Dialog, DragEntry, DragTrack, Loadable, Page};
use crate::theme::{self, Icon, Palette};

const DEFAULT_ROW_HEIGHT: f32 = 58.0;
const COMPACT_ROW_HEIGHT: f32 = 38.0;
const COVER: f32 = 44.0;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Filter {
    #[default]
    Playlists,
    Albums,
    Artists,
    Podcasts,
}

struct Entry {
    image: Option<String>,
    name: String,
    subtitle: String,
    page: Page,
    uri: String,
    round: bool,
    liked: bool,
    owned: bool,
    playlist_index: Option<usize>,
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let max_width = (ui.available_width() - 440.0).clamp(230.0, 440.0);
    let ground = palette.window.blend(palette.surface);
    let inset = Margin {
        left: 10,
        right: 3,
        top: 10,
        bottom: 6,
    };
    let mut frame = super::sheet(ui.ctx(), &palette, inset);
    // the page beside it brings its own margin.
    frame.outer_margin.right = 0;
    let panel = egui::Panel::left("sidebar")
        .resizable(true)
        .default_size(app.settings.sidebar_width)
        .size_range(230.0..=max_width)
        .show_separator_line(false)
        .frame(frame.fill(ground));
    let response = panel.show(ui, |ui| {
        contents(app, ui, ground);
    });
    let width = response.response.rect.width();
    if (width - app.settings.sidebar_width.min(max_width)).abs() > 1.0 {
        app.settings.sidebar_width = width;
        app.actions.push(Action::SettingsChanged);
    }
}

const KINDS: [(Filter, &str, Icon); 4] = [
    (Filter::Playlists, "Playlists", Icon::ListMusic),
    (Filter::Albums, "Albums", Icon::Disc),
    (Filter::Artists, "Artists", Icon::User),
    (Filter::Podcasts, "Podcasts", Icon::Mic),
];

/// The kinds of thing in the library, side by side. The chosen one opens to
/// show its name and the others keep to their icons, so all four fit the
/// narrowest sheet.
fn kinds(ui: &mut egui::Ui, palette: &Palette, filter: &mut Filter) {
    const HEIGHT: f32 = 38.0;
    const CLOSED: f32 = 44.0;
    const GAP: f32 = 4.0;
    let width = ui.available_width() - super::SHEET_GUTTER;
    let (row, _) = ui.allocate_exact_size(vec2(width, HEIGHT), Sense::hover());
    let open = width - (CLOSED + GAP) * (KINDS.len() - 1) as f32;
    let shares = KINDS.map(|(kind, ..)| {
        let id = egui::Id::new(("library-kind-open", kind as u8));
        ui.ctx().animate_bool_with_time(id, kind == *filter, 0.2)
    });
    let mut x = row.left();
    for (index, (kind, label, icon)) in KINDS.into_iter().enumerate() {
        let share = shares[index];
        let cell = Rect::from_min_size(
            pos2(x, row.top()),
            vec2(egui::lerp(CLOSED..=open, share), HEIGHT),
        );
        x = cell.right() + GAP;
        let response = ui
            .interact(cell, egui::Id::new(("library-kind", index)), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let ink = theme::chip(ui, palette, cell, &response, kind == *filter);
        let font = theme::semibold(14.5);
        let name = ui.painter().layout_no_wrap(label.into(), font, ink);
        let words = (name.size().x + 8.0) * share;
        let glyph = pos2(cell.center().x - words / 2.0, cell.center().y);
        theme::paint_icon(
            ui,
            icon,
            Rect::from_center_size(glyph, Vec2::splat(18.0)),
            18.0,
            ink,
        );
        if share > 0.0 {
            let at = pos2(glyph.x + 17.0, cell.center().y - name.size().y / 2.0);
            let ink = ink.gamma_multiply(share);
            ui.painter()
                .with_clip_rect(cell.intersect(ui.clip_rect()))
                .galley_with_override_text_color(at, name, ink);
        }
        if response.clicked() {
            *filter = kind;
        }
        if kind != *filter {
            response.on_hover_text(label);
        }
    }
}

fn contents(app: &mut App, ui: &mut egui::Ui, ground: egui::Color32) {
    let palette = app.palette;
    let filter_id = egui::Id::new("sidebar-filter");
    let mut filter = ui
        .data(|data| data.get_temp::<Filter>(filter_id))
        .unwrap_or_default();
    let show_search_id = egui::Id::new("sidebar-show-search");
    let mut show_search = ui
        .data(|data| data.get_temp::<bool>(show_search_id))
        .unwrap_or(false);
    let mut focus_search = false;

    super::sheet_head(ui, &palette, "Library", |ui| {
        let (rest, hover) = (palette.secondary, palette.text);
        let shortcut = super::keys::platform_shortcut(
            "Close the library (Ctrl+B)",
            "Close the library (Cmd+B)",
        );
        if theme::icon_button(ui, Icon::X, 17.0, rest, hover, shortcut).clicked() {
            app.actions.push(Action::ToggleSidebar);
        }
        let new = theme::icon_button(ui, Icon::Plus, 18.0, rest, hover, "Create a playlist");
        if new.clicked() {
            app.actions.push(Action::ShowDialog(Dialog::CreatePlaylist {
                name: String::new(),
                public: false,
                add_uris: Vec::new(),
            }));
        }
        let ink = if show_search { palette.accent } else { rest };
        let tip = "Search Your Library";
        if theme::icon_button(ui, Icon::Search, 17.0, ink, hover, tip).clicked() {
            show_search = !show_search;
            if show_search {
                focus_search = true;
            } else {
                app.library.filter.clear();
            }
        }
    });
    ui.add_space(2.0);
    kinds(ui, &palette, &mut filter);
    ui.add_space(6.0);

    ui.data_mut(|data| {
        data.insert_temp(filter_id, filter);
        data.insert_temp(show_search_id, show_search);
    });
    if show_search {
        ui.add_space(4.0);
        let response = super::widgets::search_field(
            ui,
            &palette,
            egui::Id::new("sidebar-search"),
            &mut app.library.filter,
            "Search in Your Library",
            ui.available_width() - super::SHEET_GUTTER,
        );
        if focus_search {
            response.request_focus();
        }
    }
    // Make sure the selected shelf is loading.
    match filter {
        Filter::Playlists => {}
        Filter::Albums => {
            if !app.library.albums.loaded_once && !app.library.albums.loading {
                app.actions.push(Action::LoadMore(Page::Albums));
            }
        }
        Filter::Artists => {
            if !app.library.artists.loaded_once && !app.library.artists.loading {
                app.actions.push(Action::LoadMore(Page::Artists));
            }
        }
        Filter::Podcasts => {
            if !app.library.shows.loaded_once && !app.library.shows.loading {
                app.actions.push(Action::LoadMore(Page::Podcasts));
            }
        }
    }

    let needle = app.library.filter.trim().to_lowercase();
    let user_id = app.user_id().unwrap_or("").to_string();
    let mut entries: Vec<Entry> = Vec::new();
    let mut loading = false;
    let mut error: Option<String> = None;
    let mut more_page: Option<Page> = None;
    match filter {
        Filter::Playlists => {
            if needle.is_empty() || "liked songs".contains(&needle) {
                entries.push(Entry {
                    image: None,
                    name: "Liked Songs".into(),
                    subtitle: match app.library.liked.total {
                        Some(total) => format!("{total} songs"),
                        None => "Your collection".into(),
                    },
                    page: Page::LikedSongs,
                    uri: String::new(),
                    round: false,
                    liked: true,
                    owned: false,
                    playlist_index: None,
                });
            }
            match &app.library.playlists {
                Loadable::Loaded(playlists) => {
                    // Recently played first, the way Spotify orders its own
                    // sidebar; the rest keep the library's order.
                    let rank = |uri: &str| {
                        app.recent_contexts
                            .iter()
                            .position(|held| held == uri)
                            .unwrap_or(usize::MAX)
                    };
                    let mut ordered: Vec<_> = playlists.iter().enumerate().collect();
                    ordered.sort_by_key(|(index, playlist)| (rank(&playlist.uri), *index));
                    for (index, playlist) in ordered {
                        if !needle.is_empty() && !playlist.name.to_lowercase().contains(&needle) {
                            continue;
                        }
                        let owned = playlist.owned_by(&user_id);
                        entries.push(Entry {
                            image: pick_image(&playlist.images, 64).map(str::to_string),
                            name: playlist.name.clone(),
                            subtitle: playlist.owner_name().to_string(),
                            page: Page::Playlist(playlist.id.clone()),
                            uri: playlist.uri.clone(),
                            round: false,
                            liked: false,
                            owned,
                            playlist_index: Some(index),
                        });
                    }
                }
                Loadable::Loading | Loadable::NotLoaded => loading = true,
                Loadable::Failed(message) => error = Some(message.clone()),
            }
        }
        Filter::Albums => {
            for saved in &app.library.albums.items {
                let album = &saved.album;
                if !needle.is_empty()
                    && !album.name.to_lowercase().contains(&needle)
                    && !album
                        .artists
                        .iter()
                        .any(|a| a.name.to_lowercase().contains(&needle))
                {
                    continue;
                }
                entries.push(Entry {
                    image: pick_image(&album.images, 64).map(str::to_string),
                    name: album.name.clone(),
                    subtitle: crate::api::models::join_names(
                        album.artists.iter().map(|a| a.name.as_str()),
                    ),
                    page: Page::Album(album.id.clone()),
                    uri: album.uri.clone(),
                    round: false,
                    liked: false,
                    owned: false,
                    playlist_index: None,
                });
            }
            loading = app.library.albums.loading && app.library.albums.items.is_empty();
            error = app.library.albums.error.clone();
            if app.library.albums.can_load_more() {
                more_page = Some(Page::Albums);
            }
        }
        Filter::Artists => {
            for artist in &app.library.artists.items {
                if !needle.is_empty() && !artist.name.to_lowercase().contains(&needle) {
                    continue;
                }
                entries.push(Entry {
                    image: pick_image(&artist.images, 64).map(str::to_string),
                    name: artist.name.clone(),
                    subtitle: "Artist".into(),
                    page: Page::Artist(artist.id.clone()),
                    uri: artist.uri.clone(),
                    round: true,
                    liked: false,
                    owned: false,
                    playlist_index: None,
                });
            }
            loading = app.library.artists.loading && app.library.artists.items.is_empty();
            error = app.library.artists.error.clone();
            if app.library.artists.can_load_more() {
                more_page = Some(Page::Artists);
            }
        }
        Filter::Podcasts => {
            for saved in &app.library.shows.items {
                let show = &saved.show;
                if !needle.is_empty() && !show.name.to_lowercase().contains(&needle) {
                    continue;
                }
                entries.push(Entry {
                    image: pick_image(&show.images, 64).map(str::to_string),
                    name: show.name.clone(),
                    subtitle: show.publisher.clone(),
                    page: Page::Show(show.id.clone()),
                    uri: show.uri.clone(),
                    round: false,
                    liked: false,
                    owned: false,
                    playlist_index: None,
                });
            }
            loading = app.library.shows.loading && app.library.shows.items.is_empty();
            error = app.library.shows.error.clone();
            if app.library.shows.can_load_more() {
                more_page = Some(Page::Podcasts);
            }
        }
    }

    // Pinned entries sit on top, in the order they were pinned; Liked
    // Songs stays above them, and everyone else keeps their order. Once
    // the playlists shelf has an order of its own, that order wins there:
    // rows sit where they were dropped, and playlists the saved order has
    // not met yet, the newly created and followed, wait at the top.
    let pin_rank = |uri: &str| {
        app.settings
            .pinned_contexts
            .iter()
            .position(|held| held == uri)
            .unwrap_or(usize::MAX)
    };
    let custom_order = filter == Filter::Playlists && !app.settings.sidebar_order.is_empty();
    let saved_rank = |uri: &str| {
        app.settings
            .sidebar_order
            .iter()
            .position(|held| held == uri)
    };
    // Pins are pins, whatever orders the rest: Liked Songs, then the
    // pinned block, then everyone else by the listener's own order or,
    // failing one, by recency.
    entries.sort_by_key(|entry| {
        if entry.liked {
            (0, 0)
        } else {
            match pin_rank(&entry.uri) {
                usize::MAX if custom_order => match saved_rank(&entry.uri) {
                    Some(rank) => (3, rank),
                    None => (2, entry.playlist_index.unwrap_or(0)),
                },
                usize::MAX => (2, 0),
                rank => (1, rank),
            }
        }
    });
    // The zones a dragged row can land in: everything sits below Liked
    // Songs, and the pinned entries form one block right after it.
    let liked_rows = entries.iter().take_while(|entry| entry.liked).count();
    let pinned_rows = entries
        .iter()
        .filter(|entry| !entry.liked && pin_rank(&entry.uri) != usize::MAX)
        .count();
    let playing_context = app.playing_context_uri();
    let context_playing = app.believed_playing();
    let current_page = app.page().clone();
    let compact = app.settings.sidebar_compact;
    let row_height = if compact {
        COMPACT_ROW_HEIGHT
    } else {
        DEFAULT_ROW_HEIGHT
    };

    let list = ui.available_rect_before_wrap();
    let scroll = egui::ScrollArea::vertical()
        .id_salt("sidebar-list")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_max_width(ui.available_width() - super::SHEET_GUTTER);
            if loading {
                super::widgets::loading_row(ui, &palette);
            }
            if let Some(error) = &error {
                let retry = match filter {
                    Filter::Playlists => None,
                    Filter::Albums => Some(Page::Albums),
                    Filter::Artists => Some(Page::Artists),
                    Filter::Podcasts => Some(Page::Podcasts),
                };
                super::widgets::error_row(ui, app, error, retry);
            }
            if entries.is_empty() && !loading && error.is_none() {
                let words = if !needle.is_empty() {
                    "No matches."
                } else {
                    match filter {
                        Filter::Playlists => "Playlists you make or follow stand here.",
                        Filter::Albums => "Albums you save stand here.",
                        Filter::Artists => "Artists you follow stand here.",
                        Filter::Podcasts => "Podcasts you follow stand here.",
                    }
                };
                ui.add_space(12.0);
                // in line with the rows it stands in for.
                ui.horizontal_wrapped(|ui| {
                    ui.add_space(10.0);
                    theme::subtle(ui, &palette, words);
                });
            }
            // While something is in hand, find where it hangs up front:
            // neighbours shift before that row draws, so the spot cannot
            // be discovered row by row. The fixed row height makes it
            // arithmetic.
            let list_top = ui.cursor().top();
            let pointer = ui
                .ctx()
                .pointer_latest_pos()
                .filter(|pos| ui.clip_rect().contains(*pos));
            // A song in hand lands on a row, when that row can take one.
            let dragging_song = egui::DragAndDrop::has_payload_of_type::<DragTrack>(ui.ctx());
            let drop_target = dragging_song
                .then_some(pointer)
                .flatten()
                .map(|pos| ((pos.y - list_top) / row_height).floor())
                .filter(|row| *row >= 0.0 && *row < entries.len() as f32)
                .map(|row| row as usize)
                .filter(|row| entries[*row].liked || entries[*row].owned);
            // A sidebar row in hand lands between rows: the slot nearest
            // the pointer, never above Liked Songs.
            let reordering = egui::DragAndDrop::has_payload_of_type::<DragEntry>(ui.ctx());
            let reorder_slot = reordering.then_some(pointer).flatten().map(|pos| {
                (((pos.y - list_top) / row_height).round().max(0.0) as usize)
                    .clamp(liked_rows, entries.len())
            });
            super::widgets::virtual_rows(ui, entries.len(), row_height, |ui, index| {
                let entry = &entries[index];
                let droppable = entry.liked || entry.owned;
                let drop_hover = drop_target == Some(index);
                let active = entry.page == current_page;
                let playing = context_playing
                    && !entry.uri.is_empty()
                    && playing_context.as_deref() == Some(entry.uri.as_str());
                let pinned =
                    !entry.uri.is_empty() && app.settings.pinned_contexts.contains(&entry.uri);
                let (rect, response) = ui.allocate_exact_size(
                    vec2(ui.available_width(), row_height),
                    Sense::click_and_drag(),
                );
                // Past the drag threshold the row itself is in hand, to be
                // pinned into place; clicks and the context menu keep their
                // meaning. Liked Songs stays where it is.
                if !entry.liked
                    && !entry.uri.is_empty()
                    && response.drag_started_by(egui::PointerButton::Primary)
                {
                    egui::DragAndDrop::set_payload(
                        ui.ctx(),
                        DragEntry {
                            uri: entry.uri.clone(),
                            title: entry.name.clone(),
                            image: entry.image.clone(),
                        },
                    );
                }
                // Neighbours ease apart around the row that would take a
                // song, macOS style, and part at the slot a dragged row
                // would land in. Each row keeps one animated offset, which
                // also eases everything back after the drag ends.
                let shift = ui.ctx().animate_value_with_time(
                    ui.id().with(("drop-shift", index)),
                    if let Some(slot) = reorder_slot {
                        if index < slot { -4.0 } else { 4.0 }
                    } else {
                        match drop_target {
                            Some(target) if index < target => -4.0,
                            Some(target) if index > target => 4.0,
                            _ => 0.0,
                        }
                    },
                    0.12,
                );
                let rect = rect.translate(vec2(0.0, shift));
                if ui.is_rect_visible(rect) {
                    let corner = CornerRadius::same(theme::RADIUS + 2);
                    // Liked Songs is the one place with a print of its own,
                    // and wears it here too.
                    let house = palette;
                    let palette = if entry.liked {
                        house.toned(theme::SIGNATURE, theme::Depth::Raised)
                    } else {
                        house
                    };
                    if entry.liked {
                        let tile = rect.shrink2(vec2(0.0, 2.0));
                        ui.painter().rect_filled(tile, corner, palette.window);
                        theme::paint_print(
                            ui.painter(),
                            tile.shrink(1.0),
                            f32::from(theme::RADIUS + 1),
                            super::widgets::LIKED_SONGS,
                            palette.print_ink(),
                            6.0,
                            |x, _| x * 1.3 - 0.2,
                        );
                    }
                    let hover = ui.ctx().animate_bool_with_time(
                        response.id.with("hover"),
                        response.hovered(),
                        0.10,
                    );
                    if active && !entry.liked {
                        ui.painter()
                            .rect_filled(rect, corner, palette.surface_active);
                    } else if hover > 0.0 && !entry.liked {
                        ui.painter().rect_filled(
                            rect,
                            corner,
                            palette.surface_hover.gamma_multiply(hover),
                        );
                    }
                    if drop_hover {
                        ui.painter()
                            .rect_filled(rect, corner, palette.accent.gamma_multiply(0.18));
                        ui.painter().rect_stroke(
                            rect,
                            corner,
                            egui::Stroke::new(1.5, palette.accent),
                            egui::StrokeKind::Inside,
                        );
                    }
                    let name_color = if playing {
                        palette.accent
                    } else {
                        palette.text
                    };
                    if compact {
                        let text_left = rect.left() + 8.0;
                        let text_right = rect.right() - if playing || pinned { 28.0 } else { 8.0 };
                        let painter = ui.painter().with_clip_rect(
                            Rect::from_min_max(
                                pos2(text_left, rect.top()),
                                pos2(text_right, rect.bottom()),
                            )
                            .intersect(ui.clip_rect()),
                        );
                        crate::bidi::paint_line(
                            &painter,
                            text_left,
                            text_right,
                            rect.center().y,
                            &entry.name,
                            theme::semibold(14.5),
                            name_color,
                        );
                    } else {
                        let cover_rect = Rect::from_center_size(
                            pos2(rect.left() + 7.0 + COVER / 2.0, rect.center().y),
                            Vec2::splat(COVER),
                        );
                        let round = if entry.round { COVER / 2.0 } else { 11.0 };
                        if entry.liked {
                            theme::paint_icon(
                                ui,
                                Icon::HeartFilled,
                                cover_rect,
                                20.0,
                                palette.accent,
                            );
                        } else {
                            super::widgets::paint_cover(
                                ui,
                                &palette,
                                entry.image.as_deref(),
                                cover_rect,
                                round,
                                if entry.round { Icon::User } else { Icon::Music },
                            );
                        }
                        let text_left = cover_rect.right() + 12.0;
                        let text_right = rect.right() - if playing || pinned { 32.0 } else { 10.0 };
                        let painter = ui.painter().with_clip_rect(
                            Rect::from_min_max(
                                pos2(text_left, rect.top()),
                                pos2(text_right, rect.bottom()),
                            )
                            .intersect(ui.clip_rect()),
                        );
                        for (text, y, font, ink) in [
                            (&entry.name, -9.5, theme::semibold(14.5), name_color),
                            (
                                &entry.subtitle,
                                9.5,
                                theme::regular(13.0),
                                palette.secondary,
                            ),
                        ] {
                            let y = rect.center().y + y;
                            crate::bidi::paint_line(
                                &painter, text_left, text_right, y, text, font, ink,
                            );
                        }
                        // Hovering the art offers to play right from here.
                        let can_play = !entry.uri.is_empty() || entry.liked;
                        let play_response = can_play.then(|| {
                            ui.interact(
                                cover_rect,
                                ui.id().with(("sidebar-play", index)),
                                Sense::click(),
                            )
                        });
                        let play_hover = play_response.as_ref().is_some_and(|play| play.hovered());
                        if play_hover || (response.hovered() && can_play) {
                            ui.painter().rect_filled(
                                cover_rect,
                                CornerRadius::same(round as u8),
                                egui::Color32::from_black_alpha(120),
                            );
                            Icon::PlayFilled
                                .image(
                                    egui::Color32::WHITE.gamma_multiply(if play_hover {
                                        1.0
                                    } else {
                                        0.85
                                    }),
                                    18.0,
                                )
                                .paint_at(
                                    ui,
                                    Rect::from_center_size(
                                        cover_rect.center()
                                            + theme::play_glyph_offset(Icon::PlayFilled, 18.0),
                                        Vec2::splat(18.0),
                                    ),
                                );
                            if let Some(play) = &play_response {
                                play.clone().on_hover_cursor(egui::CursorIcon::PointingHand);
                            }
                        }
                        if play_response.is_some_and(|play| play.clicked()) {
                            let uri = if entry.liked {
                                app.user
                                    .as_ref()
                                    .map(|user| format!("spotify:user:{}:collection", user.id))
                            } else {
                                Some(entry.uri.clone())
                            };
                            if let Some(uri) = uri {
                                app.actions.push(Action::PlayContext {
                                    uri,
                                    offset_uri: None,
                                    offset_index: None,
                                });
                            }
                        }
                    }
                    if playing {
                        super::widgets::paint_equalizer(
                            ui,
                            pos2(rect.right() - 16.0, rect.center().y),
                            palette.accent,
                            true,
                        );
                    } else if pinned {
                        let icon_rect = Rect::from_center_size(
                            pos2(rect.right() - 16.0, rect.center().y),
                            Vec2::splat(13.0),
                        );
                        Icon::Pin
                            .image(palette.secondary, 13.0)
                            .paint_at(ui, icon_rect);
                    }
                    // Rows that cannot take the song step back a little.
                    if dragging_song && !droppable {
                        ui.painter()
                            .rect_filled(rect, corner, palette.window.gamma_multiply(0.45));
                    }
                }
                if dragging_song
                    && droppable
                    && let Some(track) = response.dnd_release_payload::<DragTrack>()
                {
                    if entry.liked {
                        // Dropping on Liked Songs saves; a song already
                        // saved is left alone.
                        if app.is_saved(&track.uri) != Some(true) {
                            app.actions.push(Action::ToggleSaved(track.uri.clone()));
                        }
                    } else if let Page::Playlist(id) = &entry.page {
                        app.actions.push(Action::AddToPlaylist {
                            playlist_id: id.clone(),
                            playlist_name: entry.name.clone(),
                            uris: vec![track.uri.clone()],
                        });
                    }
                }
                if response.clicked() {
                    app.actions.push(Action::Open(entry.page.clone()));
                }
                if !entry.uri.is_empty() {
                    let owned_playlist = entry
                        .owned
                        .then_some(entry.playlist_index)
                        .flatten()
                        .and_then(|index| {
                            app.library
                                .playlists
                                .get()
                                .and_then(|list| list.get(index))
                                .cloned()
                        });
                    egui::Popup::context_menu(&response)
                        .frame(super::widgets::menu_frame(&palette))
                        .show(|ui| {
                            super::widgets::context_menu_items(
                                ui,
                                app,
                                &entry.uri,
                                &entry.name,
                                owned_playlist.as_ref(),
                            );
                            let pinned = app.settings.pinned_contexts.contains(&entry.uri);
                            if super::widgets::menu_item(
                                ui,
                                &palette,
                                Some(if pinned { Icon::PinOff } else { Icon::Pin }),
                                if pinned { "Unpin" } else { "Pin to top" },
                            ) {
                                if pinned {
                                    app.settings
                                        .pinned_contexts
                                        .retain(|held| held != &entry.uri);
                                } else {
                                    app.settings.pinned_contexts.push(entry.uri.clone());
                                    app.settings.sidebar_order.retain(|held| held != &entry.uri);
                                }
                                app.mark_settings_dirty();
                            }
                            if custom_order
                                && super::widgets::menu_item(
                                    ui,
                                    &palette,
                                    Some(Icon::Clock),
                                    "Sort by recently played",
                                )
                            {
                                // Dragging a row brings the listener's own
                                // order back, so this asks no confirmation.
                                app.settings.sidebar_order.clear();
                                app.mark_settings_dirty();
                            }
                        });
                } else if entry.liked {
                    egui::Popup::context_menu(&response)
                        .frame(super::widgets::menu_frame(&palette))
                        .show(|ui| {
                            if let Some(user) = &app.user {
                                let uri = format!("spotify:user:{}:collection", user.id);
                                let name = super::widgets::LIKED_SONGS;
                                super::widgets::context_menu_items(ui, app, &uri, name, None);
                            }
                        });
                }
                response.on_hover_cursor(egui::CursorIcon::PointingHand);
            });
            if let Some(slot) = reorder_slot {
                // A line in the gap the rows opened, so the eye lands
                // where the row will.
                let y = list_top + slot as f32 * row_height;
                ui.painter().hline(
                    ui.max_rect().x_range().shrink(6.0),
                    y,
                    egui::Stroke::new(2.0, palette.accent),
                );
                if ui.input(|input| input.pointer.any_released())
                    && let Some(drag) = egui::DragAndDrop::take_payload::<DragEntry>(ui.ctx())
                {
                    if filter == Filter::Playlists {
                        drop_playlist_row(app, &entries, liked_rows, pinned_rows, slot, &drag.uri);
                    } else {
                        drop_row(app, &entries, liked_rows, pinned_rows, slot, &drag.uri);
                    }
                }
            }
            if let Some(page) = more_page {
                super::widgets::load_more_when_near_end(ui, app, page, true);
            }
            ui.add_space(20.0);
        });
    super::sheet_melt(ui, list, ground, scroll.state.offset.y, 32.0);
}

/// A dropped playlist row lands in one of two worlds. Inside the pinned
/// block it pins, or reorders the pins, exactly where it fell. Below the
/// block it orders the rest: the first such drop snapshots the order on
/// screen so nothing jumps, and rows then sit where they are put. A
/// pinned row dropped below the block is unpinned.
fn drop_playlist_row(
    app: &mut App,
    entries: &[Entry],
    liked_rows: usize,
    pinned_rows: usize,
    slot: usize,
    uri: &str,
) {
    let section_end = liked_rows + pinned_rows;
    let was_pinned = app.settings.pinned_contexts.iter().any(|held| held == uri);
    if pinned_rows > 0 && slot < section_end {
        // Into the pinned block: the pinned entry the drop lands in front
        // of anchors the new pin position.
        let anchor = entries[liked_rows..section_end]
            .iter()
            .skip(slot.saturating_sub(liked_rows))
            .map(|entry| entry.uri.as_str())
            .find(|held| *held != uri)
            .map(str::to_string);
        let mut pinned = app.settings.pinned_contexts.clone();
        pinned.retain(|held| held != uri);
        let at = anchor
            .and_then(|anchor| pinned.iter().position(|held| *held == anchor))
            .unwrap_or(pinned.len());
        pinned.insert(at, uri.to_string());
        if pinned != app.settings.pinned_contexts {
            app.settings.pinned_contexts = pinned;
            app.settings.sidebar_order.retain(|held| held != uri);
            app.mark_settings_dirty();
        }
        return;
    }
    // Below the block: the rest of the shelf takes the listener's own
    // order, and a pinned row dropped here stops being pinned.
    if was_pinned {
        app.settings.pinned_contexts.retain(|held| held != uri);
        app.mark_settings_dirty();
        if app.settings.sidebar_order.is_empty() {
            // The automatic order stays automatic: the row returns to
            // living by recency.
            return;
        }
    }
    let mut order = full_playlist_order(app);
    let anchor = entries
        .iter()
        .skip(slot)
        .filter(|entry| !entry.liked)
        .map(|entry| entry.uri.as_str())
        .find(|held| *held != uri)
        .map(str::to_string);
    order.retain(|held| held != uri);
    let at = anchor
        .and_then(|anchor| order.iter().position(|held| *held == anchor))
        .unwrap_or(order.len());
    order.insert(at, uri.to_string());
    if order != app.settings.sidebar_order {
        app.settings.sidebar_order = order;
        app.mark_settings_dirty();
    }
}

/// Every loaded playlist in the order the shelf presents them when no
/// filter narrows the view: the saved order once one exists, with the
/// playlists it has not met yet first, otherwise the pinned block and
/// then recency. The saved order is rewritten from this, so it covers
/// the whole library rather than the rows that happened to be visible.
fn full_playlist_order(app: &App) -> Vec<String> {
    let Some(playlists) = app.library.playlists.get() else {
        return Vec::new();
    };
    let mut ordered: Vec<_> = playlists.iter().enumerate().collect();
    if app.settings.sidebar_order.is_empty() {
        let recent = |uri: &str| {
            app.recent_contexts
                .iter()
                .position(|held| held == uri)
                .unwrap_or(usize::MAX)
        };
        let pinned = |uri: &str| {
            app.settings
                .pinned_contexts
                .iter()
                .position(|held| held == uri)
        };
        ordered.sort_by_key(|(index, playlist)| match pinned(&playlist.uri) {
            Some(rank) => (0, rank, 0),
            None => (1, recent(&playlist.uri), *index),
        });
    } else {
        let saved = |uri: &str| {
            app.settings
                .sidebar_order
                .iter()
                .position(|held| held == uri)
        };
        ordered.sort_by_key(|(index, playlist)| match saved(&playlist.uri) {
            Some(rank) => (1, rank, 0),
            None => (0, *index, 0),
        });
    }
    ordered
        .into_iter()
        .map(|(_, playlist)| playlist.uri.clone())
        // Pins live in their own list; the saved order holds the rest.
        .filter(|uri| !app.settings.pinned_contexts.contains(uri))
        .collect()
}

/// A dropped album, artist, or podcast row lands in the pinned block:
/// within the block the drop position is its new pin order, and below the
/// block the row goes back to living by recency, so it simply stops being
/// pinned. Liked Songs is not part of the pinned list and never moves.
fn drop_row(
    app: &mut App,
    entries: &[Entry],
    liked_rows: usize,
    pinned_rows: usize,
    slot: usize,
    uri: &str,
) {
    let mut pinned = app.settings.pinned_contexts.clone();
    let section_end = liked_rows + pinned_rows;
    if slot <= section_end {
        // The pinned entry the drop lands in front of anchors the new
        // position, so entries pinned from another shelf keep theirs.
        let anchor = entries[liked_rows..section_end]
            .iter()
            .skip(slot - liked_rows)
            .map(|entry| entry.uri.as_str())
            .find(|held| *held != uri)
            .map(str::to_string);
        pinned.retain(|held| held != uri);
        let at = anchor
            .and_then(|anchor| pinned.iter().position(|held| *held == anchor))
            .unwrap_or(pinned.len());
        pinned.insert(at, uri.to_string());
    } else {
        pinned.retain(|held| held != uri);
    }
    if pinned != app.settings.pinned_contexts {
        app.settings.pinned_contexts = pinned;
        app.mark_settings_dirty();
    }
}
