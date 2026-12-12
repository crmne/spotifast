//! The Home page: the date and a greeting, a spotlight on the record you
//! are on (or were last on), shortcuts into your library, a chart of your
//! top songs, and the shelves below.

use egui::{CornerRadius, Rect, Sense, Stroke, UiBuilder, Vec2, pos2, vec2};

use crate::api::models::{PlayableItem, Playlist, pick_image};
use crate::app::App;
use crate::model::{Action, DISCOVER_TERMS, Loadable, Page, RowContext};
use crate::theme::{self, Icon, Palette};

use super::widgets::{self, ON_ART, ON_ART_QUIET, TrackRow};

const SPOTLIGHT_RADIUS: u8 = 28;
const SHORTCUT_HEIGHT: f32 = 64.0;
const SHORTCUT_RADIUS: u8 = 16;
const SONG_TILE: f32 = 64.0;

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    ui.add_space(4.0);
    let date = jiff::Zoned::now().strftime("%A, %B %-d").to_string();
    theme::text(ui, date, theme::semibold(13.0), palette.dim);
    theme::title(ui, crate::util::greeting(), 38.0, palette.text);
    ui.add_space(20.0);

    spotlight(app, ui);
    shortcuts(app, ui);
    recently_played(app, ui);
    top_songs(app, ui);
    made_for_you(app, ui);
    top_artists(app, ui);
    recommendations(app, ui);
}

/// What the spotlight shows: the playing record, or the last one played.
struct Spotlight {
    eyebrow: &'static str,
    live: bool,
    title: String,
    subtitle: String,
    art: Option<String>,
    album: Option<String>,
    play_icon: Icon,
    play_label: &'static str,
    play: Action,
}

fn spotlight_of(app: &App) -> Option<Spotlight> {
    if let Some(now) = app.now_playing() {
        return Some(Spotlight {
            eyebrow: if now.playing { "Now playing" } else { "Paused" },
            live: now.playing,
            title: now.title,
            subtitle: now.subtitle,
            art: now.art_url.or(now.art_small),
            album: now.album_id,
            play_icon: if now.playing {
                Icon::PauseFilled
            } else {
                Icon::PlayFilled
            },
            play_label: if now.playing { "Pause" } else { "Resume" },
            play: Action::TogglePlay,
        });
    }
    let Loadable::Loaded(history) = &app.home.recently_played else {
        return None;
    };
    let track = &history.first()?.track;
    Some(Spotlight {
        eyebrow: "Jump back in",
        live: false,
        title: track.name.clone(),
        subtitle: track.artist_names(),
        art: track.image(640).map(str::to_string),
        album: track
            .album
            .as_ref()
            .map(|album| album.id.clone())
            .filter(|id| !id.is_empty()),
        play_icon: Icon::PlayFilled,
        play_label: "Play",
        play: Action::PlayUris {
            uris: vec![track.uri.clone()],
            index: 0,
        },
    })
}

