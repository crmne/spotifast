//! Window layout: panels, overlays, keyboard shortcuts.

use std::sync::Arc;

pub mod artist;
pub mod collection;
pub(crate) mod devices;
mod dialogs;
pub(crate) mod friends;
mod holiday_lights;
mod holiday_scene;
mod holiday_snow;
pub mod home;
mod keys;
pub mod library;
mod line;
pub mod login;
mod lyric_blur;
mod lyric_dots;
mod lyric_glow;
mod lyric_motion;
mod lyrics;
pub mod new_releases;
pub mod player_bar;
mod prerelease;
pub mod queue;
pub mod radio;
pub mod search;
pub mod settings;
pub mod show;
pub mod sidebar;
pub mod skin_cards;
pub mod guess;
pub mod stats;
mod soloist;
pub mod topbar;
mod update;
pub mod widgets;
pub mod winamp;

use egui::{Align2, Color32, Context, CornerRadius, Frame, Id, Margin, Rect, Stroke, vec2};

use crate::api::models::pick_image;
use crate::app::App;
use crate::backend::AuthStatus;
use crate::model::{Action, Loadable, Page, ToastKind};
use crate::theme::{self, Icon};

/// Whether the holiday decorations are on now: the setting is on and it is the
/// season. The setting is noted each frame for the places that draw without
/// the app at hand.
pub(crate) fn holiday_decor_on(ctx: &egui::Context) -> bool {
    ctx.data(|data| data.get_temp::<bool>(Id::new("holiday-decor")))
        .unwrap_or(false)
        && player_bar::holiday_season(ctx)
}

/// The colour of a liked heart and the one it takes under the pointer: red.
pub(crate) fn liked_heart() -> (Color32, Color32) {
    (
        Color32::from_rgb(0xe8, 0x30, 0x40),
        Color32::from_rgb(0xff, 0x5a, 0x66),
    )
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    let ctx = &ctx;
    ctx.data_mut(|data| data.insert_temp(Id::new("holiday-decor"), app.settings.holiday_decor));
    keys::handle(app, ctx);
    for path in winamp::dropped_skins(ctx) {
        app.actions.push(Action::InstallSkin(path));
    }
    let signed_in = app.is_connected() && app.user.is_some();
    let connecting = matches!(app.auth, AuthStatus::Connecting | AuthStatus::Starting)
        || (app.is_connected() && app.user.is_none());
    if !signed_in {
        player_bar::end_tint_session(ctx);
        login::show(app, ui, connecting);
        update::show(app, ctx);
        toasts(app, ctx, 20.0);
        caption_buttons(ui, &app.palette, app.locale);
        fastframe_titlebar::resize(ui);
        return;
    }
    let soloist_view = app.soloist_view();
    if soloist_view != crate::app::SoloistView::App {
        player_bar::end_tint_session(ctx);
        if soloist_view == crate::app::SoloistView::Loading {
            login::show(app, ui, true);
        } else {
            soloist::onboarding(app, ui);
        }
        toasts(app, ctx, 20.0);
        caption_buttons(ui, &app.palette, app.locale);
        fastframe_titlebar::resize(ui);
        return;
    }
    #[cfg(feature = "milkdrop")]
    if app.immersive() {
        if lyrics::immersive(app, ui) {
            player_bar::show(app, ui);
        }
        lyrics::immersive_click(app, ui);
        devices::popup(app, ctx);
        dialogs::show(app, ctx);
        toasts(app, ctx, theme::PLAYER_BAR_HEIGHT + 16.0);
        return;
    }
    if titlebar_spans_window(cfg!(target_os = "macos"), fastframe_titlebar::enabled()) {
        fastframe_titlebar::drag(
            ui,
            Rect::from_min_size(
                ui.max_rect().min,
                vec2(
                    ui.max_rect().width(),
                    theme::top_bar_height() + theme::titlebar_inset(ui.ctx()),
                ),
            ),
        );
    }
    window_backdrop(app, ui);
    // Glass for this frame only: the real palette comes back at the end, so
    // nothing outside the window's drawing sees the thinned surfaces.
    let solid_palette = app.palette;
    if glass_on(app) {
        app.palette = glassy(solid_palette, glass_factor(app));
    }
    player_bar::show(app, ui);
    if app.lyrics_fullscreen.is_some() {
        lyrics::fullscreen(app, ui);
    } else {
        if app.settings.sidebar_visible {
            sidebar::show(app, ui);
        }
        if app.show_queue_panel {
            queue::side_panel(app, ui);
        }
        if app.show_lyrics_panel {
            lyrics::side_panel(app, ui);
        }
        if app.show_friends_panel {
            friends::side_panel(app, ui);
        }
        central(app, ui);
    }
    if app.settings.holiday_decor {
        holiday_snow::fall(ui, ui.max_rect());
    }
    keep_room_for_panels(app, ctx);
    devices::popup(app, ctx);
    dialogs::show(app, ctx);
    update::show(app, ctx);
    widgets::drag_ghost(ctx, &app.palette, app.locale);
    toasts(app, ctx, theme::PLAYER_BAR_HEIGHT + 16.0);
    caption_buttons(ui, &app.palette, app.locale);
    fastframe_titlebar::resize(ui);
    app.palette = solid_palette;
}

/// The main window's narrowest width with these panels open: their least
/// widths and the page's.
fn main_min_width(page: f32, sidebar: bool, right_panel: bool) -> f32 {
    let sidebar = if sidebar { SIDEBAR_MIN_WIDTH } else { 0.0 };
    let right = if right_panel {
        theme::SIDE_PANEL_MIN_WIDTH
    } else {
        0.0
    };
    (sidebar + right + page).max(crate::window::MAIN_MIN_SIZE[0])
}

