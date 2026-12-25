//! Widgets shared by every view: covers, cards, track rows, menus, sliders.

use egui::{
    Align, Color32, CornerRadius, Layout, Rect, Sense, Stroke, Ui, UiBuilder, Vec2, pos2, vec2,
};

use crate::api::models::*;
use crate::app::App;
use crate::model::{Action, Dialog, DragEntry, DragTrack, Page, RowContext};
use crate::theme::{self, Icon, Palette};
use crate::util;

// fit whole covers between the page margins at any panel width.
fn card_width(width: f32) -> f32 {
    let columns = ((width + CARD_GAP) / 216.0).round().max(2.0);
    ((width + CARD_GAP) / columns - CARD_GAP).floor().max(1.0)
}
/// What a sleeve adds under its square of artwork, for two lines of type.
const SLEEVE_FOOT: f32 = 58.0;
pub const CARD_GAP: f32 = 16.0;
pub const PAGE_PADDING: f32 = 40.0;
/// The margin at a page's sides.
pub fn page_side(width: f32) -> f32 {
    if width < 560.0 { 20.0 } else { PAGE_PADDING }
}
/// Every section on a page is named at one size, the way a shelf is.
pub const SECTION_SIZE: f32 = 22.0;
/// Type set straight on a photograph is white in either theme.
pub const ON_ART: Color32 = Color32::from_rgb(0xf7, 0xf7, 0xf9);

/// Draws an image (or a placeholder) in a square.
pub fn cover(
    ui: &mut Ui,
    palette: &Palette,
    url: Option<&str>,
    size: f32,
    radius: f32,
    fallback: Icon,
) -> Rect {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    paint_cover(ui, palette, url, rect, radius, fallback);
    rect
}

/// The texture behind a uri, once it has loaded.
pub fn texture(ui: &Ui, uri: &str, size: Vec2) -> Option<egui::load::SizedTexture> {
    let image = egui::Image::new(uri).show_loading_spinner(false);
    match image.load_for_size(ui.ctx(), size) {
        Ok(egui::load::TexturePoll::Ready { texture }) => {
            // egui keeps the texture and never asks for the file again, so say
            // that the cover is still on screen, or it would be let go.
            let _ = ui.ctx().try_load_bytes(uri);
            Some(texture)
        }
        _ => None,
    }
}

pub fn paint_cover(
    ui: &Ui,
    palette: &Palette,
    url: Option<&str>,
    rect: Rect,
    radius: f32,
    fallback: Icon,
) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    let corner = CornerRadius::same(radius.min(127.0) as u8);
    let painter = ui.painter();
    let loaded = url.is_some_and(|url| {
        let Some(texture) = texture(ui, url, rect.size()) else {
            return false;
        };
        let image_aspect = texture.size.x / texture.size.y;
        let rect_aspect = rect.width() / rect.height();
        let uv = if image_aspect > rect_aspect {
            let visible_width = rect_aspect / image_aspect;
            let inset = (1.0 - visible_width) / 2.0;
            Rect::from_min_max(pos2(inset, 0.0), pos2(1.0 - inset, 1.0))
        } else {
            let visible_height = image_aspect / rect_aspect;
            let inset = (1.0 - visible_height) / 2.0;
            Rect::from_min_max(pos2(0.0, inset), pos2(1.0, 1.0 - inset))
        };
        egui::Image::new(texture)
            .uv(uv)
            .corner_radius(corner)
            .paint_at(ui, rect);
        true
    });
    if !loaded {
        let fill = if palette.dark {
            palette.surface_hover
        } else {
            palette.surface_active
        };
        if radius >= rect.width() / 2.0 - 0.5 {
            painter.circle_filled(rect.center(), rect.width() / 2.0, fill);
        } else {
            painter.rect_filled(rect, corner, fill);
        }
        let icon_size = (rect.width() * 0.38).clamp(12.0, 64.0);
        theme::paint_icon(ui, fallback, rect, icon_size, palette.dim);
    }
    // a hair of light along the edge keeps a dark cover off a dark room.
    let outline = if palette.dark {
        Color32::from_white_alpha(20)
    } else {
        Color32::from_black_alpha(18)
    };
    painter.rect_stroke(
        rect,
        corner,
        Stroke::new(1.0, outline),
        egui::StrokeKind::Inside,
    );
}

/// The deep, soft shadow a large cover casts on the room.
pub fn paint_shadow(ui: &Ui, palette: &Palette, rect: Rect, radius: f32) {
    let shadow = egui::epaint::Shadow {
        offset: [0, 5],
        blur: 15,
        spread: 0,
        color: Color32::from_black_alpha(if palette.dark { 65 } else { 28 }),
    };
    ui.painter()
        .add(shadow.as_shape(rect, CornerRadius::same(radius.min(127.0) as u8)));
}

/// how far artwork runs past its frame at rest. plenty of sleeves are scanned
/// with a printed border, which would draw a line along the card's edge.
const ART_BLEED: f32 = 1.05;

/// Paints artwork to cover `rect`, drawn `zoom` times larger than it rests
/// at. Answers whether there was any to paint yet.
pub fn paint_art(ui: &Ui, url: Option<&str>, rect: Rect, corner: CornerRadius, zoom: f32) -> bool {
    let Some(texture) = url.and_then(|url| texture(ui, url, rect.size())) else {
        return false;
    };
    let (source, frame) = (texture.size.x / texture.size.y, rect.aspect_ratio());
    let kept = if source > frame {
        vec2(frame / source, 1.0)
    } else {
        vec2(1.0, source / frame)
    };
    egui::Image::new(texture)
        .uv(Rect::from_center_size(
            pos2(0.5, 0.5),
            kept / (zoom * ART_BLEED),
        ))
        .corner_radius(corner)
        .paint_at(ui, rect);
    true
}

#[derive(Clone, Copy)]
pub enum Melt {
    Down,
    Right,
    Left,
    /// from solid at the top to nothing, for the edge a list scrolls under.
    Up,
}

/// Dissolves whatever is under `rect` into `ground`. The curve eases at
/// both ends, so artwork has no edge where it meets its page.
pub fn paint_melt(painter: &egui::Painter, rect: Rect, ground: Color32, melt: Melt) {
    const STEPS: u32 = 16;
    let mut mesh = egui::Mesh::default();
    for step in 0..=STEPS {
        let t = step as f32 / STEPS as f32;
        let eased = t * t * (3.0 - 2.0 * t);
        let (a, b, strength) = match melt {
            Melt::Right | Melt::Left => {
                let x = egui::lerp(rect.x_range(), t);
                let strength = if matches!(melt, Melt::Left) {
                    1.0 - eased
                } else {
                    eased
                };
                (pos2(x, rect.top()), pos2(x, rect.bottom()), strength)
            }
            Melt::Down | Melt::Up => {
                let y = egui::lerp(rect.y_range(), t);
                let strength = if matches!(melt, Melt::Up) {
                    1.0 - eased
                } else {
                    eased
                };
                (pos2(rect.left(), y), pos2(rect.right(), y), strength)
            }
        };
        mesh.colored_vertex(a, ground.gamma_multiply(strength));
        mesh.colored_vertex(b, ground.gamma_multiply(strength));
        if step > 0 {
            let i = step * 2;
            mesh.add_triangle(i - 2, i - 1, i);
            mesh.add_triangle(i - 1, i + 1, i);
        }
    }
    painter.add(egui::Shape::mesh(mesh));
}

/// The colour a thing is set in: its artwork's, or one its name picks.
/// Liked Songs keeps the green of the sign-in poster.
pub fn hue_of(app: &mut App, image: Option<&str>, name: &str) -> Color32 {
    match image {
        Some(url) => app.art_hue(url),
        None if name == LIKED_SONGS => theme::SIGNATURE,
        None => theme::field_for(name),
    }
}
pub const LIKED_SONGS: &str = "Liked Songs";

/// Lays out only the rows that intersect the visible area of the enclosing
/// scroll view. Every row must occupy exactly `row_height`.
pub fn virtual_rows(
    ui: &mut Ui,
    count: usize,
    row_height: f32,
    mut row: impl FnMut(&mut Ui, usize),
) {
    if count == 0 {
        return;
    }
    let previous_spacing = ui.spacing().item_spacing;
    ui.spacing_mut().item_spacing.y = 0.0;
    let clip = ui.clip_rect();
    let start_y = ui.cursor().top();
    let width = ui.available_width();
    let first = (((clip.top() - start_y) / row_height).floor().max(0.0) as usize).min(count);
    let last = (((clip.bottom() - start_y) / row_height).ceil().max(0.0) as usize + 1).min(count);
    if first > 0 {
        ui.allocate_space(vec2(width, first as f32 * row_height));
    }
    for index in first..last {
        row(ui, index);
    }
    if last < count {
        ui.allocate_space(vec2(width, (count - last) as f32 * row_height));
    }
    ui.spacing_mut().item_spacing = previous_spacing;
}

