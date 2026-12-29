//! Widgets shared by every view: covers, cards, track rows, menus, sliders.

use egui::{
    Align, Color32, CornerRadius, Frame, Layout, Margin, Rect, Sense, Stroke, Ui, UiBuilder, Vec2,
    pos2, vec2,
};

use crate::api::models::*;
use crate::app::App;
use crate::i18n::{Locale, gettext, ngettext, pgettext};
use crate::model::{Action, Dialog, DragAlbum, DragEntry, DragTrack, Page, RowContext, RowPick};
use crate::theme::{self, Icon, Palette};
use crate::util;
use egui::emath::GuiRounding as _;
use fastframe_ui::{MenuItem, MenuUi};

use super::line::{Flow, Line};

pub const CARD_WIDTH: f32 = 172.0;
/// The cover inside a card, within its 12 point padding.
pub const CARD_ART: f32 = CARD_WIDTH - 24.0;
pub const CARD_GAP: f32 = 14.0;
pub const PAGE_PADDING: f32 = 24.0;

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
    paint_cover(ui, palette, url, rect, radius, fallback, None);
    rect
}

#[derive(Default)]
pub(super) struct CoverSources<'a> {
    pub requested: Option<&'a str>,
    pub previous: Option<&'a str>,
    pub softened: Option<&'a egui::TextureHandle>,
    pub thumbnail: Option<&'a str>,
    pub align_thumbnail: bool,
}

pub fn paint_cover(
    ui: &Ui,
    palette: &Palette,
    url: Option<&str>,
    rect: Rect,
    radius: f32,
    fallback: Icon,
    art: Option<&crate::images::ArtLoader>,
) {
    paint_cover_with_thumbnail(
        ui,
        palette,
        CoverSources {
            requested: url,
            ..Default::default()
        },
        rect,
        radius,
        fallback,
        art,
    );
}

pub(crate) fn set_album_drag(
    ctx: &egui::Context,
    response: &egui::Response,
    uri: &str,
    title: &str,
    image: Option<&str>,
) {
    if response.drag_started_by(egui::PointerButton::Primary) {
        egui::DragAndDrop::set_payload(
            ctx,
            DragAlbum {
                uri: uri.to_string(),
                title: title.to_string(),
                image: image.map(str::to_string),
            },
        );
    }
}

/// Paints the requested cover, keeping a softened thumbnail visible until it
/// is ready.
pub(super) fn paint_cover_with_thumbnail(
    ui: &Ui,
    palette: &Palette,
    sources: CoverSources<'_>,
    rect: Rect,
    radius: f32,
    fallback: Icon,
    art: Option<&crate::images::ArtLoader>,
) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    let corner = CornerRadius::same(radius.min(127.0) as u8);
    let at = |url| CoverAt { url, rect, corner };
    // A copy at this size, or while it is made, the nearest copy of the
    // same artwork already on the GPU.
    let loaded = sources.requested.is_some_and(|url| {
        paint_cover_url(ui, at(url), art, false) || paint_nearest_copy(ui, at(url), art)
    }) || sources
        .previous
        .is_some_and(|url| paint_ready_cover_url(ui, at(url), art))
        || sources.softened.is_some_and(|texture| {
            paint_cover_texture(
                ui,
                egui::load::SizedTexture::from_handle(texture),
                rect,
                corner,
                sources.align_thumbnail,
            );
            true
        })
        || sources
            .thumbnail
            .is_some_and(|url| paint_cover_url(ui, at(url), art, sources.align_thumbnail));
    if !loaded {
        let painter = ui.painter();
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
        let icon_size = (rect.width() * 0.42).clamp(12.0, 64.0);
        theme::paint_icon(ui, fallback, rect, icon_size, palette.dim);
    }
}

/// A cover to paint: its artwork, where it goes, and its corners.
#[derive(Clone, Copy)]
struct CoverAt<'a> {
    url: &'a str,
    rect: Rect,
    corner: CornerRadius,
}

/// Paints `cover`'s artwork only if it needs no wait on the network: a
/// copy made from bytes already loaded, or one already on the GPU.
fn paint_ready_cover_url(
    ui: &Ui,
    cover: CoverAt<'_>,
    art: Option<&crate::images::ArtLoader>,
) -> bool {
    art.is_some_and(|art| art.is_ready(cover.url)) && paint_cover_url(ui, cover, art, false)
        || paint_nearest_copy(ui, cover, art)
}

/// The size of the copy of a cover drawn at `rect`.
fn cover_copy_pixels(ui: &Ui, rect: Rect) -> u32 {
    crate::images::cover_pixels(rect.width().max(rect.height()) * ui.ctx().pixels_per_point())
}

/// Paints the copy of `cover`'s artwork already on the GPU that is nearest
/// the size it is drawn at, without asking for one to be made. The artwork
/// loader's bytes may be on their way back from the disk for another size
/// meanwhile; the copy is the texture egui already holds.
fn paint_nearest_copy(ui: &Ui, cover: CoverAt<'_>, art: Option<&crate::images::ArtLoader>) -> bool {
    let Some(texture) = art.and_then(|art| nearest_copy(ui, cover.url, cover.rect.size(), art))
    else {
        return false;
    };
    paint_cover_texture(ui, texture, cover.rect, cover.corner, false);
    true
}

/// The copy [`paint_nearest_copy`] paints for a cover `size` points wide.
fn nearest_copy(
    ui: &Ui,
    url: &str,
    size: Vec2,
    art: &crate::images::ArtLoader,
) -> Option<egui::load::SizedTexture> {
    let rect = Rect::from_min_size(pos2(0.0, 0.0), size);
    let uri = art.nearest_copy(url, cover_copy_pixels(ui, rect))?;
    let image = egui::Image::new(uri.as_str())
        .texture_options(crate::images::COVER_TEXTURE)
        .show_loading_spinner(false);
    let Ok(egui::load::TexturePoll::Ready { texture }) = image.load_for_size(ui.ctx(), size) else {
        return None;
    };
    art.touch(url);
    let [width, height] = [texture.size.x, texture.size.y].map(|side| side.round() as usize);
    art.note_texture(url, &uri, width, height);
    Some(texture)
}

/// How long after it was last the playing song's the last song's cover may
/// stand in for the next one's: long enough for a cover to load, short enough
/// that one which cannot be had, or a song after a gap, shows the placeholder.
const PLAYING_COVER_HOLD: f64 = 2.0;

/// The playing song's cover last shown whole in one place, and the input
/// time it was last the one asked for there.
#[derive(Clone)]
struct ShownCover {
    url: std::sync::Arc<str>,
    seen: f64,
}

/// The cover that stands in for `url`'s while it loads: the last one shown,
/// if it was another song's and it was the one asked for a moment ago.
fn stand_in(
    shown: Option<&ShownCover>,
    url: Option<&str>,
    now: f64,
) -> Option<std::sync::Arc<str>> {
    let shown = shown?;
    (url.is_some_and(|url| *shown.url != *url) && now - shown.seen < PLAYING_COVER_HOLD)
        .then(|| std::sync::Arc::clone(&shown.url))
}

/// Paints the playing song's cover. A new song's cover still being made
/// keeps the last song's in its place for a moment, so a change of song
/// does not pass through the placeholder. `key` tells apart the places that
/// show it.
pub fn playing_cover(
    ui: &Ui,
    palette: &Palette,
    art: &crate::images::ArtLoader,
    key: &str,
    url: Option<&str>,
    rect: Rect,
    radius: f32,
) {
    let id = egui::Id::unique(("playing-cover", key));
    let now = ui.input(|input| input.time);
    let shown = ui.ctx().data(|data| data.get_temp::<ShownCover>(id));
    let previous = stand_in(shown.as_ref(), url, now);
    paint_cover_with_thumbnail(
        ui,
        palette,
        CoverSources {
            requested: url,
            previous: previous.as_deref(),
            ..Default::default()
        },
        rect,
        radius,
        Icon::Music,
        Some(art),
    );
    // Remembered while its own cover has a copy, from the frame it shows.
    if let Some(url) = url
        && art.has_copy(url)
    {
        let url = match shown {
            Some(shown) if *shown.url == *url => shown.url,
            _ => std::sync::Arc::from(url),
        };
        ui.ctx()
            .data_mut(|data| data.insert_temp(id, ShownCover { url, seen: now }));
    }
}

/// What the place `id` kept on the last frame it drew, `None` once a frame
/// has passed without it: a view opened again starts afresh.
pub(super) fn kept<T: Clone + Send + Sync + 'static>(ui: &Ui, id: egui::Id) -> Option<T> {
    let frame = ui.ctx().cumulative_frame_nr();
    ui.ctx()
        .data(|data| data.get_temp::<(u64, T)>(id))
        .filter(|(seen, _)| seen + 1 >= frame)
        .map(|(_, value)| value)
}

/// Keeps `value` for the place `id` until its next frame.
pub(super) fn keep<T: Clone + Send + Sync + 'static>(ui: &Ui, id: egui::Id, value: T) {
    let frame = ui.ctx().cumulative_frame_nr();
    ui.ctx()
        .data_mut(|data| data.insert_temp(id, (frame, value)));
}

/// How far a change that began at the input time `since` has come after
/// `seconds` at most, from 0 to 1 and slowing towards its end. Asks for the
/// next frame until it is over.
pub(super) fn eased_since(ui: &Ui, since: f64, seconds: f32) -> f32 {
    let elapsed = (ui.input(|input| input.time) - since) as f32;
    let seconds = crate::motion::seconds(ui.ctx(), seconds);
    if elapsed >= seconds {
        return 1.0;
    }
    ui.ctx().request_repaint();
    egui::emath::easing::cubic_out((elapsed / seconds).clamp(0.0, 1.0))
}

/// How long a new song's cover takes to fade in over the last one in full
/// screen, in seconds.
const COVER_FADE: f32 = 0.5;

/// How many covers fade over one another at once, when songs are skipped
/// faster than that. A further one waits until the lowest is covered, since
/// taking a cover away before that would show.
const COVER_LAYERS: usize = 4;

/// A cover in one place in full screen, which fades in over the ones before
/// it since `since`, from `drift` points to the right.
#[derive(Clone)]
struct CoverLayer {
    cover: ShownCover,
    song: egui::Id,
    since: f64,
    drift: f32,
}

/// Where a cover in full screen goes. `key` tells the places apart.
pub(super) struct FullscreenCover<'a> {
    pub key: &'a str,
    /// The song it belongs to: another size of its cover does not fade in.
    pub song: egui::Id,
    /// Where it is now, perhaps on its way to another place and size.
    pub rect: Rect,
    /// The size it ends at, whose copy it is drawn from all along, so none
    /// is made for a size between.
    pub resting: Vec2,
    pub radius: f32,
    /// How far to the right a new song's cover sets out, negative for the
    /// left. Taken when it does, so it cannot change sides on the way.
    pub drift: f32,
}

/// Paints the playing song's cover in full screen, as [`playing_cover`]
/// does, but a new song's cover drifts and fades in over the last one once
/// it has a copy. A further song during a fade comes in over it at once, up
/// to [`COVER_LAYERS`].
pub(super) fn fullscreen_cover(
    ui: &Ui,
    art: &crate::images::ArtLoader,
    url: Option<&str>,
    place: FullscreenCover<'_>,
) {
    let FullscreenCover {
        key,
        song,
        rect,
        resting,
        radius,
        drift,
    } = place;
    let id = egui::Id::unique(("fullscreen-cover", key));
    let now = ui.input(|input| input.time);
    let corner = CornerRadius::same(radius.min(127.0) as u8);
    let nearest = |url: &str| nearest_copy(ui, url, resting, art);
    // Asked for on every frame, so it loads while another fade still runs.
    let requested =
        url.and_then(|url| cover_copy(ui, url, resting, Some(art)).or_else(|| nearest(url)));
    // A cover no longer asked for is painted only from what is already here.
    // One that is not from the network has no scaled copies to look among.
    let ready = |url: &str| {
        (art.is_ready(url) || !url.starts_with("http"))
            .then(|| cover_copy(ui, url, resting, Some(art)))
            .flatten()
            .or_else(|| nearest(url))
    };

    let mut layers = url
        .and_then(|_| kept::<Vec<CoverLayer>>(ui, id))
        .unwrap_or_default();
    let progress = |layer: &CoverLayer| eased_since(ui, layer.since, COVER_FADE);
    // Nothing shows from beneath a cover that is whole.
    let drop_covered = |layers: &mut Vec<CoverLayer>| {
        if let Some(whole) = layers.iter().rposition(|layer| progress(layer) >= 1.0) {
            layers.drain(..whole);
        }
    };
    drop_covered(&mut layers);
    if let Some(url) = url
        && requested.is_some()
    {
        let full = layers.len() == COVER_LAYERS;
        match layers.last_mut() {
            Some(top) if *top.cover.url == *url => {
                top.cover.seen = now;
                top.song = song;
            }
            Some(_) if full => {}
            top => {
                let last = top.filter(|top| top.song != song);
                let fades = stand_in(last.map(|top| &top.cover), Some(url), now).is_some();
                if !fades {
                    layers.clear();
                }
                layers.push(CoverLayer {
                    cover: ShownCover {
                        url: std::sync::Arc::from(url),
                        seen: now,
                    },
                    song,
                    since: if fades { now } else { f64::NEG_INFINITY },
                    drift,
                });
            }
        }
    }

    // With less motion the new cover is whole already.
    drop_covered(&mut layers);

    let mut painted = false;
    let current = |layer: &CoverLayer| url == Some(&*layer.cover.url);
    // The last cover holds its place while the next one loads, for a moment
    // or until its own fade ends.
    let holds = layers.last().is_some_and(|top| {
        current(top) || layers.len() > 1 || stand_in(Some(&top.cover), url, now).is_some()
    });
    for (index, layer) in layers.iter().enumerate().filter(|_| holds) {
        let texture = if current(layer) {
            requested
        } else {
            ready(&layer.cover.url)
        };
        let Some(texture) = texture else { continue };
        // The lowest one is whole, so what is behind never shows through.
        let progress = if index == 0 { 1.0 } else { progress(layer) };
        let offset = vec2(layer.drift * (1.0 - progress), 0.0);
        fitted_cover(texture, rect, corner, false)
            .tint(Color32::WHITE.gamma_multiply(progress))
            .paint_at(ui, rect.translate(offset));
        painted = true;
    }
    if !painted {
        paint_cover_with_thumbnail(
            ui,
            &Palette::dark(),
            CoverSources::default(),
            rect,
            radius,
            Icon::Music,
            Some(art),
        );
    }
    keep(ui, id, layers);
}

/// Paints `cover`'s artwork from a copy scaled on the CPU to the pixels it
/// covers, so the GPU holds no more than the screen shows and fine detail
/// survives. Artwork that is not fetched over the network is drawn as it is.
fn paint_cover_url(
    ui: &Ui,
    cover: CoverAt<'_>,
    art: Option<&crate::images::ArtLoader>,
    shift_thumbnail: bool,
) -> bool {
    let CoverAt { rect, corner, .. } = cover;
    let Some(texture) = cover_copy(ui, cover.url, rect.size(), art) else {
        return false;
    };
    paint_cover_texture(ui, texture, rect, corner, shift_thumbnail);
    true
}

/// The copy of `url`'s artwork for a cover `size` points wide, asking for
/// it to be fetched and made when egui has none yet.
fn cover_copy(
    ui: &Ui,
    url: &str,
    size: Vec2,
    art: Option<&crate::images::ArtLoader>,
) -> Option<egui::load::SizedTexture> {
    if let Some(art) = art {
        art.touch(url);
    }
    let rect = Rect::from_min_size(pos2(0.0, 0.0), size);
    let scaled = (url.starts_with("https://") || url.starts_with("http://"))
        .then(|| crate::images::scaled_uri(url, cover_copy_pixels(ui, rect)));
    let uri = scaled.as_deref().unwrap_or(url);
    let image = egui::Image::new(uri)
        .texture_options(crate::images::COVER_TEXTURE)
        .show_loading_spinner(false);
    let Ok(egui::load::TexturePoll::Ready { texture }) = image.load_for_size(ui.ctx(), size) else {
        return None;
    };
    match art {
        Some(art) => {
            let [width, height] =
                [texture.size.x, texture.size.y].map(|side| side.round() as usize);
            // Only on the frame this copy's texture first appears: the same
            // artwork can be wanted at another size, a row's and a page
            // header's, and releasing the bytes on every frame of the one
            // already made would snatch them from the other each time they
            // came back from the disk, so it never got made.
            if art.note_texture(url, uri, width, height) {
                art.release_bytes(url);
                crate::images::forget_decoded(ui.ctx(), uri);
            }
        }
        // Nothing tracks this cover's copies, so let go of the decoded one
        // as soon as egui holds the texture.
        None => crate::images::forget_decoded(ui.ctx(), uri),
    }
    Some(texture)
}

fn paint_cover_texture(
    ui: &Ui,
    texture: egui::load::SizedTexture,
    rect: Rect,
    corner: CornerRadius,
    shift_thumbnail: bool,
) {
    fitted_cover(texture, rect, corner, shift_thumbnail).paint_at(ui, rect);
}

/// `texture` cropped to the shape of `rect`, its corners rounded.
fn fitted_cover(
    texture: egui::load::SizedTexture,
    rect: Rect,
    corner: CornerRadius,
    shift_thumbnail: bool,
) -> egui::Image<'static> {
    let image_aspect = texture.size.x / texture.size.y;
    let rect_aspect = rect.width() / rect.height();
    let mut uv = if image_aspect > rect_aspect {
        let visible_width = rect_aspect / image_aspect;
        let inset = (1.0 - visible_width) / 2.0;
        Rect::from_min_max(pos2(inset, 0.0), pos2(1.0 - inset, 1.0))
    } else {
        let visible_height = image_aspect / rect_aspect;
        let inset = (1.0 - visible_height) / 2.0;
        Rect::from_min_max(pos2(0.0, inset), pos2(1.0, 1.0 - inset))
    };
    if shift_thumbnail {
        // Spotify's larger rendition lands about one thumbnail texel down
        // and right. Crop the preview's last row and column so it starts in
        // that same position and holds still when the full cover replaces it.
        uv.max -= uv.size() / 64.0;
    }
    egui::Image::new(texture).uv(uv).corner_radius(corner)
}

/// A soft drop shadow under a cover or card.
pub fn paint_shadow(ui: &Ui, palette: &Palette, rect: Rect, radius: f32) {
    if !palette.dark {
        return;
    }
    let shadow = egui::epaint::Shadow {
        offset: [0, 10],
        blur: 28,
        spread: 0,
        color: Color32::from_black_alpha(120),
    };
    ui.painter()
        .add(shadow.as_shape(rect, CornerRadius::same(radius as u8)));
}

/// Fills `rect` with a vertical gradient from `top` to `bottom`.
pub fn paint_vertical_gradient(ui: &Ui, rect: Rect, top: Color32, bottom: Color32) {
    ui.painter().add(vertical_gradient(rect, top, bottom));
}

/// A gradient shape whose bounds can be set after laying out its content.
pub fn vertical_gradient(rect: Rect, top: Color32, bottom: Color32) -> egui::Shape {
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), top);
    mesh.colored_vertex(rect.right_top(), top);
    mesh.colored_vertex(rect.right_bottom(), bottom);
    mesh.colored_vertex(rect.left_bottom(), bottom);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    egui::Shape::mesh(mesh)
}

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
    let (first, last) = laid_out_rows(clip, start_y, count, row_height);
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

/// The rows [`virtual_rows`] lays out, as a range's start and end: those
/// that meet `clip`, with a neighbour on either side so Tab can focus it
/// and scroll it in.
fn laid_out_rows(clip: Rect, start_y: f32, count: usize, row_height: f32) -> (usize, usize) {
    let first = (((clip.top() - start_y) / row_height).floor().max(0.0) as usize)
        .min(count)
        .saturating_sub(1);
    let last = (((clip.bottom() - start_y) / row_height).ceil().max(0.0) as usize + 1).min(count);
    (first, last)
}

/// The rows wholly inside `clip`, as a range's start and end. A row's
/// cover lies within the row, so the list paints, and so asks for, the
/// cover of every one of them. A row only partly on screen, or one
/// [`laid_out_rows`] adds for Tab, may have its cover outside the clip,
/// where nothing asks for it.
fn whole_rows(clip: Rect, start_y: f32, count: usize, row_height: f32) -> (usize, usize) {
    let row = |y: f32| ((y - start_y) / row_height).max(0.0);
    let first = (row(clip.top()).ceil() as usize).min(count);
    let last = (row(clip.bottom()).floor() as usize).clamp(first, count);
    (first, last)
}

/// How far past the rows on screen song covers are fetched and made, in
/// heights of the visible list each way.
const COVERS_AHEAD: f32 = 2.0;

/// The same reach for card grids, whose covers are larger and many to a
/// row.
const CARDS_AHEAD: f32 = 1.0;

/// Fetches and makes the covers of the songs within two screens above and
/// below those [`virtual_rows`] lays out, so a song scrolled into view
/// shows its cover at once instead of a placeholder. Call it just before
/// `virtual_rows`, with the same row count and height; `item` gives the
/// song in a row, if it is loaded.
///
/// The rows wholly on screen come first: nothing further is asked for until
/// their own covers have arrived, and each of them is asked for again after
/// these in the frame, so the cover scaler, which makes the copies asked
/// for last first, keeps them ahead. The nearest rows ahead are asked for
/// last for the same reason. Rows only partly on screen are among the
/// nearest, so their covers are asked for whether or not they show.
pub fn warm_row_covers<'a>(
    ui: &Ui,
    app: &App,
    count: usize,
    row_height: f32,
    compact: bool,
    item: impl Fn(usize) -> Option<&'a PlayableItem>,
) {
    let size = row_cover_size(compact);
    let pixels = app.art_px(size);
    let url = |row: usize| item(row).and_then(|item| app.item_image(item, pixels));
    warm_covers(ui, app, (count, 1), row_height, COVERS_AHEAD, size, url);
}

/// Fetches and makes the covers of the cards within a screen above and
/// below those [`virtual_wrapped_cards`] lays out, by the same rules as
/// [`warm_row_covers`]. Call it just before `virtual_wrapped_cards`, with
/// the same card count and height; `url` gives the cover of a card.
pub fn warm_card_covers(
    ui: &Ui,
    app: &App,
    count: usize,
    card_height: f32,
    url: impl Fn(usize) -> Option<String>,
) {
    let columns = grid_columns(ui.available_width());
    let url = |index: usize| if index < count { url(index) } else { None };
    let rows = (count.div_ceil(columns), columns);
    warm_covers(
        ui,
        app,
        rows,
        card_height + CARD_GAP,
        CARDS_AHEAD,
        CARD_ART,
        url,
    );
}

/// Fetches and makes the covers `screens` heights of the visible list above
/// and below the rows on screen, `size` points wide. `rows` is the count of
/// rows and how many covers each holds; `url` gives a cover by its index.
/// Nothing is fetched on a metered connection.
fn warm_covers(
    ui: &Ui,
    app: &App,
    (count, per_row): (usize, usize),
    row_height: f32,
    screens: f32,
    size: f32,
    url: impl Fn(usize) -> Option<String>,
) {
    if count == 0 || per_row == 0 || row_height <= 0.0 || app.metered() {
        return;
    }
    let clip = ui.clip_rect();
    let start_y = ui.cursor().top();
    let art = app.backend.art();
    let (first, last) = whole_rows(clip, start_y, count, row_height);
    let settled = (first * per_row..last * per_row)
        .filter_map(&url)
        .all(|cover| art.is_settled(&cover));
    if !settled {
        return;
    }
    let reach = clip.height() * screens;
    let rows_at = |shift: f32| {
        let clip = clip.translate(vec2(0.0, shift));
        laid_out_rows(clip, start_y, count, row_height)
    };
    let (above, below) = (rows_at(-reach).0, rows_at(reach).1);
    for row in rows_ahead(first, last, above, below) {
        for index in row * per_row..(row + 1) * per_row {
            if let Some(url) = url(index) {
                cover_copy(ui, &url, Vec2::splat(size), Some(art));
            }
        }
    }
}

