//! home: what you were just playing, the places you go back to, your
//! month in songs, and somewhere new.

use egui::{CornerRadius, Rect, Sense, Vec2, pos2, vec2};

use crate::api::models::{PlayableItem, Playlist, pick_image};
use crate::app::App;
use crate::model::{Action, DISCOVER_TERMS, Loadable, Page, RowContext};
use crate::theme::{self, Icon};

use super::widgets::{self, TrackRow};

const TILE_HEIGHT: f32 = 76.0;
const CHART_ROW: f32 = 64.0;
const CHART_ROWS: usize = 4;

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    recently_played(app, ui);
    // as many places as fill whole rows of tiles.
    let columns = shortcut_columns(ui.available_width());
    let links = quick_access(app, if columns == 3 { 6 } else { 4 });
    ui.add_space(34.0);
    shortcuts(app, ui, &links);
    ui.add_space(34.0);
    top_songs(app, ui);
    made_for_you(app, ui);
    top_artists(app, ui);
    recommendations(app, ui);
}

struct Shortcut {
    image: Option<String>,
    name: String,
    subtitle: String,
    page: Page,
    uri: Option<String>,
}

fn quick_access(app: &App, count: usize) -> Vec<Shortcut> {
    let mut list: Vec<Shortcut> = vec![Shortcut {
        image: None,
        name: "Liked Songs".to_string(),
        subtitle: match app.library.liked.total {
            Some(total) => format!("{total} songs"),
            None => "Your collection".to_string(),
        },
        page: Page::LikedSongs,
        uri: app
            .user
            .as_ref()
            .map(|user| format!("spotify:user:{}:collection", user.id)),
    }];
    let artist = app
        .home
        .top_artists
        .get()
        .and_then(|artists| artists.first());
    let playing = app.now_playing().and_then(|now| now.album_id);
    let album = app.home.recently_played.get().and_then(|history| {
        history
            .iter()
            .filter_map(|entry| entry.track.album.as_ref())
            .find(|album| {
                !album.id.is_empty() && !album.uri.is_empty() && Some(&album.id) != playing.as_ref()
            })
    });
    // reserve the last two places for other ways into the library.
    let slots = count - 1 - usize::from(artist.is_some()) - usize::from(album.is_some());
    if let Some(playlists) = app.library.playlists.get() {
        // only a few links are visible. avoid sorting the library every frame.
        let recent = app
            .recent_contexts
            .iter()
            .filter_map(|uri| playlists.iter().find(|p| p.uri == *uri));
        let others = playlists
            .iter()
            .filter(|p| !app.recent_contexts.contains(&p.uri));
        for playlist in recent.chain(others).take(slots) {
            list.push(Shortcut {
                image: pick_image(&playlist.images, 300).map(str::to_string),
                name: playlist.name.clone(),
                subtitle: playlist.owner_name().to_string(),
                page: Page::Playlist(playlist.id.clone()),
                uri: Some(playlist.uri.clone()),
            });
        }
    }
    if let Some(artist) = artist {
        list.push(Shortcut {
            image: pick_image(&artist.images, 300).map(str::to_string),
            name: artist.name.clone(),
            subtitle: "Top artist".into(),
            page: Page::Artist(artist.id.clone()),
            uri: Some(artist.uri.clone()),
        });
    }
    if let Some(album) = album {
        list.push(Shortcut {
            image: pick_image(&album.images, 300).map(str::to_string),
            name: album.name.clone(),
            subtitle: album.kind_label().into(),
            page: Page::Album(album.id.clone()),
            uri: Some(album.uri.clone()),
        });
    }
    list
}

fn shortcut_columns(width: f32) -> usize {
    ((width + widgets::CARD_GAP) / 290.0)
        .floor()
        .clamp(1.0, 3.0) as usize
}

/// Places to go back to: small sleeves on their side, the artwork melting
/// into the name set on its colour.
fn shortcuts(app: &mut App, ui: &mut egui::Ui, list: &[Shortcut]) {
    let palette = app.palette;
    widgets::section_header(ui, &palette, "Jump back in", None);
    let width = ui.available_width();
    let gap = 12.0;
    let columns = shortcut_columns(width);
    let tile_width = (width - gap * (columns - 1) as f32) / columns as f32;
    let rows = list.len().div_ceil(columns);
    let (grid, _) = ui.allocate_exact_size(
        vec2(width, rows as f32 * (TILE_HEIGHT + gap) - gap),
        Sense::hover(),
    );
    for (index, shortcut) in list.iter().enumerate() {
        let (row, column) = (index / columns, index % columns);
        let step = vec2(tile_width + gap, TILE_HEIGHT + gap);
        let tile = Rect::from_min_size(
            grid.min + vec2(column as f32, row as f32) * step,
            vec2(tile_width, TILE_HEIGHT),
        );
        if ui.is_rect_visible(tile) {
            shortcut_tile(app, ui, index, tile, shortcut);
        }
    }
}