/// Asks for the next page when the user scrolls near the end of a list.
pub fn load_more_when_near_end(ui: &Ui, app: &mut App, page: Page, can_load: bool) {
    if !can_load {
        return;
    }
    let clip = ui.clip_rect();
    let cursor = ui.cursor().top();
    if cursor - clip.bottom() < 900.0 {
        app.actions.push(Action::LoadMore(page));
    }
}

/// One entry in a popup menu. Closes the menu when chosen.
pub fn menu_item(ui: &mut Ui, palette: &Palette, icon: Option<Icon>, label: &str) -> bool {
    menu_item_enabled(ui, palette, icon, label, true)
}

pub fn menu_item_enabled(
    ui: &mut Ui,
    palette: &Palette,
    icon: Option<Icon>,
    label: &str,
    enabled: bool,
) -> bool {
    let response = menu_row(ui, palette, icon, label, enabled);
    let clicked = enabled && response.clicked();
    if clicked {
        ui.close();
    }
    if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand);
    }
    clicked
}

fn menu_row(
    ui: &mut Ui,
    palette: &Palette,
    icon: Option<Icon>,
    label: &str,
    enabled: bool,
) -> egui::Response {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(
        vec2(width, 34.0),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    if ui.is_rect_visible(rect) {
        if response.hovered() && enabled {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(12), palette.surface_hover);
        }
        let color = if enabled { palette.text } else { palette.dim };
        let mut x = rect.left() + 10.0;
        if let Some(icon) = icon {
            let icon_rect =
                Rect::from_center_size(pos2(x + 8.0, rect.center().y), Vec2::splat(16.0));
            icon.image(
                if enabled {
                    palette.secondary
                } else {
                    palette.dim
                },
                16.0,
            )
            .paint_at(ui, icon_rect);
            x += 26.0;
        }
        // A playlist can be named a paragraph; the label ends at the menu's
        // edge instead of running past it.
        let galley = crate::bidi::layout(
            ui.painter(),
            label,
            theme::regular(13.5),
            color,
            (rect.right() - 10.0 - x).max(0.0),
            1,
            Some(crate::bidi::ELLIPSIS),
        );
        let text_rect = Rect::from_min_max(
            pos2(x, rect.center().y - galley.size().y / 2.0),
            pos2(rect.right() - 10.0, rect.center().y + galley.size().y / 2.0),
        );
        ui.painter()
            .galley(crate::bidi::galley_pos(text_rect, &galley), galley, color);
    }
    response
}

/// An entry that opens a menu of its own beside this one.
pub fn submenu(
    ui: &mut Ui,
    palette: &Palette,
    icon: Icon,
    label: &str,
    contents: impl FnOnce(&mut Ui),
) {
    let response = menu_row(ui, palette, Some(icon), label, true);
    let arrow = Rect::from_center_size(
        pos2(response.rect.right() - 14.0, response.rect.center().y),
        Vec2::splat(14.0),
    );
    theme::paint_icon(ui, Icon::ChevronRight, arrow, 13.0, palette.secondary);
    // egui frames it from the style, so the style takes this menu's colour.
    ui.visuals_mut().window_fill = palette.overlay;
    egui::containers::menu::SubMenu::new().show(ui, &response, contents);
}

pub fn menu_separator(ui: &mut Ui, palette: &Palette) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 9.0), Sense::hover());
    ui.painter().hline(
        rect.x_range().shrink(6.0),
        rect.center().y,
        Stroke::new(1.0, palette.hairline()),
    );
}

/// The frame every popup menu uses.
pub fn menu_frame(palette: &Palette) -> egui::Frame {
    egui::Frame::new()
        .fill(palette.overlay)
        .stroke(Stroke::new(1.0, palette.rim()))
        .corner_radius(CornerRadius::same(18))
        .inner_margin(egui::Margin::same(6))
        .shadow(egui::epaint::Shadow {
            offset: [0, 12],
            blur: 34,
            spread: 0,
            color: palette.shadow,
        })
}

/// Everything a track (or episode) can be asked to do, as a menu.
pub fn item_menu(
    ui: &mut Ui,
    app: &mut App,
    item: &PlayableItem,
    context: Option<&RowContext>,
    index: Option<usize>,
) {
    let palette = app.palette;
    ui.set_min_width(220.0);
    ui.set_max_width(300.0);
    let uri = item.uri().to_string();
    let label = item.name().to_string();
    if menu_item(ui, &palette, Some(Icon::ListEnd), "Add to queue") {
        app.actions.push(Action::AddToQueue {
            uri: uri.clone(),
            label: label.clone(),
        });
    }
    if item.is_track() {
        let saved = app.is_saved(&uri).unwrap_or(false);
        let (icon, text) = if saved {
            (Icon::HeartFilled, "Remove from Liked Songs")
        } else {
            (Icon::Heart, "Save to Liked Songs")
        };
        if menu_item(ui, &palette, Some(icon), text) {
            app.actions.push(Action::ToggleSaved(uri.clone()));
        }
        let playlists = app.editable_playlists();
        submenu(ui, &palette, Icon::ListMusic, "Add to playlist", |ui| {
            ui.set_min_width(220.0);
            ui.set_max_width(300.0);
            if menu_item(ui, &palette, Some(Icon::Plus), "New playlist") {
                app.actions.push(Action::ShowDialog(Dialog::CreatePlaylist {
                    name: String::new(),
                    public: false,
                    add_uris: vec![uri.clone()],
                }));
            }
            if !playlists.is_empty() {
                menu_separator(ui, &palette);
            }
            egui::ScrollArea::vertical()
                .max_height(320.0)
                .show(ui, |ui| {
                    for (id, name) in &playlists {
                        if menu_item(ui, &palette, Some(Icon::ListMusic), name) {
                            app.actions.push(Action::AddToPlaylist {
                                playlist_id: id.clone(),
                                playlist_name: name.clone(),
                                uris: vec![uri.clone()],
                            });
                        }
                    }
                });
        });
    } else {
        let saved = app.is_saved(&uri).unwrap_or(false);
        let text = if saved {
            "Remove from saved episodes"
        } else {
            "Save episode"
        };
        if menu_item(ui, &palette, Some(Icon::Bookmark), text) {
            app.actions.push(Action::ToggleSaved(uri.clone()));
        }
    }
    let editable = match context {
        Some(
            RowContext::Context {
                editable_playlist, ..
            }
            | RowContext::View {
                editable_playlist, ..
            },
        ) => editable_playlist.as_ref(),
        _ => None,
    };
    if let Some(playlist_id) = editable {
        // only the playlist's own order has rows that can trade places.
        if let Some(index) = index.filter(|_| matches!(context, Some(RowContext::Context { .. }))) {
            let last = app
                .playlist_pages
                .get(playlist_id)
                .is_some_and(|page| index + 1 >= page.items.items.len());
            if index > 0 && menu_item(ui, &palette, Some(Icon::ChevronUp), "Move up") {
                app.actions.push(Action::MoveInPlaylist {
                    playlist_id: playlist_id.clone(),
                    from: index as u32,
                    to: index as u32 - 1,
                });
            }
            if !last && menu_item(ui, &palette, Some(Icon::ChevronDown), "Move down") {
                app.actions.push(Action::MoveInPlaylist {
                    playlist_id: playlist_id.clone(),
                    from: index as u32,
                    to: index as u32 + 2,
                });
            }
        }
        if menu_item(ui, &palette, Some(Icon::Minus), "Remove from this playlist") {
            app.actions.push(Action::RemoveFromPlaylist {
                playlist_id: playlist_id.clone(),
                uris: vec![uri.clone()],
            });
        }
    }
    menu_separator(ui, &palette);
    match item {
        PlayableItem::Track(track) => {
            let artists: Vec<&ArtistRef> = track
                .artists
                .iter()
                .filter(|artist| artist.id.is_some())
                .collect();
            if artists.len() == 1 {
                if menu_item(ui, &palette, Some(Icon::User), "Go to artist") {
                    app.actions.push(Action::Open(Page::Artist(
                        artists[0].id.clone().unwrap_or_default(),
                    )));
                }
            } else if artists.len() > 1 {
                submenu(ui, &palette, Icon::User, "Go to artist", |ui| {
                    ui.set_min_width(200.0);
                    for artist in &artists {
                        if menu_item(ui, &palette, Some(Icon::User), &artist.name) {
                            app.actions.push(Action::Open(Page::Artist(
                                artist.id.clone().unwrap_or_default(),
                            )));
                        }
                    }
                });
            }
            if let Some(album) = &track.album
                && !album.id.is_empty()
                && menu_item(ui, &palette, Some(Icon::Disc), "Go to album")
            {
                app.actions
                    .push(Action::Open(Page::Album(album.id.clone())));
            }
        }
        PlayableItem::Episode(episode) => {
            if let Some(show) = &episode.show
                && menu_item(ui, &palette, Some(Icon::Mic), "Go to podcast")
            {
                app.actions.push(Action::Open(Page::Show(show.id.clone())));
            }
        }
    }
    menu_separator(ui, &palette);
    if menu_item(ui, &palette, Some(Icon::Copy), "Copy link") {
        app.actions.push(Action::CopyLink(uri.clone()));
    }
    if menu_item(ui, &palette, Some(Icon::ExternalLink), "Open in Spotify") {
        app.actions.push(Action::OpenInSpotify(uri));
    }
}