/// The sidebar's narrowest width.
pub(crate) const SIDEBAR_MIN_WIDTH: f32 = 210.0;

/// Raise the window's minimum width while the Queue or Lyrics panel is open,
/// so even at its narrowest the page beside the panels keeps the room its
/// top bar needs (#624), and lower it again once they close. Window managers
/// that tile ignore the minimum; the panels still give way there.
///
/// Full-screen lyrics draw no sidebar or side panel (an open queue becomes a
/// column inside them), so they ask for no room for them. A screen narrower
/// than the panels' minimum, such as a portrait monitor, then holds the
/// full-screen window without a minimum wider than itself (#783).
fn keep_room_for_panels(app: &App, ctx: &Context) {
    if crate::window::fixed_size() {
        return;
    }
    let panels = app.lyrics_fullscreen.is_none();
    let width = main_min_width(
        topbar::least_width(ctx),
        panels && app.settings.sidebar_visible,
        panels && (app.show_queue_panel || app.show_lyrics_panel || app.show_friends_panel),
    )
    .round();
    let id = Id::unique("main-min-width");
    let sent = ctx.data(|data| data.get_temp::<f32>(id));
    // The window starts at MAIN_MIN_SIZE, so there is nothing to send until
    // the panels need more.
    if sent.unwrap_or(crate::window::MAIN_MIN_SIZE[0]) != width {
        ctx.data_mut(|data| data.insert_temp(id, width));
        ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(vec2(
            width,
            crate::window::MAIN_MIN_SIZE[1],
        )));
    }
}

/// How a resizable side panel fits beside the page.
pub(crate) struct PanelFit {
    /// The widths the panel may take this frame.
    pub range: std::ops::RangeInclusive<f32>,
    /// Whether the room the page needs holds the panel under the width the
    /// person chose for it.
    pub yielding: bool,
}

/// Fit a side panel between `range` and the page beside it. The panel gives
/// up width, down to its minimum, so the page keeps `room_for_page`, the
/// least its top bar needs (#624). The width chosen for the panel stays in
/// the settings and comes back once the window widens again.
///
/// `room` is what the panel and everything after it share. `ui` is the one
/// the panel is shown in: since egui 0.37 a panel's id comes from its parent
/// `Ui` and its salt.
pub(crate) fn yielding_panel(
    ui: &egui::Ui,
    id: &str,
    range: std::ops::RangeInclusive<f32>,
    chosen: f32,
    room: f32,
) -> PanelFit {
    let (min, max) = range.into_inner();
    let max = max.min(room).max(min);
    let width = chosen.clamp(min, max);
    // egui remembers the width the panel last drew at. While nobody drags
    // its handle, hand it back the chosen width, either way: a resize made
    // elsewhere (the fullscreen queue column shares the queue width) shows
    // here too, and the panel never writes a stale width back over it.
    let ctx = ui.ctx();
    let id = ui.make_persistent_id(id);
    if !ctx.is_being_dragged(id.with("__resize"))
        && let Some(mut state) = egui::containers::panel::PanelState::load(ctx, id)
        && (state.outer_rect.width() - width).abs() > 0.5
    {
        state.outer_rect.set_width(width);
        ctx.data_mut(|data| data.insert_persisted(id, state));
    }
    PanelFit {
        range: min..=max,
        yielding: max < chosen - 0.5,
    }
}

/// Whether the person is dragging the resize handle of the panel `id`
/// shown in `ui` right now.
pub(crate) fn panel_dragged(ui: &egui::Ui, id: &str) -> bool {
    ui.ctx()
        .is_being_dragged(ui.make_persistent_id(id).with("__resize"))
}

/// Whether a panel's new width is one the person chose: it moved while not
/// held back by the page, or by their own drag.
pub(crate) fn panel_width_chosen(ui: &egui::Ui, id: &str, fit: &PanelFit) -> bool {
    !fit.yielding || panel_dragged(ui, id)
}

/// The id of the panel `id` shown in the root `Ui`, as the app shows its
/// side panels and player bar.
#[cfg(test)]
pub(crate) fn root_panel_id(id: &str) -> Id {
    egui::ViewportId::ROOT.root_ui_id().with(id)
}

/// Keeps the most recent loading preview of each metadata type available to
/// the loaded hero as an artwork fallback. The fixed typed slot bounds this to
/// one playlist, album, artist, and show instead of scanning known metadata on
/// every loaded frame.
fn loading_preview<T>(
    ctx: &Context,
    key: &str,
    details: &Loadable<T>,
    known: impl FnOnce() -> Option<T>,
) -> Option<Arc<T>>
where
    T: Send + Sync + 'static,
{
    let memory_id = Id::unique("collection-loading-preview");
    let key = Id::unique(key);
    if details.get().is_some() {
        ctx.data(|data| data.get_temp::<(Id, Arc<T>)>(memory_id))
            .filter(|(stored_key, _)| *stored_key == key)
            .map(|(_, preview)| preview)
    } else {
        let preview = known().map(Arc::new);
        ctx.data_mut(|data| match &preview {
            Some(preview) => {
                data.insert_temp(memory_id, (key, Arc::clone(preview)));
            }
            None => data.remove::<(Id, Arc<T>)>(memory_id),
        });
        preview
    }
}