/// The rows within `above..below` but outside `first..last` whose covers
/// are fetched ahead, the farthest first, so the nearest are asked for last
/// and made first.
fn rows_ahead(
    first: usize,
    last: usize,
    above: usize,
    below: usize,
) -> impl Iterator<Item = usize> {
    let farthest = first.saturating_sub(above).max(below.saturating_sub(last));
    (1..=farthest).rev().flat_map(move |distance| {
        let up = first.checked_sub(distance).filter(|row| *row >= above);
        let down = Some(last + distance - 1).filter(|row| *row < below);
        up.into_iter().chain(down)
    })
}

/// The side of a song row's cover.
fn row_cover_size(compact: bool) -> f32 {
    if compact { 36.0 } else { 40.0 }
}

/// A wrapping grid of cards, laid out row by row so only visible cards are
/// measured and painted.
pub fn virtual_wrapped_cards(
    ui: &mut Ui,
    count: usize,
    card_height: f32,
    mut card: impl FnMut(&mut Ui, usize),
) {
    if count == 0 {
        return;
    }
    let spacing = CARD_GAP / 2.0;
    let row_width = ui.available_width().max(CARD_WIDTH);
    let cards_per_row = grid_columns(row_width);
    let row_count = count.div_ceil(cards_per_row);
    // CARD_GAP is already in the row height. Do not also inherit item_spacing.y.
    let previous_spacing = ui.spacing().item_spacing;
    ui.spacing_mut().item_spacing.y = 0.0;
    let grid_id = ui.unique_id().with("virtual-card");
    virtual_rows(ui, row_count, card_height + CARD_GAP, |ui, row| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(spacing, CARD_GAP);
            let start = row * cards_per_row;
            let end = (start + cards_per_row).min(count);
            for index in start..end {
                ui.scope_builder(UiBuilder::new().scope_id(grid_id.with(index)), |ui| {
                    card(ui, index);
                });
            }
        });
        ui.allocate_space(vec2(row_width, CARD_GAP));
    });
    ui.spacing_mut().item_spacing = previous_spacing;
}

/// How many cards a row of [`virtual_wrapped_cards`] `width` points wide
/// holds.
fn grid_columns(width: f32) -> usize {
    let spacing = CARD_GAP / 2.0;
    let width = width.max(CARD_WIDTH);
    ((width + spacing) / (CARD_WIDTH + spacing))
        .floor()
        .max(1.0) as usize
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

/// One entry in a popup menu: a fastframe-ui menu row. Closes the menu
/// when chosen.
pub fn menu_item(ui: &mut MenuUi<'_>, palette: &Palette, icon: Option<Icon>, label: &str) -> bool {
    menu_item_enabled(ui, palette, icon, label, true)
}

pub fn menu_item_enabled(
    ui: &mut MenuUi<'_>,
    palette: &Palette,
    icon: Option<Icon>,
    label: &str,
    enabled: bool,
) -> bool {
    let mut item = MenuItem::new(label).disabled(!enabled);
    if let Some(icon) = icon {
        item = item.icon(icon.image(palette.secondary, 16.0));
    }
    ui.add(item).clicked() && enabled
}

/// One entry in a popup menu that opens a child submenu.
pub fn menu_submenu<R>(
    ui: &mut MenuUi<'_>,
    palette: &Palette,
    icon: Option<Icon>,
    label: &str,
    add_contents: impl FnOnce(&mut MenuUi<'_>) -> R,
) -> Option<R> {
    let mut item = MenuItem::new(label);
    if let Some(icon) = icon {
        item = item.icon(icon.image(palette.secondary, 16.0));
    }
    ui.submenu(item, add_contents).inner
}

pub fn menu_separator(ui: &mut MenuUi<'_>, _palette: &Palette) {
    ui.separator();
}

/// Draws `add` in a fastframe-ui menu that is already open, for tests
/// that read or click a menu's rows without opening it from a control.
#[cfg(any(test, feature = "demo"))]
pub fn open_menu<R>(ui: &mut Ui, add: impl FnOnce(&mut MenuUi<'_>) -> R) -> Option<R> {
    let trigger = ui.allocate_response(vec2(1.0, 1.0), Sense::click());
    fastframe_ui::Menu::new()
        .id(egui::Id::unique("spotifast-test-menu"))
        .default_open(true)
        .show(&trigger, add)
}

/// A submenu that holds a field to type in, with its contents in the
/// submenu's own `Ui`: a click inside it focuses the field or scrolls its
/// list instead of closing the menu.
fn menu_submenu_with_field<R>(
    ui: &mut MenuUi<'_>,
    palette: &Palette,
    icon: Option<Icon>,
    label: &str,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> Option<R> {
    menu_submenu(ui, palette, icon, label, |menu| add_contents(menu.ui()))
}

/// A row of a list drawn inside a menu but outside fastframe-ui's rows
/// (the playlist picker's scrolling, filterable list), in the menu's
/// geometry. Closes the menu when chosen.
pub fn picker_item(ui: &mut Ui, palette: &Palette, icon: Option<Icon>, label: &str) -> bool {
    menu_item_response(ui, palette, icon, label, true, false).1
}

/// The line between groups of [`picker_item`]s.
pub fn picker_separator(ui: &mut Ui, palette: &Palette) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 9.0), Sense::hover());
    ui.painter().hline(
        rect.x_range().shrink(6.0),
        rect.center().y,
        Stroke::new(1.0, palette.outline),
    );
}

/// A menu item that may be highlighted as the keyboard's choice, as the
/// pointer would highlight it. Returns its response and whether it was
/// clicked.
fn menu_item_response(
    ui: &mut Ui,
    palette: &Palette,
    icon: Option<Icon>,
    label: &str,
    enabled: bool,
    highlighted: bool,
) -> (egui::Response, bool) {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(
        vec2(width, 28.0),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    if ui.is_rect_visible(rect) {
        if (response.hovered() || highlighted) && enabled {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(6), palette.surface_hover);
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
    response.widget_info(|| {
        let mut info =
            egui::WidgetInfo::labeled(egui::Role::Button, enabled && ui.is_enabled(), label);
        if highlighted {
            info.selected = Some(true);
        }
        info
    });
    theme::focus_ring(ui, &response);
    if enabled {
        crate::autoscroll::row(ui, &response);
    }
    let clicked = enabled && response.clicked();
    if clicked {
        ui.close();
    }
    (response, clicked)
}

/// The frame of a popup that is not a menu (the device picker's panel),
/// in the menus' colours.
pub fn menu_frame(palette: &Palette) -> egui::Frame {
    egui::Frame::new()
        .fill(palette.overlay)
        .stroke(Stroke::new(1.0, palette.outline))
        .corner_radius(CornerRadius::same(theme::RADIUS))
        .inner_margin(egui::Margin::same(6))
        .shadow(egui::epaint::Shadow {
            offset: [0, 6],
            blur: 20,
            spread: 0,
            color: palette.shadow,
        })
}

/// Context menu for actions on selected tracks.
///
/// Tracks stay in table order rather than selection order.
pub fn picked_menu(
    ui: &mut MenuUi<'_>,
    app: &mut App,
    songs: &[PlayableItem],
    positions: &[u32],
    editable_playlist: Option<&(String, Option<String>)>,
) {
    let palette = app.palette;
    let locale = app.locale;
    ui.ui().set_min_width(220.0);
    ui.ui().set_max_width(300.0);
    let count = songs.len();
    let uris: Vec<String> = songs.iter().map(|item| item.uri().to_string()).collect();
    ui.label(
        ngettext(
            locale,
            // Translators: Keep {count} exactly as written. It becomes the number of selected songs.
            "{count} song",
            "{count} songs",
            count as u32,
        )
        .replace("{count}", &count.to_string()),
    );
    menu_separator(ui, &palette);
    // Local files queue only on this computer's player (#1002); the
    // others in the selection still go.
    let queueable = songs.iter().any(|item| app.can_queue(item.uri()));
    if menu_item_enabled(
        ui,
        &palette,
        Some(Icon::SkipForward),
        &gettext(locale, "Play next"),
        app.queue_locally_reorderable() && queueable,
    ) {
        app.actions.push(Action::PlayNext {
            items: songs.to_vec(),
        });
    }
    if menu_item_enabled(
        ui,
        &palette,
        Some(Icon::ListEnd),
        &gettext(locale, "Add to queue"),
        queueable,
    ) {
        app.actions.push(Action::QueueMany {
            songs: songs
                .iter()
                .map(|item| (item.uri().to_string(), item.name().to_string()))
                .collect(),
        });
    }
    // Set one explicit saved state for the full selection.
    let all_saved = uris.iter().all(|uri| app.is_saved(uri).unwrap_or(false));
    let (icon, text) = if all_saved {
        (
            Icon::HeartFilled,
            gettext(locale, "Remove from Liked Songs"),
        )
    } else {
        (Icon::Heart, gettext(locale, "Save to Liked Songs"))
    };
    if menu_item(ui, &palette, Some(icon), &text) {
        app.actions.push(Action::SetSavedMany {
            uris: uris.clone(),
            saved: !all_saved,
        });
    }
    // One entry covers the whole selection on both the unsorted context and
    // a sorted or filtered view. The caller only passes a playlist when
    // every picked row shares it.
    if let Some((playlist_id, _)) = editable_playlist
        && menu_item(
            ui,
            &palette,
            Some(Icon::Minus),
            &gettext(locale, "Remove from this playlist"),
        )
    {
        app.actions.push(Action::RemoveFromPlaylist {
            playlist_id: playlist_id.clone(),
            uris: uris.clone(),
            positions: positions.to_vec(),
        });
    }
    add_to_playlist_menu(ui, app, songs);
}

fn add_to_playlist_menu(ui: &mut MenuUi<'_>, app: &mut App, items: &[PlayableItem]) {
    let query_id = ui.ui().make_persistent_id("add-to-playlist-query");
    let palette = app.palette;
    let opened = menu_submenu_with_field(
        ui,
        &palette,
        Some(Icon::ListPlus),
        &gettext(app.locale, "Add to playlist"),
        |ui| {
            let frame = ui.ctx().cumulative_frame_nr();
            let previous = ui
                .data(|data| data.get_temp::<(u64, String)>(query_id))
                .filter(|(last_frame, _)| frame.saturating_sub(*last_frame) <= 1);
            let fresh = previous.is_none();
            let mut query = previous.map(|(_, query)| query).unwrap_or_default();
            let field = playlist_picker(ui, app, items, &mut query, None);
            if fresh {
                field.request_focus();
            }
            ui.data_mut(|data| data.insert_temp(query_id, (frame, query)));
        },
    );
    if opened.is_none() {
        ui.ui()
            .data_mut(|data| data.remove::<(u64, String)>(query_id));
    }
}

/// The heart's choices while its menu is open: whether the playing song
/// stays in Liked Songs and which playlists should hold it. Nothing changes
/// until Done.
#[derive(Clone)]
pub(crate) struct PlaylistChecks {
    /// The song the menu opened for.
    pub uri: String,
    pub liked: bool,
    /// The playlists known to hold the song when the menu opened.
    holding: std::collections::BTreeSet<String>,
    /// The playlists not read far enough to tell. Done never takes the song
    /// out of one, and adding to one first looks for it there.
    unread: std::collections::BTreeSet<String>,
    chosen: std::collections::BTreeSet<String>,
}

/// The mark at the end of a checklist row.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Mark {
    Checked,
    Unchecked,
    /// Unchecked, though the playlist may already hold the song.
    Unknown,
}

impl PlaylistChecks {
    /// A liked song, with a check on each playlist known to hold it.
    pub(crate) fn new(app: &App, item: &PlayableItem) -> Self {
        let mut holding = std::collections::BTreeSet::new();
        let mut unread = std::collections::BTreeSet::new();
        for (id, _) in app.editable_playlists() {
            match app.local_playlist_duplicates(&id, std::slice::from_ref(item)) {
                Some(found) if found.is_empty() => {}
                Some(_) => {
                    holding.insert(id);
                }
                None => {
                    unread.insert(id);
                }
            }
        }
        Self {
            uri: item.uri().to_string(),
            liked: true,
            chosen: holding.clone(),
            holding,
            unread,
        }
    }

    /// Whether some playlist is not read far enough to tell.
    pub(crate) fn has_unread(&self) -> bool {
        !self.unread.is_empty()
    }

    /// Takes in what has been learned of the unread playlists since. One
    /// found to hold the song is checked, also when the listener had just
    /// checked it themselves: it is not added again.
    pub(crate) fn learn(&mut self, app: &App) {
        let uri = &self.uri;
        let (holding, chosen) = (&mut self.holding, &mut self.chosen);
        self.unread.retain(|id| match app.playlist_holds(id, uri) {
            Some(holds) => {
                if holds {
                    holding.insert(id.clone());
                    chosen.insert(id.clone());
                }
                false
            }
            None => true,
        });
    }

    pub(crate) fn mark(&self, id: &str) -> Mark {
        if self.chosen.contains(id) {
            Mark::Checked
        } else if self.unread.contains(id) {
            Mark::Unknown
        } else {
            Mark::Unchecked
        }
    }

    fn toggle(&mut self, id: &str) {
        if !self.chosen.remove(id) {
            self.chosen.insert(id.to_string());
        }
    }

    /// What Done asks of the playlists, as one action: `item` added to each
    /// newly checked one and taken out of each unchecked one that held it.
    /// None when no playlist changes.
    pub(crate) fn changes(&self, app: &App, item: &PlayableItem) -> Option<Action> {
        let mut add = Vec::new();
        let mut remove = Vec::new();
        for (id, name) in app.editable_playlists() {
            match (self.holding.contains(&id), self.chosen.contains(&id)) {
                (false, true) => add.push((id, name)),
                (true, false) => remove.push(id),
                _ => {}
            }
        }
        if add.is_empty() && remove.is_empty() {
            return None;
        }
        Some(Action::UpdatePlaylists {
            item: Box::new(item.clone()),
            add,
            remove,
        })
    }
}

/// Shared by single-item and selection menus. Filtering is local and keeps
/// the existing playlist edit permissions and library order. With `checks`,
/// as the heart's menu, Liked Songs leads the list and a click or Enter
/// checks a playlist instead of adding to it.
pub(crate) fn playlist_picker(
    ui: &mut Ui,
    app: &mut App,
    items: &[PlayableItem],
    query: &mut String,
    mut checks: Option<&mut PlaylistChecks>,
) -> egui::Response {
    let palette = app.palette;
    let locale = app.locale;
    ui.set_min_width(220.0);
    ui.set_max_width(300.0);
    let width = ui.available_width();
    let field_id = ui.make_persistent_id("playlist-filter");
    let highlight_id = ui.make_persistent_id("playlist-highlight");
    let playlists = app.editable_playlists();
    let matching = |query: &str| {
        let needle = query.trim().to_lowercase();
        playlists
            .iter()
            .filter(move |(_, name)| name.to_lowercase().contains(&needle))
            .count()
    };
    // The keyboard's choice among the matches, for the filter it was made
    // under. Typing chooses the first match; Up and Down move the choice
    // and Enter adds to it. The keys are taken before the field sees them.
    // Like the filter itself, the choice lasts while the menu is drawn.
    let frame = ui.ctx().cumulative_frame_nr();
    let (mut highlighted, chosen_for) = ui
        .data(|data| data.get_temp::<(u64, Option<usize>, String)>(highlight_id))
        .filter(|(last_frame, _, _)| frame.saturating_sub(*last_frame) <= 1)
        .map(|(_, highlighted, query)| (highlighted, query))
        .unwrap_or_default();
    let mut moved = false;
    let mut enter = false;
    if ui.memory(|memory| memory.has_focus(field_id)) {
        let count = matching(query);
        let (down, up, pressed) = ui.input_mut(|input| {
            (
                input.count_and_consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown),
                input.count_and_consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp),
                highlighted.is_some_and(|index| index < count)
                    && input.consume_key(egui::Modifiers::NONE, egui::Key::Enter),
            )
        });
        enter = pressed;
        if count > 0 && down + up > 0 {
            moved = true;
            let last = count - 1;
            let mut index = highlighted.map(|index| index.min(last));
            for _ in 0..down {
                index = Some(index.map_or(0, |index| (index + 1).min(last)));
            }
            for _ in 0..up {
                index = Some(index.map_or(last, |index| index.saturating_sub(1)));
            }
            highlighted = index;
        }
    }
    let field = search_field(
        ui,
        &palette,
        locale,
        field_id,
        query,
        &gettext(locale, "Filter playlists"),
        width,
    );
    if *query != chosen_for {
        highlighted = (!query.trim().is_empty()).then_some(0);
    }
    ui.add_space(4.0);
    if picker_item(
        ui,
        &palette,
        Some(Icon::Plus),
        &gettext(locale, "New playlist"),
    ) {
        app.actions.push(Action::ShowDialog(Dialog::CreatePlaylist {
            name: String::new(),
            public: false,
            add_uris: items.iter().map(|item| item.uri().to_string()).collect(),
        }));
    }
    picker_separator(ui, &palette);
    let needle = query.trim().to_lowercase();
    let matches: Vec<_> = playlists
        .iter()
        .filter(|(_, name)| name.to_lowercase().contains(&needle))
        .collect();
    highlighted = highlighted.filter(|index| *index < matches.len());
    ui.data_mut(|data| data.insert_temp(highlight_id, (frame, highlighted, query.clone())));
    if enter && let Some((id, name)) = highlighted.and_then(|index| matches.get(index)) {
        if let Some(checks) = checks.as_deref_mut() {
            checks.toggle(id);
        } else {
            app.actions.push(Action::AddToPlaylist {
                playlist_id: id.clone(),
                playlist_name: name.clone(),
                items: items.to_vec(),
            });
            ui.close();
        }
    }
    if let Some(checks) = checks.as_deref_mut() {
        let (_, clicked) = picker_row(
            ui,
            &palette,
            |ui, rect| super::sidebar::liked_cover(ui, rect, 4.0),
            &gettext(locale, "Liked Songs"),
            false,
            Some(if checks.liked {
                Mark::Checked
            } else {
                Mark::Unchecked
            }),
        );
        if clicked {
            checks.liked = !checks.liked;
        }
    }
    if matches.is_empty() {
        theme::subtle(
            ui,
            &palette,
            &if needle.is_empty() {
                gettext(locale, "No editable playlists")
            } else {
                gettext(locale, "No matching playlists")
            },
        );
    }
    // The popup lays out within last frame's size, so a list a filter has
    // shrunk would stay that short once the filter is cleared. Asking for
    // the full height lets it grow back; it still shrinks to fit its rows.
    let list_height = 320.0;
    let art = app.backend.art().clone();
    // Every row's cover, read in one pass over the library.
    let covers: std::collections::HashMap<String, String> = app
        .library
        .playlists
        .get()
        .into_iter()
        .flatten()
        .filter_map(|playlist| {
            let image = pick_image(&playlist.images, 64)?;
            Some((playlist.id.clone(), image.to_string()))
        })
        .collect();
    crate::autoscroll::show(
        ui,
        "filtered-playlists",
        egui::ScrollArea::vertical()
            .max_height(list_height)
            .min_scrolled_height(list_height),
        egui::Vec2b::new(false, true),
        |ui| {
            for (index, (id, name)) in matches.into_iter().enumerate() {
                ui.push_id(id, |ui| {
                    let chosen = highlighted == Some(index);
                    let image = covers.get(id).map(String::as_str);
                    let (row, clicked) = picker_row(
                        ui,
                        &palette,
                        |ui, rect| {
                            paint_cover(ui, &palette, image, rect, 4.0, Icon::Music, Some(&art))
                        },
                        name,
                        chosen,
                        checks.as_deref().map(|checks| checks.mark(id)),
                    );
                    if chosen && moved {
                        row.scroll_to_me(None);
                    }
                    if clicked {
                        if let Some(checks) = checks.as_deref_mut() {
                            checks.toggle(id);
                        } else {
                            app.actions.push(Action::AddToPlaylist {
                                playlist_id: id.clone(),
                                playlist_name: name.clone(),
                                items: items.to_vec(),
                            });
                        }
                    }
                });
            }
        },
    );
    field
}

/// A playlist in the picker, with its cover. A row with a `mark` shows a
/// check that a click turns on or off, leaving the menu open; otherwise a
/// click closes the menu.
fn picker_row(
    ui: &mut Ui,
    palette: &Palette,
    cover: impl FnOnce(&Ui, Rect),
    label: &str,
    highlighted: bool,
    mark: Option<Mark>,
) -> (egui::Response, bool) {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(vec2(width, 36.0), Sense::click());
    if ui.is_rect_visible(rect) {
        if response.hovered() || highlighted {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(6), palette.surface_hover);
        }
        let cover_rect =
            Rect::from_center_size(pos2(rect.left() + 20.0, rect.center().y), Vec2::splat(28.0));
        cover(ui, cover_rect);
        let x = cover_rect.right() + 10.0;
        let right = rect.right() - if mark.is_some() { 36.0 } else { 10.0 };
        let galley = crate::bidi::layout(
            ui.painter(),
            label,
            theme::regular(13.5),
            palette.text,
            (right - x).max(0.0),
            1,
            Some(crate::bidi::ELLIPSIS),
        );
        let text_rect = Rect::from_min_max(
            pos2(x, rect.center().y - galley.size().y / 2.0),
            pos2(right, rect.center().y + galley.size().y / 2.0),
        );
        ui.painter().galley(
            crate::bidi::galley_pos(text_rect, &galley),
            galley,
            palette.text,
        );
        if let Some(mark) = mark {
            let center = pos2(rect.right() - 20.0, rect.center().y);
            match mark {
                Mark::Checked => {
                    ui.painter().circle_filled(center, 9.0, palette.accent);
                    Icon::Check
                        .image(palette.on_accent, 12.0)
                        .paint_at(ui, Rect::from_center_size(center, Vec2::splat(12.0)));
                }
                Mark::Unchecked => {
                    ui.painter()
                        .circle_stroke(center, 8.5, Stroke::new(1.5, palette.secondary));
                }
                Mark::Unknown => {
                    let faint = palette.secondary.gamma_multiply(0.4);
                    ui.painter()
                        .circle_stroke(center, 8.5, Stroke::new(1.5, faint));
                }
            }
        }
    }
    response.widget_info(|| match mark {
        Some(mark) => {
            let checked = mark == Mark::Checked;
            egui::WidgetInfo::selected(egui::Role::CheckBox, ui.is_enabled(), checked, label)
        }
        None => {
            let mut info = egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label);
            if highlighted {
                info.selected = Some(true);
            }
            info
        }
    });
    theme::focus_ring(ui, &response);
    crate::autoscroll::row(ui, &response);
    let clicked = response.clicked();
    if clicked && mark.is_none() {
        ui.close();
    }
    (response, clicked)
}

pub fn item_menu(
    ui: &mut MenuUi<'_>,
    app: &mut App,
    item: &PlayableItem,
    context: Option<&RowContext>,
    index: Option<usize>,
) {
    item_menu_at(ui, app, item, context, index, None);
}