/// Menu for a context (playlist, album, artist, show).
pub fn context_menu_items(
    ui: &mut Ui,
    app: &mut App,
    uri: &str,
    name: &str,
    owned_playlist: Option<&Playlist>,
) {
    let palette = app.palette;
    ui.set_min_width(200.0);
    ui.set_max_width(300.0);
    let kind = util::uri_kind(uri).unwrap_or("");
    if menu_item(ui, &palette, Some(Icon::Play), "Play") {
        app.actions.push(Action::PlayContext {
            uri: uri.to_string(),
            offset_uri: None,
            offset_index: None,
        });
    }
    if kind != "artist" && menu_item(ui, &palette, Some(Icon::Shuffle), "Shuffle play") {
        app.actions.push(Action::ShufflePlay {
            uri: uri.to_string(),
            view: None,
        });
    }
    // Liked Songs is not a thing to save, share, or delete.
    if uri.ends_with(":collection") {
        return;
    }
    if kind == "album" && menu_item(ui, &palette, Some(Icon::ListEnd), "Add to queue") {
        app.actions.push(Action::AddToQueue {
            uri: uri.to_string(),
            label: name.to_string(),
        });
    }
    if kind == "album"
        && let Some(id) = album_artist(app, uri)
        && menu_item(ui, &palette, Some(Icon::User), "Go to artist")
    {
        app.actions.push(Action::Open(Page::Artist(id)));
    }
    let saved = app.is_saved(uri).unwrap_or(false);
    if app.is_saved(uri).is_none() {
        app.request_contains(vec![uri.to_string()]);
    }
    let (icon, text) = match (kind, saved) {
        ("artist", true) => (Icon::CircleX, "Unfollow"),
        ("artist", false) => (Icon::CirclePlus, "Follow"),
        (_, true) => (Icon::CircleX, "Remove from Your Library"),
        (_, false) => (Icon::CirclePlus, "Add to Your Library"),
    };
    if owned_playlist.is_none() && menu_item(ui, &palette, Some(icon), text) {
        app.actions.push(Action::ToggleSaved(uri.to_string()));
    }
    if let Some(playlist) = owned_playlist {
        if menu_item(ui, &palette, Some(Icon::Pencil), "Edit details") {
            app.actions.push(Action::ShowDialog(Dialog::EditPlaylist {
                id: playlist.id.clone(),
                name: playlist.name.clone(),
                description: playlist
                    .description
                    .clone()
                    .map(|d| util::strip_html(&d))
                    .unwrap_or_default(),
                public: playlist.public.unwrap_or(false),
            }));
        }
        if menu_item(ui, &palette, Some(Icon::Trash), "Delete") {
            app.actions
                .push(Action::ShowDialog(Dialog::ConfirmDeletePlaylist {
                    id: playlist.id.clone(),
                    name: playlist.name.clone(),
                    owned: true,
                }));
        }
    }
    menu_separator(ui, &palette);
    if menu_item(ui, &palette, Some(Icon::Copy), "Copy link") {
        app.actions.push(Action::CopyLink(uri.to_string()));
    }
    if menu_item(ui, &palette, Some(Icon::ExternalLink), "Open in Spotify") {
        app.actions.push(Action::OpenInSpotify(uri.to_string()));
    }
}

/// Who made an album, when one of the lists that hold albums knows it.
fn album_artist(app: &App, uri: &str) -> Option<String> {
    let id = util::uri_id(uri)?;
    let open = app.album_pages.get(id).and_then(|page| page.album.get());
    let mut saved = app.library.albums.items.iter().map(|saved| &saved.album);
    let album = open.or_else(|| saved.find(|album| album.uri == uri))?;
    album.artists.first()?.id.clone()
}

/// Describes one row of a track table.
pub struct TrackRow<'a> {
    pub index: usize,
    pub number: Option<usize>,
    pub item: &'a PlayableItem,
    pub context: &'a RowContext,
    pub show_cover: bool,
    pub show_album: bool,
    pub added_at: Option<&'a str>,
    /// Who put the song here, on playlists made together.
    pub added_by: Option<&'a str>,
    pub show_added_by: bool,
    pub compact: bool,
    /// One line for the name and artists in the compact track list. `compact`
    /// remains the queue's narrow row, so the two layouts stay independent.
    pub thin: bool,
    /// Vertical offset while rows part around the slot a dragged row
    /// would land in; 0.0 everywhere else.
    pub shift: f32,
}

/// Column widths of a track list, computed from the available width.
struct Columns {
    /// the cover, or the number where the list has no covers: either way
    /// it is what a click plays from.
    lead: f32,
    album: f32,
    added_by: f32,
    added: f32,
    heart: f32,
    duration: f32,
    more: f32,
}

fn columns(width: f32, row: &TrackRow<'_>) -> Columns {
    let show = |shown: bool, width: f32| if shown { width } else { 0.0 };
    Columns {
        lead: match (row.show_cover, row.compact) {
            (true, true) => 40.0 + 12.0,
            (true, false) => 44.0 + 14.0,
            (false, _) => 40.0,
        },
        album: show(
            row.show_album && width > 540.0,
            (width * 0.28).clamp(130.0, 340.0),
        ),
        added_by: show(row.show_added_by && width > 900.0, 120.0),
        added: show(row.added_at.is_some() && width > 760.0, 110.0),
        heart: show(!row.compact, 36.0),
        duration: 48.0,
        more: show(!row.compact, 36.0),
    }
}

/// Three bars that dance while a song plays and rest at mid-height when it
/// is paused: the "this one" mark on rows, the sidebar, and the queue.
pub fn paint_equalizer(ui: &Ui, center: egui::Pos2, color: Color32, live: bool) {
    let time = ui.input(|input| input.time) as f32;
    let (bar, gap, tall) = (3.0, 2.0, 14.0);
    for (index, phase) in [0.0_f32, 1.9, 0.8].into_iter().enumerate() {
        let level = if live {
            0.35 + 0.65 * (0.5 + 0.5 * (time * 7.0 + phase).sin()).powf(1.4)
        } else {
            [0.45, 0.75, 0.55][index]
        };
        let height = tall * level;
        let x = center.x + (index as f32 - 1.0) * (bar + gap);
        let rect = Rect::from_min_max(
            pos2(x - bar / 2.0, center.y + tall / 2.0 - height),
            pos2(x + bar / 2.0, center.y + tall / 2.0),
        );
        ui.painter().rect_filled(rect, CornerRadius::same(1), color);
    }
    if live {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(33));
    }
}