fn page_tint(app: &mut App) -> Option<Color32> {
    let page = app.page().clone();
    let image = match &page {
        Page::Playlist(id) => app
            .playlist_pages
            .get(id)
            .and_then(|page| page.playlist.get())
            .or_else(|| app.known_playlist(id))
            .and_then(|playlist| pick_image(&playlist.images, 64))
            .map(str::to_string),
        Page::Album(id) => app
            .album_pages
            .get(id)
            .and_then(|page| page.album.get())
            .or_else(|| app.known_album(id))
            .and_then(|album| pick_image(&album.images, 64))
            .map(str::to_string),
        Page::Artist(id) => app
            .artist_pages
            .get(id)
            .and_then(|page| page.artist.get())
            .or_else(|| app.known_artist(id))
            .and_then(|artist| pick_image(&artist.images, 64))
            .map(str::to_string),
        Page::Show(id) => app
            .show_pages
            .get(id)
            .and_then(|page| page.show.get())
            .or_else(|| app.known_show(id))
            .and_then(|show| pick_image(&show.images, 64))
            .map(str::to_string),
        Page::Radio(seed) => pick_image(&app.radio_images(seed), 64).map(str::to_string),
        Page::LikedSongs => {
            return app
                .settings
                .accent_from_art
                .then_some(Color32::from_rgb(0x50, 0x38, 0xc8));
        }
        _ => None,
    };
    if !app.settings.accent_from_art && image.is_some() {
        return None;
    }
    match image {
        Some(url) => app.tint_for(Some(&url)).or_else(|| app.now_playing_tint()),
        None => app.now_playing_tint(),
    }
}

/// How much of a panel's own colour stays over the cover behind the window;
/// the rest lets the blurred art show through. Lower is clearer glass.
fn glass_factor(app: &App) -> f32 {
    f32::from(app.settings.glass_opacity.clamp(10, 100)) / 100.0
}

/// How the blurred cover behind the window is made: how soft, and how
/// saturated, contrasty and bright. A lower brightness keeps the text
/// easier to read.
fn backdrop_look(app: &App) -> crate::images::BackdropLook {
    let percent = |value: u8, least: u8| f32::from(value.clamp(least, 200)) / 100.0;
    crate::images::BackdropLook {
        blur: f32::from(app.settings.glass_blur.clamp(1, 40)),
        saturation: percent(app.settings.glass_saturation, 0),
        contrast: percent(app.settings.glass_contrast, 10),
        brightness: percent(app.settings.glass_brightness, 10),
    }
}

/// How far the secondary and dim text colours move toward the main text
/// colour on a blurred cover, where grey text loses against a bright cover.
const GLASS_TEXT_LIFT: f32 = 0.45;

/// The palette with its surfaces thinned, for a window on a blurred cover:
/// the page's cards, pills and rows turn to glass too, a little less clear
/// than the panels around them.
fn glassy(mut palette: theme::Palette, factor: f32) -> theme::Palette {
    let surface = (factor + 0.08).min(1.0);
    palette.surface = palette.surface.gamma_multiply(surface);
    palette.surface_hover = palette
        .surface_hover
        .gamma_multiply((surface + 0.15).min(1.0));
    palette.surface_active = palette
        .surface_active
        .gamma_multiply((surface + 0.25).min(1.0));
    palette.secondary = palette.secondary.lerp_to_gamma(palette.text, GLASS_TEXT_LIFT);
    palette.dim = palette.dim.lerp_to_gamma(palette.text, GLASS_TEXT_LIFT);
    palette
}

/// Whether the window sits on a blurred cover. Only the dark look has it:
/// a dark cover under pale panels would only make them grey.
fn glass_on(app: &App) -> bool {
    app.settings.glass_backdrop && app.palette.dark && app.window_backdrop.ready()
}

/// The space around each panel on a blurred cover, in points, so the cover
/// shows between the panels as well as through them.
const PANEL_GAP: i8 = 4;

/// The margin outside a panel's plate: the gap on a blurred cover, none
/// otherwise, so a window without the backdrop keeps its layout.
pub(crate) fn gap(app: &App) -> Margin {
    if glass_on(app) {
        Margin::same(PANEL_GAP)
    } else {
        Margin::same(0)
    }
}

/// How round the corners of each panel's plate are on a blurred cover, in
/// points.
const PANEL_RADIUS: u8 = 12;

/// The rounding of a panel's plate: round on a blurred cover, square
/// otherwise, like [`gap`].
pub(crate) fn rounding(app: &App) -> CornerRadius {
    if glass_on(app) {
        CornerRadius::same(PANEL_RADIUS)
    } else {
        CornerRadius::same(0)
    }
}

/// A panel colour thinned to let the cover behind the window through, or
/// the colour itself when there is no cover to show.
pub(crate) fn glass(app: &App, color: Color32) -> Color32 {
    if glass_on(app) {
        color.gamma_multiply(glass_factor(app))
    } else {
        color
    }
}