/// [`item_menu`] for a playlist row at `position`, so removing it removes
/// that copy of a song the list holds more than once.
fn item_menu_at(
    ui: &mut MenuUi<'_>,
    app: &mut App,
    item: &PlayableItem,
    context: Option<&RowContext>,
    index: Option<usize>,
    position: Option<u32>,
) {
    let palette = app.palette;
    let locale = app.locale;
    ui.ui().set_min_width(220.0);
    ui.ui().set_max_width(300.0);
    let uri = item.uri().to_string();
    let label = item.name().to_string();
    // A local file queues only on this computer's player (#1002).
    let queueable = app.can_queue(&uri);
    if menu_item_enabled(
        ui,
        &palette,
        Some(Icon::SkipForward),
        &gettext(locale, "Play next"),
        app.queue_locally_reorderable() && queueable,
    ) {
        app.actions.push(Action::PlayNext {
            items: vec![item.clone()],
        });
    }
    if menu_item_enabled(
        ui,
        &palette,
        Some(Icon::ListEnd),
        &gettext(locale, "Add to queue"),
        queueable,
    ) {
        app.actions.push(Action::AddToQueue {
            uri: uri.clone(),
            label: label.clone(),
        });
    }
    // Only a song the user queued, and only on this computer's queue: the
    // context's rows play themselves, and no other queue can be rewritten.
    if let (Some(RowContext::Queue), Some(index)) = (context, index)
        && app.can_remove_from_queue(index)
        && menu_item(
            ui,
            &palette,
            Some(Icon::Minus),
            &gettext(locale, "Remove from queue"),
        )
    {
        app.actions.push(Action::RemoveFromQueue {
            rows: vec![(index, uri.clone())],
        });
    }
    // The timer pauses what plays now, so only that item's menu offers it.
    if app.current_track_uri().as_deref() == Some(uri.as_str()) {
        sleep_timer_menu(ui, app);
    }
    if item.is_track() {
        let saved = app.is_saved(&uri).unwrap_or(false);
        let (icon, text) = if saved {
            (
                Icon::HeartFilled,
                gettext(locale, "Remove from Liked Songs"),
            )
        } else {
            (Icon::Heart, gettext(locale, "Save to Liked Songs"))
        };
        if menu_item(ui, &palette, Some(icon), &text) {
            app.actions.push(Action::ToggleSaved(uri.clone()));
        }
        add_to_playlist_menu(ui, app, std::slice::from_ref(item));
    } else if menu_item(
        ui,
        &palette,
        Some(Icon::Bookmark),
        &gettext(locale, "Save episode"),
    ) {
        app.actions.push(Action::ToggleSaved(uri.clone()));
    }
    // Removal names the row's song and position, so it stays available on
    // a sorted or filtered view. Moves are positional, so they stay on the unsorted
    // context only, where screen positions match server positions.
    let editable = match context {
        Some(RowContext::Context {
            editable_playlist: Some((playlist_id, _)),
            ..
        }) => Some((playlist_id, true)),
        Some(RowContext::View {
            editable_playlist: Some((playlist_id, _)),
            ..
        }) => Some((playlist_id, false)),
        _ => None,
    };
    if let Some((playlist_id, can_move)) = editable {
        if can_move && let Some(index) = index {
            if index > 0
                && menu_item(
                    ui,
                    &palette,
                    Some(Icon::ChevronUp),
                    &gettext(locale, "Move up"),
                )
            {
                app.actions.push(Action::MoveInPlaylist {
                    playlist_id: playlist_id.clone(),
                    rows: vec![index as u32],
                    to: index as u32 - 1,
                });
            }
            if menu_item(
                ui,
                &palette,
                Some(Icon::ChevronDown),
                &gettext(locale, "Move down"),
            ) {
                app.actions.push(Action::MoveInPlaylist {
                    playlist_id: playlist_id.clone(),
                    rows: vec![index as u32],
                    to: index as u32 + 2,
                });
            }
        }
        if menu_item(
            ui,
            &palette,
            Some(Icon::Minus),
            &gettext(locale, "Remove from this playlist"),
        ) {
            app.actions.push(Action::RemoveFromPlaylist {
                playlist_id: playlist_id.clone(),
                uris: vec![uri.clone()],
                positions: position.into_iter().collect(),
            });
        }
    }
    // Spotify's own mixes hide a song for this listener without removing
    // it from anyone's copy (#779).
    let hide_in = match context {
        Some(RowContext::Context { uri, .. }) => Some(uri),
        Some(RowContext::View { context_uri, .. }) => Some(context_uri),
        _ => None,
    }
    .filter(|playlist| item.is_track() && app.can_hide_in(playlist))
    .cloned();
    if let Some(playlist_uri) = hide_in {
        let hidden = app.hidden_in(&playlist_uri, &uri);
        let (icon, text) = if hidden {
            (Icon::Eye, gettext(locale, "Show in this playlist"))
        } else {
            (Icon::EyeOff, gettext(locale, "Hide in this playlist"))
        };
        if menu_item(ui, &palette, Some(icon), &text) {
            app.actions.push(Action::SetHiddenInPlaylist {
                playlist_uri,
                track_uri: uri.clone(),
                hidden: !hidden,
            });
        }
    }
    menu_separator(ui, &palette);
    match item {
        PlayableItem::Track(track) => {
            if menu_item(
                ui,
                &palette,
                Some(Icon::Radio),
                &gettext(locale, "Go to song radio"),
            ) {
                app.actions.push(Action::OpenSongRadio {
                    uri: uri.clone(),
                    track: Box::new(track.clone()),
                });
            }
            let artists: Vec<&ArtistRef> = track
                .artists
                .iter()
                .filter(|artist| artist.id.is_some())
                .collect();
            if artists.len() == 1 {
                if menu_item(
                    ui,
                    &palette,
                    Some(Icon::User),
                    &gettext(locale, "Go to artist"),
                ) {
                    app.actions.push(Action::Open(Page::Artist(
                        artists[0].id.clone().unwrap_or_default(),
                    )));
                }
            } else if artists.len() > 1 {
                let label = gettext(locale, "Go to artist");
                menu_submenu(ui, &palette, Some(Icon::User), &label, |ui| {
                    ui.ui().set_min_width(200.0);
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
                && menu_item(
                    ui,
                    &palette,
                    Some(Icon::Disc),
                    &gettext(locale, "Go to album"),
                )
            {
                app.actions
                    .push(Action::Open(Page::Album(album.id.clone())));
            }
        }
        PlayableItem::Episode(episode) => {
            if let Some(show) = &episode.show
                && menu_item(
                    ui,
                    &palette,
                    Some(Icon::Mic),
                    &gettext(locale, "Go to podcast"),
                )
            {
                app.actions.push(Action::Open(Page::Show(show.id.clone())));
            }
        }
    }
    menu_separator(ui, &palette);
    if menu_item(
        ui,
        &palette,
        Some(Icon::Copy),
        &gettext(locale, "Copy link"),
    ) {
        app.actions.push(Action::CopyLink(uri.clone()));
    }
    if let PlayableItem::Track(track) = item {
        let artists = track.artist_names();
        let has_title = !track.name.is_empty();
        let has_artists = !artists.is_empty();
        if has_title || has_artists {
            menu_submenu(
                ui,
                &palette,
                Some(Icon::Copy),
                &gettext(locale, "Copy details"),
                |ui| {
                    ui.ui().set_min_width(200.0);
                    ui.ui().set_max_width(300.0);
                    if has_title && menu_item(ui, &palette, None, &gettext(locale, "Song title")) {
                        app.actions.push(Action::CopyText(track.name.clone()));
                    }
                    if has_artists && menu_item(ui, &palette, None, &gettext(locale, "Artist")) {
                        app.actions.push(Action::CopyText(artists.clone()));
                    }
                    if has_title
                        && has_artists
                        && menu_item(
                            ui,
                            &palette,
                            None,
                            &gettext(locale, "Artist and song title"),
                        )
                    {
                        app.actions
                            .push(Action::CopyText(format!("{artists} - {}", track.name)));
                    }
                },
            );
        }
    }
    if menu_item(
        ui,
        &palette,
        Some(Icon::ExternalLink),
        &gettext(locale, "Open in Spotify"),
    ) {
        app.actions.push(Action::OpenInSpotify(uri));
    }
}

/// Sets, shows and cancels the sleep timer, in the menu of what is playing.
fn sleep_timer_menu(ui: &mut MenuUi<'_>, app: &mut App) {
    let palette = app.palette;
    let locale = app.locale;
    let status = match &app.sleep_timer {
        Some(crate::app::SleepTimer::Deadline(end)) => {
            let remaining = end.saturating_duration_since(std::time::Instant::now());
            let seconds = remaining.as_secs() + u64::from(remaining.subsec_nanos() > 0);
            Some(format!("{}:{:02}", seconds / 60, seconds % 60))
        }
        Some(crate::app::SleepTimer::Track { .. }) => {
            Some(gettext(locale, "End of track").into_owned())
        }
        None => None,
    };
    let title = gettext(locale, "Sleep timer");
    let label = status.map_or_else(|| title.to_string(), |status| format!("{title}: {status}"));
    menu_submenu(ui, &palette, Some(Icon::Clock), &label, |ui| {
        ui.ui().set_min_width(200.0);
        for minutes in [5_u64, 10, 15, 30, 45, 60] {
            // Translators: A length of time, abbreviated. Keep {minutes}.
            let label = gettext(locale, "{minutes} min").replace("{minutes}", &minutes.to_string());
            if menu_item(ui, &palette, None, &label) {
                app.actions.push(Action::SetSleepTimer(Some(minutes * 60)));
            }
        }
        let can_end = app
            .now_playing()
            .is_some_and(|now| !now.resuming && now.duration_ms > 0);
        if menu_item_enabled(
            ui,
            &palette,
            None,
            &gettext(locale, "End of track"),
            can_end,
        ) {
            app.actions.push(Action::SleepAtTrackEnd);
        }
        if app.sleep_timer.is_some()
            && menu_item(ui, &palette, None, &gettext(locale, "Cancel timer"))
        {
            app.actions.push(Action::SetSleepTimer(None));
        }
    });
}

/// Menu for a context (playlist, album, artist, show).
pub fn context_menu_items(
    ui: &mut MenuUi<'_>,
    app: &mut App,
    uri: &str,
    name: &str,
    owned_playlist: Option<&Playlist>,
) {
    let palette = app.palette;
    let locale = app.locale;
    ui.ui().set_min_width(200.0);
    ui.ui().set_max_width(300.0);
    let kind = util::uri_kind(uri).unwrap_or("");
    if menu_item(ui, &palette, Some(Icon::Play), &gettext(locale, "Play")) {
        app.actions.push(Action::PlayContext {
            uri: uri.to_string(),
            offset_uri: None,
            offset_index: None,
        });
    }
    if kind != "artist"
        && menu_item(
            ui,
            &palette,
            Some(Icon::Shuffle),
            &gettext(locale, "Shuffle play"),
        )
    {
        app.actions.push(Action::ShufflePlay(uri.to_string()));
    }
    if kind == "album"
        && menu_item(
            ui,
            &palette,
            Some(Icon::ListEnd),
            &gettext(locale, "Add to queue"),
        )
    {
        app.actions.push(Action::AddToQueue {
            uri: uri.to_string(),
            label: name.to_string(),
        });
    }
    let saved = app.is_saved(uri).unwrap_or(false);
    let (icon, text) = match (kind, saved) {
        ("artist", true) => (Icon::CircleX, pgettext(locale, "artist", "Unfollow")),
        ("artist", false) => (Icon::CirclePlus, pgettext(locale, "artist", "Follow")),
        (_, true) => (Icon::CircleX, gettext(locale, "Remove from Your Library")),
        (_, false) => (Icon::CirclePlus, gettext(locale, "Add to Your Library")),
    };
    if owned_playlist.is_none() && menu_item(ui, &palette, Some(icon), &text) {
        app.actions.push(Action::ToggleSaved(uri.to_string()));
    }
    if let Some(playlist) = owned_playlist {
        if menu_item(
            ui,
            &palette,
            Some(Icon::Pencil),
            &gettext(locale, "Edit details"),
        ) {
            app.actions.push(Action::ShowDialog(Dialog::EditPlaylist {
                cover: Default::default(),
                id: playlist.id.clone(),
                name: playlist.name.clone(),
                description: playlist
                    .description
                    .clone()
                    .map(|d| util::strip_html(&d))
                    .unwrap_or_default(),
                public: playlist.public,
            }));
        }
        if menu_item(ui, &palette, Some(Icon::Trash), &gettext(locale, "Delete")) {
            app.actions
                .push(Action::ShowDialog(Dialog::ConfirmDeletePlaylist {
                    id: playlist.id.clone(),
                    name: playlist.name.clone(),
                    owned: true,
                }));
        }
    }
    menu_separator(ui, &palette);
    let radio = match kind {
        "playlist" => Some(gettext(locale, "Go to playlist radio")),
        "album" => Some(gettext(locale, "Go to album radio")),
        "artist" => Some(gettext(locale, "Go to artist radio")),
        _ => None,
    };
    if let Some(label) = radio
        && util::station_uri(uri).is_some()
        && menu_item(ui, &palette, Some(Icon::Radio), &label)
    {
        app.actions.push(Action::Open(Page::Radio(uri.to_string())));
    }
    if menu_item(
        ui,
        &palette,
        Some(Icon::Copy),
        &gettext(locale, "Copy link"),
    ) {
        app.actions.push(Action::CopyLink(uri.to_string()));
    }
    if menu_item(
        ui,
        &palette,
        Some(Icon::ExternalLink),
        &gettext(locale, "Open in Spotify"),
    ) {
        app.actions.push(Action::OpenInSpotify(uri.to_string()));
    }
}

/// The opacity of every cell in a row whose song cannot play.
pub(crate) const UNAVAILABLE_ROW_OPACITY: f32 = 0.4;

/// Whether a row can start playback through Spotify. Unknown availability
/// remains playable, while local files and missing entries cannot be requested.
pub(crate) fn row_playable(item: &PlayableItem) -> bool {
    !item.uri().is_empty()
        && !item.uri().starts_with("spotify:local:")
        && !matches!(item, PlayableItem::Track(track)
            if track.is_local || track.is_playable == Some(false))
}

/// The size of the round picture beside an adder's name.
const ADDER_AVATAR: f32 = 18.0;

/// The picture Spotify holds for a row's adder, when it gave one.
pub(crate) fn adder_avatar<'a>(app: &'a App, id: Option<&str>) -> Option<&'a str> {
    id.and_then(|id| app.user_images.get(id))
        .and_then(|image| image.as_deref())
}

/// The square an adder's avatar fills at the reading edge of its cell.
fn adder_avatar_rect(cell: Rect, rtl: bool, size: f32) -> Rect {
    let left = if rtl {
        cell.right() - size
    } else {
        cell.left()
    };
    Rect::from_min_size(pos2(left, cell.center().y - size / 2.0), Vec2::splat(size))
}

/// The part of its cell the adder's name may fill: the whole cell without
/// an avatar, otherwise after the avatar that leads the name in a
/// left-to-right cell and trails it in a right-to-left one.
fn adder_text_span(cell: Rect, rtl: bool, avatar: Option<f32>) -> (f32, f32) {
    const GAP: f32 = 6.0;
    match avatar {
        None => (cell.left(), cell.right()),
        Some(size) if rtl => (cell.left(), cell.right() - size - GAP),
        Some(size) => (cell.left() + size + GAP, cell.right()),
    }
}

/// The room a non-empty adder's name leaves for an avatar whenever the
/// cell is wide enough, even when Spotify has no picture and the round
/// user placeholder stands in.
fn adder_avatar_size(cell: Rect, name: &str) -> Option<f32> {
    (!name.is_empty() && cell.width() > ADDER_AVATAR + 24.0).then_some(ADDER_AVATAR)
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
    /// The adder's Spotify id, so the row can paint the picture the name
    /// lookup found for it.
    pub added_by_id: Option<&'a str>,
    pub show_added_by: bool,
    /// Spotify's play count for the song, on album pages and an artist's
    /// popular songs once the counts arrived.
    pub show_plays: bool,
    pub compact: bool,
    /// One line for the name and the artists in a shorter row without the
    /// cover: the compact track list. `compact` stays the queue's narrow row.
    pub thin: bool,
    /// Vertical offset while rows part around the slot a dragged row
    /// would land in; 0.0 everywhere else.
    pub shift: f32,
    /// Whether this row is one of the picked-out ones.
    pub picked: bool,
    /// Every picked-out song in this table, in the order they sit in it, so
    /// the menu can update a destination playlist before Spotify answers.
    /// Empty where a list does not offer picking.
    pub picked_songs: &'a [PlayableItem],
    /// The playlist position of each of `picked_songs`, when the list is a
    /// playlist that knows them; empty otherwise.
    pub picked_positions: &'a [u32],
    /// This row's position in its playlist, whatever the view's order.
    pub position: Option<u32>,
}

/// Draw each credited artist separately so its Spotify id remains clickable.
pub(crate) fn artist_links(
    ui: &mut (impl Flow + ?Sized),
    app: &mut App,
    artists: &[ArtistRef],
    font: egui::FontId,
    color: Color32,
) -> bool {
    let spacing = ui.spacing_x();
    let mut clicked = false;
    ui.set_spacing_x(0.0);
    for (index, artist) in artists.iter().enumerate() {
        if index > 0 {
            ui.text(", ", font.clone(), color);
        }
        // egui advances the cursor with the spacing of the widget just
        // drawn. The final artist needs the surrounding gap before the
        // next metadata separator, while commas between artists stay snug.
        if index + 1 == artists.len() {
            ui.set_spacing_x(spacing);
        }
        if let Some(id) = &artist.id {
            if ui.link(&artist.name, font.clone(), color).clicked() {
                app.actions.push(Action::Open(Page::Artist(id.clone())));
                clicked = true;
            }
        } else {
            ui.text(&artist.name, font.clone(), color);
        }
    }
    ui.set_spacing_x(spacing);
    clicked
}

/// Column widths of the track table, computed from the available width.
struct Columns {
    number: f32,
    cover: f32,
    album: f32,
    added_by: f32,
    added: f32,
    plays: f32,
    heart: f32,
    duration: f32,
    more: f32,
}

/// The play count column's width, in rows and in the header alike.
const PLAYS_WIDTH: f32 = 120.0;

/// Whether a list `width` wide has room for play counts.
fn plays_fit(width: f32) -> bool {
    width > 560.0
}

fn columns(width: f32, row: &TrackRow<'_>) -> Columns {
    let extra_wide = width > 920.0;
    let wide = width > 760.0;
    let medium = width > 560.0;
    Columns {
        number: if row.compact { 0.0 } else { 44.0 },
        cover: if row.show_cover {
            if row.compact { 44.0 } else { 52.0 }
        } else {
            0.0
        },
        album: if row.show_album && medium {
            (width * 0.28).clamp(140.0, 360.0)
        } else {
            0.0
        },
        added_by: if row.show_added_by && extra_wide {
            130.0
        } else {
            0.0
        },
        added: if row.added_at.is_some() && wide {
            120.0
        } else {
            0.0
        },
        plays: if row.show_plays && !row.compact && plays_fit(width) {
            PLAYS_WIDTH
        } else {
            0.0
        },
        heart: if row.compact { 0.0 } else { 36.0 },
        duration: if row.compact { 44.0 } else { 56.0 },
        more: if row.compact { 0.0 } else { 36.0 },
    }
}

/// Draws one song in a list.
///
/// Returns the selection behavior for a row-body click. The caller supplies
/// the display index because sorting and filtering change row positions.
pub fn track_row(ui: &mut Ui, app: &mut App, row: TrackRow<'_>) -> Option<RowPick> {
    track_row_response(ui, app, row).1
}

/// Also exposes the row body so a collection can navigate between whole songs.
pub(crate) fn track_row_response(
    ui: &mut Ui,
    app: &mut App,
    row: TrackRow<'_>,
) -> (egui::Response, Option<RowPick>) {
    // Virtual lists reuse the visible slots as they scroll. Keep focus and
    // accessibility actions attached to the song and its occurrence instead.
    // Now playing and Next up can both contain the same song at index zero.
    // Their actions have different meanings, so they must not share an ID.
    let id = ui.unique_id().with((
        "track-row",
        std::mem::discriminant(row.context),
        row.item.uri(),
        // Playback can omit unavailable rows; the displayed occurrence keeps
        // a distinct identity even when playback positions are compacted.
        row.number
            .map(|number| number.saturating_sub(1))
            .unwrap_or(row.index),
    ));
    track_row_contents(ui, app, row, &mut ScopeIds::new(id))
}

/// The ids a scope with the id `scope` would hand out, for widgets drawn
/// straight into its parent: a song row drew into a scope of its own,
/// and a Ui per row cost more than the row. The row takes its place as
/// the scope did (one id of the parent's) and its widgets keep the ids
/// the scope gave them.
struct ScopeIds {
    scope: egui::Id,
    next: u64,
}

impl ScopeIds {
    fn new(scope: egui::Id) -> Self {
        Self {
            scope,
            next: scope.value().wrapping_add(1),
        }
    }

    /// The scope's next automatic id, as `Ui::next_auto_id`: the row's,
    /// and those of the title and album cells, which once made child Uis
    /// and took one each.
    fn next(&mut self) -> egui::Id {
        let id = egui::Id::unique(self.next);
        self.next = self.next.wrapping_add(1);
        id
    }

    /// The id of the button the scope's next `new_child` would have held
    /// first, for a button drawn in its cell without that child: it keeps
    /// the id it had.
    fn button_in_child(&mut self) -> egui::Id {
        egui::Id::unique(self.child().value().wrapping_add(1))
    }

    /// The id the scope's next `new_child` would have had, for a child Ui
    /// the row still makes: its widgets keep their ids.
    fn child(&mut self) -> egui::Id {
        let id = self.scope.with(egui::IdSalt::new("child")).with(self.next);
        self.next = self.next.wrapping_add(1);
        id
    }
}

/// A child Ui over `rect` with its content centred, as a cell holds a
/// button or a spinner; `id`, when given, is the id it had as a child
/// of a song row's scope.
fn cell_child(ui: &mut Ui, rect: Rect, id: Option<egui::Id>) -> Ui {
    let builder = UiBuilder::new()
        .max_rect(rect)
        .layout(Layout::centered_and_justified(egui::Direction::LeftToRight));
    ui.new_child(match id {
        Some(id) => builder.scope_id(id),
        None => builder,
    })
}

/// Spotify can omit track details without reporting whether the song plays.
fn incomplete_playlist_track(context: &RowContext, item: &PlayableItem) -> bool {
    let playlist = matches!(
        context,
        RowContext::Context { uri, .. } | RowContext::View { context_uri: uri, .. }
            if uri.starts_with("spotify:playlist:")
    );
    playlist
        && matches!(item, PlayableItem::Track(track)
            if !track.is_local
                && track.uri.starts_with("spotify:track:")
                && track.is_playable.is_none()
                && (track.name.trim().is_empty()
                    || track.duration_ms == 0
                    || track.artists.iter().all(|artist| artist.name.trim().is_empty())))
}

fn track_row_contents(
    ui: &mut Ui,
    app: &mut App,
    row: TrackRow<'_>,
    ids: &mut ScopeIds,
) -> (egui::Response, Option<RowPick>) {
    let palette = app.palette;
    let row_height = if row.thin {
        theme::THIN_ROW_HEIGHT
    } else if row.compact {
        theme::COMPACT_ROW_HEIGHT
    } else {
        theme::ROW_HEIGHT
    };
    let width = ui.available_width();
    // As `allocate_exact_size` in the scope: the parent's one id for the
    // space, the scope's first for the row.
    let size = vec2(width, row_height);
    let (_, space) = ui.allocate_space(size);
    let mut response = ui.interact(space, ids.next(), Sense::click_and_drag());
    response.set_intrinsic_size(size);
    let rect = ui.layout().align_size_within_rect(size, response.rect);
    let rect = rect.translate(vec2(0.0, row.shift));
    row_widget_info(ui, app, &row, &response);
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    let cols = columns(width, &row);
    // The cells' child Uis each took one of the list's automatic ids: a
    // spinner still does, and the Like and More cells' ids stay taken. A row
    // takes as many whether it shows or not, and whether a spinner shows,
    // so a widget after the rows keeps its id as they scroll and start.
    let spinner_slot = cols.number > 0.0 || cols.cover > 0.0;
    let slots = usize::from(spinner_slot)
        + usize::from(cols.heart > 0.0 && row.item.is_track())
        + usize::from(cols.more > 0.0);
    if !ui.is_rect_visible(rect) && !response.has_focus() && !response.clicked() {
        ui.skip_ahead_auto_ids(slots);
        return (response, None);
    }
    // Start a sidebar drag only after egui's drag threshold.
    start_row_drag(ui, app, &row, &response);
    let look = row_look(ui, app, &row, rect, &response);
    paint_row_fill(ui, &palette, rect, row.picked, look.hovered, true);
    // The row highlight also shows keyboard focus. Do not add an outline
    // when a mouse click gives the row focus for arrow-key navigation.
    // Without a spinner its id stays taken all the same (`slots`), as do
    // the Like and More cells'.
    ui.skip_ahead_auto_ids(slots - usize::from(spinner_slot && look.pending));
    // A song that cannot play fades in every cell. A removed song keeps its
    // cover, album and dates but loses its title, so dimming the title alone
    // left the row looking playable.
    let opacity = ui.opacity();
    if row_faded(&row, &look) {
        ui.multiply_opacity(UNAVAILABLE_ROW_OPACITY);
    }
    let mut x = rect.left() + 8.0;

    // Number / play.
    if cols.number > 0.0 {
        let cell = Rect::from_min_size(pos2(x, rect.top()), vec2(cols.number, row_height));
        let spinner = look.pending.then(|| ids.child());
        number_cell(ui, app, &row, &look, cell, spinner);
        x += cols.number;
    }
    // Cover.
    if cols.cover > 0.0 {
        let cell = Rect::from_min_size(pos2(x, rect.top()), vec2(cols.cover, row_height));
        let play = cols.number == 0.0;
        let spinner = (play && look.pending).then(|| ids.child());
        cover_cell(ui, app, &row, &look, cell, play, spinner);
        x += cols.cover;
    }
    let right_fixed = cols.heart + cols.duration + cols.more + 8.0;
    let text_right =
        rect.right() - right_fixed - cols.plays - cols.added - cols.added_by - cols.album;
    let title_rect = Rect::from_min_max(
        pos2(x, rect.top()),
        pos2((text_right - 12.0).max(x), rect.bottom()),
    );
    let id = ids.next();
    title_cell(ui, id, app, &row, &look, title_rect, cols.added == 0.0);
    x = text_right;

    // Album.
    if cols.album > 0.0 {
        let cell = Rect::from_min_max(
            pos2(x, rect.top()),
            pos2(x + cols.album - 12.0, rect.bottom()),
        );
        let id = ids.next();
        album_cell(ui, id, app, &row, &look, cell);
        x += cols.album;
    }
    // Added by.
    if cols.added_by > 0.0 {
        let cell = Rect::from_min_max(
            pos2(x, rect.top()),
            pos2(x + cols.added_by - 12.0, rect.bottom()),
        );
        added_by_cell(ui, app, &palette, &row, cell);
        x += cols.added_by;
    }
    // Date added.
    if cols.added > 0.0 {
        let cell = Rect::from_min_size(pos2(x, rect.top()), vec2(cols.added, row_height));
        added_cell(ui, app, &row, cell);
        x += cols.added;
    }
    // Plays.
    if cols.plays > 0.0 {
        let cell = Rect::from_min_size(pos2(x, rect.top()), vec2(cols.plays, row_height));
        plays_cell(ui, app, &row, cell);
        x += cols.plays;
    }

    // Heart.
    if cols.heart > 0.0 {
        let cell = Rect::from_min_size(pos2(x, rect.top()), vec2(cols.heart, row_height));
        if row.item.is_track() {
            let id = ids.button_in_child();
            heart_cell(ui, app, &row, &look, cell, id);
        }
        x += cols.heart;
    }

    // Duration.
    let duration_rect = Rect::from_min_size(pos2(x, rect.top()), vec2(cols.duration, row_height));
    duration_cell(ui, &palette, &row, duration_rect);
    x += cols.duration;

    // More.
    let menu_id = ids.scope.with(("row-menu", row.index));
    if cols.more > 0.0 {
        let cell = Rect::from_min_size(pos2(x, rect.top()), vec2(cols.more, row_height));
        let id = ids.button_in_child();
        more_cell(ui, app, &row, &look, cell, menu_id, id);
    }
    ui.set_opacity(opacity);

    // Row interactions. The cell that holds the play control: the number
    // column when there is one, the cover when there is not.
    let control = if cols.number > 0.0 {
        Some(cols.number)
    } else if cols.cover > 0.0 {
        Some(cols.cover)
    } else {
        None
    }
    .map(|width| Rect::from_min_size(pos2(rect.left() + 8.0, rect.top()), vec2(width, row_height)));
    let pick = row_clicks(ui, app, &row, &look, &response, control);
    crate::autoscroll::row(ui, &response);
    (response, pick)
}

/// How a song row draws this frame: whether it plays, waits to play or
/// cannot play, and whether the pointer or the keyboard is on it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RowLook {
    pub unavailable: bool,
    pub is_current: bool,
    pub pending: bool,
    pub playing: bool,
    pub hovered: bool,
}