/// Draws a track row; pushes actions for what the user did.
pub fn track_row(ui: &mut Ui, app: &mut App, row: TrackRow<'_>) {
    let palette = app.palette;
    let row_height = if row.thin {
        theme::THIN_ROW_HEIGHT
    } else if row.compact {
        theme::COMPACT_ROW_HEIGHT
    } else {
        theme::ROW_HEIGHT
    };
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(vec2(width, row_height), Sense::click_and_drag());
    let rect = rect.translate(vec2(0.0, row.shift));
    if !ui.is_rect_visible(rect) {
        return;
    }
    // Moving past the drag threshold puts the track in hand for the sidebar
    // to catch. egui tells clicks and drags apart by that threshold, so
    // single click, double click, and the context menu stay as they were.
    if row.item.is_track() && response.drag_started_by(egui::PointerButton::Primary) {
        // A drag that begins on an editable playlist's own row remembers
        // where, so that playlist's table can move the row while every
        // other target keeps treating the drop as a copy.
        let from = match row.context {
            RowContext::Context {
                editable_playlist: Some(id),
                ..
            } => Some((id.clone(), row.index as u32)),
            _ => None,
        };
        egui::DragAndDrop::set_payload(
            ui.ctx(),
            DragTrack {
                uri: row.item.uri().to_string(),
                title: row.item.name().to_string(),
                image: row.item.image(64).map(str::to_string),
                from,
            },
        );
    }
    let is_current = app
        .current_track_uri()
        .is_some_and(|uri| uri == row.item.uri());
    let playing = is_current && app.believed_playing();
    let hovered = ui.rect_contains_pointer(rect);
    // a compact row has no lane for its menu, so the button takes the
    // running time's place while it is wanted.
    let menu_id = ui.id().with(("row-menu", row.index));
    let wants_menu = hovered || egui::Popup::is_id_open(ui.ctx(), menu_id);
    let unavailable = match row.item {
        PlayableItem::Track(track) => track.is_playable == Some(false) || track.is_local,
        PlayableItem::Episode(_) => false,
    };

    // the row in hand or under the pointer lifts off the page; the playing
    // one stays lifted.
    let corner = CornerRadius::same(theme::RADIUS + 2);
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id.with("hover"), hovered, 0.12);
    let veil = hover.max(if is_current { 0.8 } else { 0.0 });
    if veil > 0.0 {
        ui.painter()
            .rect_filled(rect, corner, palette.surface_hover.gamma_multiply(veil));
    }
    let cols = columns(width, &row);
    let painter = ui.painter().clone();
    let inset = 8.0;
    let mut x = rect.left() + inset;

    // the lead: a cover, or a number. under the pointer it offers to play,
    // and on the playing row it carries the dancing bars.
    let lead = if row.show_cover {
        let size = if row.compact { 40.0 } else { 44.0 };
        let cover = Rect::from_min_size(pos2(x, rect.center().y - size / 2.0), Vec2::splat(size));
        paint_cover(
            ui,
            &palette,
            row.item.image(64),
            cover,
            10.0,
            if row.item.is_track() {
                Icon::Music
            } else {
                Icon::Mic
            },
        );
        cover
    } else {
        Rect::from_min_size(pos2(x, rect.top()), vec2(cols.lead - 6.0, row_height))
    };
    let pending = app.play_pending(row.item.uri());
    let offers = (hovered || response.has_focus()) && !unavailable;
    if row.show_cover && (pending || offers || is_current) {
        painter.rect_filled(lead, CornerRadius::same(10), Color32::from_black_alpha(140));
    }
    let mark = if row.show_cover {
        ON_ART
    } else if is_current {
        palette.accent
    } else {
        palette.text
    };
    if pending {
        theme::paint_spinner(ui, lead.center(), 18.0, mark);
    } else if offers {
        let icon = if playing {
            Icon::PauseFilled
        } else {
            Icon::PlayFilled
        };
        theme::paint_icon(ui, icon, lead, 16.0, mark);
    } else if is_current {
        paint_equalizer(ui, lead.center(), mark, playing);
    } else if !row.show_cover {
        painter.text(
            lead.center(),
            egui::Align2::CENTER_CENTER,
            row.number.unwrap_or(row.index + 1).to_string(),
            theme::medium(14.0),
            palette.dim,
        );
    }
    x += cols.lead;
    let right_fixed = cols.heart + cols.duration + cols.more + 6.0;
    let text_right = rect.right() - right_fixed - cols.added - cols.added_by - cols.album;
    let title_rect =
        Rect::from_min_max(pos2(x, rect.top()), pos2(text_right - 12.0, rect.bottom()));

    // Title and artists.
    let title_color = if unavailable {
        palette.dim
    } else if is_current {
        palette.accent
    } else {
        palette.text
    };
    let subtitle_color = if hovered {
        palette.text
    } else {
        palette.secondary
    };
    if row.thin {
        let mut child = ui.new_child(
            UiBuilder::new()
                .max_rect(title_rect)
                .layout(Layout::left_to_right(Align::Center)),
        );
        child.set_clip_rect(title_rect.intersect(ui.clip_rect()));
        child.spacing_mut().item_spacing = vec2(6.0, 0.0);
        theme::text(
            &mut child,
            row.item.name(),
            theme::semibold(14.5),
            title_color,
        );
        match row.item {
            PlayableItem::Track(track) => {
                if track.explicit {
                    explicit_badge(&mut child, &palette);
                }
                theme::text(
                    &mut child,
                    "•",
                    theme::regular(12.0),
                    palette.secondary.gamma_multiply(0.6),
                );
                let names = track.artist_names();
                let first_artist = track.artists.iter().find_map(|artist| artist.id.clone());
                let response = theme::link(&mut child, names, theme::regular(13.0), subtitle_color);
                if response.clicked()
                    && let Some(id) = first_artist
                {
                    app.actions.push(Action::Open(Page::Artist(id)));
                }
            }
            PlayableItem::Episode(episode) => {
                let subtitle = episode
                    .show
                    .as_ref()
                    .map(|show| show.name.clone())
                    .unwrap_or_default();
                if !subtitle.is_empty() {
                    theme::text(
                        &mut child,
                        "•",
                        theme::regular(12.0),
                        palette.secondary.gamma_multiply(0.6),
                    );
                    let show_id = episode.show.as_ref().map(|show| show.id.clone());
                    let response =
                        theme::link(&mut child, subtitle, theme::regular(13.0), subtitle_color);
                    if response.clicked()
                        && let Some(id) = show_id
                    {
                        app.actions.push(Action::Open(Page::Show(id)));
                    }
                }
            }
        }
    } else {
        let mut child = ui.new_child(
            UiBuilder::new()
                .max_rect(title_rect)
                .layout(Layout::top_down(Align::LEFT)),
        );
        child.set_clip_rect(title_rect.intersect(ui.clip_rect()));
        child.spacing_mut().item_spacing = vec2(6.0, 2.0);
        child.spacing_mut().interact_size.y = 16.0;
        let vertical_pad = ((row_height - 38.0) / 2.0).max(4.0);
        child.add_space(vertical_pad);
        child.horizontal(|ui| {
            ui.set_max_width(title_rect.width());
            theme::text(ui, row.item.name(), theme::semibold(14.5), title_color);
        });
        child.horizontal(|ui| {
            ui.set_max_width(title_rect.width());
            match row.item {
                PlayableItem::Track(track) => {
                    if track.explicit {
                        explicit_badge(ui, &palette);
                    }
                    let names = track.artist_names();
                    let first_artist = track.artists.iter().find_map(|artist| artist.id.clone());
                    let response = theme::link(ui, names, theme::regular(13.0), subtitle_color);
                    if response.clicked()
                        && let Some(id) = first_artist
                    {
                        app.actions.push(Action::Open(Page::Artist(id)));
                    }
                }
                PlayableItem::Episode(episode) => {
                    let subtitle = episode
                        .show
                        .as_ref()
                        .map(|show| show.name.clone())
                        .unwrap_or_default();
                    let show_id = episode.show.as_ref().map(|show| show.id.clone());
                    let response = theme::link(ui, subtitle, theme::regular(13.0), subtitle_color);
                    if response.clicked()
                        && let Some(id) = show_id
                    {
                        app.actions.push(Action::Open(Page::Show(id)));
                    }
                }
            }
        });
    }
    x = text_right;

    // Album.
    if cols.album > 0.0 {
        if let PlayableItem::Track(track) = row.item
            && let Some(album) = &track.album
        {
            let album_rect = Rect::from_min_max(
                pos2(x, rect.top()),
                pos2(x + cols.album - 12.0, rect.bottom()),
            );
            let mut child = ui.new_child(
                UiBuilder::new()
                    .max_rect(album_rect)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            child.set_clip_rect(album_rect.intersect(ui.clip_rect()));
            let response = theme::link(
                &mut child,
                album.name.clone(),
                theme::regular(13.0),
                subtitle_color,
            );
            if response.clicked() && !album.id.is_empty() {
                app.actions
                    .push(Action::Open(Page::Album(album.id.clone())));
            }
        }
        x += cols.album;
    }
    // Added by.
    if cols.added_by > 0.0 {
        if let Some(adder) = row.added_by {
            let cell = Rect::from_min_max(
                pos2(x, rect.top()),
                pos2(x + cols.added_by - 12.0, rect.bottom()),
            );
            let clipped = painter.with_clip_rect(cell.intersect(ui.clip_rect()));
            crate::bidi::paint_line(
                &clipped,
                cell.left(),
                cell.right(),
                cell.center().y,
                adder,
                theme::regular(13.0),
                palette.secondary,
            );
        }
        x += cols.added_by;
    }
    // Date added.
    if cols.added > 0.0 {
        // Spotify stamps the epoch on dates it never recorded; an empty
        // cell is truer than January 1970.
        if let Some(added) = row
            .added_at
            .filter(|added| !added.starts_with("1970-01-01"))
        {
            let cell = Rect::from_min_size(pos2(x, rect.top()), vec2(cols.added, row_height));
            painter.text(
                pos2(cell.left(), cell.center().y),
                egui::Align2::LEFT_CENTER,
                util::format_date(added),
                theme::regular(13.0),
                palette.secondary,
            );
        }
        x += cols.added;
    }

    // Heart.
    if cols.heart > 0.0 {
        let saved = app.is_saved(row.item.uri());
        let heart_rect = Rect::from_min_size(pos2(x, rect.top()), vec2(cols.heart, row_height));
        if row.item.is_track() && (hovered || saved == Some(true)) {
            let mut child = ui.new_child(
                UiBuilder::new()
                    .max_rect(heart_rect)
                    .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
            );
            let (icon, color) = if saved == Some(true) {
                (Icon::HeartFilled, palette.accent)
            } else {
                (Icon::Heart, palette.secondary)
            };
            let tooltip = if saved == Some(true) {
                "Remove from Liked Songs"
            } else {
                "Save to Liked Songs"
            };
            if theme::icon_button(&mut child, icon, 16.0, color, palette.text, tooltip).clicked() {
                app.actions
                    .push(Action::ToggleSaved(row.item.uri().to_string()));
            }
        }
        x += cols.heart;
    }

    // Duration.
    let duration_rect = Rect::from_min_size(pos2(x, rect.top()), vec2(cols.duration, row_height));
    if !(row.compact && wants_menu) {
        painter.text(
            pos2(duration_rect.right() - 6.0, duration_rect.center().y),
            egui::Align2::RIGHT_CENTER,
            util::format_duration_ms(row.item.duration_ms()),
            theme::regular(13.0),
            palette.secondary,
        );
        x += cols.duration;
    }

    // More.
    // The row's menu stays alive while it is open: when the button existed
    // only on a hovered row, the pointer's trip to the menu could leave
    // the row and close it before anything was clicked.
    if wants_menu {
        let lane = if row.compact {
            cols.duration
        } else {
            cols.more
        };
        let more_rect = Rect::from_min_size(pos2(x, rect.top()), vec2(lane, row_height));
        let mut child = ui.new_child(
            UiBuilder::new()
                .max_rect(more_rect)
                .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
        );
        let more = theme::icon_button(
            &mut child,
            Icon::Ellipsis,
            18.0,
            palette.secondary,
            palette.text,
            "More",
        );
        egui::Popup::menu(&more)
            .id(menu_id)
            .frame(menu_frame(&palette))
            .show(|ui| item_menu(ui, app, row.item, Some(row.context), Some(row.index)));
    }

    if response.has_focus() {
        focus_ring(ui, rect, corner, &palette);
    }

    // Row interactions.
    if response.double_clicked() && !unavailable {
        app.actions.push(Action::PlayFromRow {
            context: row.context.clone(),
            uri: row.item.uri().to_string(),
            index: row.index as u32,
        });
    } else if response.clicked() {
        let play_zone = Rect::from_min_max(rect.min, pos2(lead.right() + 4.0, rect.bottom()));
        // the keyboard presses a row without pointing at any part of it.
        if response
            .interact_pointer_pos()
            .is_none_or(|pos| play_zone.contains(pos))
            && !unavailable
        {
            if is_current {
                app.actions.push(Action::TogglePlay);
            } else {
                app.actions.push(Action::PlayFromRow {
                    context: row.context.clone(),
                    uri: row.item.uri().to_string(),
                    index: row.index as u32,
                });
            }
        }
    }
    egui::Popup::context_menu(&response)
        .frame(menu_frame(&palette))
        .show(|ui| item_menu(ui, app, row.item, Some(row.context), Some(row.index)));
}