/// The blurred cover of the playing song across the whole window, under
/// every panel. The panels are painted after it, and thinned by [`glass`].
fn window_backdrop(app: &mut App, ui: &mut egui::Ui) {
    let fade_id = Id::new("window-backdrop-fade");
    if !app.settings.glass_backdrop || !app.palette.dark {
        // Off: let go of the blurred cover and the fade's textures.
        app.window_backdrop = Default::default();
        ui.data_mut(|data| data.remove::<BackdropFade>(fade_id));
        return;
    }
    let rect = ui.ctx().viewport_rect();
    let calm = app.settings.holiday_decor && player_bar::holiday_season(ui.ctx());
    let look = backdrop_look(app);
    let art = app
        .now_playing()
        .and_then(|now| now.art_small.or(now.art_url));
    // Right after a skip the song playing can go back and forth for a moment
    // while Spotify catches up, so a new cover is followed only once it has
    // stayed.
    let art = steady_art(ui, "window", art);
    let painter = ui.painter().with_clip_rect(rect);
    let Some(texture) = app
        .window_backdrop
        .texture_with(ui.ctx(), app.backend.art(), art.as_deref(), look)
        .cloned()
    else {
        return;
    };
    // When the song changes, the new cover comes up over the old one
    // rather than replacing it at once.
    let now = ui.input(|input| input.time);
    let known: Option<BackdropFade> = ui.data(|data| data.get_temp(fade_id));
    let fade = match known {
        Some(fade) if fade.to.id() == texture.id() => fade,
        Some(fade) => BackdropFade {
            from: Some(fade.to),
            to: texture,
            since: now,
        },
        None => BackdropFade {
            from: None,
            to: texture,
            since: now,
        },
    };
    let progress = ((now - fade.since) / BACKDROP_FADE_SECS).clamp(0.0, 1.0) as f32;
    // A finished fade keeps only the cover it ended on, not the old texture.
    let kept = if progress >= 1.0 {
        BackdropFade { from: None, ..fade.clone() }
    } else {
        fade.clone()
    };
    ui.data_mut(|data| data.insert_temp(fade_id, kept));
    let paint = |texture: &egui::TextureHandle, tint: Color32| {
        painter.image(
            texture.id(),
            rect,
            lyrics::cover_uv(rect.size(), texture.size_vec2()),
            tint,
        );
    };
    let luma = app.window_backdrop.mean_luma();
    let calm = calm && luma > BACKDROP_CEILING;
    let full = if calm {
        Color32::from_gray((255.0 * BACKDROP_CEILING / luma) as u8)
    } else {
        Color32::WHITE
    };
    if progress < 1.0 {
        if let Some(from) = &fade.from {
            paint(from, full);
        }
        paint(&fade.to, full.gamma_multiply(progress));
        ui.ctx().request_repaint();
    } else {
        paint(&fade.to, full);
    }
    // A bright cover leaves the window to the winter scene, which fades in
    // and out as the songs change.
    let bright = calm && luma >= BACKDROP_BRIGHT;
    let scene = ui
        .ctx()
        .animate_bool_with_time(Id::new("window-winter-scene"), bright, 0.8);
    if scene > 0.0 {
        holiday_scene::paint(ui, rect, rect, 0.0, scene, true);
    }
}

/// How bright the window's backdrop may be on average in the holiday season:
/// a brighter cover is darkened to this.
const BACKDROP_CEILING: f32 = 0.2;
/// How bright a cover's backdrop has to be on average, in the holiday
/// season, for the winter scene to take the window instead.
const BACKDROP_BRIGHT: f32 = 0.4;

/// How long the new cover takes to come up over the old one.
const BACKDROP_FADE_SECS: f64 = 0.8;

/// How long a different cover has to stay before the backdrop follows it.
const BACKDROP_SETTLE_SECS: f64 = 0.6;

/// The cover the backdrop follows, and the one asking to replace it.
#[derive(Clone, Default)]
struct BackdropArt {
    shown: Option<String>,
    wanted: Option<String>,
    since: f64,
}

/// `art`, held back while it differs from the cover shown for less than
/// [`BACKDROP_SETTLE_SECS`]. The first cover, and the end of the song, are
/// followed at once; a cover that comes back to the one shown starts over.
pub(super) fn steady_art(ui: &egui::Ui, key: &str, art: Option<String>) -> Option<String> {
    let id = Id::new(("backdrop-art", key));
    let now = ui.input(|input| input.time);
    let mut state: BackdropArt = ui.data(|data| data.get_temp(id)).unwrap_or_default();
    if state.shown.is_none() || art.is_none() || art == state.shown {
        state.shown = art.clone();
        state.wanted = art;
        state.since = now;
    } else {
        if state.wanted != art {
            state.wanted = art.clone();
            state.since = now;
        }
        if now - state.since >= BACKDROP_SETTLE_SECS {
            state.shown = art;
        } else {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(100));
        }
    }
    let shown = state.shown.clone();
    ui.data_mut(|data| data.insert_temp(id, state));
    shown
}

/// The backdrop's cover changing: the one fading out, the one coming in,
/// and when it began.
#[derive(Clone)]
struct BackdropFade {
    from: Option<egui::TextureHandle>,
    to: egui::TextureHandle,
    since: f64,
}

/// The cover shown under `key`, and the one it replaces while the new one
/// comes up: the old one if there is one, the new one, and how far the new
/// one has come, from 0 to 1.
pub(super) fn fade_between(
    ui: &egui::Ui,
    key: &str,
    texture: egui::TextureHandle,
) -> (Option<egui::TextureHandle>, egui::TextureHandle, f32) {
    let id = Id::new(("backdrop-fade", key));
    let now = ui.input(|input| input.time);
    let known: Option<BackdropFade> = ui.data(|data| data.get_temp(id));
    let fade = match known {
        Some(fade) if fade.to.id() == texture.id() => fade,
        Some(fade) => BackdropFade {
            from: Some(fade.to),
            to: texture,
            since: now,
        },
        None => BackdropFade {
            from: None,
            to: texture,
            since: now,
        },
    };
    let progress = ((now - fade.since) / BACKDROP_FADE_SECS).clamp(0.0, 1.0) as f32;
    // Once the new one is all the way up, the old one is let go.
    let kept = if progress >= 1.0 {
        BackdropFade {
            from: None,
            ..fade.clone()
        }
    } else {
        ui.ctx().request_repaint();
        fade.clone()
    };
    ui.data_mut(|data| data.insert_temp(id, kept));
    (fade.from, fade.to, progress)
}