/// Whether a song row fades in every cell: its song cannot play, or a
/// playlist left out the details that would say whether it can.
pub(crate) fn row_faded(row: &TrackRow<'_>, look: &RowLook) -> bool {
    look.unavailable || incomplete_playlist_track(row.context, row.item)
}

/// What a song row at `rect`, sensing with `response`, shows about playback.
pub(crate) fn row_look(
    ui: &Ui,
    app: &App,
    row: &TrackRow<'_>,
    rect: Rect,
    response: &egui::Response,
) -> RowLook {
    // A queue row is a position, not the song itself: the same song can
    // sit in the queue while it plays (a repeat wrapping around, a song
    // queued twice), and only the Now playing row is the playing one.
    // A song started from one of its copies in this list marks that copy
    // alone: the others are other places in the list.
    let played_copy = app.row_is_played_copy(row.context, row.index, row.item.uri());
    let is_current = !matches!(row.context, RowContext::Queue)
        && played_copy
        && app
            .current_track_uri()
            .is_some_and(|uri| uri == row.item.uri());
    RowLook {
        unavailable: !app.row_playable(row.item),
        is_current,
        pending: played_copy && app.play_pending(row.item.uri()),
        playing: is_current && app.believed_playing(),
        hovered: ui.is_enabled() && (ui.rect_contains_pointer(rect) || response.has_focus()),
    }
}

/// Names the row for assistive technology: the song it plays.
pub(crate) fn row_widget_info(ui: &Ui, app: &App, row: &TrackRow<'_>, response: &egui::Response) {
    let unavailable = !app.row_playable(row.item);
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::Role::Button,
            ui.is_enabled() && !unavailable,
            row.picked,
            row_label(app.locale, row.item),
        )
    });
}

/// What a screen reader calls a song row: the song it plays.
pub(crate) fn row_label(locale: Locale, item: &PlayableItem) -> String {
    gettext(
        locale,
        // Translators: {title} is a song or episode name, {subtitle} its artists or podcast.
        "Play {title}, {subtitle}",
    )
    .replace("{title}", item.name())
    .replace("{subtitle}", &item.subtitle())
}

/// Paints a picked row's fill, and a hovered one's when `hover` asks for
/// it (a table that paints its own hovered rows does not).
pub(crate) fn paint_row_fill(
    ui: &Ui,
    palette: &Palette,
    rect: Rect,
    picked: bool,
    hovered: bool,
    hover: bool,
) {
    if picked {
        // Keep the existing translucent selection, using a neutral palette
        // color so selecting a song does not mark it as playing.
        ui.painter().rect_filled(
            rect,
            CornerRadius::same(6),
            palette
                .secondary
                .gamma_multiply(if hovered { 0.30 } else { 0.20 }),
        );
    } else if hovered && hover {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(6), row_hover_fill(palette));
    }
}

/// A hovered song row's fill.
pub(crate) fn row_hover_fill(palette: &Palette) -> Color32 {
    palette
        .surface_hover
        .gamma_multiply(if palette.dark { 0.7 } else { 1.0 })
}

/// Starts dragging the row's song, or the picked songs when the row is
/// one of them, once the drag passes egui's threshold.
pub(crate) fn start_row_drag(ui: &Ui, app: &App, row: &TrackRow<'_>, response: &egui::Response) {
    if ui.is_enabled() {
        set_row_drag(ui.ctx(), app, row, response);
    }
}

/// Puts the row's song, or the picked songs when the row is one of them,
/// in egui's drag and drop, once `response` starts a drag with the
/// primary button: what a song row drags, wherever it is drawn.
pub(crate) fn set_row_drag(
    ctx: &egui::Context,
    app: &App,
    row: &TrackRow<'_>,
    response: &egui::Response,
) {
    if !(row.item.is_track() && response.drag_started_by(egui::PointerButton::Primary)) {
        return;
    }
    let items = dragged_items(row.item, row.picked, row.picked_songs);
    // The rows' positions travel with them, so dropped back between
    // their own playlist's rows they move instead of adding copies.
    let source_playlist = match row.context {
        RowContext::Context {
            editable_playlist: Some((id, _)),
            ..
        } => Some((
            id.clone(),
            if row.picked && !row.picked_songs.is_empty() {
                row.picked_positions.to_vec()
            } else {
                row.position.into_iter().collect()
            },
        )),
        _ => None,
    };
    // Keep the source index for moves within an editable playlist, or
    // within the manually queued section while it can be rewritten.
    let from = (items.len() == 1)
        .then(|| match row.context {
            RowContext::Context {
                editable_playlist: Some((id, _)),
                ..
            } => Some((id.clone(), row.index as u32)),
            RowContext::Queue
                if row.index < app.queued_rows_len() && app.queue_locally_reorderable() =>
            {
                Some(("queue".to_string(), row.index as u32))
            }
            _ => None,
        })
        .flatten();
    let preview = items.first().unwrap_or(row.item);
    egui::DragAndDrop::set_payload(
        ctx,
        DragTrack {
            title: preview.name().to_string(),
            image: app.item_image(preview, 64),
            items,
            from,
            source_playlist,
            from_queue: matches!(row.context, RowContext::Queue),
        },
    );
}

/// The number cell: the row's number, or the play control under the
/// pointer, the playing bars, or the spinner while it starts.
/// `spinner` names the spinner's Ui, as `cell_child`.
pub(crate) fn number_cell(
    ui: &mut Ui,
    app: &App,
    row: &TrackRow<'_>,
    look: &RowLook,
    cell: Rect,
    spinner: Option<egui::Id>,
) {
    let palette = app.palette;
    if look.pending {
        let mut child = cell_child(ui, cell, spinner);
        theme::spinner(&mut child, 16.0, palette.accent);
    } else if look.hovered && !look.unavailable {
        let icon = if look.playing {
            Icon::PauseFilled
        } else {
            Icon::PlayFilled
        };
        theme::paint_icon(ui, icon, cell, 14.0, palette.text);
    } else if look.playing {
        theme::paint_icon(ui, Icon::AudioLines, cell, 16.0, palette.accent);
    } else {
        let color = if look.is_current {
            palette.accent
        } else {
            palette.secondary
        };
        let label = row.number.unwrap_or(row.index + 1).to_string();
        ui.painter().text(
            cell.center(),
            egui::Align2::CENTER_CENTER,
            label,
            theme::regular(14.0),
            color,
        );
    }
}

/// The cover cell, starting at `cell`'s left. Without a number column
/// (`play`) the cover carries the play control: hover shows it, a click
/// uses it, and what plays shows there.
/// A song row's cover, in points.
pub(crate) const COVER_SIZE: f32 = 40.0;

pub(crate) fn cover_cell(
    ui: &mut Ui,
    app: &App,
    row: &TrackRow<'_>,
    look: &RowLook,
    cell: Rect,
    play: bool,
    spinner: Option<egui::Id>,
) {
    let palette = app.palette;
    let size = row_cover_size(row.compact);
    let cover_rect = Rect::from_center_size(
        pos2(cell.left() + size / 2.0 + 2.0, cell.center().y),
        Vec2::splat(size),
    );
    paint_cover(
        ui,
        &palette,
        app.item_image(row.item, app.art_px(size)).as_deref(),
        cover_rect,
        4.0,
        if row.item.is_track() {
            Icon::Music
        } else {
            Icon::Mic
        },
        Some(app.backend.art()),
    );
    if play {
        let painter = ui.painter().clone();
        let scrim = |alpha: u8| {
            painter.rect_filled(
                cover_rect,
                CornerRadius::same(4),
                Color32::from_black_alpha(alpha),
            );
        };
        if look.pending {
            scrim(140);
            let mut child = cell_child(ui, cover_rect, spinner);
            theme::spinner(&mut child, 16.0, Color32::WHITE);
        } else if look.hovered && !look.unavailable {
            scrim(140);
            let icon = if look.playing {
                Icon::PauseFilled
            } else {
                Icon::PlayFilled
            };
            theme::paint_icon(ui, icon, cover_rect, 16.0, Color32::WHITE);
        } else if look.playing {
            scrim(110);
            theme::paint_icon(ui, Icon::AudioLines, cover_rect, 16.0, palette.accent);
        }
    }
}

/// The date a song was added, after its artists, where the list has no
/// column for it.
fn inline_added(line: &mut Line<'_>, palette: &Palette, locale: Locale, added: &str) {
    line.text(
        "•",
        theme::regular(12.0),
        palette.secondary.gamma_multiply(0.6),
    );
    let now = jiff::Timestamp::now();
    let label = util::format_relative_date(locale, added, now);
    line.text(&label, theme::regular(12.0), palette.secondary);
    if let Some(wait) = util::relative_date_refresh_after(added, now) {
        line.ui().ctx().request_repaint_after(wait);
    }
}

/// The title cell: the song's name over its artists (one line in a thin
/// row), and the date it was added when `added` says the list has no
/// column for it. It draws into `ui` itself, its lines laid out where the
/// child Uis it once made put them (`Line`): a child per line cost more
/// than the text in it.
pub(crate) fn title_cell(
    ui: &mut Ui,
    id: egui::Id,
    app: &mut App,
    row: &TrackRow<'_>,
    look: &RowLook,
    title_rect: Rect,
    added: bool,
) {
    let palette = app.palette;
    let locale = app.locale;
    let row_height = title_rect.height();
    // An unplayable row is already faded whole.
    let title_color = if look.is_current {
        palette.accent
    } else {
        palette.text
    };
    let subtitle_color = if look.hovered {
        palette.text
    } else {
        palette.secondary
    };
    let added = row
        .added_at
        .filter(|a| added && !a.starts_with("1970-01-01"));
    let clip = ui.clip_rect();
    ui.set_clip_rect(title_rect.intersect(clip));
    if row.thin {
        let mut line = Line::new(ui, id, title_rect, 6.0);
        line.text(row.item.name(), theme::medium(14.0), title_color);
        match row.item {
            PlayableItem::Track(track) => {
                if track.explicit {
                    explicit_badge(&mut line, &palette);
                }
                line.text(
                    "•",
                    theme::regular(12.0),
                    palette.secondary.gamma_multiply(0.6),
                );
                artist_links(
                    &mut line,
                    app,
                    &track.artists,
                    theme::regular(13.0),
                    subtitle_color,
                );
                if let Some(added) = added {
                    inline_added(&mut line, &palette, locale, added);
                }
            }
            PlayableItem::Episode(episode) => {
                let subtitle = episode
                    .show
                    .as_ref()
                    .map(|show| show.name.clone())
                    .unwrap_or_default();
                if !subtitle.is_empty() {
                    line.text(
                        "•",
                        theme::regular(12.0),
                        palette.secondary.gamma_multiply(0.6),
                    );
                    let show_id = episode.show.as_ref().map(|show| show.id.clone());
                    let response = line.link(&subtitle, theme::regular(13.0), subtitle_color);
                    if response.clicked()
                        && let Some(id) = show_id
                    {
                        app.actions.push(Action::Open(Page::Show(id)));
                    }
                }
                if let Some(added) = added {
                    inline_added(&mut line, &palette, locale, added);
                }
            }
        }
    } else {
        // A column, top down from `title_rect`'s top and its padding, of two
        // `ui.horizontal` lines one point apart, each at least 16 points tall.
        let width = title_rect.width();
        let vertical_pad = ((row_height - 37.0) / 2.0).max(4.0);
        let line_rect = |top: f32| {
            let column = Rect::from_min_max(
                pos2(title_rect.left(), top),
                pos2(title_rect.right(), title_rect.bottom().max(top)),
            );
            let size = vec2(column.round_ui().width(), 16.0);
            let frame = egui::Align2::LEFT_TOP
                .align_size_within_rect(size, column)
                .round_ui();
            egui::Align2::LEFT_TOP
                .align_size_within_rect(size, frame)
                .round_ui()
        };
        let top = title_rect.top() + vertical_pad.round_ui();
        let mut line = Line::new(ui, id.with(0), line_rect(top), 6.0);
        line.set_max_width(width);
        line.text(row.item.name(), theme::medium(14.5), title_color);
        let top = line.bottom() + 1.0;
        let mut line = Line::new(ui, id.with(1), line_rect(top), 6.0);
        line.set_max_width(width);
        match row.item {
            PlayableItem::Track(track) => {
                if track.explicit {
                    explicit_badge(&mut line, &palette);
                }
                artist_links(
                    &mut line,
                    app,
                    &track.artists,
                    theme::regular(12.5),
                    subtitle_color,
                );
                if let Some(added) = added {
                    inline_added(&mut line, &palette, locale, added);
                }
            }
            PlayableItem::Episode(episode) => {
                let subtitle = episode
                    .show
                    .as_ref()
                    .map(|show| show.name.clone())
                    .unwrap_or_default();
                let show_id = episode.show.as_ref().map(|show| show.id.clone());
                let response = line.link(&subtitle, theme::regular(12.5), subtitle_color);
                if response.clicked()
                    && let Some(id) = show_id
                {
                    app.actions.push(Action::Open(Page::Show(id)));
                }
                if let Some(added) = added {
                    inline_added(&mut line, &palette, locale, added);
                }
            }
        }
    }
    ui.set_clip_rect(clip);
}

/// The album cell: a link to the song's album, drawn into `ui` itself
/// where a left-to-right child over `album_rect` would put it (`Line`).
pub(crate) fn album_cell(
    ui: &mut Ui,
    id: egui::Id,
    app: &mut App,
    row: &TrackRow<'_>,
    look: &RowLook,
    album_rect: Rect,
) {
    let clip = ui.clip_rect();
    ui.set_clip_rect(album_rect.intersect(clip));
    let spacing = ui.spacing().item_spacing.x;
    let response = album_link(&mut Line::new(ui, id, album_rect, spacing), app, row, look);
    if let Some(response) = response
        && let PlayableItem::Track(track) = row.item
        && let Some(album) = &track.album
        && !album.id.is_empty()
    {
        set_album_drag(
            ui.ctx(),
            &response,
            &album.uri,
            &album.name,
            pick_image(&album.images, 64),
        );
    }
    ui.set_clip_rect(clip);
}

/// The link to the song's album, where `ui` puts it.
fn album_link(
    ui: &mut impl Flow,
    app: &mut App,
    row: &TrackRow<'_>,
    look: &RowLook,
) -> Option<egui::Response> {
    let PlayableItem::Track(track) = row.item else {
        return None;
    };
    let Some(album) = &track.album else {
        return None;
    };
    let palette = app.palette;
    let subtitle_color = if look.hovered {
        palette.text
    } else {
        palette.secondary
    };
    let response = ui.draggable_link(&album.name, theme::regular(13.0), subtitle_color);
    if response.clicked() && !album.id.is_empty() {
        app.actions
            .push(Action::Open(Page::Album(album.id.clone())));
    }
    Some(response)
}

/// The cell naming who added the song.
pub(crate) fn added_by_cell(ui: &Ui, app: &App, palette: &Palette, row: &TrackRow<'_>, cell: Rect) {
    if let Some(adder) = row.added_by {
        let rtl = crate::bidi::is_rtl(adder);
        let room = adder_avatar_size(cell, adder);
        let picture = adder_avatar(app, row.added_by_id).filter(|_| room.is_some());
        let (left, right) = adder_text_span(cell, rtl, room);
        if room.is_some() {
            paint_cover(
                ui,
                palette,
                picture,
                adder_avatar_rect(cell, rtl, ADDER_AVATAR),
                ADDER_AVATAR / 2.0,
                Icon::User,
                Some(app.backend.art()),
            );
        }
        let clipped = ui.painter().with_clip_rect(cell.intersect(ui.clip_rect()));
        crate::bidi::paint_line(
            &clipped,
            left,
            right,
            cell.center().y,
            adder,
            theme::regular(13.0),
            palette.secondary,
        );
    }
}

/// The date-added cell.
pub(crate) fn added_cell(ui: &Ui, app: &App, row: &TrackRow<'_>, cell: Rect) {
    // Spotify stamps the epoch on dates it never recorded; an empty
    // cell is truer than January 1970.
    if let Some(added) = row
        .added_at
        .filter(|added| !added.starts_with("1970-01-01"))
    {
        let now = jiff::Timestamp::now();
        let label = util::format_relative_date(app.locale, added, now);
        ui.painter().text(
            pos2(cell.left(), cell.center().y),
            egui::Align2::LEFT_CENTER,
            &label,
            theme::regular(13.0),
            app.palette.secondary,
        );
        // Relative labels cross a boundary while the table is idle, so
        // wake at the next boundary rather than every second.
        if let Some(wait) = util::relative_date_refresh_after(added, now) {
            ui.ctx().request_repaint_after(wait);
        }
    }
}

/// The play-count cell.
pub(crate) fn plays_cell(ui: &Ui, app: &App, row: &TrackRow<'_>, cell: Rect) {
    if let Some(plays) = app.play_counts.get(row.item.uri()) {
        ui.painter().text(
            pos2(cell.left(), cell.center().y),
            egui::Align2::LEFT_CENTER,
            util::format_count(*plays),
            theme::regular(13.0),
            app.palette.secondary,
        );
    }
}

/// The Like button, shown on a hovered or liked row, in its cell,
/// `heart_rect`: sensed as `id` over the whole cell and drawn in its
/// middle, as a centred child Ui over the cell once held it.
pub(crate) fn heart_cell(
    ui: &Ui,
    app: &mut App,
    row: &TrackRow<'_>,
    look: &RowLook,
    heart_rect: Rect,
    id: egui::Id,
) {
    if !row.item.is_track() {
        return;
    }
    let saved = app.is_saved(row.item.uri());
    let hidden = heart_hidden(ui, look, saved, id);
    let (icon, color, hover, tooltip) = heart_look(app, saved);
    if theme::icon_button_in_cell(
        ui, id, heart_rect, icon, 16.0, color, hover, hidden, &tooltip,
    )
    .clicked()
    {
        app.actions
            .push(Action::ToggleSaved(row.item.uri().to_string()));
    }
}

/// The Like button centred in `rect`, sensed as `id`, for a painted table
/// cell: no Ui of its own, so a row moved aside for a drop only moves
/// `rect`.
pub(crate) fn heart_button_at(
    ui: &Ui,
    id: egui::Id,
    rect: Rect,
    app: &mut App,
    row: &TrackRow<'_>,
    look: &RowLook,
) {
    if !row.item.is_track() {
        return;
    }
    let saved = app.is_saved(row.item.uri());
    let hidden = heart_hidden(ui, look, saved, id);
    let (icon, color, hover, tooltip) = heart_look(app, saved);
    if theme::icon_button_at(ui, id, rect, icon, 16.0, color, hover, hidden, &tooltip).clicked() {
        app.actions
            .push(Action::ToggleSaved(row.item.uri().to_string()));
    }
}