/// The chip that rides the pointer while a song is being dragged.
pub fn drag_ghost(ctx: &egui::Context, palette: &Palette) {
    // A song and a sidebar row ride the pointer the same way.
    let chip = egui::DragAndDrop::payload::<DragTrack>(ctx)
        .map(|track| (track.title.clone(), track.image.clone()))
        .or_else(|| {
            egui::DragAndDrop::payload::<DragEntry>(ctx)
                .map(|entry| (entry.title.clone(), entry.image.clone()))
        });
    let Some((title, image)) = chip else {
        return;
    };
    // The payload lives through the release frame; the chip should not.
    if !ctx.input(|input| input.pointer.any_down()) {
        return;
    }
    let Some(pos) = ctx.pointer_latest_pos() else {
        return;
    };
    egui::Area::new(egui::Id::new("drag-ghost"))
        .order(egui::Order::Tooltip)
        .interactable(false)
        .fixed_pos(pos + vec2(16.0, 6.0))
        .show(ctx, |ui| {
            ui.set_opacity(0.9);
            egui::Frame::new()
                .fill(palette.overlay)
                .stroke(Stroke::new(1.0, palette.rim()))
                .corner_radius(CornerRadius::same(theme::RADIUS))
                .inner_margin(egui::Margin::symmetric(8, 8))
                .shadow(egui::epaint::Shadow {
                    offset: [0, 4],
                    blur: 16,
                    spread: 0,
                    color: palette.shadow,
                })
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.set_max_width(280.0);
                        ui.spacing_mut().item_spacing.x = 8.0;
                        cover(ui, palette, image.as_deref(), 32.0, 8.0, Icon::Music);
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(&title)
                                    .font(theme::medium(13.0))
                                    .color(palette.text),
                            )
                            .truncate()
                            .selectable(false),
                        );
                    });
                });
        });
}

pub fn explicit_badge(ui: &mut Ui, palette: &Palette) {
    let (rect, _) = ui.allocate_exact_size(vec2(15.0, 15.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(4), palette.dim);
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        "E",
        theme::bold(9.5),
        palette.on_text(),
    );
}

/// The one control a track list needs above it: what it is sorted by. It
/// answers with a choice; choosing the current one again turns it round.
pub fn sort_menu(
    ui: &mut Ui,
    palette: &Palette,
    choices: &[(crate::model::SortColumn, &str)],
    sort: Option<crate::model::TableSort>,
) -> Option<crate::model::SortColumn> {
    let current = sort.map_or(crate::model::SortColumn::Index, |sort| sort.column);
    let label = choices
        .iter()
        .find(|(column, _)| *column == current)
        .map_or("Sort", |(_, label)| label);
    let turned = sort.is_some_and(|sort| !sort.ascending);
    let arrow = if turned {
        Icon::ChevronUp
    } else {
        Icon::ChevronDown
    };
    let button = theme::soft_button(ui, palette, Some(arrow), label, false);
    let mut chosen = None;
    egui::Popup::menu(&button)
        .frame(menu_frame(palette))
        .show(|ui| {
            ui.set_width(180.0);
            for (column, label) in choices {
                if menu_item(ui, palette, (*column == current).then_some(arrow), label) {
                    chosen = Some(*column);
                }
            }
        });
    chosen
}

/// Lays out text limited to `max_rows` lines, ending with an ellipsis.
pub fn ellipsized(
    ui: &Ui,
    text: &str,
    font: egui::FontId,
    color: Color32,
    width: f32,
    max_rows: usize,
) -> std::sync::Arc<egui::Galley> {
    crate::bidi::layout(
        ui.painter(),
        text,
        font,
        color,
        width,
        max_rows,
        Some(crate::bidi::ELLIPSIS),
    )
}

#[derive(Default)]
pub struct CardResponse {
    pub clicked: bool,
    pub play: bool,
    /// The whole sleeve, while it is on screen.
    whole: Option<egui::Response>,
}

impl CardResponse {
    /// Gives the sleeve the right-click menu of the thing it stands for.
    pub fn menu(self, app: &mut App, uri: &str, name: &str) -> Self {
        if let Some(whole) = &self.whole {
            context_menu(app, whole, uri, name);
        }
        self
    }

    /// The same, for a sleeve that stands for one song.
    pub fn song_menu(self, app: &mut App, track: &Track) -> Self {
        if let Some(whole) = &self.whole {
            song_menu(app, whole, track);
        }
        self
    }
}

/// The right-click menu of a playlist, album, artist, or podcast.
pub fn context_menu(app: &mut App, on: &egui::Response, uri: &str, name: &str) {
    let palette = app.palette;
    egui::Popup::context_menu(on)
        .frame(menu_frame(&palette))
        .show(|ui| {
            let owned = app.user_id().and_then(|user| {
                let mut playlists = app.library.playlists.get()?.iter();
                playlists.find(|list| list.uri == uri && list.owned_by(user))
            });
            let owned = owned.cloned();
            context_menu_items(ui, app, uri, name, owned.as_ref());
        });
}

/// The right-click menu of a song that is not a row in a list.
pub fn song_menu(app: &mut App, on: &egui::Response, track: &Track) {
    let palette = app.palette;
    egui::Popup::context_menu(on)
        .frame(menu_frame(&palette))
        .show(|ui| item_menu(ui, app, &PlayableItem::Track(track.clone()), None, None));
}

/// Search's top artist result: one wide sleeve.
pub(crate) fn artist_search_result(
    ui: &mut Ui,
    app: &mut App,
    portrait_image: Option<&str>,
    title: &str,
    uri: &str,
) -> CardResponse {
    let size = vec2(ui.available_width(), 248.0);
    feature(ui, app, portrait_image, title, "Artist", uri, size)
}

/// What a sleeve's play button was asked to do.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Press {
    None,
    Start,
    /// Paused or resumed what was already on; nothing is left to start.
    Toggled,
}