/// Lets go of the covers the backdrops keep, for a window nobody can see.
pub(crate) fn release_backdrops(ctx: &Context) {
    ctx.data_mut(|data| {
        for key in ["window", "lyrics"] {
            data.remove::<BackdropFade>(Id::new(("backdrop-fade", key)));
        }
    });
}

/// How round a panel's corners are, in points: the same as [`rounding`].
pub(crate) fn rounding_points(app: &App) -> f32 {
    if glass_on(app) { f32::from(PANEL_RADIUS) } else { 0.0 }
}

fn central(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let tint = page_tint(app);
    egui::CentralPanel::default()
        .frame(
            Frame::new()
                .fill(glass(app, palette.window))
                .outer_margin(gap(app))
                .corner_radius(rounding(app)),
        )
        .show(ui, |ui| {
            let rect = ui.max_rect();
            let page = app.page().clone();
            let overview = matches!(
                page,
                Page::Home
                    | Page::Search
                    | Page::Settings
                    | Page::Queue
                    | Page::Stats
                    | Page::Guess
            );
            // The wash belongs to the page's hero, so it scrolls away with
            // it. The page's offset is known once it has been laid out, so
            // the previous frame's serves.
            let scrolled_id = Id::unique(("page-scrolled", page.encode()));
            let scrolled = ui
                .ctx()
                .data(|data| data.get_temp::<f32>(scrolled_id))
                .unwrap_or(0.0);
            let countdown = matches!(&page, Page::Album(id)
                if app.album_pages.get(id).is_some_and(|page| page.prerelease.is_some()));
            // Countdown pages own their hero gradient. The generic artwork wash
            // otherwise leaves an unrelated color band behind the search bar.
            if !countdown
                && !glass_on(app)
                && let Some((top, bottom)) = header_wash(&palette, overview, tint)
            {
                widgets::paint_vertical_gradient(ui, header_rect(rect, scrolled), top, bottom);
            }
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            // egui fades a scrolled page's edge into the panel's plain
            // colour, which shows as a pale band over a cover's tint; the
            // page casts a shadow under the header instead.
            ui.spacing_mut().scroll.fade.strength = 0.0;
            topbar::show(app, ui);
            // One banner at a time: a song that will not play matters more
            // than a slow app, which waits its turn.
            if app.dialog.is_none() && page != Page::Settings {
                if app.soloist_waiting() {
                    soloist::banner(app, ui);
                } else if app.audio_key_banner {
                    audio_key_banner(app, ui);
                } else if app.slow_banner {
                    slow_banner(app, ui);
                }
            }
            let page_key = page.encode();
            let mut area = egui::ScrollArea::vertical().auto_shrink([false, false]);
            if let Some((_, offset)) = app.restore_scroll.take().filter(|(at, _)| *at == page_key) {
                area = area.vertical_scroll_offset(offset);
            }
            let scroll = crate::autoscroll::show(
                ui,
                ("page", &page_key),
                area,
                egui::Vec2b::new(false, true),
                |ui| {
                    Frame::new()
                        .inner_margin(Margin {
                            left: widgets::PAGE_PADDING as i8,
                            right: widgets::PAGE_PADDING as i8,
                            top: 4,
                            bottom: 48,
                        })
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            match page {
                                Page::Home => home::show(app, ui),
                                Page::TopSongs => collection::top_songs(app, ui),
                                Page::NewReleases => new_releases::page(app, ui),
                                Page::Search => search::show(app, ui),
                                Page::LikedSongs => collection::liked(app, ui),
                                Page::Albums | Page::Artists | Page::Podcasts | Page::Episodes => {
                                    library::show(app, ui, page)
                                }
                                Page::Playlist(id) => collection::playlist(app, ui, &id),
                                Page::Album(id) => collection::album(app, ui, &id),
                                Page::Artist(id) => artist::show(app, ui, &id),
                                Page::ArtistLiked(id) => artist::liked(app, ui, &id),
                                Page::Show(id) => show::show(app, ui, &id),
                                Page::Radio(seed) => radio::radio(app, ui, &seed),
                                Page::Queue => queue::page(app, ui),
                                Page::Stats => stats::page(app, ui),
                                Page::Guess => guess::page(app, ui),
                                Page::Settings => settings::show(app, ui),
                            }
                        });
                    if app.dialog.is_none() && !app.show_devices {
                        keys::scroll_page(ui);
                    }
                },
            );
            app.page_scroll = Some((page_key, scroll.state.clamped_offset().y));
            ui.ctx()
                .data_mut(|data| data.insert_temp(scrolled_id, scroll.state.clamped_offset().y));
            header_shadow(
                ui,
                scroll.inner_rect,
                scroll.state.clamped_offset().y,
                palette.dark,
            );
        });
}

/// Where the "Why?" link of the slow-app banner leads.
const SLOW_BANNER_GUIDE: &str = "https://spotifast.rocks/troubleshooting/#rate-limits";
/// Where the "Why?" link of the audio-key banner leads.
pub const AUDIO_KEY_GUIDE: &str = "https://spotifast.rocks/troubleshooting/#audio-key";