/// A song row button's name, `msgid` in `locale`, looked up once per
/// language: every row names its Like and More buttons every frame. A
/// change of language starts the names over.
fn row_button_name(locale: Locale, msgid: &'static str) -> std::rc::Rc<str> {
    type Names = (Option<Locale>, Vec<(&'static str, std::rc::Rc<str>)>);
    thread_local! {
        static NAMES: std::cell::RefCell<Names> = const { std::cell::RefCell::new((None, Vec::new())) };
    }
    NAMES.with_borrow_mut(|(of, names)| {
        if *of != Some(locale) {
            *of = Some(locale);
            names.clear();
        }
        if let Some((_, name)) = names.iter().find(|(id, _)| *id == msgid) {
            return name.clone();
        }
        let name: std::rc::Rc<str> = gettext(locale, msgid).into();
        names.push((msgid, name.clone()));
        name
    })
}

/// Whether the Like button `id` hides: off hover, unliked and without
/// the focus.
fn heart_hidden(ui: &Ui, look: &RowLook, saved: Option<bool>, id: egui::Id) -> bool {
    !look.hovered && saved != Some(true) && !ui.memory(|memory| memory.has_focus(id))
}

/// The Like button's icon, colour, hover colour and name.
fn heart_look(app: &App, saved: Option<bool>) -> (Icon, Color32, Color32, std::rc::Rc<str>) {
    let palette = app.palette;
    // A liked heart stays green under the pointer.
    if saved == Some(true) {
        (
            Icon::HeartFilled,
            palette.accent,
            palette.accent_hover,
            row_button_name(app.locale, "Remove from Liked Songs"),
        )
    } else {
        (
            Icon::Heart,
            palette.secondary,
            palette.text,
            row_button_name(app.locale, "Save to Liked Songs"),
        )
    }
}

/// The duration cell, right-aligned.
pub(crate) fn duration_cell(ui: &Ui, palette: &Palette, row: &TrackRow<'_>, cell: Rect) {
    ui.painter().text(
        pos2(cell.right() - 6.0, cell.center().y),
        egui::Align2::RIGHT_CENTER,
        util::format_duration_ms(row.item.duration_ms()),
        theme::regular(13.0),
        palette.secondary,
    );
}

/// The More button and its menu, `menu_id`, in its cell, `more_rect`:
/// sensed as `id` over the whole cell and drawn in its middle, as a
/// centred child Ui over the cell once held it.
pub(crate) fn more_cell(
    ui: &Ui,
    app: &mut App,
    row: &TrackRow<'_>,
    look: &RowLook,
    more_rect: Rect,
    menu_id: egui::Id,
    id: egui::Id,
) {
    let hidden = more_hidden(ui, look, menu_id, id);
    let palette = app.palette;
    let more = theme::icon_button_in_cell(
        ui,
        id,
        more_rect,
        Icon::Ellipsis,
        18.0,
        palette.secondary,
        palette.text,
        hidden,
        &row_button_name(app.locale, "More"),
    );
    more_menu(&more, app, row, menu_id);
}

/// The More button centred in `rect`, sensed as `id`, and its menu,
/// `menu_id`, for a painted table cell.
pub(crate) fn more_button_at(
    ui: &Ui,
    id: egui::Id,
    rect: Rect,
    app: &mut App,
    row: &TrackRow<'_>,
    look: &RowLook,
    menu_id: egui::Id,
) {
    let hidden = more_hidden(ui, look, menu_id, id);
    let palette = app.palette;
    let more = theme::icon_button_at(
        ui,
        id,
        rect,
        Icon::Ellipsis,
        18.0,
        palette.secondary,
        palette.text,
        hidden,
        &row_button_name(app.locale, "More"),
    );
    more_menu(&more, app, row, menu_id);
}

/// Whether the More button `id` hides: off hover, its menu shut, without
/// the focus. The row's menu stays alive while it is open: when the
/// button existed only on a hovered row, the pointer's trip to the menu
/// could leave the row and close it before anything was clicked.
fn more_hidden(ui: &Ui, look: &RowLook, menu_id: egui::Id, id: egui::Id) -> bool {
    !look.hovered
        && !egui::Popup::is_id_open(ui.ctx(), menu_id)
        && !ui.memory(|memory| memory.has_focus(id))
}

/// The row's menu, `menu_id`, on its More button.
fn more_menu(more: &egui::Response, app: &mut App, row: &TrackRow<'_>, menu_id: egui::Id) {
    fastframe_ui::Menu::new().id(menu_id).show(more, |ui| {
        item_menu_at(
            ui,
            app,
            row.item,
            Some(row.context),
            Some(row.index),
            row.position,
        )
    });
}

/// What a click on the row did: a double click (or the keyboard) plays
/// it, a click on its play `control` plays or pauses it, and a click on
/// its body picks it, as the returned pick says. Also opens the row's
/// context menu.
pub(crate) fn row_clicks(
    ui: &Ui,
    app: &mut App,
    row: &TrackRow<'_>,
    look: &RowLook,
    response: &egui::Response,
    control: Option<Rect>,
) -> Option<RowPick> {
    let mut pick = None;
    let unavailable = look.unavailable;
    let accessible_click = response.clicked() && response.interact_pointer_pos().is_none();
    if ui.is_enabled() && (response.double_clicked() || accessible_click) && !unavailable {
        app.actions.push(Action::PlayFromRow {
            context: row.context.clone(),
            uri: row.item.uri().to_string(),
            index: row.index as u32,
        });
    } else if ui.is_enabled() && response.clicked() {
        let on_control = control.is_some_and(|control_rect| {
            response
                .interact_pointer_pos()
                .is_some_and(|pos| control_rect.contains(pos))
        });
        if on_control && !unavailable {
            if look.is_current {
                app.actions.push(Action::TogglePlay);
            } else {
                app.actions.push(Action::PlayFromRow {
                    context: row.context.clone(),
                    uri: row.item.uri().to_string(),
                    index: row.index as u32,
                });
            }
        } else if !on_control {
            // The body of the row, which plays nothing on a single click.
            response.request_focus();
            let modifiers = ui.input(|input| input.modifiers);
            pick = Some(if modifiers.shift {
                RowPick::Range
            } else if modifiers.command {
                RowPick::Toggle
            } else {
                RowPick::Only
            });
        }
    }
    fastframe_ui::Menu::new().show_context(response, |ui| {
        // Right-clicking one of several picked rows acts on all of
        // them; on anything else it is the ordinary single-song menu,
        // including a picked row that is the only one picked.
        if row.picked && row.picked_songs.len() > 1 {
            // Every picked row shares this table's context, so one
            // editable playlist covers the whole selection, including
            // a sorted or filtered view where removal stays URI-based.
            let editable = match row.context {
                RowContext::Context {
                    editable_playlist: Some(playlist),
                    ..
                }
                | RowContext::View {
                    editable_playlist: Some(playlist),
                    ..
                } => Some(playlist),
                _ => None,
            };
            picked_menu(ui, app, row.picked_songs, row.picked_positions, editable);
        } else {
            item_menu_at(
                ui,
                app,
                row.item,
                Some(row.context),
                Some(row.index),
                row.position,
            );
        }
    });
    pick
}

/// Scroll the enclosing list while a held drag approaches its visible edges.
/// Call only from a list that accepts the current payload.
pub(crate) fn scroll_during_drag(ui: &Ui) {
    let viewport = ui.clip_rect();
    let Some(pos) = ui.ctx().pointer_hover_pos() else {
        return;
    };
    if !ui.is_enabled()
        || !ui.rect_contains_pointer(viewport)
        || !ui.input(|input| input.focused && input.pointer.primary_down())
    {
        return;
    }
    let edge = 48.0_f32.min(viewport.height() / 2.0);
    if edge <= 0.0 {
        return;
    }
    let strength = if pos.y < viewport.top() + edge {
        (viewport.top() + edge - pos.y) / edge
    } else if pos.y > viewport.bottom() - edge {
        -(pos.y - viewport.bottom() + edge) / edge
    } else {
        return;
    };
    // Logical pixels per second, independent of display scale and frame rate.
    // No animation tail: moving away from the edge or dropping stops at once.
    let delta = strength * 900.0 * ui.input(|input| input.stable_dt.min(0.05));
    ui.scroll_with_delta_animation(vec2(0.0, delta), egui::style::ScrollAnimation::none());
    ui.ctx().request_repaint();
}

fn dragged_items(
    item: &PlayableItem,
    picked: bool,
    picked_songs: &[PlayableItem],
) -> Vec<PlayableItem> {
    if picked && !picked_songs.is_empty() {
        picked_songs.to_vec()
    } else {
        vec![item.clone()]
    }
}

fn drag_label(locale: Locale, track: &DragTrack) -> String {
    match track.items.as_slice() {
        [] => track.title.clone(),
        [item] => item.name().to_string(),
        [first, rest @ ..] => ngettext(
            locale,
            // Translators: The label beside the pointer while songs are dragged. {name} is the first song's name and {count} how many more songs are dragged with it.
            "{name} + {count} more",
            "{name} + {count} more",
            rest.len() as u32,
        )
        .replace("{name}", first.name())
        .replace("{count}", &rest.len().to_string()),
    }
}

/// The chip that rides the pointer while a song is being dragged.
pub fn drag_ghost(ctx: &egui::Context, palette: &Palette, locale: Locale) {
    // Songs, albums, and sidebar rows ride the pointer the same way.
    let chip = egui::DragAndDrop::payload::<DragTrack>(ctx)
        .map(|track| (drag_label(locale, &track), track.image.clone()))
        .or_else(|| {
            egui::DragAndDrop::payload::<DragAlbum>(ctx)
                .map(|album| (album.title.clone(), album.image.clone()))
        })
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
    egui::Area::new(egui::Id::unique("drag-ghost"))
        .order(egui::Order::Tooltip)
        .interactable(false)
        .fixed_pos(pos + vec2(16.0, 6.0))
        .show(ctx, |ui| {
            ui.set_opacity(0.9);
            egui::Frame::new()
                .fill(palette.overlay)
                .stroke(Stroke::new(1.0, palette.outline))
                .corner_radius(CornerRadius::same(theme::RADIUS))
                .inner_margin(egui::Margin::symmetric(10, 6))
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
                        cover(ui, palette, image.as_deref(), 24.0, 4.0, Icon::Music);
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

pub(crate) fn explicit_badge(line: &mut Line<'_>, palette: &Palette) {
    let rect = line.square(15.0);
    let painter = line.ui().painter();
    painter.rect_filled(rect, CornerRadius::same(2), palette.secondary);
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        "E",
        theme::bold(9.5),
        palette.window,
    );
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

pub struct CardResponse {
    /// Give attached menus an item-based ID: hovering a Play button can shift
    /// later cards' automatic response IDs.
    pub response: egui::Response,
    pub clicked: bool,
    pub play: bool,
}

/// The cover a [`card`] shows: its shape and what its play control does.
#[derive(Clone, Copy, Default)]
pub struct CardCover {
    /// A circular cover, as an artist's portrait.
    pub circular: bool,
    /// Hover offers a play control; cards that only navigate leave it off.
    pub playable: bool,
    /// The card's context is the one playing, so the control pauses.
    pub playing: bool,
}

impl CardCover {
    /// A square cover that plays on hover.
    pub fn square(playing: bool) -> Self {
        Self {
            playable: true,
            playing,
            ..Self::default()
        }
    }

    /// A circular artist portrait that plays on hover.
    pub fn portrait(playing: bool) -> Self {
        Self {
            circular: true,
            ..Self::square(playing)
        }
    }
}

/// Fixed height of a [`card`] row for virtualised grids.
pub fn card_row_height(ui: &mut Ui) -> f32 {
    const PAD: f32 = 12.0;
    const TITLE_GAP: f32 = 10.0;
    const SUBTITLE_GAP: f32 = 2.0;
    const BOTTOM_PAD: f32 = 8.0;
    let image_size = CARD_ART;
    let title_font = theme::semibold(14.0);
    let subtitle_font = theme::regular(12.5);
    let (title_row, subtitle_row) = ui.fonts_mut(|fonts| {
        (
            fonts.row_height(&title_font),
            fonts.row_height(&subtitle_font),
        )
    });
    PAD + image_size + TITLE_GAP + title_row + SUBTITLE_GAP + 2.0 * subtitle_row + BOTTOM_PAD
}

/// A cover-and-title card for grids and shelves.
pub fn card(
    ui: &mut Ui,
    app: &mut App,
    image: Option<&str>,
    title: &str,
    subtitle: &str,
    cover: CardCover,
) -> CardResponse {
    let CardCover {
        circular,
        playable,
        playing,
    } = cover;
    let palette = app.palette;
    const PAD: f32 = 12.0;
    const TITLE_GAP: f32 = 10.0;
    const SUBTITLE_GAP: f32 = 2.0;
    const BOTTOM_PAD: f32 = 8.0;
    let image_size = CARD_ART;
    let text_width = image_size;
    let title_font = theme::semibold(14.0);
    let subtitle_font = theme::regular(12.5);
    // Every card reserves the title row and two subtitle rows, whatever its
    // own subtitle needs: a two-line subtitle then sits inside the hover
    // background, and a shelf that mixes one- and two-line subtitles keeps
    // its covers on one line instead of centring cards of different heights.
    let (title_row, subtitle_row) = ui.fonts_mut(|fonts| {
        (
            fonts.row_height(&title_font),
            fonts.row_height(&subtitle_font),
        )
    });
    let height =
        PAD + image_size + TITLE_GAP + title_row + SUBTITLE_GAP + 2.0 * subtitle_row + BOTTOM_PAD;
    let (rect, response) =
        ui.allocate_exact_size(vec2(CARD_WIDTH, height), Sense::click_and_drag());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Button,
            ui.is_enabled(),
            format!("{title}, {subtitle}"),
        )
    });
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    let mut play = false;
    if ui.is_rect_visible(rect) {
        let hovered = ui.rect_contains_pointer(rect);
        if hovered {
            ui.painter().rect_filled(
                rect,
                CornerRadius::same(theme::RADIUS),
                palette
                    .surface_hover
                    .gamma_multiply(if palette.dark { 0.8 } else { 1.0 }),
            );
        }
        let image_rect = Rect::from_min_size(rect.min + vec2(PAD, PAD), Vec2::splat(image_size));
        let radius = if circular { image_size / 2.0 } else { 6.0 };
        paint_shadow(ui, &palette, image_rect, radius);
        paint_cover(
            ui,
            &palette,
            image,
            image_rect,
            radius,
            if circular { Icon::User } else { Icon::Music },
            Some(app.backend.art()),
        );
        let text_left = rect.left() + PAD;
        let title_galley = ellipsized(ui, title, title_font, palette.text, text_width, 1);
        let title_rect = Rect::from_min_size(
            pos2(text_left, image_rect.bottom() + TITLE_GAP),
            vec2(text_width, title_row),
        );
        let title_pos = match title_galley.job.halign {
            Align::RIGHT => pos2(title_rect.right(), title_rect.top()),
            Align::Center => pos2(title_rect.center().x, title_rect.top()),
            _ => title_rect.min,
        };
        ui.painter().galley(title_pos, title_galley, palette.text);
        let subtitle_galley = ellipsized(
            ui,
            subtitle,
            subtitle_font,
            palette.secondary,
            text_width,
            2,
        );
        let subtitle_rect = Rect::from_min_size(
            pos2(text_left, title_rect.bottom() + SUBTITLE_GAP),
            vec2(text_width, 2.0 * subtitle_row),
        );
        let subtitle_pos = match subtitle_galley.job.halign {
            Align::RIGHT => pos2(subtitle_rect.right(), subtitle_rect.top()),
            Align::Center => pos2(subtitle_rect.center().x, subtitle_rect.top()),
            _ => subtitle_rect.min,
        };
        ui.painter()
            .galley(subtitle_pos, subtitle_galley, palette.secondary);

        if playable && hovered {
            let button_rect = Rect::from_center_size(
                pos2(image_rect.right() - 26.0, image_rect.bottom() - 26.0),
                Vec2::splat(44.0),
            );
            let mut child = ui.new_child(
                UiBuilder::new()
                    .max_rect(button_rect)
                    .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
            );
            play = theme::circle_button(
                &mut child,
                if playing {
                    Icon::PauseFilled
                } else {
                    Icon::PlayFilled
                },
                44.0,
                palette.accent,
                palette.accent_hover,
                palette.on_accent,
                &gettext(app.locale, if playing { "Pause" } else { "Play" }),
            )
            .clicked();
        }
    }
    crate::autoscroll::row(ui, &response);
    theme::focus_ring(ui, &response);
    CardResponse {
        clicked: response.clicked() && !play,
        response,
        play,
    }
}

/// A horizontal shelf of cards with a title.
pub fn shelf(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    id: &str,
    title: &str,
    add_contents: impl FnOnce(&mut Ui),
) {
    ui.add_space(8.0);
    theme::section_title(ui, palette, title);
    shelf_cards(ui, palette, locale, id, add_contents);
}

/// A shelf whose title opens a page, as Your top songs does; true when the
/// title was clicked.
pub fn linked_shelf(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    id: &str,
    title: &str,
    add_contents: impl FnOnce(&mut Ui),
) -> bool {
    ui.add_space(8.0);
    let clicked = theme::link(ui, title, theme::bold(17.0), palette.text).clicked();
    shelf_cards(ui, palette, locale, id, add_contents);
    clicked
}

/// The diameter of the round arrows over a shelf's edges.
const SHELF_ARROW: f32 = 32.0;
/// How far inside the shelf's edge an arrow sits.
const SHELF_ARROW_INSET: f32 = 8.0;

/// Whether the widget with the keyboard's focus shows inside `area` of `ui`.
fn keyboard_within(ui: &Ui, area: Rect) -> bool {
    // Reading a widget's response while the pointer presses elsewhere takes
    // the focus from it, even when it was given in this same frame.
    if ui.input(|input| input.pointer.any_pressed() || input.pointer.any_click()) {
        return false;
    }
    ui.memory(|memory| memory.focused())
        .and_then(|id| ui.ctx().read_response(id))
        .is_some_and(|focused| {
            let shown = focused.interact_rect.intersect(area);
            focused.layer_id == ui.layer_id() && shown.is_positive()
        })
}

/// A shelf's cards in one row that scrolls sideways. It draws no scroll bar:
/// while the pointer is over the row, or the keyboard is in it, a round arrow
/// over each edge with more beyond it glides the shelf a page that way. The
/// cards also scroll when dragged, as on a touch screen, and with a sideways
/// wheel, a trackpad, or Shift and the wheel.
fn shelf_cards(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    id: &str,
    add_contents: impl FnOnce(&mut Ui),
) {
    ui.add_space(4.0);
    let shelf_id = ui.make_persistent_id(("shelf", id));
    let page_key = shelf_id.with("page");
    let paged = ui.ctx().data_mut(|data| data.remove_temp::<f32>(page_key));
    let shelf = crate::autoscroll::show(
        ui,
        id,
        egui::ScrollArea::horizontal()
            .auto_shrink([false, true])
            .scroll_source(egui::scroll_area::ScrollSource::ALL)
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden),
        egui::Vec2b::new(true, false),
        |ui| {
            // An arrow's page glides like a wheel turn, within this shelf.
            if let Some(delta) = paged {
                ui.scroll_with_delta(vec2(-delta, 0.0));
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = CARD_GAP / 2.0;
                add_contents(ui);
            });
        },
    );
    let mut view = shelf.inner_rect;
    // The available height can be taller than a card or shrink to almost
    // nothing at the foot of the page. Clip the arrows with the cards
    // without moving them as the page scrolls.
    view.max.y = view.top() + shelf.content_size.y;
    let end = shelf.content_size.x - view.width();
    // At rest nothing covers the cards.
    if end > 1.0 && (ui.rect_contains_pointer(view) || keyboard_within(ui, view)) {
        let offset = shelf.state.clamped_offset().x;
        // Centre on the complete card, including its title and subtitle.
        let y = view.center().y;
        let reach = SHELF_ARROW_INSET + SHELF_ARROW / 2.0;
        let arrows = [
            (
                Icon::ChevronLeft,
                -view.width(),
                offset > 1.0,
                view.left() + reach,
                gettext(locale, "Scroll left"),
            ),
            (
                Icon::ChevronRight,
                view.width(),
                offset < end - 1.0,
                view.right() - reach,
                gettext(locale, "Scroll right"),
            ),
        ];
        for (index, (icon, delta, more, x, label)) in arrows.into_iter().enumerate() {
            if !more {
                continue;
            }
            let rect = Rect::from_center_size(pos2(x, y), Vec2::splat(SHELF_ARROW));
            let shadow = egui::epaint::Shadow {
                offset: [0, 2],
                blur: 8,
                spread: 0,
                color: palette.shadow,
            };
            let round = CornerRadius::same((SHELF_ARROW / 2.0) as u8);
            ui.painter().add(shadow.as_shape(rect, round));
            let clicked = theme::circle_button_in_cell(
                ui,
                shelf_id.with(("arrow", index)),
                rect,
                icon,
                SHELF_ARROW,
                palette.overlay,
                palette.surface_active,
                palette.text,
                &label,
            )
            .clicked();
            if clicked {
                ui.ctx().data_mut(|data| data.insert_temp(page_key, delta));
                ui.ctx().request_repaint();
            }
        }
    }
    ui.add_space(12.0);
}

/// A wrapping grid of cards.
pub fn grid(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui)) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(CARD_GAP / 2.0, CARD_GAP);
        add_contents(ui);
    });
}

/// The colour of a skeleton's shapes: the surface a loaded row or card
/// draws on, so the page keeps its look while it loads.
fn skeleton_fill(palette: &Palette) -> egui::Color32 {
    palette
        .surface_hover
        .gamma_multiply(if palette.dark { 0.9 } else { 1.0 })
}

/// How wide a skeleton's text bar is, as a share of its room: varied by
/// row so the placeholder reads as a list rather than a grid.
fn skeleton_share(index: usize, line: usize) -> f32 {
    const SHARES: [f32; 5] = [0.62, 0.48, 0.71, 0.55, 0.4];
    SHARES[(index * 2 + line) % SHARES.len()] * if line == 0 { 1.0 } else { 0.7 }
}

/// Placeholder rows shaped like the songs a page is loading, in place of a
/// spinner (#674): a cover and two lines each. They are drawn once and do
/// not move, so loading asks for no frames. Screen readers hear Loading….
pub fn skeleton_rows(ui: &mut Ui, palette: &Palette, locale: Locale, count: usize) {
    let fill = skeleton_fill(palette);
    let (rect, response) = ui.allocate_exact_size(
        vec2(ui.available_width(), theme::ROW_HEIGHT * count as f32),
        Sense::hover(),
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Label, true, gettext(locale, "Loading…"))
    });
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter_at(rect);
    for index in 0..count {
        let top = rect.top() + theme::ROW_HEIGHT * index as f32;
        let cover = Rect::from_min_size(
            pos2(rect.left() + 12.0, top + (theme::ROW_HEIGHT - 40.0) / 2.0),
            Vec2::splat(40.0),
        );
        painter.rect_filled(cover, CornerRadius::same(4), fill);
        let room = (rect.right() - cover.right() - 32.0).clamp(0.0, 420.0);
        for (line, (y, height)) in [(top + 18.0, 10.0), (top + 34.0, 8.0)]
            .into_iter()
            .enumerate()
        {
            let bar = Rect::from_min_size(
                pos2(cover.right() + 14.0, y),
                vec2(room * skeleton_share(index, line), height),
            );
            painter.rect_filled(bar, CornerRadius::same(4), fill);
        }
    }
}