/// A wide card on a blur of its own cover: the cover large, the title
/// larger, and one primary action. The type on it is white in either
/// theme, since the artwork under it is veiled dark.
fn spotlight(app: &mut App, ui: &mut egui::Ui) {
    let Some(spot) = spotlight_of(app) else {
        return;
    };
    let palette = app.palette;
    let width = ui.available_width();
    let wide = width >= 720.0;
    let height = if wide { 300.0 } else { 232.0 };
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    ui.add_space(14.0);
    if !ui.is_rect_visible(rect) {
        return;
    }
    widgets::art_panel(ui, rect, spot.art.as_deref(), SPOTLIGHT_RADIUS);

    let inset = if wide { 28.0 } else { 20.0 };
    let side = (height - 2.0 * inset).min(width * 0.38);
    let cover = Rect::from_min_size(
        pos2(rect.left() + inset, rect.center().y - side / 2.0),
        Vec2::splat(side),
    );
    // concentric: the cover's radius is the card's less its inset.
    let cover_radius = (f32::from(SPOTLIGHT_RADIUS) - inset * 0.5).max(10.0);
    widgets::paint_shadow(ui, &palette, cover, cover_radius);
    widgets::paint_cover(
        ui,
        &palette,
        spot.art.as_deref(),
        cover,
        cover_radius,
        Icon::Music,
    );
    let cover_response = ui
        .interact(cover, ui.id().with("spotlight-cover"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if cover_response.clicked()
        && let Some(id) = &spot.album
    {
        app.actions.push(Action::Open(Page::Album(id.clone())));
    }

    let left = cover.right() + if wide { 32.0 } else { 20.0 };
    let right = rect.right() - inset;
    if right - left < 120.0 {
        return;
    }
    let column = Rect::from_min_max(pos2(left, rect.top()), pos2(right, rect.bottom()));
    let painter = ui.painter().with_clip_rect(column);
    let eyebrow_y = cover.top() + 14.0;
    let mut eyebrow_x = left;
    if spot.live {
        widgets::paint_equalizer(ui, pos2(left + 6.0, eyebrow_y), ON_ART, true);
        eyebrow_x += 22.0;
    }
    painter.text(
        pos2(eyebrow_x, eyebrow_y),
        egui::Align2::LEFT_CENTER,
        spot.eyebrow,
        theme::semibold(13.0),
        ON_ART_QUIET,
    );
    let title = theme::title_galley(
        &painter,
        &spot.title,
        if wide { 36.0 } else { 26.0 },
        ON_ART,
        right - left,
        2,
    );
    let title_top = eyebrow_y + 18.0;
    let title_height = title.size().y;
    painter.galley(pos2(title_x(&title, left, right), title_top), title, ON_ART);
    crate::bidi::paint_line(
        &painter,
        left,
        right,
        title_top + title_height + 16.0,
        &spot.subtitle,
        theme::medium(if wide { 16.0 } else { 14.0 }),
        ON_ART_QUIET,
    );

    // the buttons sit on artwork, so they wear the dark theme's inks.
    let on_art = Palette::dark();
    let buttons = Rect::from_min_max(
        pos2(left, cover.bottom() - 44.0),
        pos2(right, cover.bottom()),
    );
    let mut row = ui.new_child(
        UiBuilder::new()
            .id_salt("spotlight-actions")
            .max_rect(buttons)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    row.spacing_mut().item_spacing.x = 10.0;
    if theme::icon_pill(
        &mut row,
        &on_art,
        spot.play_icon,
        spot.play_label,
        true,
        false,
    )
    .clicked()
    {
        app.actions.push(spot.play);
    }
    if let Some(id) = &spot.album
        && row.available_width() > 150.0
        && theme::icon_pill(&mut row, &on_art, Icon::Disc, "Go to album", false, false).clicked()
    {
        app.actions.push(Action::Open(Page::Album(id.clone())));
    }
}

/// Where a title starts: at the left, or hung from the right when its
/// script reads that way.
fn title_x(galley: &egui::Galley, left: f32, right: f32) -> f32 {
    match galley.job.halign {
        egui::Align::RIGHT => right,
        egui::Align::Center => (left + right) / 2.0,
        _ => left,
    }
}

struct Shortcut {
    image: Option<String>,
    name: String,
    subtitle: String,
    page: Page,
    uri: Option<String>,
    liked: bool,
}

/// Liked Songs and the playlists you reach for most, as a grid of tonal
/// tiles. A tile opens its collection; the button that appears on it plays.
fn shortcuts(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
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
        liked: true,
    }];
    if let Some(playlists) = app.library.playlists.get() {
        // the ones played lately come first; the rest keep the library's order.
        let rank = |uri: &str| {
            app.recent_contexts
                .iter()
                .position(|held| held == uri)
                .unwrap_or(usize::MAX)
        };
        let mut ordered: Vec<_> = playlists.iter().enumerate().collect();
        ordered.sort_by_key(|(index, playlist)| (rank(&playlist.uri), *index));
        for (_, playlist) in ordered.into_iter().take(5) {
            list.push(Shortcut {
                image: pick_image(&playlist.images, 64).map(str::to_string),
                name: playlist.name.clone(),
                subtitle: playlist.owner_name().to_string(),
                page: Page::Playlist(playlist.id.clone()),
                uri: Some(playlist.uri.clone()),
                liked: false,
            });
        }
    }
    let width = ui.available_width();
    let gap = 10.0;
    let columns = (((width + gap) / (250.0 + gap)).floor() as usize).clamp(1, 3);
    let tile_width = (width - gap * (columns as f32 - 1.0)) / columns as f32;
    let rows = list.len().div_ceil(columns);
    let (grid, _) = ui.allocate_exact_size(
        vec2(width, rows as f32 * (SHORTCUT_HEIGHT + gap) - gap),
        Sense::hover(),
    );
    for (index, shortcut) in list.iter().enumerate() {
        let (row, column) = (index / columns, index % columns);
        let tile = Rect::from_min_size(
            pos2(
                grid.left() + column as f32 * (tile_width + gap),
                grid.top() + row as f32 * (SHORTCUT_HEIGHT + gap),
            ),
            vec2(tile_width, SHORTCUT_HEIGHT),
        );
        let response = ui
            .interact(tile, ui.id().with(("shortcut", index)), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let hovered = ui.rect_contains_pointer(tile) || response.has_focus();
        let lit = ui
            .ctx()
            .animate_bool_with_time(response.id.with("lit"), hovered, 0.12);
        ui.painter().rect_filled(
            tile,
            CornerRadius::same(SHORTCUT_RADIUS),
            palette.surface.lerp_to_gamma(palette.surface_active, lit),
        );
        // concentric: the cover sits 8 in, so its radius is the tile's less 8.
        let cover = Rect::from_min_size(
            pos2(tile.left() + 8.0, tile.top() + 8.0),
            Vec2::splat(SHORTCUT_HEIGHT - 16.0),
        );
        let cover_radius = f32::from(SHORTCUT_RADIUS) - 8.0;
        if shortcut.liked {
            super::sidebar::liked_cover(ui, cover, cover_radius);
        } else {
            widgets::paint_cover(
                ui,
                &palette,
                shortcut.image.as_deref(),
                cover,
                cover_radius,
                Icon::Music,
            );
        }
        let text_left = cover.right() + 12.0;
        let text_right = tile.right() - if hovered { 52.0 } else { 14.0 };
        let painter = ui.painter().with_clip_rect(Rect::from_min_max(
            pos2(text_left, tile.top()),
            pos2(text_right, tile.bottom()),
        ));
        crate::bidi::paint_line(
            &painter,
            text_left,
            text_right,
            tile.center().y - 9.0,
            &shortcut.name,
            theme::semibold(14.0),
            palette.text,
        );
        crate::bidi::paint_line(
            &painter,
            text_left,
            text_right,
            tile.center().y + 9.0,
            &shortcut.subtitle,
            theme::regular(12.5),
            palette.secondary,
        );
        let mut played = false;
        if hovered && let Some(uri) = &shortcut.uri {
            let button = Rect::from_center_size(
                pos2(tile.right() - 28.0, tile.center().y),
                Vec2::splat(36.0),
            );
            let mut child = ui.new_child(
                UiBuilder::new()
                    .id_salt(("shortcut-play", index))
                    .max_rect(button)
                    .layout(egui::Layout::centered_and_justified(
                        egui::Direction::LeftToRight,
                    )),
            );
            if theme::circle_button(
                &mut child,
                Icon::PlayFilled,
                36.0,
                palette.text,
                palette.text_hover(),
                palette.on_text(),
                "Play",
            )
            .clicked()
            {
                played = true;
                app.actions.push(Action::PlayContext {
                    uri: uri.clone(),
                    offset_uri: None,
                    offset_index: None,
                });
            }
        }
        if response.clicked() && !played {
            app.actions.push(Action::Open(shortcut.page.clone()));
        }
    }
    ui.add_space(8.0);
}

/// Top songs as a chart: big numerals, filled down each column, ruled
/// between rows.
fn top_songs(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let tracks = match app.home.top_tracks.clone() {
        Loadable::Loaded(tracks) if !tracks.is_empty() => tracks,
        Loadable::Loading | Loadable::NotLoaded => {
            ui.add_space(20.0);
            widgets::section_header(ui, &palette, "Top songs", None);
            widgets::loading_row(ui, &palette);
            return;
        }
        _ => return,
    };
    ui.add_space(20.0);
    if widgets::section_header(ui, &palette, "Top songs", Some("See all")) {
        app.actions.push(Action::Open(Page::TopSongs));
    }
    let width = ui.available_width();
    let columns = ((width / 300.0).floor() as usize).clamp(1, 3);
    let gap = 24.0;
    let tile_width = (width - gap * (columns as f32 - 1.0)) / columns as f32;
    let shown = tracks.len().min(columns * 3);
    let rows = shown.div_ceil(columns);
    let (grid, _) = ui.allocate_exact_size(vec2(width, rows as f32 * SONG_TILE), Sense::hover());
    let uris: Vec<String> = tracks.iter().map(|track| track.uri.clone()).collect();
    let playing_uri = app.now_playing().map(|now| now.uri);
    // fill down each column first, so the numbers read like a chart.
    for (index, track) in tracks.iter().take(shown).enumerate() {
        let (column, row) = (index / rows, index % rows);
        let tile = Rect::from_min_size(
            pos2(
                grid.left() + column as f32 * (tile_width + gap),
                grid.top() + row as f32 * SONG_TILE,
            ),
            vec2(tile_width, SONG_TILE),
        );
        let response = ui
            .interact(tile, ui.id().with(("top-song", index)), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let lit = ui.ctx().animate_bool_with_time(
            response.id.with("lit"),
            response.hovered() || response.has_focus(),
            0.10,
        );
        let cover = Rect::from_min_size(
            pos2(tile.left() + 40.0, tile.center().y - 24.0),
            Vec2::splat(48.0),
        );
        let text_left = cover.right() + 14.0;
        let text_right = tile.right() - 10.0;
        if lit > 0.0 {
            ui.painter().rect_filled(
                tile,
                CornerRadius::same(12),
                palette.surface_hover.gamma_multiply(lit),
            );
        } else if row + 1 < rows {
            ui.painter().hline(
                text_left..=text_right,
                tile.bottom() - 0.5,
                Stroke::new(1.0, palette.hairline()),
            );
        }
        let current = playing_uri.as_deref() == Some(track.uri.as_str());
        let numeral_ink = if current { palette.accent } else { palette.dim };
        let numeral = theme::title_galley(
            ui.painter(),
            &(index + 1).to_string(),
            20.0,
            numeral_ink,
            40.0,
            1,
        );
        ui.painter().galley(
            pos2(
                tile.left() + 20.0 - numeral.size().x / 2.0,
                tile.center().y - numeral.size().y / 2.0,
            ),
            numeral,
            numeral_ink,
        );
        widgets::paint_cover(ui, &palette, track.image(64), cover, 8.0, Icon::Music);
        let painter = ui.painter().with_clip_rect(Rect::from_min_max(
            pos2(text_left, tile.top()),
            pos2(text_right, tile.bottom()),
        ));
        crate::bidi::paint_line(
            &painter,
            text_left,
            text_right,
            tile.center().y - 9.0,
            &track.name,
            theme::semibold(14.0),
            if current {
                palette.accent
            } else {
                palette.text
            },
        );
        crate::bidi::paint_line(
            &painter,
            text_left,
            text_right,
            tile.center().y + 9.0,
            &track.artist_names(),
            theme::regular(12.5),
            palette.secondary,
        );
        if response.clicked() {
            app.actions.push(Action::PlayUris {
                uris: uris.clone(),
                index: index as u32,
            });
        }
    }
    ui.add_space(8.0);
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
        return;
    }
    widgets::shelf(ui, &palette, "recent", "Recently played", |ui| {
        for entry in &tracks {
            let track = &entry.track;
            let card = widgets::card(
                ui,
                app,
                track.image(300),
                &track.name,
                &track.artist_names(),
                false,
                true,
            );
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
            ui.add_space(20.0);
            widgets::section_header(ui, &palette, title, None);
            widgets::loading_row(ui, &palette);
            ui.add_space(12.0);
            return;
        }
        Loadable::Failed(message) => {
            ui.add_space(20.0);
            widgets::section_header(ui, &palette, title, None);
            widgets::error_row(ui, app, &message, Some(title_page.unwrap_or(Page::Home)));
            ui.add_space(12.0);
            return;
        }
    };
    if tracks.is_empty() {
        return;
    }
    ui.add_space(20.0);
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