/// A strip under the top bar suggesting a personal app, after Spotify
/// told the shared app, which only listeners signed in before 0.14.2 still
/// use, that it sent too many requests. It stays put while the
/// page scrolls, and goes when it is closed.
fn slow_banner(app: &mut App, ui: &mut egui::Ui) {
    use crate::i18n::gettext;
    let locale = app.locale;
    banner(
        app,
        ui,
        &gettext(locale, "Spotify is being slow on the shared sign-in."),
        &gettext(
            locale,
            "Spotifast no longer offers the shared sign-in, and Spotify can stop accepting it at any time. Register Spotifast and you won't have to wait.",
        ),
        false,
        vec![
            (
                gettext(locale, "Register Spotifast"),
                Action::OpenPersonalAppSetup,
            ),
            (
                // Translators: a button that opens a page explaining why
                // the banner it sits in appeared.
                gettext(locale, "Why?"),
                Action::OpenUrl(SLOW_BANNER_GUIDE.into()),
            ),
        ],
        Some(Action::CloseSlowBanner),
    );
}

/// A strip under the top bar after Spotify refused the key that decrypts a
/// song on this computer, offering another Spotify device, which fetches
/// its own audio, and the guide's explanation.
fn audio_key_banner(app: &mut App, ui: &mut egui::Ui) {
    use crate::i18n::gettext;
    let locale = app.locale;
    banner(
        app,
        ui,
        &gettext(
            locale,
            "Spotify won't let this computer play this song right now.",
        ),
        &gettext(
            locale,
            "Spotify refused the key that unlocks the audio. Spotifast can't fix that, but it sometimes clears up on its own. You can still play on your phone or another Spotify device.",
        ),
        false,
        vec![
            (
                gettext(locale, "Play on another device"),
                Action::PlayOnAnotherDevice,
            ),
            (
                gettext(locale, "Why?"),
                Action::OpenUrl(AUDIO_KEY_GUIDE.into()),
            ),
        ],
        Some(Action::CloseAudioKeyBanner),
    );
}

/// A notice under the top bar: a bold line, with a spinner while `busy`, a
/// sentence or two, its buttons with the main one first, and a close button
/// unless the notice goes by itself.
fn banner(
    app: &mut App,
    ui: &mut egui::Ui,
    title: &str,
    text: &str,
    busy: bool,
    buttons: Vec<(std::borrow::Cow<'static, str>, Action)>,
    close: Option<Action>,
) {
    use crate::i18n::gettext;
    let palette = app.palette;
    let locale = app.locale;
    Frame::new()
        .outer_margin(Margin {
            left: widgets::PAGE_PADDING as i8,
            right: widgets::PAGE_PADDING as i8,
            top: 0,
            bottom: 8,
        })
        .fill(palette.surface)
        .stroke(Stroke::new(1.0, palette.outline))
        .corner_radius(CornerRadius::same(theme::RADIUS))
        .inner_margin(Margin {
            left: 16,
            right: 6,
            top: 12,
            bottom: 12,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                if let Some(close) = close
                    && theme::icon_button(
                        ui,
                        Icon::X,
                        16.0,
                        palette.secondary,
                        palette.text,
                        &gettext(locale, "Close banner"),
                    )
                    .clicked()
                {
                    app.actions.push(close);
                }
                ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.spacing_mut().item_spacing = vec2(8.0, 4.0);
                    ui.horizontal(|ui| {
                        if busy {
                            theme::spinner(ui, 14.0, palette.accent);
                        }
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(title)
                                    .font(theme::bold(14.0))
                                    .color(palette.text),
                            )
                            .wrap(),
                        );
                    });
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(text)
                                .font(theme::regular(13.0))
                                .color(palette.secondary),
                        )
                        .wrap(),
                    );
                    if !buttons.is_empty() {
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            for (index, (label, action)) in buttons.into_iter().enumerate() {
                                if theme::pill_button(ui, &palette, &label, index == 0).clicked() {
                                    app.actions.push(action);
                                }
                            }
                        });
                    }
                });
            });
        });
}

/// The gradient behind a page's header, top to bottom: the art's colour
/// blended into the window, stronger on a cover's own page than on an
/// overview, or else the palette's `tint` fading out, whose alpha is its
/// strength. `None` leaves the plain window.
fn header_wash(
    palette: &theme::Palette,
    overview: bool,
    art: Option<Color32>,
) -> Option<(Color32, Color32)> {
    if let Some(art) = art {
        let strength = if overview { 0.45 } else { 0.85 };
        return Some((blend(palette.window, art, strength), palette.window));
    }
    (palette.tint.a() > 0).then_some((palette.tint, Color32::TRANSPARENT))
}

/// Where the header's wash is painted: the top of the panel, moved up by
/// how far the page has scrolled, so it leaves with the hero.
fn header_rect(panel: Rect, scrolled: f32) -> Rect {
    Rect::from_min_size(
        panel.min - vec2(0.0, scrolled.max(0.0)),
        vec2(panel.width(), 340.0),
    )
}

/// The shadow the header casts on a page scrolled under it, deepening over
/// the first few points of scrolling. Dark in both themes, lighter over a
/// light page.
fn header_shadow(ui: &egui::Ui, page: Rect, scrolled: f32, dark: bool) {
    let depth = (scrolled / 24.0).clamp(0.0, 1.0);
    if depth <= 0.0 {
        return;
    }
    let strength = if dark { 110.0 } else { 36.0 };
    let rect = Rect::from_min_size(page.min, vec2(page.width(), 14.0));
    widgets::paint_vertical_gradient(
        ui,
        rect,
        egui::Color32::from_black_alpha((strength * depth) as u8),
        egui::Color32::TRANSPARENT,
    );
}