/// Placeholder cards for a shelf that is loading, the size of the cards it
/// will show, round for artists. Like [`skeleton_rows`], they do not move.
pub fn skeleton_cards(ui: &mut Ui, palette: &Palette, locale: Locale, count: usize, round: bool) {
    const PAD: f32 = 12.0;
    let height = PAD + CARD_ART + 10.0 + 14.0 + 6.0 + 10.0 + PAD;
    skeleton_cards_sized(ui, palette, locale, count, round, height);
}

/// Fills a previous card grid's height with placeholders. Each row uses at
/// least the loaded card height, including its two subtitle lines, and shares
/// any extra room (such as the old Load more button) across the rows.
pub fn skeleton_cards_filling(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    count: usize,
    round: bool,
    min_height: f32,
) {
    let spacing = CARD_GAP / 2.0;
    let columns = ((ui.available_width() + spacing) / (CARD_WIDTH + spacing))
        .floor()
        .max(1.0) as usize;
    let rows = count.max(1).div_ceil(columns);
    let height = ((min_height - CARD_GAP * rows.saturating_sub(1) as f32) / rows as f32)
        .max(card_row_height(ui));
    skeleton_cards_sized(ui, palette, locale, count, round, height);
}

/// Draws skeleton covers and text at an explicitly chosen row height.
fn skeleton_cards_sized(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    count: usize,
    round: bool,
    height: f32,
) {
    let fill = skeleton_fill(palette);
    const PAD: f32 = 12.0;
    for index in 0..count {
        let (rect, response) = ui.allocate_exact_size(vec2(CARD_WIDTH, height), Sense::hover());
        if index == 0 {
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Label, true, gettext(locale, "Loading…"))
            });
        }
        if !ui.is_rect_visible(rect) {
            continue;
        }
        let painter = ui.painter();
        let art = Rect::from_min_size(rect.min + vec2(PAD, PAD), Vec2::splat(CARD_ART));
        let radius = if round { CARD_ART / 2.0 } else { 6.0 };
        painter.rect_filled(art, CornerRadius::same(radius as u8), fill);
        let title = Rect::from_min_size(
            pos2(art.left(), art.bottom() + 12.0),
            vec2(CARD_ART * skeleton_share(index, 0), 12.0),
        );
        painter.rect_filled(title, CornerRadius::same(4), fill);
        let subtitle = Rect::from_min_size(
            pos2(art.left(), title.bottom() + 8.0),
            vec2(CARD_ART * skeleton_share(index, 1), 9.0),
        );
        painter.rect_filled(subtitle, CornerRadius::same(4), fill);
    }
}

pub fn loading_row(ui: &mut Ui, palette: &Palette, locale: Locale) {
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        theme::spinner(ui, 18.0, palette.accent);
        theme::subtle(ui, palette, &gettext(locale, "Loading…"));
    });
}

pub fn sanitize_error_message<'a>(message: &'a str, locale: Locale) -> std::borrow::Cow<'a, str> {
    if message.contains("http://")
        || message.contains("https://")
        || message.contains("error sending request for url")
        || message.contains("dns error")
        || message.contains("connection closed")
    {
        gettext(locale, "Network connection error. Check your connection.")
    } else {
        std::borrow::Cow::Borrowed(message)
    }
}

pub fn error_row(ui: &mut Ui, app: &mut App, message: &str, retry: Option<Page>) {
    let palette = app.palette;
    let sanitized = sanitize_error_message(message, app.locale);
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        theme::icon(ui, Icon::CircleAlert, 16.0, palette.danger);
        theme::text(
            ui,
            sanitized.as_ref(),
            theme::regular(13.0),
            palette.secondary,
        );
        if let Some(page) = retry
            && theme::soft_button(
                ui,
                &palette,
                Some(Icon::Refresh),
                &gettext(app.locale, "Retry"),
                false,
            )
            .clicked()
        {
            app.actions.push(Action::Reload(page));
        }
    });
}

/// Where a page has nothing to show: fastframe-ui's empty state.
pub fn empty_state(ui: &mut Ui, palette: &Palette, icon: Icon, title: &str, body: &str) {
    ui.add_space(48.0);
    ui.add(
        fastframe_ui::Empty::new()
            .icon(icon.image(palette.dim, 40.0))
            .title(title)
            .description(body),
    );
}

pub enum SliderEvent {
    None,
    Dragging(f32),
    Committed(f32),
}

/// Whole notches the wheel turned over `response` since last asked, up
/// being positive: fastframe-ui's, which came from here.
pub use fastframe_ui::wheel_notches;

/// A thin horizontal slider whose handle appears on hover, for seeking and
/// volume. `value` is 0..=1.
pub fn thin_slider(
    ui: &mut Ui,
    palette: &Palette,
    id: egui::Id,
    label: &str,
    value: f32,
    width: f32,
    wheel_step: Option<f32>,
) -> SliderEvent {
    let (_, rect) = ui.allocate_space(vec2(width, 16.0));
    thin_slider_at(ui, palette, id, label, value, rect, wheel_step)
}

/// A [`thin_slider`] over `rect`, without a place in `ui`'s layout.
pub fn thin_slider_at(
    ui: &Ui,
    palette: &Palette,
    id: egui::Id,
    label: &str,
    value: f32,
    rect: Rect,
    wheel_step: Option<f32>,
) -> SliderEvent {
    let response = ui.interact(rect, id, Sense::click_and_drag());
    let dragging_value = ui.data(|data| data.get_temp::<f32>(id));
    let pointer_value = response
        .interact_pointer_pos()
        .map(|pos| ((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0));
    let mut event = SliderEvent::None;
    // Preview on press, before egui's click-or-drag movement threshold.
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
    if let Some(step) = wheel_step
        && response.enabled()
    {
        let notches = wheel_notches(ui, &response);
        if notches != 0 {
            event = SliderEvent::Committed((value + step * notches as f32).clamp(0.0, 1.0));
        }
    }
    let step = wheel_step.unwrap_or(0.01);
    let focused = response.has_focus();
    if focused {
        ui.memory_mut(|memory| {
            memory.set_focus_lock_filter(
                response.id,
                egui::EventFilter {
                    horizontal_arrows: true,
                    ..Default::default()
                },
            )
        });
    }
    if response.enabled() {
        ui.input(|input| {
            use egui::accesskit::{Action, ActionData};
            let mut change = input.num_accesskit_action_requests(response.id, Action::Increment)
                as i32
                - input.num_accesskit_action_requests(response.id, Action::Decrement) as i32;
            if focused {
                change += input.num_presses(egui::Key::ArrowRight) as i32
                    - input.num_presses(egui::Key::ArrowLeft) as i32;
            }
            if change != 0 {
                event = SliderEvent::Committed((value + change as f32 * step).clamp(0.0, 1.0));
            }
            for request in input.accesskit_action_requests(response.id, Action::SetValue) {
                if let Some(ActionData::NumericValue(value)) = request.data
                    && value.is_finite()
                {
                    event = SliderEvent::Committed((value / 100.0).clamp(0.0, 1.0) as f32);
                }
            }
        });
    }
    let shown = match &event {
        SliderEvent::Dragging(v) => *v,
        SliderEvent::Committed(v) => *v,
        SliderEvent::None => dragging_value.unwrap_or(value),
    };
    response
        .widget_info(|| egui::WidgetInfo::slider(ui.is_enabled(), f64::from(shown) * 100.0, label));
    ui.ctx().accesskit_node_builder(response.id, |node| {
        use egui::accesskit::Action;
        node.set_min_numeric_value(0.0);
        node.set_max_numeric_value(100.0);
        node.set_numeric_value_step(f64::from(step) * 100.0);
        node.add_action(Action::SetValue);
        if shown > 0.0 {
            node.add_action(Action::Decrement);
        }
        if shown < 1.0 {
            node.add_action(Action::Increment);
        }
    });
    if ui.is_rect_visible(rect) {
        let active = response.hovered()
            || response.has_focus()
            || response.dragged()
            || dragging_value.is_some();
        let bar = Rect::from_center_size(rect.center(), vec2(rect.width(), 4.0));
        let track_color = if palette.dark {
            Color32::from_white_alpha(50)
        } else {
            Color32::from_black_alpha(40)
        };
        ui.painter().rect_filled(bar, 2.0, track_color);
        let filled = Rect::from_min_max(
            bar.min,
            pos2(bar.left() + bar.width() * shown.clamp(0.0, 1.0), bar.max.y),
        );
        let fill = if active { palette.accent } else { palette.text };
        ui.painter().rect_filled(filled, 2.0, fill);
        if active {
            ui.painter()
                .circle_filled(pos2(filled.right(), bar.center().y), 6.0, palette.text);
        }
    }
    event
}

/// A tab-like chip row: returns the newly selected index, if any.
pub fn chips<T: PartialEq + Copy>(
    ui: &mut Ui,
    palette: &Palette,
    options: &[(T, &str)],
    current: T,
) -> Option<T> {
    let mut selected = None;
    let id = ui.next_auto_id();
    chip_row(ui, id, palette.window, |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        for (value, label) in options {
            let chip = theme::soft_button(ui, palette, None, label, *value == current);
            if chip.clicked() {
                chip.scroll_to_me(None);
                selected = Some(*value);
            }
        }
    });
    selected
}

/// Chips for a list of any length, such as installed skins: they wrap onto as
/// many rows as they need, so every choice is in sight.
pub fn wrapped_chips<T: PartialEq + Copy>(
    ui: &mut Ui,
    palette: &Palette,
    options: &[(T, &str)],
    current: T,
) -> Option<T> {
    let mut selected = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        for (value, label) in options {
            if theme::soft_button(ui, palette, None, label, *value == current).clicked() {
                selected = Some(*value);
            }
        }
    });
    selected
}

/// How wide the fade over a chip row's clipped edge is.
const CHIP_FADE: f32 = 24.0;

/// One row of chips that scrolls when it overflows. It draws no scroll bar,
/// which has no room of its own and would lie over the chips: the clipped
/// chip and a fade into `fill` say there is more. A plain mouse wheel scrolls
/// the row, since most mice have no sideways wheel.
pub fn chip_row(
    ui: &mut Ui,
    id: egui::Id,
    fill: egui::Color32,
    add_contents: impl FnOnce(&mut Ui),
) {
    // The wheel setting holds for the row alone, set and put back rather
    // than kept in a scope of its own: a Ui per row cost more than the
    // setting.
    let style = std::sync::Arc::clone(ui.style());
    ui.style_mut().always_scroll_the_only_direction = true;
    let row = egui::ScrollArea::horizontal()
        .id_salt(id)
        .animated(false)
        .auto_shrink([false, true])
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show(ui, |ui| {
            ui.horizontal(add_contents);
        });
    ui.set_style(style);
    let rect = row.inner_rect;
    let hidden = row.content_size.x - row.state.clamped_offset().x - rect.width();
    if hidden > 0.5 {
        let fade = Rect::from_min_max(pos2(rect.right() - CHIP_FADE, rect.top()), rect.max);
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(fade.left_top(), egui::Color32::TRANSPARENT);
        mesh.colored_vertex(fade.right_top(), fill);
        mesh.colored_vertex(fade.right_bottom(), fill);
        mesh.colored_vertex(fade.left_bottom(), egui::Color32::TRANSPARENT);
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        ui.painter().add(egui::Shape::mesh(mesh));
    }
}

/// A text input with the native clipboard actions and a selection-aware menu.
pub fn text_edit(ui: &mut Ui, locale: Locale, edit: egui::TextEdit<'_>) -> egui::Response {
    // Since 0.37 egui makes a text field at least a widget (`interact_size`)
    // tall. Spotifast's fields take their height from their text and the
    // frame drawn around them, as before.
    let interact_height = ui.spacing().interact_size.y;
    ui.spacing_mut().interact_size.y = 0.0;
    let mut output = edit.show(ui);
    ui.spacing_mut().interact_size.y = interact_height;
    let response = &output.response;
    let selection_id = response.id.with("edit-menu-selection");
    // egui moves the caret on any mouse-button press and clears a selection
    // when a popup takes focus. Keep the field's previous selection while its
    // edit menu is opening or open.
    let keep_selection = response.context_menu_opened()
        || response.secondary_clicked()
        || (response.contains_pointer()
            && ui.input(|input| input.pointer.button_pressed(egui::PointerButton::Secondary)));
    if keep_selection {
        if let Some(range) = ui.data(|data| data.get_temp::<egui::text::CCursorRange>(selection_id))
        {
            output.state.cursor.set_char_range(Some(range));
            output.state.clone().store(ui.ctx(), response.id);
        }
    } else if let Some(range) = output.state.cursor.char_range() {
        ui.data_mut(|data| data.insert_temp(selection_id, range));
    }
    let selected = output
        .state
        .cursor
        .char_range()
        .is_some_and(|range| !range.is_empty());
    response.context_menu(|ui| {
        for (label, enabled, command) in [
            (
                gettext(locale, "Cut"),
                selected,
                egui::ViewportCommand::RequestCut,
            ),
            (
                gettext(locale, "Copy"),
                selected,
                egui::ViewportCommand::RequestCopy,
            ),
            (
                gettext(locale, "Paste"),
                true,
                egui::ViewportCommand::RequestPaste,
            ),
        ] {
            if ui
                .add_enabled(enabled, egui::Button::new(label.as_ref()))
                .clicked()
            {
                // Menu clicks take focus. Restore this field before the native
                // integration delivers the clipboard event on the next frame.
                response.request_focus();
                ui.ctx().send_viewport_cmd(command);
                ui.close();
            }
        }
        ui.separator();
        if ui.button(gettext(locale, "Select all").as_ref()).clicked() {
            let end = output.galley.job.text.chars().count();
            output
                .state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::two(
                    egui::text::CCursor::new(0),
                    egui::text::CCursor::new(end),
                )));
            output.state.clone().store(ui.ctx(), response.id);
            response.request_focus();
            ui.close();
        }
    });
    output.response.response
}

/// A text field with a leading search icon.
pub fn search_field(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    id: egui::Id,
    text: &mut String,
    hint: &str,
    width: f32,
) -> egui::Response {
    let height = 34.0;
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let has_focus = ui.memory(|memory| memory.has_focus(id));
    let fill = if has_focus {
        palette.surface_hover
    } else {
        palette.surface
    };
    ui.painter().rect_filled(rect, height / 2.0, fill);
    if has_focus {
        ui.painter().rect_stroke(
            rect,
            height / 2.0,
            Stroke::new(1.5, palette.text.gamma_multiply(0.6)),
            egui::StrokeKind::Inside,
        );
    }
    let icon_rect =
        Rect::from_center_size(pos2(rect.left() + 18.0, rect.center().y), Vec2::splat(16.0));
    Icon::Search
        .image(palette.secondary, 16.0)
        .paint_at(ui, icon_rect);
    let field_rect = Rect::from_min_max(
        pos2(rect.left() + 34.0, rect.top() + 1.0),
        pos2(rect.right() - 30.0, rect.bottom() - 1.0),
    );
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(field_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    // A right-to-left query is shown in reading order. The glyphs stay in
    // the buffer's order, flagged by direction, so the caret follows them.
    let text_color = palette.text;
    let mut layouter = |ui: &egui::Ui, buffer: &dyn egui::TextBuffer, _wrap_width: f32| {
        let mut galley = ui
            .painter()
            .layout_job(egui::text::LayoutJob::simple_singleline(
                buffer.as_str().to_owned(),
                theme::regular(14.0),
                text_color,
            ));
        crate::bidi::reorder(&mut galley);
        galley
    };
    let response = text_edit(
        &mut child,
        locale,
        egui::TextEdit::singleline(text)
            .id(id)
            .hint_text(egui::RichText::new(hint).color(palette.dim))
            .font(theme::regular(14.0))
            .text_color(palette.text)
            .frame(egui::Frame::NONE)
            .desired_width(field_rect.width())
            .align(egui::Align2::LEFT_CENTER)
            .layouter(&mut layouter),
    );
    ui.ctx()
        .accesskit_node_builder(response.id, |node| node.set_label(hint));
    if !text.is_empty() {
        // The box must fit what `theme::icon_button` allocates around the
        // glyph; a smaller child makes egui clamp its centered layout to
        // the child's top edge, dropping the glyph below the midline.
        let clear_size = 15.0;
        let clear_rect = Rect::from_center_size(
            pos2(rect.right() - 17.0, rect.center().y),
            Vec2::splat(clear_size + theme::ICON_BUTTON_PAD),
        );
        let mut clear = ui.new_child(
            UiBuilder::new()
                .max_rect(clear_rect)
                .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
        );
        if theme::icon_button(
            &mut clear,
            Icon::X,
            clear_size,
            palette.secondary,
            palette.text,
            &gettext(locale, "Clear"),
        )
        .clicked()
        {
            text.clear();
            ui.memory_mut(|memory| memory.request_focus(id));
        }
    }
    response
}

/// A toggle drawn as a switch: fastframe-ui's, in the look's switch style.
pub fn switch(ui: &mut Ui, _palette: &Palette, label: &str, on: &mut bool) -> egui::Response {
    let response =
        ui.add(fastframe_ui::Toggle::without_label(on).style(&fastframe_ui::toggle_styles::Switch));
    let checked = *on;
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Switch, ui.is_enabled(), checked, label)
    });
    response
}

/// The author's website, linked from the credit line.
pub const AUTHOR_URL: &str = "https://paolino.me";

/// "Built with love by Carmine Paolino", with the name linking to
/// [`AUTHOR_URL`]. Returns whether the name was clicked.
pub fn credit(ui: &mut Ui, palette: &Palette, locale: Locale) -> bool {
    // Translators: {name} is replaced by the author's name, shown as a link.
    let sentence = gettext(locale, "Built with love by {name}");
    let (before, after) = sentence.split_once("{name}").unwrap_or((&sentence, ""));
    let mut clicked = false;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        theme::text(ui, "\u{2665}  ", theme::regular(13.0), palette.danger);
        theme::text(ui, before, theme::regular(13.0), palette.secondary);
        clicked = theme::link(ui, "Carmine Paolino", theme::medium(13.0), palette.text)
            .on_hover_text(AUTHOR_URL)
            .clicked();
        if !after.is_empty() {
            theme::text(ui, after, theme::regular(13.0), palette.secondary);
        }
    });
    clicked
}

/// The width a settings row keeps for its control: switches, fields and
/// most choices fit in it, and a wider control asks for more
/// ([`setting_row_sized`]).
const SETTING_CONTROL_WIDTH: f32 = 260.0;

/// The narrowest a settings row's text may get beside its control before
/// the control moves below it (fastframe-ui's, which the tests check).
#[cfg(test)]
const SETTING_TEXT_MIN_WIDTH: f32 = 140.0;

/// A labelled row in a settings section.
pub fn setting_row(
    ui: &mut Ui,
    palette: &Palette,
    label: &str,
    description: &str,
    control: impl FnOnce(&mut Ui),
) {
    setting_row_sized(ui, palette, label, description, 0.0, control);
}

/// A settings row that only says something: fastframe-ui's setting row
/// with no control.
pub fn setting_note(ui: &mut Ui, _palette: &Palette, label: &str, description: &str) {
    fastframe_ui::SettingItem::new(label)
        .description(description)
        .show_note(ui);
    ui.add_space(10.0);
}

/// A settings row whose control needs `control_width` points, such as a
/// row of choices: fastframe-ui's setting row, which wraps its text before
/// the control and, in a window too narrow for both, puts the control on
/// its own line below the text.
///
/// The control reserves its column, `control_width` and a margin but at
/// least `SETTING_CONTROL_WIDTH`, as Spotifast's rows always kept, so
/// every row's text wraps at the same column whatever its control.
pub fn setting_row_sized(
    ui: &mut Ui,
    _palette: &Palette,
    label: &str,
    description: &str,
    control_width: f32,
    control: impl FnOnce(&mut Ui),
) {
    let reserved = (control_width + 16.0)
        .max(SETTING_CONTROL_WIDTH)
        .min(ui.available_width());
    let mut item = fastframe_ui::SettingItem::new(label);
    if !description.is_empty() {
        item = item.description(description);
    }
    item.show(ui, |ui| {
        ui.set_min_width(reserved);
        control(ui);
    });
    ui.add_space(10.0);
}

/// A labelled text field: the caption sits above the box.
pub fn labeled_field(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    label: &str,
    value: &mut String,
    hint: &str,
    password: bool,
) -> egui::Response {
    let response = ui
        .vertical(|ui| {
            theme::text(ui, label, theme::medium(13.0), palette.text);
            ui.add_space(6.0);
            Frame::new()
                .fill(palette.surface)
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::symmetric(12, 10))
                .show(ui, |ui| {
                    text_edit(
                        ui,
                        locale,
                        egui::TextEdit::singleline(value)
                            .hint_text(egui::RichText::new(hint).color(palette.dim))
                            .font(theme::regular(14.0))
                            .password(password)
                            .frame(egui::Frame::NONE)
                            .desired_width(ui.available_width()),
                    )
                })
                .inner
        })
        .inner;
    ui.ctx()
        .accesskit_node_builder(response.id, |node| node.set_label(label));
    response
}

/// Host, port, username, and password in two columns.
pub fn proxy_manual_form(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    host: &mut String,
    port: &mut String,
    username: &mut String,
    password: &mut String,
) -> bool {
    let mut changed = false;
    let mut address_changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        let half = ((ui.available_width() - 12.0) / 2.0).max(80.0);
        ui.vertical(|ui| {
            ui.set_width(half);
            if labeled_field(
                ui,
                palette,
                locale,
                &gettext(locale, "Host"),
                host,
                "127.0.0.1",
                false,
            )
            .changed()
            {
                changed = true;
                address_changed = true;
            }
        });
        ui.vertical(|ui| {
            ui.set_width(half);
            if labeled_field(
                ui,
                palette,
                locale,
                &gettext(locale, "Port"),
                port,
                "1080",
                false,
            )
            .changed()
            {
                changed = true;
                address_changed = true;
            }
        });
    });
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        let half = ((ui.available_width() - 12.0) / 2.0).max(80.0);
        ui.vertical(|ui| {
            ui.set_width(half);
            let label = gettext(locale, "Username");
            if labeled_field(ui, palette, locale, &label, username, &label, false).changed() {
                changed = true;
                address_changed = true;
            }
        });
        ui.vertical(|ui| {
            ui.set_width(half);
            if address_changed {
                password.clear();
            }
            let label = gettext(locale, "Password");
            if labeled_field(ui, palette, locale, &label, password, &label, true).changed() {
                changed = true;
            }
        });
    });
    changed
}

pub fn proxy_scope_note(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    mode: crate::settings::ProxyMode,
) {
    let note = match mode {
        crate::settings::ProxyMode::Http => gettext(
            locale,
            "Proxy login applies to Web requests. Local playback uses this proxy only without a login.",
        ),
        crate::settings::ProxyMode::Socks => gettext(
            locale,
            "Spotify hostnames are resolved by the proxy. Local playback connects directly.",
        ),
        crate::settings::ProxyMode::Off | crate::settings::ProxyMode::System => return,
    };
    ui.add(
        egui::Label::new(
            egui::RichText::new(note)
                .font(theme::regular(13.0))
                .color(palette.secondary),
        )
        .wrap(),
    );
}

#[cfg(test)]
mod playing_cover_tests {
    use super::*;