fn shortcut_tile(app: &mut App, ui: &mut egui::Ui, index: usize, tile: Rect, shortcut: &Shortcut) {
    let response = ui
        .interact(tile, ui.id().with(("shortcut", index)), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let hue = widgets::hue_of(app, shortcut.image.as_deref(), &shortcut.name);
    let hue = theme::ease_color(ui.ctx(), response.id.with("hue"), hue);
    let palette = app.palette.toned(hue, theme::Depth::Raised);
    let hovered = ui.rect_contains_pointer(tile) || response.has_focus();
    let lift = ui
        .ctx()
        .animate_bool_with_time(response.id.with("lift"), hovered, 0.2);
    let face = if response.is_pointer_button_down_on() {
        tile.shrink(1.5)
    } else {
        tile
    };
    let corner = CornerRadius::same(theme::RADIUS_PANE);
    ui.painter().rect_filled(face, corner, palette.window);
    let art = Rect::from_min_size(face.min, vec2(TILE_HEIGHT * 1.15, face.height()));
    let left = CornerRadius {
        ne: 0,
        se: 0,
        ..corner
    };
    let zoom = 1.0 + 0.06 * lift;
    let image = shortcut.image.as_deref();
    let text_left = if widgets::paint_art(ui, image, art, left, zoom) {
        let mut edge = art;
        edge.min.x += art.width() * 0.4;
        edge.max.x += 0.5;
        widgets::paint_melt(ui.painter(), edge, palette.window, widgets::Melt::Right);
        art.right() + 6.0
    } else {
        theme::paint_print(
            ui.painter(),
            face.shrink(1.0),
            f32::from(theme::RADIUS_PANE - 1),
            &shortcut.name,
            palette.print_ink(),
            7.0,
            |x, _| 0.15 + x * 1.1,
        );
        face.left() + 22.0
    };
    let text_right = face.right() - 20.0 - lift * (widgets::PLAY_PILL.x - 4.0);
    let painter = ui.painter().with_clip_rect(face.intersect(ui.clip_rect()));
    for (text, y, font, ink) in [
        (&shortcut.name, -10.0, theme::semibold(16.5), palette.text),
        (
            &shortcut.subtitle,
            12.0,
            theme::regular(13.5),
            palette.secondary,
        ),
    ] {
        let y = face.center().y + y;
        crate::bidi::paint_line(&painter, text_left, text_right, y, text, font, ink);
    }
    if response.has_focus() {
        widgets::focus_ring(ui, face, corner, &palette);
    }
    let mut played = false;
    if lift > 0.0
        && let Some(uri) = &shortcut.uri
    {
        let size = vec2(56.0, 38.0);
        let at = pos2(
            face.right() - 16.0 - size.x / 2.0 + 6.0 * (1.0 - lift),
            face.center().y,
        );
        let id = response.id.with("play");
        let pill = Rect::from_center_size(at, size);
        let mut over = ui.new_child(egui::UiBuilder::new().max_rect(pill));
        over.set_opacity(lift);
        let icon = Icon::PlayFilled;
        played = theme::play_pill(&mut over, &palette, pill, id, icon, "Play").clicked();
        if played {
            app.actions.push(Action::PlayContext {
                uri: uri.clone(),
                offset_uri: None,
                offset_index: None,
            });
        }
    }
    if let Some(uri) = &shortcut.uri {
        widgets::context_menu(app, &response, uri, &shortcut.name);
    }
    if response.clicked() && !played {
        app.actions.push(Action::Open(shortcut.page.clone()));
    }
}

/// The month's chart: large numerals, two columns where there is room.
fn top_songs(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let Some(tracks) = app
        .home
        .top_tracks
        .get()
        .filter(|tracks| !tracks.is_empty())
        .cloned()
    else {
        return;
    };
    if widgets::section_header(ui, &palette, "Top songs", Some("See all")) {
        app.actions.push(Action::Open(Page::TopSongs));
    }
    let playing = app.now_playing();
    let width = ui.available_width();
    let columns = if width >= 700.0 { 2 } else { 1 };
    let shown = tracks.len().min(CHART_ROWS * columns);
    let rows = shown.div_ceil(columns);
    let gap = 28.0;
    let cell = vec2(
        (width - gap * (columns - 1) as f32) / columns as f32,
        CHART_ROW,
    );
    let (chart, _) = ui.allocate_exact_size(vec2(width, CHART_ROW * rows as f32), Sense::hover());
    for (index, track) in tracks.iter().take(shown).enumerate() {
        let (column, row) = (index / rows, index % rows);
        let row = Rect::from_min_size(
            chart.min + vec2(column as f32 * (cell.x + gap), row as f32 * CHART_ROW),
            cell,
        );
        if !ui.is_rect_visible(row) {
            continue;
        }
        let response = ui
            .interact(row, ui.id().with(("top-song", index)), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let over = response.hovered() || response.has_focus();
        let lit = ui
            .ctx()
            .animate_bool_with_time(response.id.with("lit"), over, 0.12);
        let current = playing.as_ref().is_some_and(|now| now.uri == track.uri);
        let ink = if current {
            palette.accent
        } else {
            palette.text
        };
        ui.painter()
            .rect_filled(row, theme::RADIUS, palette.surface.gamma_multiply(lit));
        let cy = row.center().y;
        let mark = pos2(row.left() + 24.0, cy);
        if over {
            let at = Rect::from_center_size(mark, Vec2::splat(20.0));
            theme::paint_icon(ui, Icon::PlayFilled, at, 18.0, ink);
        } else if current {
            let live = playing.as_ref().is_some_and(|now| now.playing);
            widgets::paint_equalizer(ui, mark, ink, live);
        } else {
            ui.painter().text(
                mark,
                egui::Align2::CENTER_CENTER,
                index + 1,
                theme::semibold(22.0),
                palette.accent,
            );
        }
        let cover = Rect::from_center_size(pos2(row.left() + 74.0, cy), Vec2::splat(48.0));
        widgets::paint_cover(ui, &palette, track.image(64), cover, 12.0, Icon::Music);
        let (left, right) = (cover.right() + 14.0, row.right() - 60.0);
        let painter = ui.painter().with_clip_rect(row.intersect(ui.clip_rect()));
        for (text, y, font, ink) in [
            (&track.name, -10.0, theme::semibold(15.0), ink),
            (
                &track.artist_names(),
                10.0,
                theme::regular(13.5),
                palette.secondary,
            ),
        ] {
            crate::bidi::paint_line(&painter, left, right, cy + y, text, font, ink);
        }
        ui.painter().text(
            pos2(row.right() - 12.0, cy),
            egui::Align2::RIGHT_CENTER,
            crate::util::format_duration_ms(track.duration_ms),
            theme::regular(13.5),
            palette.secondary,
        );
        widgets::song_menu(app, &response, track);
        if response.clicked() {
            app.actions.push(Action::PlayUris {
                uris: tracks.iter().map(|t| t.uri.clone()).collect(),
                index: index as u32,
            });
        }
    }
}

fn made_for_you(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let mut playlists: Vec<Playlist> = Vec::new();
    let mut loading = false;
    let mut failed = false;
    for term in DISCOVER_TERMS {
        match app.home.discover.get(*term) {
            Some(Loadable::Loaded(list)) => {
                for playlist in list {
                    let duplicate = playlists.iter().any(|existing| {
                        existing.id == playlist.id
                            || existing.name.eq_ignore_ascii_case(&playlist.name)
                    });
                    if !duplicate {
                        playlists.push(playlist.clone());
                    }
                }
            }
            Some(Loadable::Loading) => loading = true,
            Some(Loadable::Failed(_)) => failed = true,
            _ => {}
        }
    }
    if playlists.is_empty() && !loading && !failed {
        return;
    }
    widgets::shelf(ui, &palette, "made-for-you", "Made for you", |ui| {
        if playlists.is_empty() && loading {
            widgets::loading_row(ui, &palette);
        } else if playlists.is_empty() && failed {
            widgets::error_row(ui, app, "Couldn't load this shelf", Some(Page::Home));
        }
        for playlist in &playlists {
            let subtitle = playlist
                .description
                .as_deref()
                .map(crate::util::strip_html)
                .filter(|d| !d.is_empty())
                .unwrap_or_else(|| format!("By {}", playlist.owner_name()));
            let card = widgets::card(
                ui,
                app,
                pick_image(&playlist.images, 300),
                &playlist.name,
                &subtitle,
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
    });
}

fn recently_played(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let history = match app.home.recently_played.clone() {
        Loadable::Loaded(history) => history,
        Loadable::Loading | Loadable::NotLoaded => {
            widgets::shelf(ui, &palette, "recent", "Recently played", |ui| {
                widgets::loading_row(ui, &palette)
            });
            return;
        }
        Loadable::Failed(message) => {
            widgets::shelf(ui, &palette, "recent", "Recently played", |ui| {
                widgets::error_row(ui, app, &message, Some(Page::Home));
            });
            return;
        }
    };
    let mut seen = std::collections::HashSet::new();
    let tracks: Vec<_> = history
        .into_iter()
        .filter(|entry| {
            entry
                .track
                .id
                .as_ref()
                .is_some_and(|id| seen.insert(id.clone()))
        })
        .take(16)
        .collect();
    if tracks.is_empty() {
        theme::page_title(ui, &palette, crate::util::greeting());
        return;
    }
    widgets::shelf(ui, &palette, "recent", "Recently played", |ui| {
        // the last thing you played takes two places and its full title.
        let size = widgets::card_size(ui.max_rect().width().min(ui.clip_rect().width()));
        for (index, entry) in tracks.iter().enumerate() {
            let track = &entry.track;
            let (image, artists) = (track.image(300), track.artist_names());
            let card = if index == 0 {
                let size = vec2(size.x * 2.0 + widgets::CARD_GAP, size.y);
                widgets::feature(
                    ui,
                    app,
                    track.image(640),
                    &track.name,
                    &artists,
                    &track.uri,
                    size,
                )
            } else {
                widgets::card(
                    ui,
                    app,
                    image,
                    &track.name,
                    &artists,
                    false,
                    Some(&track.uri),
                )
            }
            .song_menu(app, track);
            if card.play {
                app.actions.push(Action::PlayUris {
                    uris: vec![track.uri.clone()],
                    index: 0,
                });
            }
            if card.clicked
                && let Some(album) = &track.album
                && !album.id.is_empty()
            {
                app.actions
                    .push(Action::Open(Page::Album(album.id.clone())));
            }
        }
    });
}

fn top_artists(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let artists = match app.home.top_artists.clone() {
        Loadable::Loaded(artists) => artists,
        Loadable::Loading | Loadable::NotLoaded => {
            widgets::shelf(ui, &palette, "top-artists", "Your top artists", |ui| {
                widgets::loading_row(ui, &palette)
            });
            return;
        }
        Loadable::Failed(message) => {
            widgets::shelf(ui, &palette, "top-artists", "Your top artists", |ui| {
                widgets::error_row(ui, app, &message, Some(Page::Home));
            });
            return;
        }
    };
    if artists.is_empty() {
        return;
    }
    widgets::shelf(ui, &palette, "top-artists", "Your top artists", |ui| {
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
}

fn track_list(
    app: &mut App,
    ui: &mut egui::Ui,
    title: &str,
    tracks: Loadable<Vec<crate::api::models::Track>>,
    limit: usize,
    title_page: Option<Page>,
    more_label: Option<&str>,
) {
    let palette = app.palette;
    let tracks = match tracks {
        Loadable::Loaded(tracks) => tracks,
        Loadable::Loading | Loadable::NotLoaded => {
            ui.add_space(34.0);
            widgets::section_header(ui, &palette, title, None);
            widgets::loading_row(ui, &palette);
            ui.add_space(12.0);
            return;
        }
        Loadable::Failed(message) => {
            ui.add_space(34.0);
            widgets::section_header(ui, &palette, title, None);
            widgets::error_row(ui, app, &message, Some(title_page.unwrap_or(Page::Home)));
            ui.add_space(12.0);
            return;
        }
    };
    if tracks.is_empty() {
        return;
    }
    ui.add_space(34.0);
    if widgets::section_header(ui, &palette, title, title_page.as_ref().map(|_| "See all"))
        && let Some(page) = title_page
    {
        app.actions.push(Action::Open(page));
    }
    let uris: Vec<String> = tracks.iter().map(|track| track.uri.clone()).collect();
    let context = RowContext::Uris(uris);
    let items: Vec<PlayableItem> = tracks.into_iter().map(PlayableItem::Track).collect();
    for (index, item) in items.iter().take(limit).enumerate() {
        widgets::track_row(
            ui,
            app,
            TrackRow {
                index,
                number: None,
                item,
                context: &context,
                show_cover: !app.settings.tracklist_compact,
                show_album: true,
                added_at: None,
                added_by: None,
                show_added_by: false,
                compact: false,
                thin: app.settings.tracklist_compact,
                shift: 0.0,
            },
        );
    }
    if let Some(label) = more_label
        && items.len() > limit
        && theme::link(ui, label, theme::semibold(14.0), palette.secondary).clicked()
    {
        app.actions.push(Action::Open(Page::TopSongs));
    }
    ui.add_space(16.0);
}

fn recommendations(app: &mut App, ui: &mut egui::Ui) {
    let tracks = app.home.recommendations.clone();
    track_list(app, ui, "Recommended for you", tracks, 20, None, None);
}