/// Without a native title bar, the top of every panel drags the window, not
/// only the page's top bar.
const fn titlebar_spans_window(on_macos: bool, custom_titlebar: bool) -> bool {
    on_macos || custom_titlebar
}

/// The room the top bar's own controls need beside the caption buttons: the
/// 760-point minimum with the default 250-point sidebar leaves 510 points.
const TOPBAR_MIN_CONTENT: f32 = 510.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct WindowControlsReservation {
    pub topbar_width: f32,
    pub topbar_top: f32,
    pub queue_top: f32,
    pub lyrics_top: f32,
}

/// The caption buttons on the right belong to the outermost header: the
/// queue's or the lyrics' when either panel is open, otherwise the top bar,
/// beside its controls or above them when the page is too narrow.
fn controls_reservation(
    footprint: fastframe_titlebar::Footprint,
    queue: bool,
    lyrics: bool,
    topbar_width: f32,
) -> WindowControlsReservation {
    let mut space = WindowControlsReservation {
        topbar_width: 0.0,
        topbar_top: 0.0,
        queue_top: 0.0,
        lyrics_top: 0.0,
    };
    if footprint.right <= 0.0 {
        return space;
    }
    if queue {
        space.queue_top = footprint.height;
    } else if lyrics {
        space.lyrics_top = footprint.height;
    } else {
        let reserve = footprint.reserve(topbar_width, TOPBAR_MIN_CONTENT);
        space.topbar_width = reserve.inline_width;
        space.topbar_top = reserve.push_down;
    }
    space
}

/// Left-hand Linux controls sit above the sidebar's navigation rows.
pub(super) fn linux_left_controls_inset(ctx: &egui::Context) -> f32 {
    if !cfg!(target_os = "linux") {
        return 0.0;
    }
    let footprint = fastframe_titlebar::footprint(ctx, theme::CUSTOM_TOP_BAR_HEIGHT);
    if footprint.left > 0.0 {
        footprint.height
    } else {
        0.0
    }
}

pub(super) fn window_controls_reservation(
    ctx: &egui::Context,
    queue: bool,
    lyrics: bool,
    topbar_width: f32,
) -> WindowControlsReservation {
    controls_reservation(
        fastframe_titlebar::footprint(ctx, theme::CUSTOM_TOP_BAR_HEIGHT),
        queue,
        lyrics,
        topbar_width,
    )
}

/// Draws the caption buttons over the window's top corners in the palette's
/// colours: Windows' glyphs in the secondary text colour, GNOME's round
/// buttons in the text colour on the hover surface.
fn caption_buttons(ui: &mut egui::Ui, palette: &theme::Palette, locale: crate::i18n::Locale) {
    use crate::i18n::gettext;
    let style = fastframe_titlebar::Style {
        icon: if cfg!(target_os = "linux") {
            palette.text
        } else {
            palette.secondary
        },
        button: palette.surface_hover,
        header_height: theme::CUSTOM_TOP_BAR_HEIGHT,
    };
    // Literal calls, so xgettext extracts each label.
    let minimize = gettext(locale, "Minimize");
    let maximize = gettext(locale, "Maximize");
    let restore = gettext(locale, "Restore");
    let close = gettext(locale, "Close");
    let labels = fastframe_titlebar::Labels {
        minimize: &minimize,
        maximize: &maximize,
        restore: &restore,
        close: &close,
    };
    fastframe_titlebar::controls(ui, &style, &labels);
}

pub fn blend(base: Color32, tint: Color32, amount: f32) -> Color32 {
    let a = egui::Rgba::from(base);
    let b = egui::Rgba::from(tint);
    let mixed = a * (1.0 - amount) + b * amount;
    let mut color = Color32::from(mixed);
    color[3] = 255;
    color
}

fn toasts(app: &mut App, ctx: &egui::Context, bottom_offset: f32) {
    if app.toasts.is_empty() {
        return;
    }
    let palette = app.palette;
    egui::Area::new(egui::Id::unique("toasts"))
        .anchor(Align2::RIGHT_BOTTOM, vec2(-20.0, -bottom_offset))
        .order(egui::Order::Tooltip)
        .interactable(false)
        .show(ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            for toast in &app.toasts {
                let age = toast.created.elapsed().as_secs_f32();
                let alpha = if age < 0.15 {
                    age / 0.15
                } else if age > 2.8 {
                    ((3.2 - age) / 0.4).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                ui.set_opacity(alpha);
                Frame::new()
                    .fill(palette.overlay)
                    .stroke(Stroke::new(1.0, palette.outline))
                    .corner_radius(CornerRadius::same(theme::RADIUS))
                    .inner_margin(Margin::symmetric(14, 10))
                    .shadow(egui::epaint::Shadow {
                        offset: [0, 4],
                        blur: 16,
                        spread: 0,
                        color: palette.shadow,
                    })
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let (icon, color) = match toast.kind {
                                ToastKind::Info => (Icon::CircleCheck, palette.accent),
                                ToastKind::Error => (Icon::CircleAlert, palette.danger),
                            };
                            theme::icon(ui, icon, 16.0, color);
                            // Laid out at its own width. The area
                            // remembers its size, so after a short toast a
                            // label left to wrap at the area's width broke
                            // long messages on every word.
                            let galley = ui.painter().layout(
                                toast.message.clone(),
                                theme::medium(13.5),
                                palette.text,
                                280.0,
                            );
                            ui.add(egui::Label::new(galley));
                        });
                    });
            }
        });
}