    /// The last song's cover stands in for the next one's only right after
    /// the change: not for a song without art, not after a gap, and not for
    /// good when the new cover cannot be had.
    #[test]
    fn the_last_songs_cover_stands_in_only_for_a_moment() {
        let shown = ShownCover {
            url: std::sync::Arc::from("https://i.scdn.co/image/a"),
            seen: 10.0,
        };
        let next = Some("https://i.scdn.co/image/c");
        assert_eq!(
            stand_in(Some(&shown), next, 10.5).as_deref(),
            Some("https://i.scdn.co/image/a")
        );
        assert_eq!(
            stand_in(Some(&shown), None, 10.5),
            None,
            "a song without art"
        );
        assert_eq!(
            stand_in(Some(&shown), Some("https://i.scdn.co/image/a"), 10.5),
            None
        );
        assert_eq!(
            stand_in(Some(&shown), next, 10.0 + PLAYING_COVER_HOLD),
            None,
            "too late"
        );
        assert_eq!(stand_in(None, next, 10.5), None);
    }

    /// Hands out a plain picture for the covers whose copies are made.
    #[derive(Default)]
    struct Copies(std::sync::Mutex<Vec<String>>);

    impl egui::load::ImageLoader for Copies {
        fn id(&self) -> &str {
            "spotifast-test-copies"
        }

        fn load(
            &self,
            _: &egui::Context,
            uri: &str,
            _: egui::load::SizeHint,
        ) -> egui::load::ImageLoadResult {
            if self.0.lock().unwrap().iter().any(|made| made == uri) {
                let image = egui::ColorImage::filled([8, 8], Color32::RED);
                Ok(egui::load::ImagePoll::Ready {
                    image: std::sync::Arc::new(image),
                })
            } else {
                Ok(egui::load::ImagePoll::Pending { size: None })
            }
        }

        fn forget(&self, _: &str) {}

        fn forget_all(&self) {}

        fn byte_size(&self) -> usize {
            0
        }
    }

    /// Full screen keeps the last cover whole while the next one loads and
    /// then drifts and fades in over it. A song skipped to meanwhile does the
    /// same over both, and nothing is painted twice once it is over.
    #[test]
    fn full_screen_covers_fade_over_the_last_one_in_turn() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let art = crate::images::ArtLoader::new(
            crate::http::plain_builder().build().unwrap(),
            runtime.handle().clone(),
            std::env::temp_dir().join(format!("spotifast-cover-fade-{}", std::process::id())),
        );
        let [a, b, c, d, e] = [
            "https://i.scdn.co/image/a",
            "https://i.scdn.co/image/b",
            "https://i.scdn.co/image/c",
            "https://i.scdn.co/image/d",
            "https://i.scdn.co/image/e",
        ];
        let copy = |url: &str| crate::images::scaled_uri(url, crate::images::cover_pixels(200.0));
        let copies = std::sync::Arc::new(Copies::default());
        let rect = Rect::from_min_size(pos2(100.0, 100.0), Vec2::splat(200.0));
        let ctx = egui::Context::default();
        ctx.add_image_loader(copies.clone());
        // The song playing, one for each cover unless it is set.
        let song = std::cell::Cell::new(None);
        // Each cover painted: its copy, its left edge and its opacity.
        let drifting = |time: f64, url: Option<&str>, drift: f32| {
            let input = egui::RawInput {
                time: Some(time),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                let place = FullscreenCover {
                    key: "test",
                    song: egui::Id::unique(song.get().or(url)),
                    rect,
                    resting: rect.size(),
                    radius: 4.0,
                    drift,
                };
                fullscreen_cover(ui, &art, url, place);
            });
            output.textures_delta.clear();
            let textures = ctx.tex_manager();
            let painted: Vec<(String, f32, u8)> = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Rect(shape) => {
                        let id = shape.brush.as_ref()?.fill_texture_id;
                        let name = textures.read().meta(id)?.name.clone();
                        Some((name, shape.rect.left(), shape.fill.a()))
                    }
                    _ => None,
                })
                .collect();
            let delay = output.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
            (painted, delay)
        };
        let frame = |time: f64, url: Option<&str>| drifting(time, url, 24.0);
        let whole = |url: &str| vec![(copy(url), 100.0, 255)];

        copies.0.lock().unwrap().push(copy(a));
        frame(0.0, Some(a));
        assert_eq!(frame(0.1, Some(a)).0, whole(a), "the first does not fade");

        assert_eq!(frame(0.2, Some(b)).0, whole(a), "the last one stays");
        copies.0.lock().unwrap().extend([copy(b), copy(c)]);
        frame(1.0, Some(b));
        // The side it comes from is the one it set out from.
        let (painted, delay) = drifting(1.1, Some(b), -24.0);
        assert_eq!(painted[0], whole(a)[0], "the last one is whole beneath");
        let (name, left, alpha) = &painted[1];
        assert_eq!(*name, copy(b));
        assert!(*left > 100.0 && *left < 124.0, "from the right: {left}");
        assert!((1..255).contains(alpha), "it fades in: {alpha}");
        assert_eq!(delay, std::time::Duration::ZERO);

        // A further song does not wait, and what is there stays as it is.
        drifting(1.2, Some(c), -24.0);
        let (painted, _) = frame(1.3, Some(c));
        assert_eq!(painted[0], whole(a)[0], "still whole beneath");
        assert_eq!(painted[1].0, copy(b));
        assert!(painted[1].1 < *left, "it nears its place");
        assert!(painted[1].2 > *alpha, "its fade goes on");
        assert_eq!(painted[2].0, copy(c), "over both of them");
        let left = painted[2].1;
        assert!(left > 76.0 && left < 100.0, "from the left: {left}");
        assert!((1..255).contains(&painted[2].2));
        let (painted, _) = frame(1.55, Some(c));
        assert_eq!(painted.len(), 2, "the first is gone once covered");
        assert_eq!(painted[0], whole(b)[0]);
        frame(2.0, Some(c));
        for time in [2.1, 2.2] {
            let (painted, delay) = frame(time, Some(c));
            assert_eq!(painted, whole(c), "one cover at rest");
            assert!(delay > std::time::Duration::ZERO, "no frames at rest");
        }

        song.set(Some(c));
        assert_eq!(frame(2.25, Some(b)).0, whole(b), "one song's other size");
        song.set(None);

        assert!(frame(2.3, None).0.is_empty(), "no art, no stand-in");

        // One song too many waits, and what is there goes on as it was.
        copies.0.lock().unwrap().extend([copy(d), copy(e)]);
        for (time, url) in [(2.4, a), (2.45, b), (2.5, c), (2.55, d)] {
            frame(time, Some(url));
        }
        let names = |painted: &[(String, f32, u8)]| -> Vec<String> {
            painted.iter().map(|(name, ..)| name.clone()).collect()
        };
        for time in [2.6, 2.7] {
            let (painted, _) = frame(time, Some(e));
            assert_eq!(names(&painted), [a, b, c, d].map(copy));
            assert!(painted[1].2 < 255, "the second does not jump");
        }
        frame(2.96, Some(e));
        let (painted, _) = frame(2.98, Some(e));
        assert_eq!(names(&painted), [b, c, d, e].map(copy), "its turn");
        assert_eq!(painted[0], whole(b)[0]);

        frame(4.0, Some(a));
        crate::motion::apply(&ctx, true);
        assert_eq!(frame(4.1, Some(b)).0, whole(b), "less motion swaps at once");
    }
}

/// How [`copyable_text`] fits text wider than its row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CopyFit {
    /// The text wraps, and a narrow column puts the button under it, so
    /// all of it stays readable (a redirect address to type elsewhere).
    Wrap,
    /// One line, cut off with an ellipsis and shown whole on hover, with
    /// the button always beside it (a command to paste).
    OneLine,
}