/// The play button on a sleeve, which pauses what the sleeve is playing.
fn sleeve_pill(
    ui: &mut Ui,
    app: &mut App,
    palette: &Palette,
    at: Rect,
    sleeve: egui::Id,
    uri: &str,
    title: &str,
) -> Press {
    let held = app.holds(uri);
    let (icon, verb) = if held == Some(true) {
        (Icon::PauseFilled, "Pause")
    } else {
        (Icon::PlayFilled, "Play")
    };
    let tip = format!("{verb} {title}");
    if !theme::play_pill(ui, palette, at, sleeve.with("play"), icon, &tip).clicked() {
        Press::None
    } else if held.is_some() {
        app.actions.push(Action::TogglePlay);
        Press::Toggled
    } else {
        Press::Start
    }
}

pub const PLAY_PILL: Vec2 = Vec2::new(68.0, 44.0);

/// A wide sleeve: the artwork stands full height at the left and melts
/// into its own colour, where the title is set large over a play pill.
pub fn feature(
    ui: &mut Ui,
    app: &mut App,
    image: Option<&str>,
    title: &str,
    subtitle: &str,
    uri: &str,
    size: Vec2,
) -> CardResponse {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if !ui.is_rect_visible(rect) {
        return CardResponse::default();
    }
    let hue = hue_of(app, image, title);
    let hue = theme::ease_color(ui.ctx(), response.id.with("hue"), hue);
    let palette = app.palette.toned(hue, theme::Depth::Raised);
    let hovered = ui.rect_contains_pointer(rect) || response.has_focus();
    let lift = ui
        .ctx()
        .animate_bool_with_time(response.id.with("lift"), hovered, 0.24);
    let corner = CornerRadius::same(theme::RADIUS_PANE);
    ui.painter().rect_filled(rect, corner, palette.window);
    // a narrow sleeve gives the type half of itself.
    let art = Rect::from_min_size(
        rect.min,
        vec2(rect.height().min(rect.width() * 0.62), rect.height()),
    );
    let left = CornerRadius {
        ne: 0,
        se: 0,
        ..corner
    };
    if paint_art(ui, image, art, left, 1.0 + 0.04 * lift) {
        let mut edge = art;
        edge.min.x += art.width() * 0.34;
        // half a point over, so no sliver of artwork survives the join.
        edge.max.x += 0.5;
        paint_melt(ui.painter(), edge, palette.window, Melt::Right);
    } else {
        theme::paint_print(
            ui.painter(),
            rect.shrink(1.0),
            f32::from(theme::RADIUS_PANE - 1),
            title,
            palette.print_ink(),
            9.0,
            |x, _| 1.0 - x * 1.5,
        );
    }
    let text_left = rect.left() + art.width() * 0.80;
    let text_width = (rect.right() - 22.0 - text_left).max(1.0);
    // the longest word decides the size, so a title never breaks inside one.
    let mut title_size: f32 = 32.0;
    let longest = title
        .split_whitespace()
        .max_by_key(|word| word.chars().count())
        .unwrap_or("");
    while title_size > 18.0
        && theme::title_galley(
            ui.painter(),
            longest,
            title_size,
            palette.text,
            f32::INFINITY,
            1,
        )
        .size()
        .x > text_width
    {
        title_size -= 2.0;
    }
    let name = theme::title_galley(ui.painter(), title, title_size, palette.text, text_width, 3);
    let below = ellipsized(
        ui,
        subtitle,
        theme::medium(14.0),
        palette.secondary,
        text_width,
        1,
    );
    let play_rect = Rect::from_min_size(
        pos2(text_left, rect.bottom() - 22.0 - PLAY_PILL.y),
        PLAY_PILL,
    );
    let mut y = rect.top() + 24.0;
    for (galley, ink) in [(name, palette.text), (below, palette.secondary)] {
        let line = Rect::from_min_size(pos2(text_left, y), vec2(text_width, galley.size().y));
        y = line.bottom() + 6.0;
        ui.painter()
            .galley(crate::bidi::galley_pos(line, &galley), galley, ink);
    }
    let play = sleeve_pill(ui, app, &palette, play_rect, response.id, uri, title);
    if response.has_focus() {
        focus_ring(ui, rect, corner, &palette);
    }
    CardResponse {
        clicked: response.clicked() && play == Press::None,
        play: play == Press::Start,
        whole: Some(response),
    }
}

pub fn focus_ring(ui: &Ui, rect: Rect, corner: CornerRadius, palette: &Palette) {
    ui.painter().rect_stroke(
        rect,
        corner,
        Stroke::new(2.0, palette.accent),
        egui::StrokeKind::Inside,
    );
}

/// The size of a sleeve on a page `width` wide, for laying out a shelf.
pub fn card_size(width: f32) -> Vec2 {
    let side = card_width(width);
    vec2(side, side + SLEEVE_FOOT)
}

/// A sleeve: artwork that melts into its own colour, with its name set on
/// the colour. Artists are people rather than records, so theirs is a round
/// portrait with the name beneath. `plays` is what its play button starts,
/// for a sleeve that has one.
pub fn card(
    ui: &mut Ui,
    app: &mut App,
    image: Option<&str>,
    title: &str,
    subtitle: &str,
    round: bool,
    plays: Option<&str>,
) -> CardResponse {
    let size = card_size(ui.max_rect().width().min(ui.clip_rect().width()));
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if !ui.is_rect_visible(rect) {
        return CardResponse::default();
    }
    let hue = hue_of(app, image, title);
    let hue = theme::ease_color(ui.ctx(), response.id.with("hue"), hue);
    let palette = app.palette.toned(hue, theme::Depth::Raised);
    let hovered = ui.rect_contains_pointer(rect) || response.has_focus();
    let lift = ui
        .ctx()
        .animate_bool_with_time(response.id.with("lift"), hovered, 0.24);
    let zoom = 1.0 + 0.05 * lift;
    let art = Rect::from_min_size(rect.min, Vec2::splat(size.x));
    let corner = CornerRadius::same(theme::RADIUS_PANE - 2);
    let (inks, inset, play_at) = if round {
        let portrait = art.shrink(6.0);
        let radius = CornerRadius::same((portrait.width() / 2.0).min(255.0) as u8);
        ui.painter()
            .circle_filled(portrait.center(), portrait.width() / 2.0, palette.window);
        if !paint_art(ui, image, portrait, radius, zoom) {
            theme::paint_icon(
                ui,
                Icon::User,
                portrait,
                portrait.width() * 0.3,
                palette.secondary,
            );
        }
        let play_at = portrait.center_bottom() - vec2(0.0, 34.0);
        (app.palette, 4.0, play_at)
    } else {
        ui.painter().rect_filled(rect, corner, palette.window);
        let top = CornerRadius {
            sw: 0,
            se: 0,
            ..corner
        };
        if paint_art(ui, image, art, top, zoom) {
            let mut edge = art;
            edge.min.y += art.height() * 0.52;
            edge.max.y += 0.5;
            paint_melt(ui.painter(), edge, palette.window, Melt::Down);
        } else {
            theme::paint_print(
                ui.painter(),
                rect.shrink(1.0),
                f32::from(theme::RADIUS_PANE - 3),
                title,
                palette.print_ink(),
                8.0,
                |_, y| 1.25 - y * 1.5,
            );
        }
        let play_at = art.right_bottom() - PLAY_PILL * 0.5 - vec2(12.0, 6.0);
        (palette, 16.0, play_at)
    };
    // the name hangs just inside the melt; people are centred under theirs.
    let mut y = rect.bottom() - 54.0;
    for (text, font, ink) in [
        (title, theme::semibold(15.5), inks.text),
        (subtitle, theme::regular(13.0), inks.secondary),
    ] {
        let galley = ellipsized(ui, text, font, ink, size.x - inset * 2.0, 1);
        let line = Rect::from_min_size(
            pos2(rect.left() + inset, y),
            vec2(size.x - inset * 2.0, galley.size().y),
        );
        y = line.bottom() + 2.0;
        let at = if round && galley.job.halign == Align::LEFT {
            pos2(line.center().x - galley.size().x / 2.0, line.top())
        } else {
            crate::bidi::galley_pos(line, &galley)
        };
        ui.painter().galley(at, galley, ink);
    }
    let mut play = Press::None;
    if let Some(uri) = plays.filter(|_| lift > 0.0) {
        // it rises the last few points into place.
        let at = Rect::from_center_size(play_at + vec2(0.0, 6.0 * (1.0 - lift)), PLAY_PILL);
        // in a ui of its own, so its arrival never moves the next sleeve.
        let mut over = ui.new_child(UiBuilder::new().max_rect(at));
        over.set_opacity(lift);
        play = sleeve_pill(&mut over, app, &palette, at, response.id, uri, title);
    }
    if response.has_focus() {
        focus_ring(ui, rect, corner, &app.palette);
    }
    CardResponse {
        clicked: response.clicked() && play == Press::None,
        play: play == Press::Start,
        whole: Some(response),
    }
}