#[cfg(test)]
mod window_chrome_tests {
    use super::*;
    use fastframe_titlebar::Footprint;

    /// Windows' three buttons in its 48-point header.
    const BUTTONS: Footprint = Footprint {
        left: 0.0,
        right: 3.0 * 36.0 + 5.0,
        height: theme::CUSTOM_TOP_BAR_HEIGHT,
    };

    #[test]
    fn the_side_panels_drag_a_window_without_a_native_title_bar() {
        assert!(titlebar_spans_window(true, false));
        assert!(titlebar_spans_window(false, true));
        assert!(!titlebar_spans_window(false, false));
    }

    #[test]
    fn caption_space_belongs_to_the_outermost_header() {
        let values = |footprint, queue, lyrics| {
            let space = controls_reservation(footprint, queue, lyrics, f32::INFINITY);
            [
                space.topbar_width,
                space.topbar_top,
                space.queue_top,
                space.lyrics_top,
            ]
        };
        let [width, height] = [BUTTONS.right, BUTTONS.height];
        assert_eq!(values(BUTTONS, false, false), [width, 0.0, 0.0, 0.0]);
        assert_eq!(values(BUTTONS, true, false), [0.0, 0.0, height, 0.0]);
        assert_eq!(values(BUTTONS, false, true), [0.0, 0.0, 0.0, height]);
        assert_eq!(values(BUTTONS, true, true), [0.0, 0.0, height, 0.0]);
        // No buttons on the right: full screen, the native frame, macOS's
        // traffic lights, or a GNOME layout with them all on the left.
        let none = Footprint {
            left: 50.0,
            ..Footprint::default()
        };
        for (queue, lyrics) in [(false, false), (true, false), (false, true)] {
            assert_eq!(values(none, queue, lyrics), [0.0; 4]);
        }
    }

    #[test]
    fn minimum_windows_window_stacks_caption_space_above_the_topbar() {
        let available = 760.0 - 250.0;
        let space = controls_reservation(BUTTONS, false, false, available);
        assert_eq!(space.topbar_width, 0.0);
        assert_eq!(space.topbar_top, BUTTONS.height);

        let inline =
            controls_reservation(BUTTONS, false, false, TOPBAR_MIN_CONTENT + BUTTONS.right);
        assert_eq!(inline.topbar_width, BUTTONS.right);
        assert_eq!(inline.topbar_top, 0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page fades from its cover's colour while art tints the interface,
    /// otherwise from the palette's own wash, and from nothing when the
    /// palette has none.
    #[test]
    fn the_header_fades_from_the_art_or_the_palettes_wash() {
        let mut palette = theme::Palette::dark();
        assert_eq!(header_wash(&palette, false, None), None);

        let art = Color32::from_rgb(0x50, 0x38, 0xc8);
        let (page, _) = header_wash(&palette, false, Some(art)).unwrap();
        let (overview, _) = header_wash(&palette, true, Some(art)).unwrap();
        assert_eq!(page, blend(palette.window, art, 0.85));
        assert_eq!(overview, blend(palette.window, art, 0.45));

        palette.tint = Color32::from_black_alpha(24);
        assert_eq!(
            header_wash(&palette, false, None),
            Some((palette.tint, Color32::TRANSPARENT))
        );
        assert_eq!(
            header_wash(&palette, false, Some(art)).unwrap().0,
            page,
            "art wins over the wash"
        );
    }

    /// The wash sits at the top of an unscrolled page and leaves with the
    /// hero as the page scrolls, instead of staying behind the page.
    #[test]
    fn the_header_wash_scrolls_away_with_the_page() {
        let panel = Rect::from_min_size(egui::pos2(0.0, 80.0), vec2(800.0, 600.0));
        assert_eq!(header_rect(panel, 0.0).min, panel.min);
        assert_eq!(header_rect(panel, 0.0).width(), 800.0);
        assert_eq!(header_rect(panel, 120.0).min.y, panel.min.y - 120.0);
        assert_eq!(header_rect(panel, 120.0).max.y, panel.min.y + 220.0);
        assert!(
            header_rect(panel, 400.0).max.y < panel.min.y,
            "gone once scrolled past"
        );
        assert_eq!(
            header_rect(panel, -5.0).min,
            panel.min,
            "no overscroll bounce"
        );
    }

    /// The header casts a shadow only on a page scrolled under it, and it
    /// is black in both themes, never the page's own colour.
    #[test]
    fn the_header_shadow_appears_once_the_page_scrolls() {
        let ctx = egui::Context::default();
        let page = Rect::from_min_size(egui::pos2(0.0, 80.0), vec2(800.0, 600.0));
        let shadows = |scrolled: f32, dark: bool| {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                header_shadow(ui, page, scrolled, dark);
            });
            output.textures_delta.clear();
            output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Mesh(mesh) => Some(mesh.vertices.clone()),
                    _ => None,
                })
                .flatten()
                .collect::<Vec<_>>()
        };
        assert!(
            shadows(0.0, true).is_empty(),
            "nothing at the top of the page"
        );
        for dark in [true, false] {
            let vertices = shadows(40.0, dark);
            let top = vertices
                .iter()
                .find(|vertex| vertex.pos.y == page.top())
                .expect("a shadow along the page's top edge");
            assert!(top.color.a() > 0);
            assert_eq!((top.color.r(), top.color.g(), top.color.b()), (0, 0, 0));
        }
    }
}