/// Text to paste somewhere else, such as a redirect address or a command,
/// in monospace, with a Copy button that says Copied for a moment. `fit`
/// says what happens when it is wider than the row; Copy always copies all
/// of it.
pub fn copyable_text(
    ui: &mut egui::Ui,
    palette: &Palette,
    locale: Locale,
    id: egui::Id,
    text: &str,
    size: f32,
    fit: CopyFit,
) {
    const GAP: f32 = 8.0;
    // The Frame's inner margin, on both sides.
    const MARGIN: f32 = 20.0;
    let now = ui.input(|input| input.time);
    let copied = ui
        .data(|data| data.get_temp::<f64>(id))
        .is_some_and(|at| now - at < 2.0);
    let copy = gettext(locale, "Copy");
    // Translators: shown on the Copy button for a moment after it copied.
    let copied_label = gettext(locale, "Copied");
    let body = |ui: &mut egui::Ui, room: Option<f32>| {
        Frame::new()
            .fill(palette.surface)
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::symmetric(10, 6))
            .show(ui, |ui| {
                let label = egui::Label::new(
                    egui::RichText::new(text)
                        .font(egui::FontId::monospace(size))
                        .color(palette.text),
                )
                .selectable(true);
                match room {
                    Some(room) => {
                        ui.set_max_width(room);
                        ui.add(label.truncate());
                    }
                    None => {
                        ui.add(label);
                    }
                }
            });
        let label = if copied {
            copied_label.clone()
        } else {
            copy.clone()
        };
        if theme::pill_button(ui, palette, &label, false).clicked() {
            ui.ctx().copy_text(text.to_owned());
            ui.data_mut(|data| data.insert_temp(id, now));
        }
    };
    match fit {
        CopyFit::Wrap => {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(GAP, 6.0);
                body(ui, None);
            });
        }
        CopyFit::OneLine => {
            // Room for the wider of the two labels, so the text keeps its
            // width when the button says Copied. pill_button pads 18 points
            // a side.
            let button = [&copy, &copied_label]
                .iter()
                .map(|label| {
                    ui.painter()
                        .layout_no_wrap(label.to_string(), theme::semibold(13.0), palette.text)
                        .size()
                        .x
                })
                .fold(0.0, f32::max)
                + 36.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(GAP, 6.0);
                let room = (ui.available_width() - button - GAP - MARGIN).max(40.0);
                body(ui, Some(room));
            });
        }
    }
    if copied {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(500));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{App, AppOptions};
    use crate::model::{Action, Page};
    use crate::paths::AppDirs;
    use crate::settings::Settings;

    /// Covers are fetched two screens past the rows on screen each way,
    /// nearest last, and never for a row wholly on screen or past the list.
    #[test]
    fn covers_ahead_reach_two_screens_each_way_nearest_last() {
        let clip = Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 100.0));
        // Scrolled 50 rows of 10 points down a list of 100.
        let rows_at = |shift: f32| {
            let clip = clip.translate(vec2(0.0, shift));
            laid_out_rows(clip, -500.0, 100, 10.0)
        };
        assert_eq!(rows_at(0.0), (49, 61));
        let (first, last) = whole_rows(clip, -500.0, 100, 10.0);
        assert_eq!((first, last), (50, 60));
        let reach = clip.height() * COVERS_AHEAD;
        let (above, below) = (rows_at(-reach).0, rows_at(reach).1);
        assert_eq!((above, below), (29, 81));
        let ahead: Vec<usize> = rows_ahead(first, last, above, below).collect();
        assert_eq!(ahead.len(), 42);
        assert_eq!(&ahead[..2], &[29, 80], "the farthest first");
        assert_eq!(&ahead[40..], &[49, 60], "the nearest last");
        assert!(ahead.iter().all(|row| !(first..last).contains(row)));
        // At the top of the list only the rows below are fetched.
        let ahead: Vec<usize> = rows_ahead(0, 10, 0, 31).collect();
        assert_eq!(ahead, (10..31).rev().collect::<Vec<_>>());
        // A list shorter than the screen fetches nothing more.
        assert_eq!(rows_ahead(0, 5, 0, 5).count(), 0);
    }

    /// Covers are fetched ahead once those of the rows wholly on screen
    /// have arrived. The list paints, and so asks for, the cover of each of
    /// those rows, but not of a row whose cover is off screen: the one
    /// `virtual_rows` lays out on either side for Tab, or one only partly
    /// on screen. Waiting on those would wait forever.
    #[test]
    fn covers_ahead_wait_only_for_covers_the_list_asks_for() {
        let clip = Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 100.0));
        // Scrolled 50.5 rows of 10 points down a list of 100, so rows 50
        // and 60 are half on screen and 49 and 61 wholly off it.
        let start_y = -505.0;
        assert_eq!(laid_out_rows(clip, start_y, 100, 10.0), (49, 62));
        let (first, last) = whole_rows(clip, start_y, 100, 10.0);
        assert_eq!((first, last), (51, 60));
        for row in first..last {
            let top = start_y + row as f32 * 10.0;
            assert!(
                clip.top() <= top && top + 10.0 <= clip.bottom(),
                "row {row}"
            );
        }
        let ahead: Vec<usize> = rows_ahead(first, last, 29, 82).collect();
        assert_eq!(
            &ahead[ahead.len() - 4..],
            &[49, 61, 50, 60],
            "the nearest last"
        );
        // A list shorter than a row waits for nothing, and fetches every
        // row within reach.
        let sliver = Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 5.0));
        let (first, last) = whole_rows(sliver, -502.0, 100, 10.0);
        assert_eq!(first, last);
        let mut ahead: Vec<usize> = rows_ahead(first, last, 48, 53).collect();
        ahead.sort_unstable();
        assert_eq!(ahead, (48..53).collect::<Vec<_>>());
    }

    #[test]
    fn editing_a_proxy_endpoint_clears_its_password_but_password_entry_is_preserved() {
        for label in ["Host", "Port", "Username", "Password"] {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            theme::install(&ctx);
            let mut fields = [
                "127.0.0.1".to_string(),
                "8080".into(),
                "dummy-user".into(),
                "dummy-password".into(),
            ];
            let mut frame = |events| {
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(
                            egui::Pos2::ZERO,
                            vec2(600.0, 400.0),
                        )),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        let [host, port, username, password] = &mut fields;
                        proxy_manual_form(
                            ui,
                            &Palette::dark(),
                            Locale::English,
                            host,
                            port,
                            username,
                            password,
                        );
                    },
                );
                output.textures_delta.clear();
                output
            };
            let tree = frame(vec![]).platform_output.accesskit_update.unwrap();
            let target = tree
                .nodes
                .iter()
                .find(|(_, node)| {
                    node.label() == Some(label)
                        && matches!(
                            node.role(),
                            egui::accesskit::Role::TextInput | egui::accesskit::Role::PasswordInput
                        )
                })
                .expect("labeled proxy field")
                .0;
            frame(vec![egui::Event::AccessKitActionRequest(
                egui::accesskit::ActionRequest {
                    target_tree: egui::accesskit::TreeId::ROOT,
                    target_node: target,
                    action: egui::accesskit::Action::Focus,
                    data: None,
                },
            )]);
            frame(vec![egui::Event::Text("x".into())]);
            if label == "Password" {
                assert!(fields[3].contains("dummy-password"));
                assert!(fields[3].contains('x'));
            } else {
                assert!(
                    fields[3].is_empty(),
                    "{label} must clear the previous endpoint's password"
                );
            }
        }
    }

    struct TextMenu {
        ctx: egui::Context,
        text: String,
        multiline: bool,
        response: Option<egui::Response>,
    }

    impl TextMenu {
        fn new(multiline: bool) -> Self {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            theme::install(&ctx);
            let mut menu = Self {
                ctx,
                text: "Björk 音楽".into(),
                multiline,
                response: None,
            };
            menu.frame(vec![]);
            menu
        }

        fn frame(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
            let mut output = self.ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(600.0, 400.0))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    self.response = Some(if self.multiline {
                        text_edit(
                            ui,
                            Locale::English,
                            egui::TextEdit::multiline(&mut self.text).id_source("edit"),
                        )
                    } else {
                        search_field(
                            ui,
                            &Palette::dark(),
                            Locale::English,
                            egui::Id::unique("edit"),
                            &mut self.text,
                            "Search",
                            300.0,
                        )
                    });
                },
            );
            output.textures_delta.clear();
            output
        }

        fn select(&mut self, start: usize, end: usize) {
            self.response.as_ref().unwrap().request_focus();
            self.frame(vec![]);
            let response = self.response.as_ref().unwrap();
            let mut state = egui::TextEdit::load_state(&self.ctx, response.id).unwrap();
            state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::two(
                    egui::text::CCursor::new(start),
                    egui::text::CCursor::new(end),
                )));
            state.store(&self.ctx, response.id);
            response.request_focus();
            self.frame(vec![]);
        }

        fn open(&mut self) -> egui::accesskit::TreeUpdate {
            let pos = self.response.as_ref().unwrap().rect.center();
            self.frame(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Secondary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
            self.frame(vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Secondary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }]);
            self.frame(vec![]).platform_output.accesskit_update.unwrap()
        }

        fn choose(&mut self, label: &str) -> egui::FullOutput {
            let tree = self.open();
            let (target, node) = tree
                .nodes
                .iter()
                .find(|(_, node)| node.label() == Some(label))
                .expect(label);
            assert!(!node.is_disabled(), "{label} is disabled");
            self.frame(vec![egui::Event::AccessKitActionRequest(
                egui::accesskit::ActionRequest {
                    target_tree: egui::accesskit::TreeId::ROOT,
                    target_node: *target,
                    action: egui::accesskit::Action::Click,
                    data: None,
                },
            )])
        }
    }

    #[test]
    fn text_menu_preserves_selection_and_uses_native_clipboard_events() {
        for multiline in [false, true] {
            let mut menu = TextMenu::new(multiline);
            menu.select(6, 8);
            let output = menu.choose("Copy");
            assert!(
                output.viewport_output[&egui::ViewportId::ROOT]
                    .commands
                    .contains(&egui::ViewportCommand::RequestCopy)
            );
            // The native integration delivers these events after reading the
            // clipboard. Keep tests independent of the user's real clipboard.
            let output = menu.frame(vec![egui::Event::Copy]);
            assert!(
                output
                    .platform_output
                    .commands
                    .contains(&egui::OutputCommand::CopyText("音楽".into()))
            );
            assert_eq!(menu.text, "Björk 音楽");

            let output = menu.choose("Cut");
            assert!(
                output.viewport_output[&egui::ViewportId::ROOT]
                    .commands
                    .contains(&egui::ViewportCommand::RequestCut)
            );
            menu.frame(vec![egui::Event::Cut]);
            assert_eq!(menu.text, "Björk ");
            assert!(menu.response.as_ref().unwrap().changed());

            menu.frame(vec![egui::Event::Key {
                key: egui::Key::Z,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::COMMAND,
            }]);
            assert_eq!(menu.text, "Björk 音楽", "menu edits keep keyboard undo");

            menu.select(0, 5);
            let output = menu.choose("Paste");
            assert!(
                output.viewport_output[&egui::ViewportId::ROOT]
                    .commands
                    .contains(&egui::ViewportCommand::RequestPaste)
            );
            menu.frame(vec![egui::Event::Paste("新しい".into())]);
            assert_eq!(menu.text, "新しい 音楽");
            assert!(menu.response.as_ref().unwrap().changed());

            menu.choose("Select all");
            menu.frame(vec![egui::Event::Text("replacement".into())]);
            assert_eq!(menu.text, "replacement");
            assert!(menu.response.as_ref().unwrap().has_focus());
        }
    }

    #[test]
    fn text_menu_disables_cut_and_copy_without_a_selection() {
        let mut menu = TextMenu::new(false);
        menu.select(2, 2);
        let tree = menu.open();
        for label in ["Cut", "Copy"] {
            let (_, node) = tree
                .nodes
                .iter()
                .find(|(_, node)| node.label() == Some(label))
                .unwrap();
            assert!(node.is_disabled(), "{label} needs a selection");
        }
    }

    /// The clear button sits on the search pill's midline. The button
    /// allocates its glyph plus [`theme::ICON_BUTTON_PAD`] on every side,
    /// so the box handed to it must be that wide: in a tighter one egui
    /// clamps the centered layout to the box's top edge and the glyph
    /// lands below the midline.
    #[test]
    fn the_clear_button_sits_on_the_search_pill_midline() {
        use egui::accesskit::Role;
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        theme::install(&ctx);
        let mut text = "michael".to_string();
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(600.0, 400.0))),
                ..Default::default()
            },
            |ui| {
                search_field(
                    ui,
                    &Palette::dark(),
                    Locale::English,
                    egui::Id::unique("clear-midline"),
                    &mut text,
                    "Search",
                    300.0,
                );
            },
        );
        output.textures_delta.clear();
        let tree = output
            .platform_output
            .accesskit_update
            .expect("screen-reader tree");
        let midline = |label: &str, role: Role| {
            let bounds = tree
                .nodes
                .iter()
                .find(|(_, node)| node.label() == Some(label) && node.role() == role)
                .unwrap_or_else(|| panic!("missing {label:?} {role:?}"))
                .1
                .bounds()
                .expect("bounds");
            (bounds.y0 + bounds.y1) / 2.0
        };
        let field = midline("Search", Role::TextInput);
        let clear = midline("Clear", Role::Button);
        assert!(
            (field - clear).abs() < 0.6,
            "the clear button must sit on the search pill's midline: got {clear}, expected {field}"
        );
    }

    fn test_app() -> App {
        let root = std::env::temp_dir().join(format!(
            "spotifast-virtual-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        App::new(
            &crate::backend::Waker::default(),
            AppDirs {
                config: root.join("config"),
                state: root.join("state"),
                cache: root.join("cache"),
            },
            Settings::default(),
            AppOptions {
                media_controls: false,
                restore_sign_in: false,
                tray: false,
                autostart: false,
            },
        )
    }

    fn run_on(
        ctx: &egui::Context,
        size: Vec2,
        clip: Rect,
        events: Vec<egui::Event>,
        mut f: impl FnMut(&mut Ui),
    ) {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), size)),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            ui.set_clip_rect(clip);
            f(ui);
        });
        output.textures_delta.clear();
    }

    #[test]
    fn thin_slider_responds_on_press_and_commits_without_movement() {
        for enabled in [true, false] {
            let ctx = egui::Context::default();
            let id = egui::Id::unique("press-slider");
            let size = vec2(300.0, 100.0);
            let clip = Rect::from_min_size(pos2(0.0, 0.0), size);
            let frame = |events| {
                let mut event = SliderEvent::None;
                run_on(&ctx, size, clip, events, |ui| {
                    ui.add_enabled_ui(enabled, |ui| {
                        event =
                            thin_slider(ui, &Palette::dark(), id, "Volume", 0.2, 100.0, Some(0.05));
                    });
                });
                event
            };
            frame(Vec::new());
            let rect = ctx.read_response(id).unwrap().rect;
            let pos = pos2(rect.left() + rect.width() * 0.75, rect.center().y);
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            let pressed = frame(vec![egui::Event::PointerMoved(pos), button(true)]);
            if enabled {
                assert!(
                    matches!(pressed, SliderEvent::Dragging(v) if (v - 0.75).abs() < 0.001),
                    "the initial press must preview volume without any mouse movement"
                );
            } else {
                assert!(matches!(pressed, SliderEvent::None));
            }
            let released = frame(vec![button(false)]);
            if enabled {
                assert!(matches!(released, SliderEvent::Committed(v) if (v - 0.75).abs() < 0.001));
                assert!(ctx.data(|data| data.get_temp::<f32>(id)).is_none());
                // A quick click can arrive entirely within one frame.
                let clicked = frame(vec![button(true), button(false)]);
                assert!(matches!(clicked, SliderEvent::Committed(v) if (v - 0.75).abs() < 0.001));
            } else {
                assert!(matches!(released, SliderEvent::None));
            }
        }
    }
    fn run(size: Vec2, clip: Rect, events: Vec<egui::Event>, f: impl FnMut(&mut Ui)) {
        run_on(&egui::Context::default(), size, clip, events, f);
    }

    #[test]
    fn virtual_rows_only_build_visible_indices() {
        let mut painted = Vec::new();
        let size = vec2(400.0, 240.0);
        let clip = Rect::from_min_size(pos2(0.0, 0.0), size);
        run(size, clip, Vec::new(), |ui| {
            virtual_rows(ui, 10_000, 40.0, |_, index| painted.push(index));
        });
        assert!(
            painted.len() < 20,
            "a long list must not build every row: {} painted",
            painted.len()
        );
        assert!(!painted.is_empty());
        assert_eq!(painted[0], 0);
        assert!(
            painted.windows(2).all(|pair| pair[1] == pair[0] + 1),
            "visible indices must be consecutive"
        );
    }

    #[test]
    fn virtual_rows_keep_full_height_when_scrolled() {
        let mut painted = Vec::new();
        let mut span = 0.0;
        let size = vec2(400.0, 800.0);
        let clip = Rect::from_min_max(pos2(0.0, 400.0), pos2(400.0, 600.0));
        run(size, clip, Vec::new(), |ui| {
            let start = ui.cursor().top();
            virtual_rows(ui, 10_000, 40.0, |ui, index| {
                painted.push(index);
                ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
            });
            span = ui.cursor().top() - start;
        });
        assert!(
            (span - 10_000.0 * 40.0).abs() < 1.0,
            "scroll height must match the full list, got {span}"
        );
        assert!(
            painted.first().copied().unwrap_or(0) >= 8,
            "rows above the clip must be skipped: {painted:?}"
        );
        assert!(
            painted.last().copied().unwrap_or(0) < 20,
            "rows below the clip must be skipped: {painted:?}"
        );
        assert!(painted.len() < 20);
    }

    #[test]
    fn a_click_on_a_visible_virtual_row_still_fires() {
        let ctx = egui::Context::default();
        let size = vec2(400.0, 240.0);
        let clip = Rect::from_min_size(pos2(0.0, 0.0), size);
        let mut row0 = Rect::NOTHING;
        run_on(&ctx, size, clip, Vec::new(), |ui| {
            virtual_rows(ui, 500, 40.0, |ui, index| {
                let (rect, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::click());
                if index == 0 {
                    row0 = rect;
                }
            });
        });
        let pos = row0.center();
        let mut clicked = None;
        let events = vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ];
        run_on(&ctx, size, clip, events, |ui| {
            virtual_rows(ui, 500, 40.0, |ui, index| {
                let (_, response) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::click());
                if response.clicked() {
                    clicked = Some(index);
                }
            });
        });
        assert_eq!(clicked, Some(0));
    }

    #[test]
    fn load_more_asks_when_the_list_end_is_near() {
        let mut app = test_app();
        let size = vec2(400.0, 800.0);
        let clip = Rect::from_min_size(pos2(0.0, 0.0), size);
        run(size, clip, Vec::new(), |ui| {
            virtual_rows(ui, 5, 40.0, |ui, _| {
                ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
            });
            load_more_when_near_end(ui, &mut app, Page::Albums, true);
        });
        assert!(
            app.actions
                .iter()
                .any(|action| matches!(action, Action::LoadMore(Page::Albums))),
            "a short list must request the next page: {:?}",
            app.actions
        );
    }

    #[test]
    fn load_more_waits_until_a_long_list_is_near_the_end() {
        let mut app = test_app();
        let size = vec2(400.0, 200.0);
        let clip = Rect::from_min_size(pos2(0.0, 0.0), size);
        run(size, clip, Vec::new(), |ui| {
            virtual_rows(ui, 10_000, 40.0, |_, _| {});
            load_more_when_near_end(ui, &mut app, Page::Albums, true);
        });
        assert!(
            app.actions.is_empty(),
            "the top of a long list must not page: {:?}",
            app.actions
        );

        run(
            size,
            Rect::from_min_max(pos2(0.0, 399_200.0), pos2(400.0, 400_000.0)),
            Vec::new(),
            |ui| {
                virtual_rows(ui, 10_000, 40.0, |_, _| {});
                load_more_when_near_end(ui, &mut app, Page::Albums, true);
            },
        );
        assert!(
            app.actions
                .iter()
                .any(|action| matches!(action, Action::LoadMore(Page::Albums))),
            "scrolling near the end must page: {:?}",
            app.actions
        );
    }

    #[test]
    fn virtual_rows_keep_the_gap_a_for_loop_would() {
        let size = vec2(400.0, 800.0);
        let clip = Rect::from_min_size(pos2(0.0, 0.0), size);
        let mut loop_span = 0.0;
        let mut virt_span = 0.0;
        run(size, clip, Vec::new(), |ui| {
            let start = ui.cursor().top();
            for _ in 0..8 {
                ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
            }
            loop_span = ui.cursor().top() - start;
        });
        run(size, clip, Vec::new(), |ui| {
            let start = ui.cursor().top();
            let gap = ui.spacing().item_spacing.y;
            virtual_rows(ui, 8, 40.0 + gap, |ui, _| {
                let width = ui.available_width();
                ui.allocate_exact_size(vec2(width, 40.0), Sense::hover());
                ui.allocate_space(vec2(width, gap));
            });
            virt_span = ui.cursor().top() - start;
        });
        assert!(
            loop_span > 8.0 * 40.0,
            "a for-loop keeps item spacing: {loop_span}"
        );
        assert!(
            (loop_span - virt_span).abs() < 1.0,
            "playing-next style virtual rows must keep that spacing: loop={loop_span} virtual={virt_span}"
        );
    }

    /// The covers fetched ahead of a card grid are counted in its own
    /// columns.
    #[test]
    fn card_grids_fetch_covers_by_their_own_columns() {
        assert_eq!(grid_columns(100.0), 1);
        assert_eq!(grid_columns(CARD_WIDTH * 2.0 + CARD_GAP / 2.0), 2);
        assert_eq!(grid_columns(CARD_WIDTH * 2.0 + CARD_GAP / 2.0 - 1.0), 1);
        let (mut tops, mut width) = (Vec::new(), 0.0);
        let size = vec2(800.0, 400.0);
        run(
            size,
            Rect::from_min_size(pos2(0.0, 0.0), size),
            Vec::new(),
            |ui| {
                width = ui.available_width();
                virtual_wrapped_cards(ui, 40, 180.0, |ui, _| tops.push(ui.min_rect().top()));
            },
        );
        let first_row = tops.iter().take_while(|top| (**top - tops[0]).abs() < 0.5);
        assert_eq!(first_row.count(), grid_columns(width));
        assert!(grid_columns(width) > 1);
    }

    #[test]
    fn virtual_wrapped_cards_keep_widget_ids_when_the_first_row_changes() {
        use std::collections::HashMap;
        let ctx = egui::Context::default();
        let size = vec2(400.0, 800.0);
        let mut top_ids = HashMap::new();
        run_on(
            &ctx,
            size,
            Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 220.0)),
            Vec::new(),
            |ui| {
                virtual_wrapped_cards(ui, 40, 180.0, |ui, index| {
                    let response = ui.button(format!("Card {index}"));
                    top_ids.insert(index, response.id);
                });
            },
        );
        let mut scrolled_ids = HashMap::new();
        run_on(
            &ctx,
            size,
            Rect::from_min_max(pos2(0.0, 400.0), pos2(400.0, 620.0)),
            Vec::new(),
            |ui| {
                virtual_wrapped_cards(ui, 40, 180.0, |ui, index| {
                    let response = ui.button(format!("Card {index}"));
                    scrolled_ids.insert(index, response.id);
                });
            },
        );
        let shared = top_ids
            .keys()
            .find(|index| scrolled_ids.contains_key(index))
            .copied()
            .expect("a card must remain built after the first visible row changes");
        assert_eq!(
            top_ids[&shared], scrolled_ids[&shared],
            "card {shared} must keep its widget id when earlier rows leave the clip"
        );
    }

    #[test]
    fn virtual_wrapped_cards_only_build_visible_rows() {
        let mut painted = Vec::new();
        let size = vec2(400.0, 220.0);
        let clip = Rect::from_min_size(pos2(0.0, 0.0), size);
        run(size, clip, Vec::new(), |ui| {
            virtual_wrapped_cards(ui, 200, 180.0, |_, index| painted.push(index));
        });
        assert!(
            painted.len() < 40,
            "a long grid must not build every card: {} painted",
            painted.len()
        );
        assert!(!painted.is_empty());
        assert_eq!(painted[0], 0);
    }

    fn song(uri: &str) -> PlayableItem {
        PlayableItem::Track(Track {
            uri: uri.to_string(),
            ..Default::default()
        })
    }

    #[test]
    fn track_row_selection_preserves_transparency_and_focus_without_an_outline() {
        for mut palette in [Palette::dark(), Palette::light()] {
            // A vivid custom accent must not tint a selected row either.
            palette.accent = Color32::from_rgb(255, 0, 90);
            for (picked, focused) in [(true, false), (true, true), (false, true)] {
                let mut app = test_app();
                app.backend.shutdown();
                app.palette = palette;
                let ctx = egui::Context::default();
                theme::install(&ctx);
                theme::apply(&ctx, &palette);
                let item = song("spotify:track:selected");
                let context = RowContext::Queue;
                let mut rect = Rect::NOTHING;
                let mut id = egui::Id::NULL;
                let mut draw = || {
                    let mut output = ctx.run_ui(
                        egui::RawInput {
                            screen_rect: Some(Rect::from_min_size(
                                egui::Pos2::ZERO,
                                vec2(760.0, 520.0),
                            )),
                            events: vec![egui::Event::PointerGone],
                            ..Default::default()
                        },
                        |ui| {
                            let (response, _) = track_row_response(
                                ui,
                                &mut app,
                                TrackRow {
                                    index: 0,
                                    number: Some(1),
                                    item: &item,
                                    context: &context,
                                    show_cover: false,
                                    show_album: false,
                                    added_at: None,
                                    added_by: None,
                                    added_by_id: None,
                                    show_added_by: false,
                                    show_plays: false,
                                    compact: false,
                                    thin: false,
                                    shift: 0.0,
                                    picked,
                                    picked_songs: &[],
                                    picked_positions: &[],
                                    position: None,
                                },
                            );
                            rect = response.rect;
                            id = response.id;
                            if focused {
                                response.request_focus();
                            }
                        },
                    );
                    output.textures_delta.clear();
                    output
                };
                draw();
                let output = draw();
                let fills: Vec<_> = output
                    .shapes
                    .iter()
                    .filter_map(|shape| match &shape.shape {
                        egui::epaint::Shape::Rect(shape) if shape.rect == rect => Some(shape.fill),
                        _ => None,
                    })
                    .collect();
                assert_eq!(
                    fills,
                    [if picked {
                        palette
                            .secondary
                            .gamma_multiply(if focused { 0.30 } else { 0.20 })
                    } else {
                        palette
                            .surface_hover
                            .gamma_multiply(if palette.dark { 0.7 } else { 1.0 })
                    }]
                );
                if focused {
                    assert!(ctx.memory(|memory| memory.has_focus(id)));
                }
                assert!(
                    output.shapes.iter().all(|shape| match &shape.shape {
                        egui::epaint::Shape::Rect(shape)
                            if shape.rect == rect || shape.rect == rect.expand(2.0) =>
                        {
                            shape.stroke == Stroke::NONE
                                && (shape.rect != rect
                                    || shape.corner_radius == CornerRadius::same(6))
                        }
                        _ => true,
                    }),
                    "row selection and focus must not add a border or change the row shape"
                );
                assert_eq!(rect.height(), theme::ROW_HEIGHT);
                assert!(app.actions.is_empty());
            }
        }
    }

    #[test]
    fn missing_playlist_metadata_only_fades_unknown_catalogue_tracks() {
        let playlist = RowContext::Context {
            uri: "spotify:playlist:followed".into(),
            editable_playlist: None,
        };
        let view = RowContext::View {
            uris: Default::default(),
            context_uri: "spotify:playlist:followed".into(),
            editable_playlist: None,
        };
        let complete = Track {
            uri: "spotify:track:song".into(),
            name: "Song".into(),
            duration_ms: 180_000,
            artists: vec![ArtistRef {
                name: "Artist".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        assert!(!incomplete_playlist_track(
            &playlist,
            &PlayableItem::Track(complete.clone())
        ));
        for missing in [
            Track {
                name: " ".into(),
                ..complete.clone()
            },
            Track {
                artists: vec![ArtistRef::default()],
                ..complete.clone()
            },
            Track {
                duration_ms: 0,
                ..complete.clone()
            },
        ] {
            let item = PlayableItem::Track(missing.clone());
            assert!(incomplete_playlist_track(&playlist, &item));
            assert!(incomplete_playlist_track(&view, &item));
            assert!(!incomplete_playlist_track(&RowContext::Queue, &item));
            assert!(row_playable(&item));
            assert!(!incomplete_playlist_track(
                &playlist,
                &PlayableItem::Track(Track {
                    is_playable: Some(true),
                    ..missing.clone()
                })
            ));
            assert!(!incomplete_playlist_track(
                &playlist,
                &PlayableItem::Track(Track {
                    is_local: true,
                    ..missing
                })
            ));
        }
    }

    /// A removed song keeps its cover, album and dates but has no title, so
    /// every cell of a row that cannot play fades, not only the title.
    #[test]
    fn a_song_that_cannot_play_fades_its_whole_row() {
        let song = |is_playable| {
            PlayableItem::Track(Track {
                uri: "spotify:track:removed".to_string(),
                name: "Gone".to_string(),
                explicit: true,
                duration_ms: 200_000,
                artists: vec![ArtistRef {
                    name: "Someone".to_string(),
                    ..Default::default()
                }],
                album: Some(Album {
                    id: "album".to_string(),
                    name: "WOW".to_string(),
                    ..Default::default()
                }),
                is_playable,
                ..Default::default()
            })
        };
        let mut app = test_app();
        app.backend.shutdown();
        let ctx = egui::Context::default();
        theme::install(&ctx);
        theme::apply(&ctx, &app.palette);
        let context = RowContext::Context {
            uri: "spotify:playlist:followed".into(),
            editable_playlist: None,
        };
        // The strongest alpha each piece of text is drawn with.
        let mut strengths = |item: &PlayableItem| {
            let mut draw = || {
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(
                            egui::Pos2::ZERO,
                            vec2(760.0, 520.0),
                        )),
                        events: vec![egui::Event::PointerGone],
                        ..Default::default()
                    },
                    |ui| {
                        track_row_response(
                            ui,
                            &mut app,
                            TrackRow {
                                index: 0,
                                number: Some(1),
                                item,
                                context: &context,
                                show_cover: true,
                                show_album: true,
                                added_at: None,
                                added_by: None,
                                added_by_id: None,
                                show_added_by: false,
                                show_plays: false,
                                compact: false,
                                thin: false,
                                shift: 0.0,
                                picked: false,
                                picked_songs: &[],
                                picked_positions: &[],
                                position: None,
                            },
                        );
                    },
                );
                output.textures_delta.clear();
                output
            };
            draw();
            let output = draw();
            output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::epaint::Shape::Text(text) => {
                        let alpha = text
                            .galley
                            .rows
                            .iter()
                            .flat_map(|placed| placed.row.visuals.mesh.vertices.iter())
                            .map(|vertex| match vertex.color {
                                Color32::PLACEHOLDER => {
                                    text.override_text_color.unwrap_or(text.fallback_color)
                                }
                                color => color,
                            })
                            .map(|color| color.a())
                            .max()?;
                        Some((text.galley.text().to_string(), alpha))
                    }
                    _ => None,
                })
                .collect::<std::collections::BTreeMap<_, _>>()
        };
        let shown = strengths(&song(None));
        let faded = strengths(&song(Some(false)));
        let mut incomplete = song(None);
        if let PlayableItem::Track(track) = &mut incomplete {
            track.duration_ms = 0;
        }
        let incomplete = strengths(&incomplete);
        for text in ["1", "Gone", "Someone", "WOW", "3:20"] {
            let (Some(&before), Some(&after)) = (shown.get(text), faded.get(text)) else {
                panic!("{text} is drawn in both rows: {shown:?} {faded:?}");
            };
            assert!(
                f32::from(after) <= f32::from(before) * UNAVAILABLE_ROW_OPACITY + 1.0,
                "{text} fades with its row: {before} -> {after}"
            );
            if text != "3:20" {
                assert_eq!(incomplete.get(text), Some(&after));
            }
        }
        assert!(app.actions.is_empty());
    }

    #[test]
    fn dragging_a_picked_row_carries_the_whole_selection() {
        let first = song("spotify:track:first");
        let second = song("spotify:track:second");
        let dragged = dragged_items(&second, true, &[first.clone(), second.clone()]);
        assert_eq!(
            dragged.iter().map(PlayableItem::uri).collect::<Vec<_>>(),
            [first.uri(), second.uri()],
            "the sidebar receives every selected row in table order"
        );
    }

    #[test]
    fn dragging_multiple_songs_labels_the_first_and_the_rest() {
        let track = DragTrack {
            title: "Fitraten (VDJ Fly LoFi)".into(),
            image: None,
            items: vec![
                PlayableItem::Track(Track {
                    name: "Kora Panna".into(),
                    ..Default::default()
                }),
                PlayableItem::Track(Track {
                    name: "Fitraten (VDJ Fly LoFi)".into(),
                    ..Default::default()
                }),
            ],
            from: None,
            source_playlist: None,
            from_queue: false,
        };
        assert_eq!(drag_label(Locale::English, &track), "Kora Panna + 1 more");
    }

    /// Draws a settings row in a window `width` points wide with a control
    /// `control_width` points wide; returns the description's and the
    /// control's bounds.
    fn setting_row_bounds(
        width: f32,
        control_width: f32,
    ) -> (egui::accesskit::Rect, egui::accesskit::Rect) {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        crate::theme::install(&ctx);
        let palette = crate::theme::Palette::dark();
        // Long enough to wrap, as a translation of a short English line can be.
        let description = "Höhere Bitraten verbrauchen mehr Daten und Cache-Speicher, \
            besonders unterwegs, und brauchen länger, bis die Wiedergabe beginnt, wenn die \
            Verbindung langsam ist.";
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 600.0),
                )),
                ..Default::default()
            },
            |ui| {
                super::setting_row_sized(
                    ui,
                    &palette,
                    "Audioqualität",
                    description,
                    control_width,
                    |ui| {
                        let _ = ui.add_sized(
                            [control_width.max(40.0), 28.0],
                            egui::Button::new("The control"),
                        );
                    },
                );
            },
        );
        output.textures_delta.clear();
        let tree = output.platform_output.accesskit_update.unwrap();
        let bounds = |label: &str| {
            tree.nodes
                .iter()
                .find(|(_, node)| {
                    [node.label(), node.value()]
                        .into_iter()
                        .flatten()
                        .any(|text| text.starts_with(label))
                })
                .and_then(|(_, node)| node.bounds())
                .unwrap_or_else(|| panic!("{label} is drawn"))
        };
        (bounds("Höhere Bitraten"), bounds("The control"))
    }

    /// A settings row whose control is wider than the usual 260 points,
    /// like the audio quality choices, wraps its description before the
    /// control instead of running underneath it.
    #[test]
    fn a_setting_row_wraps_its_description_before_a_wide_control() {
        let (text, control) = setting_row_bounds(1000.0, 600.0);
        assert!(
            text.x1 <= control.x0,
            "the description ends at {} but the control starts at {}",
            text.x1,
            control.x0
        );
    }

    /// #574: in a narrow window a wide control leaves no room beside it,
    /// so it goes below the text rather than squeezing the text into a
    /// column one letter wide.
    #[test]
    fn a_setting_row_puts_a_control_that_leaves_no_room_below_its_text() {
        let (text, control) = setting_row_bounds(560.0, 600.0);
        assert!(
            text.width() >= super::SETTING_TEXT_MIN_WIDTH as f64,
            "the description is only {} points wide",
            text.width()
        );
        assert!(
            control.y0 >= text.y1,
            "the control starts at {} but the description ends at {}",
            control.y0,
            text.y1
        );
    }

    /// Ordinary controls stay beside the text while it has room, as they
    /// always did; only a window too narrow for both moves them below.
    #[test]
    fn an_ordinary_setting_row_keeps_its_control_beside_the_text() {
        let (below, beside) = setting_row_bounds(380.0, 0.0);
        assert!(
            beside.y0 >= below.y1,
            "a window too narrow for both puts the control below: {below:?} {beside:?}"
        );
        let (text, control) = setting_row_bounds(460.0, 0.0);
        // Stacked, the description would run under the control's column.
        assert!(
            text.x1 <= control.x0,
            "the control moved: description {text:?}, control {control:?}"
        );
    }

    /// The adder's avatar sits at the reading edge of its cell: before the
    /// name left to right, after it right to left. A name without a
    /// picture keeps the whole cell.
    #[test]
    fn an_adder_avatar_sits_at_the_cells_reading_edge() {
        let cell = Rect::from_min_max(pos2(100.0, 0.0), pos2(230.0, 32.0));
        assert_eq!(adder_text_span(cell, false, None), (100.0, 230.0));
        assert_eq!(adder_text_span(cell, false, Some(18.0)), (124.0, 230.0));
        assert_eq!(adder_text_span(cell, true, Some(18.0)), (100.0, 206.0));
        assert_eq!(
            adder_avatar_rect(cell, false, 18.0),
            Rect::from_min_size(pos2(100.0, 7.0), vec2(18.0, 18.0))
        );
        assert_eq!(
            adder_avatar_rect(cell, true, 18.0),
            Rect::from_min_size(pos2(212.0, 7.0), vec2(18.0, 18.0))
        );
    }

    /// A name whose adder has no picture still leaves room for the round
    /// user placeholder, so the text starts at the same edge either way.
    #[test]
    fn an_adder_without_a_picture_keeps_the_placeholder_span() {
        let cell = Rect::from_min_max(pos2(100.0, 0.0), pos2(230.0, 32.0));
        let room = adder_avatar_size(cell, "Sam");
        assert_eq!(room, Some(18.0));
        assert_eq!(adder_text_span(cell, false, room), (124.0, 230.0));
        assert_eq!(adder_text_span(cell, true, room), (100.0, 206.0));
        assert_eq!(
            adder_avatar_rect(cell, false, 18.0),
            Rect::from_min_size(pos2(100.0, 7.0), vec2(18.0, 18.0))
        );
        assert_eq!(
            adder_avatar_rect(cell, true, 18.0),
            Rect::from_min_size(pos2(212.0, 7.0), vec2(18.0, 18.0))
        );
    }

    /// Covers are painted well below their pixel size, so they are sampled
    /// through mipmaps: without them a 640 pixel cover on a 148 point card
    /// shows stair-stepped edges and grain.
    #[test]
    fn covers_are_uploaded_with_mipmaps() {
        let ctx = egui::Context::default();
        egui_extras::install_image_loaders(&ctx);
        let mut encoded = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_pixel(64, 64, image::Rgb([20, 30, 40]))
            .write_to(&mut encoded, image::ImageFormat::Png)
            .unwrap();
        let uri = "bytes://mipmapped-cover.png";
        ctx.include_bytes(uri, encoded.into_inner());
        let palette = theme::Palette::dark();
        let started = std::time::Instant::now();
        while !ctx
            .tex_manager()
            .read()
            .allocated()
            .any(|(_, meta)| meta.name == uri)
        {
            assert!(
                started.elapsed() < std::time::Duration::from_secs(10),
                "the cover never loaded"
            );
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(148.0, 148.0));
                paint_cover(ui, &palette, Some(uri), rect, 6.0, Icon::Disc, None);
            });
            output.textures_delta.clear();
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let manager = ctx.tex_manager();
        let manager = manager.read();
        let (_, meta) = manager
            .allocated()
            .find(|(_, meta)| meta.name == uri)
            .unwrap();
        assert_eq!(meta.options, crate::images::COVER_TEXTURE);
        assert_eq!(meta.options.mipmap_mode, Some(egui::TextureFilter::Linear));
    }
}