/// A section's heading, with an optional quiet action at its far end.
/// Answers whether the action was clicked.
pub fn section_header(ui: &mut Ui, palette: &Palette, title: &str, action: Option<&str>) -> bool {
    // a section that leads somewhere carries a chevron after its name, and
    // the two together are the link.
    let mut clicked = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let Some(action) = action else {
            theme::title(ui, title, SECTION_SIZE, palette.text);
            return;
        };
        let galley = theme::title_galley(
            ui.painter(),
            title,
            SECTION_SIZE,
            palette.text,
            ui.available_width() - 24.0,
            1,
        );
        let size = galley.size() + vec2(22.0, 0.0);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        let lit =
            ui.ctx()
                .animate_bool_with_time(response.id.with("lit"), response.hovered(), 0.12);
        ui.painter().galley(
            pos2(rect.left(), rect.center().y - galley.size().y / 2.0),
            galley,
            palette.text,
        );
        theme::paint_icon(
            ui,
            Icon::ChevronRight,
            Rect::from_center_size(
                pos2(rect.right() - 8.0 + 2.0 * lit, rect.center().y + 1.0),
                Vec2::splat(16.0),
            ),
            15.0,
            palette.secondary.lerp_to_gamma(palette.text, lit),
        );
        clicked = response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(action)
            .clicked();
    });
    ui.add_space(12.0);
    clicked
}

/// keep the paging controls beside the heading so they never mask artwork.
pub fn shelf(
    ui: &mut Ui,
    palette: &Palette,
    id: &str,
    title: &str,
    add_contents: impl FnOnce(&mut Ui),
) {
    const GLIDE_SECONDS: f64 = 0.24;
    ui.add_space(34.0);
    let bounds_id = ui.id().with(("shelf-range", id));
    let (offset, reach) = ui
        .data(|data| data.get_temp::<(f32, f32)>(bounds_id))
        .unwrap_or_default();
    let mut direction = 0.0;
    ui.horizontal(|ui| {
        theme::title(ui, title, SECTION_SIZE, palette.text);
        if reach > 1.0 {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for (step, icon, enabled, tip) in [
                    (1.0, Icon::ChevronRight, offset < reach - 1.0, "Next"),
                    (-1.0, Icon::ChevronLeft, offset > 1.0, "Previous"),
                ] {
                    if ui
                        .add_enabled_ui(enabled, |ui| {
                            theme::icon_button(ui, icon, 17.0, palette.secondary, palette.text, tip)
                        })
                        .inner
                        .clicked()
                    {
                        direction = step;
                    }
                }
            });
        }
    });
    ui.add_space(12.0);
    let glide_id = bounds_id.with("glide");
    let time = ui.input(|input| input.time);
    let mut area = egui::ScrollArea::horizontal()
        .id_salt(id)
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden);
    if let Some((from, to, since)) = ui.data(|data| data.get_temp::<(f32, f32, f64)>(glide_id)) {
        let t = ((time - since) / GLIDE_SECONDS).clamp(0.0, 1.0) as f32;
        area = area.horizontal_scroll_offset(egui::lerp(from..=to, 1.0 - (1.0 - t).powi(3)));
        if t >= 1.0 {
            ui.data_mut(|data| data.remove::<(f32, f32, f64)>(glide_id));
        } else {
            ui.ctx().request_repaint();
        }
    }
    let output = area.show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = CARD_GAP;
            add_contents(ui);
        });
    });
    let view = output.inner_rect;
    let offset = output.state.offset.x;
    let reach = (output.content_size.x - view.width()).max(0.0);
    ui.data_mut(|data| data.insert_temp(bounds_id, (offset, reach)));
    if direction != 0.0 {
        let step = card_width(view.width()) + CARD_GAP;
        let page = (view.width() / step).round().max(1.0) * step;
        let to = (offset + direction * page).clamp(0.0, reach);
        ui.data_mut(|data| data.insert_temp(glide_id, (offset, to, time)));
        ui.ctx().request_repaint();
    }
}

/// A wrapping grid of cards.
pub fn grid(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui)) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::splat(CARD_GAP);
        add_contents(ui);
    });
}

pub fn loading_row(ui: &mut Ui, palette: &Palette) {
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        theme::spinner(ui, 18.0, palette.accent);
        theme::subtle(ui, palette, "Loading…");
    });
}

pub fn error_row(ui: &mut Ui, app: &mut App, message: &str, retry: Option<Page>) {
    let palette = app.palette;
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        theme::icon(ui, Icon::CircleAlert, 16.0, palette.danger);
        theme::text(ui, message, theme::regular(13.0), palette.secondary);
        if let Some(page) = retry
            && theme::soft_button(ui, &palette, Some(Icon::Refresh), "Retry", false).clicked()
        {
            app.actions.push(Action::Reload(page));
        }
    });
}

pub fn empty_state(ui: &mut Ui, palette: &Palette, icon: Icon, title: &str, body: &str) {
    ui.add_space(56.0);
    ui.vertical_centered(|ui| {
        theme::icon(ui, icon, 34.0, palette.accent);
        ui.add_space(14.0);
        theme::title(ui, title, 22.0, palette.text);
        ui.add_space(2.0);
        theme::text(ui, body, theme::regular(14.0), palette.secondary);
    });
}

pub enum SliderEvent {
    None,
    Dragging(f32),
    Committed(f32),
}

/// Whole notches the wheel turned over `response` since it was last asked,
/// with up being positive. Line-based mouse wheels report one event per
/// detent even when the OS expands that event into several scroll lines;
/// point-based trackpads and free-spinning wheels accumulate until they reach
/// the same fifty-point notch.
pub fn wheel_notches(ui: &Ui, response: &egui::Response) -> i32 {
    const NOTCH: f32 = 50.0;
    if !response.hovered() {
        return 0;
    }
    let (lines, points) = ui.input(|input| {
        let mut lines = 0.0f32;
        let mut points = 0.0f32;
        for event in &input.events {
            if let egui::Event::MouseWheel { unit, delta, .. } = event {
                match unit {
                    egui::MouseWheelUnit::Line | egui::MouseWheelUnit::Page => {
                        lines += if delta.y.abs() >= 1.0 {
                            delta.y.signum()
                        } else {
                            delta.y
                        };
                    }
                    egui::MouseWheelUnit::Point => points += delta.y,
                }
            }
        }
        (lines, points)
    });
    let id = response.id.with("wheel");
    let total = ui.data(|data| data.get_temp::<f32>(id)).unwrap_or(0.0) + points + lines * NOTCH;
    let notches = (total / NOTCH).trunc();
    ui.data_mut(|data| data.insert_temp(id, total - notches * NOTCH));
    notches as i32
}

pub enum SliderKind<'a> {
    /// a line that is drawn as the song goes by: a wave while it plays,
    /// lying flat while it rests.
    Seek {
        live: bool,
    },
    Volume,
    /// the volume as a row of bars, each standing as high as its part of
    /// the sound.
    Meter {
        levels: &'a [f32],
    },
}

pub const SLIDER_HEIGHT: f32 = 20.0;
pub const METER_HEIGHT: f32 = 40.0;

pub fn slider(
    ui: &mut Ui,
    palette: &Palette,
    id: egui::Id,
    value: f32,
    width: f32,
    kind: SliderKind<'_>,
) -> SliderEvent {
    let height = match kind {
        SliderKind::Meter { .. } => METER_HEIGHT,
        _ => SLIDER_HEIGHT,
    };
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click_and_drag());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let dragging_value = ui.data(|data| data.get_temp::<f32>(id));
    let pointer_value = response
        .interact_pointer_pos()
        .map(|pos| ((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0));
    let mut event = SliderEvent::None;
    // preview on press, before egui's click-or-drag movement threshold, and
    // keep following a held press.
    if (response.is_pointer_button_down_on() || response.drag_started() || response.dragged())
        && let Some(v) = pointer_value
    {
        ui.data_mut(|data| data.insert_temp(id, v));
        event = SliderEvent::Dragging(v);
    }
    if response.drag_stopped() {
        let v = dragging_value.or(pointer_value).unwrap_or(value);
        ui.data_mut(|data| data.remove::<f32>(id));
        event = SliderEvent::Committed(v);
    } else if response.clicked()
        && let Some(v) = pointer_value
    {
        ui.data_mut(|data| data.remove::<f32>(id));
        event = SliderEvent::Committed(v);
    }
    if !matches!(kind, SliderKind::Seek { .. }) {
        let notches = wheel_notches(ui, &response);
        if notches != 0 {
            event = SliderEvent::Committed((value + 0.05 * notches as f32).clamp(0.0, 1.0));
        }
    }
    let shown = match &event {
        SliderEvent::Dragging(v) => *v,
        SliderEvent::Committed(v) => *v,
        SliderEvent::None => dragging_value.unwrap_or(value),
    };
    if ui.is_rect_visible(rect) {
        let active = response.hovered() || response.dragged() || dragging_value.is_some();
        let swell = ui
            .ctx()
            .animate_bool_with_time(id.with("swell"), active, 0.12);
        let progress = shown.clamp(0.0, 1.0);
        let painter = ui.painter();
        match kind {
            SliderKind::Seek { live } => {
                let waving = ui
                    .ctx()
                    .animate_bool_with_time(id.with("waving"), live, 0.5);
                let height = 3.4 * waving + 0.8 * swell;
                let thickness = 3.0;
                let head = rect.left() + width * progress;
                let y = rect.center().y;
                let ahead = Rect::from_min_max(
                    pos2((head + 7.0).min(rect.right()), y - thickness / 2.0),
                    pos2(rect.right(), y + thickness / 2.0),
                );
                painter.rect_filled(ahead, thickness / 2.0, palette.accent.gamma_multiply(0.24));
                let played = head - 7.0 - rect.left();
                if played > 1.0 {
                    let steps = (played / 2.0).ceil() as usize;
                    let points = (0..=steps)
                        .map(|step| {
                            let along = played * step as f32 / steps as f32;
                            // it settles onto the line at either end.
                            let ease = (along.min(played - along) / 12.0).min(1.0);
                            let turn = along / 17.0 * std::f32::consts::TAU;
                            pos2(rect.left() + along, y + turn.sin() * height * ease)
                        })
                        .collect();
                    painter.add(egui::Shape::line(
                        points,
                        Stroke::new(thickness, palette.accent),
                    ));
                }
                let cursor = Rect::from_center_size(pos2(head, y), vec2(4.0, 15.0 + 3.0 * swell));
                painter.rect_filled(cursor, 2, palette.text);
            }
            SliderKind::Volume => {
                let thickness = 4.0 + 2.0 * swell;
                let mut bar = Rect::from_center_size(rect.center(), vec2(width, thickness));
                painter.rect_filled(bar, thickness / 2.0, palette.accent.gamma_multiply(0.24));
                bar.set_width(width * progress);
                painter.rect_filled(
                    bar,
                    thickness / 2.0,
                    palette.text.gamma_multiply(0.8 + 0.2 * swell),
                );
            }
            SliderKind::Meter { levels } => {
                let pitch = width / levels.len() as f32;
                let thick = (pitch * 0.5).clamp(2.0, 5.0);
                let rest = thick + 2.0 * swell;
                for (index, level) in levels.iter().enumerate() {
                    let x = rect.left() + pitch * (index as f32 + 0.5);
                    let tall = rest + (rect.height() - rest) * level;
                    let bar = Rect::from_center_size(pos2(x, rect.center().y), vec2(thick, tall));
                    // the bar the volume ends on is lit in part.
                    let lit = (progress * levels.len() as f32 - index as f32).clamp(0.0, 1.0);
                    let ink = palette.accent.gamma_multiply(egui::lerp(0.24..=1.0, lit));
                    painter.rect_filled(bar, thick / 2.0, ink);
                }
            }
        }
    }
    event
}

/// A row of choices in the shape of the navigation pill: the chosen one is
/// a raised chip. It wraps when a side sheet narrows the page.
pub fn tabs<T: PartialEq + Copy>(
    ui: &mut Ui,
    palette: &Palette,
    options: &[(T, &str)],
    current: T,
) -> Option<T> {
    let mut selected = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
        for (value, label) in options {
            let active = *value == current;
            let font = theme::semibold(14.0);
            let text = ui
                .painter()
                .layout_no_wrap((*label).into(), font, Color32::PLACEHOLDER);
            let (rect, response) =
                ui.allocate_exact_size(vec2(text.size().x + 30.0, 38.0), Sense::click());
            let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
            let ink = theme::chip(ui, palette, rect, &response, active);
            ui.painter()
                .galley(rect.center() - text.size() / 2.0, text, ink);
            if response.clicked() {
                selected = Some(*value);
            }
        }
    });
    selected
}

/// A text field with a leading search icon, on a tonal veil.
pub fn search_field(
    ui: &mut Ui,
    palette: &Palette,
    id: egui::Id,
    text: &mut String,
    hint: &str,
    width: f32,
) -> egui::Response {
    let height = 38.0;
    let radius = 19;
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let has_focus = ui.memory(|memory| memory.has_focus(id));
    let corner = CornerRadius::same(radius);
    let fill = if has_focus {
        palette.surface_hover
    } else {
        palette.surface
    };
    ui.painter().rect_filled(rect, corner, fill);
    if has_focus {
        ui.painter().rect_stroke(
            rect,
            corner,
            Stroke::new(1.5, palette.accent),
            egui::StrokeKind::Inside,
        );
    }
    let icon_rect =
        Rect::from_center_size(pos2(rect.left() + 20.0, rect.center().y), Vec2::splat(15.0));
    Icon::Search
        .image(palette.secondary, 15.0)
        .paint_at(ui, icon_rect);
    let field_rect = Rect::from_min_max(
        pos2(rect.left() + 38.0, rect.top() + 1.0),
        pos2(rect.right() - 32.0, rect.bottom() - 1.0),
    );
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(field_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    // A right-to-left query is shown in reading order. The caret keeps
    // egui's own idea of where it is: at the end of what was typed.
    let text_color = palette.text;
    let mut layouter = |ui: &egui::Ui, buffer: &dyn egui::TextBuffer, _wrap_width: f32| {
        let shown = crate::bidi::display_text(buffer.as_str()).into_owned();
        ui.painter()
            .layout_job(egui::text::LayoutJob::simple_singleline(
                shown,
                theme::regular(14.0),
                text_color,
            ))
    };
    let response = child.add(
        egui::TextEdit::singleline(text)
            .id(id)
            .hint_text(egui::RichText::new(hint).color(palette.dim))
            .font(theme::regular(14.0))
            .text_color(palette.text)
            .frame(egui::Frame::NONE)
            .desired_width(field_rect.width())
            .vertical_align(Align::Center)
            .layouter(&mut layouter),
    );
    if !text.is_empty() {
        let clear_rect = Rect::from_center_size(
            pos2(rect.right() - 19.0, rect.center().y),
            Vec2::splat(24.0),
        );
        let mut clear = ui.new_child(
            UiBuilder::new()
                .max_rect(clear_rect)
                .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
        );
        if theme::icon_button(
            &mut clear,
            Icon::X,
            13.0,
            palette.secondary,
            palette.text,
            "Clear",
        )
        .clicked()
        {
            text.clear();
            ui.memory_mut(|memory| memory.request_focus(id));
        }
    }
    response
}

/// A toggle drawn as a switch.
pub fn switch(ui: &mut Ui, palette: &Palette, on: &mut bool) -> egui::Response {
    let size = vec2(44.0, 26.0);
    let (rect, mut response) = ui.allocate_exact_size(size, Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    if ui.is_rect_visible(rect) {
        let t = ui.ctx().animate_bool(response.id, *on);
        let fill = egui::lerp(
            egui::Rgba::from(palette.surface_active)..=egui::Rgba::from(palette.accent),
            t,
        );
        ui.painter()
            .rect_filled(rect, rect.height() / 2.0, Color32::from(fill));
        let knob = pos2(
            egui::lerp(rect.left() + 13.0..=rect.right() - 13.0, t),
            rect.center().y,
        );
        ui.painter()
            .circle_filled(knob + vec2(0.0, 1.0), 11.0, Color32::from_black_alpha(40));
        ui.painter().circle_filled(knob, 11.0, Color32::WHITE);
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A titled group of settings on one soft sheet.
pub fn section(
    ui: &mut egui::Ui,
    palette: &Palette,
    title: &str,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    ui.add_space(26.0);
    theme::title(ui, title, SECTION_SIZE, palette.text);
    ui.add_space(12.0);
    egui::Frame::new()
        .fill(palette.surface)
        .corner_radius(CornerRadius::same(theme::RADIUS_PANE))
        .inner_margin(egui::Margin {
            left: 24,
            right: 24,
            top: 22,
            bottom: 12,
        })
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            add_contents(ui);
        });
}

/// A labelled row in a settings section.
pub fn setting_row(
    ui: &mut Ui,
    palette: &Palette,
    label: &str,
    description: &str,
    control: impl FnOnce(&mut Ui),
) {
    if ui.available_width() < 560.0 {
        theme::text(ui, label, theme::semibold(14.5), palette.text);
        if !description.is_empty() {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(description)
                        .font(theme::regular(13.5))
                        .color(palette.secondary),
                )
                .wrap(),
            );
        }
        ui.add_space(8.0);
        ui.horizontal_wrapped(control);
        ui.add_space(16.0);
        return;
    }
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            // A frame can arrive before the window has its size (a fullscreen
            // request on Wayland answers a frame late), so never go negative.
            ui.set_width((ui.available_width() - 260.0).max(0.0));
            theme::text(ui, label, theme::semibold(14.5), palette.text);
            if !description.is_empty() {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(description)
                            .font(theme::regular(13.5))
                            .color(palette.secondary),
                    )
                    .wrap(),
                );
            }
        });
        ui.with_layout(Layout::right_to_left(Align::Center), control);
    });
    ui.add_space(14.0);
}
