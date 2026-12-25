//! The Connections page: a map of artists that share listeners, drawn as
//! blobs to pan, zoom, drag and open.

use std::time::Instant;

use egui::{Align, Color32, Id, Key, Layout, Rect, Sense, Stroke, Vec2, pos2, vec2};

use crate::api::models::{Artist, pick_image};
use crate::app::App;
use crate::artist_map::{Map, MapAction, Status, View};
use crate::i18n::{Locale, gettext, ngettext, pgettext};
use crate::model::{Action, Page};
use crate::theme::{self, Icon, Palette};

use super::widgets;

/// The widest a name under a blob gets.
const NAME_WIDTH: f32 = 116.0;
/// Below this width the page leaves out what the map can do without.
const NARROW: f32 = 620.0;
/// Below this width the toolbar gets a line of its own.
const STACKED: f32 = 360.0;
/// The toolbar's buttons, and the room each has.
const TOOLS: usize = 5;
const TOOL: f32 = 40.0;
/// How far a zoom button or key goes.
const ZOOM_STEP: f32 = 1.3;

/// What the page is called, on its own heading and on the artist page's
/// button.
pub fn title(locale: Locale) -> std::borrow::Cow<'static, str> {
    // Translators: The map of artists who share listeners. Not network connections.
    pgettext(locale, "artist map", "Connections")
}

pub fn show(app: &mut App, ui: &mut egui::Ui, id: &str) {
    if app.artist_maps.map(id).is_none() {
        app.ensure_loaded(Page::ArtistMap(id.to_string()));
    }
    egui::Frame::new()
        .inner_margin(egui::Margin {
            left: widgets::PAGE_PADDING as i8,
            right: widgets::PAGE_PADDING as i8,
            top: 4,
            bottom: 12,
        })
        .show(ui, |ui| page(app, ui, id));
}

fn page(app: &mut App, ui: &mut egui::Ui, id: &str) {
    let palette = app.palette;
    let locale = app.locale;
    // Taken out while it is drawn, as every page's data is.
    let maps = std::mem::take(&mut app.artist_maps);
    let map = maps.map(id);
    match (maps.status(id), map) {
        (Status::Ready, Some(map)) => {
            let now = Instant::now();
            // The footer has the same height for every artist, so the canvas
            // keeps its size when another is chosen.
            let footer = if ui.available_width() < NARROW {
                96.0
            } else {
                56.0
            };
            let bar = heading(app, ui, id, true);
            let size = vec2(
                ui.available_width(),
                (ui.available_height() - footer - 12.0).max(120.0),
            );
            let view = canvas(app, ui, map, size, now);
            toolbar(app, ui, id, map, bar, (view, size), now);
            ui.add_space(4.0);
            let details = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), footer));
            ui.scope_builder(egui::UiBuilder::new().max_rect(details), |ui| {
                chosen(app, ui, id, &maps, map);
            });
        }
        (status, _) => {
            heading(app, ui, id, false);
            let offline = !app.network_reachable;
            match status {
                Status::Loading | Status::Failed(_) if offline => widgets::empty_state(
                    ui,
                    &palette,
                    Icon::WifiOff,
                    &gettext(locale, "You're offline"),
                    &gettext(
                        locale,
                        "Spotifast will reconnect automatically when your connection returns.",
                    ),
                ),
                Status::Failed(error) => {
                    let error = widgets::sanitize_error_message(error, locale);
                    widgets::empty_state(
                        ui,
                        &palette,
                        Icon::CircleAlert,
                        &gettext(locale, "Couldn't load connections"),
                        &error,
                    );
                    ui.add_space(12.0);
                    ui.vertical_centered(|ui| {
                        if theme::soft_button(
                            ui,
                            &palette,
                            Some(Icon::Refresh),
                            &gettext(locale, "Retry"),
                            false,
                        )
                        .clicked()
                        {
                            app.actions
                                .push(Action::Reload(Page::ArtistMap(id.to_string())));
                        }
                    });
                }
                Status::Empty => widgets::empty_state(
                    ui,
                    &palette,
                    Icon::Users,
                    &gettext(locale, "No connections found"),
                    &gettext(locale, "Spotify lists no similar artists for this one."),
                ),
                Status::Loading | Status::Ready => {
                    ui.add_space((ui.available_height() * 0.35).max(48.0));
                    ui.vertical_centered(|ui| {
                        theme::spinner(ui, 24.0, palette.accent);
                        theme::subtle(ui, &palette, &gettext(locale, "Loading…"));
                    });
                }
            }
        }
    }
    app.artist_maps = maps;
}

/// The page's name, what its lines mean, and, beside them, the room for the
/// toolbar, which is drawn once the canvas has said where it looks.
fn heading(app: &mut App, ui: &mut egui::Ui, id: &str, tools: bool) -> Rect {
    let palette = app.palette;
    let locale = app.locale;
    let width = ui.available_width();
    let stacked = tools && width < STACKED;
    let room = if tools { TOOLS as f32 * TOOL } else { TOOL };
    let top = ui.cursor().min;
    ui.scope(|ui| {
        ui.set_max_width(if stacked { width } else { width - room - 12.0 });
        theme::section_title(ui, &palette, &title(locale));
    });
    let text = gettext(
        locale,
        // Translators: Explains a map of artists. The ranking is Spotify's list of similar artists.
        "Artists with fans in common. Thicker lines rank higher on Spotify.",
    );
    let galley = widgets::ellipsized(
        ui,
        &text,
        theme::regular(13.0),
        palette.secondary,
        if width < NARROW {
            width
        } else {
            width - room - 12.0
        },
        3,
    );
    let (rect, response) =
        ui.allocate_exact_size(vec2(width, galley.size().y.max(18.0)), Sense::hover());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text.as_ref()));
    let x = if galley.job.halign == Align::RIGHT {
        rect.right()
    } else {
        rect.left()
    };
    ui.painter()
        .galley(pos2(x, rect.top()), galley, palette.secondary);
    let bar = if stacked {
        ui.allocate_exact_size(vec2(width, 36.0), Sense::hover()).0
    } else {
        ui.add_space(6.0);
        let height = if width < NARROW { 28.0 } else { 36.0 };
        Rect::from_min_size(pos2(top.x + width - room, top.y), vec2(room, height))
    };
    if !tools {
        starters(app, ui, id, bar);
    }
    bar
}

/// Another artist to start from, among the listener's own.
fn starters(app: &mut App, ui: &mut egui::Ui, id: &str, bar: Rect) {
    let artists = app.map_starters(id);
    if artists.is_empty() {
        return;
    }
    let palette = app.palette;
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(bar)
            .layout(Layout::right_to_left(Align::Center)),
    );
    let button = theme::icon_button(
        &mut child,
        Icon::Compass,
        18.0,
        palette.secondary,
        palette.text,
        &gettext(app.locale, "Start from another artist"),
    );
    fastframe_ui::Menu::new().show(&button, |ui| {
        ui.ui().set_min_width(200.0);
        ui.ui().set_max_width(300.0);
        for artist in &artists {
            if widgets::menu_item(ui, &palette, Some(Icon::User), &artist.name) {
                app.actions
                    .push(Action::Open(Page::ArtistMap(artist.id.clone())));
            }
        }
    });
}

fn toolbar(
    app: &mut App,
    ui: &mut egui::Ui,
    id: &str,
    map: &Map,
    bar: Rect,
    (view, size): (View, Vec2),
    now: Instant,
) {
    let palette = app.palette;
    let locale = app.locale;
    let cell = bar.width() / TOOLS as f32;
    let at = |index: usize| {
        Rect::from_min_size(
            pos2(bar.left() + cell * index as f32, bar.top()),
            vec2(cell, bar.height()),
        )
    };
    // The whole map, or the map framing itself when that is the same.
    let whole = map.whole(size, now);
    let framed = (map.framed(size, now) != whole).then_some(whole);
    let buttons = [
        (
            Icon::ArrowLeft,
            gettext(locale, "Previous artist"),
            MapAction::Previous { from: view },
            map.has_previous(),
        ),
        (
            Icon::Minus,
            gettext(locale, "Zoom out"),
            zoom(view, 1.0 / ZOOM_STEP),
            true,
        ),
        (
            Icon::Plus,
            gettext(locale, "Zoom in"),
            zoom(view, ZOOM_STEP),
            true,
        ),
        (
            Icon::Expand,
            gettext(locale, "Show the whole map"),
            MapAction::Look {
                to: framed,
                glide_from: Some(view),
            },
            true,
        ),
    ];
    let keys = zoom_keys(app, ui);
    for (index, (icon, label, action, enabled)) in buttons.into_iter().enumerate() {
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(at(index))
                .layout(Layout::right_to_left(Align::Center)),
        );
        let clicked = child
            .add_enabled_ui(enabled, |ui| {
                theme::icon_button(ui, icon, 18.0, palette.secondary, palette.text, &label)
                    .clicked()
            })
            .inner;
        if clicked || keys == Some(icon) {
            app.actions.push(Action::ArtistMap(action));
        }
    }
    starters(app, ui, id, at(TOOLS - 1));
}

fn zoom(view: View, factor: f32) -> MapAction {
    MapAction::Look {
        to: Some(view.zoomed(factor, Vec2::ZERO)),
        glide_from: Some(view),
    }
}

/// The toolbar button a key stands for: + and - zoom, 0 shows it all.
fn zoom_keys(app: &App, ui: &egui::Ui) -> Option<Icon> {
    if app.dialog.is_some() || ui.text_edit_focused() || egui::Popup::is_any_open(ui.ctx()) {
        return None;
    }
    ui.input(|input| {
        input.events.iter().rev().find_map(|event| match event {
            egui::Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } if !modifiers.command && !modifiers.ctrl && !modifiers.alt => match key {
                Key::Plus | Key::Equals => Some(Icon::Plus),
                Key::Minus => Some(Icon::Minus),
                Key::Num0 => Some(Icon::Expand),
                _ => None,
            },
            _ => None,
        })
    })
}

/// Draws the map and takes what is done on it. Answers the view it drew.
fn canvas(app: &mut App, ui: &mut egui::Ui, map: &Map, size: Vec2, now: Instant) -> View {
    let palette = app.palette;
    let locale = app.locale;
    let now = if crate::motion::reduced(ui.ctx()) {
        // Everything is where it ends at once.
        now + std::time::Duration::from_secs(60)
    } else {
        now
    };
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let view = map.view(size, now);
    let mut ui = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("artist-map")
            .max_rect(rect)
            .layout(Layout::top_down(Align::Min)),
    );
    let ui = &mut ui;
    ui.set_clip_rect(rect.intersect(ui.clip_rect()));
    ui.painter().rect_filled(
        rect,
        f32::from(theme::RADIUS) * 1.5,
        palette.surface.gamma_multiply(0.45),
    );

    // Not a control of its own: what it does is on the toolbar as well.
    let ground = ui.interact(rect, ui.scope_id().with("ground"), Sense::DRAG);
    let mut next = view;
    if ground.dragged() {
        next.center -= ground.drag_delta() / view.zoom;
    }
    if ui.rect_contains_pointer(rect)
        && let Some(pointer) = ui.input(|input| input.pointer.hover_pos())
    {
        let (scroll, pinch) = ui.input_mut(|input| {
            (
                std::mem::take(&mut input.smooth_scroll_delta),
                input.zoom_delta(),
            )
        });
        let factor = (scroll.y / 240.0).exp() * pinch;
        if factor != 1.0 {
            next = next.zoomed(factor, pointer - rect.center());
        }
    }
    if next != view {
        app.actions.push(Action::ArtistMap(MapAction::Look {
            to: Some(next),
            glide_from: None,
        }));
    }

    let on_screen = |place: Vec2| rect.center() + (place - view.center) * view.zoom;
    let blobs: Vec<Rect> = (0..map.blobs().len())
        .map(|index| {
            let (place, grown) = map.shown(index, now);
            let radius = map.radius(index) * view.zoom * (0.3 + 0.7 * grown);
            Rect::from_center_size(on_screen(place), Vec2::splat(radius * 2.0))
        })
        .collect();

    // Hover is known before drawing, so the lines under the blobs show it.
    let base = ui.scope_id();
    let responses: Vec<egui::Response> = map
        .blobs()
        .iter()
        .zip(&blobs)
        .map(|(blob, at)| ui.interact(*at, base.with(&blob.artist.id), Sense::click_and_drag()))
        .collect();
    let chosen = &map.selected().artist.id;
    let pointed = responses
        .iter()
        .position(|response| response.dragged())
        .or_else(|| responses.iter().position(|response| response.hovered()))
        .or_else(|| responses.iter().position(|response| response.has_focus()));
    let lit = pointed.or_else(|| map.index(chosen));

    for link in map.links() {
        let of_lit = lit.is_some_and(|lit| link.a == lit || link.b == lit);
        ui.painter().line_segment(
            [blobs[link.a].center(), blobs[link.b].center()],
            link_stroke(&palette, link.strength, of_lit, view.zoom),
        );
    }

    let mut names: Vec<usize> = Vec::with_capacity(blobs.len());
    for (index, response) in responses.iter().enumerate() {
        let artist = &map.blobs()[index].artist;
        let selected = &artist.id == chosen;
        let near = Some(index) == lit
            || map.links().iter().any(|link| {
                (Some(link.a) == lit && link.b == index) || (Some(link.b) == lit && link.a == index)
            });
        paint_blob(app, ui, artist, blobs[index], selected, response, near);
        blob_response(app, map, index, response, view, rect);
        if near {
            names.insert(0, index);
        } else {
            names.push(index);
        }
    }
    // The one pointed at names itself first, then the chosen artist, their
    // connections, and whoever still has room.
    names.sort_by_key(|&index| {
        let id = &map.blobs()[index].artist.id;
        (Some(index) != pointed, id != chosen, !map.is_root(index))
    });
    let mut taken: Vec<Rect> = Vec::with_capacity(names.len());
    for index in names {
        let must = Some(index) == pointed || &map.blobs()[index].artist.id == chosen;
        paint_name(
            ui,
            &palette,
            &map.blobs()[index].artist.name,
            (index, &blobs),
            view.zoom,
            must,
            &mut taken,
        );
    }
    for (index, response) in responses.into_iter().enumerate() {
        let artist = map.blobs()[index].artist.clone();
        let selected = &artist.id == chosen;
        response.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::Role::Button,
                true,
                selected,
                format!(
                    "{}: {}",
                    artist.name,
                    count_label(locale, map.degree(index))
                ),
            )
        });
        fastframe_ui::Menu::new()
            .id(Id::unique(("artist-map-menu", &artist.uri)))
            .show_context(&response, |ui| {
                if widgets::menu_item(
                    ui,
                    &palette,
                    Some(Icon::User),
                    &gettext(locale, "Go to artist"),
                ) {
                    app.actions
                        .push(Action::Open(Page::Artist(artist.id.clone())));
                }
                widgets::context_menu_items(ui, app, &artist.uri, &artist.name, None);
            });
    }
    if map.moving(now) {
        ui.ctx().request_repaint();
    }
    view
}

fn count_label(locale: Locale, count: usize) -> String {
    let n = u32::try_from(count).unwrap_or(u32::MAX);
    ngettext(
        locale,
        // Translators: {count} is how many artists on the map share listeners with this one.
        "{count} connection on this map",
        "{count} connections on this map",
        n,
    )
    .replace("{count}", &count.to_string())
}

fn link_stroke(palette: &Palette, strength: f32, lit: bool, zoom: f32) -> Stroke {
    let width = (0.8 + 3.7 * strength * strength) * zoom.clamp(0.5, 1.2);
    let color = if lit {
        palette
            .accent
            .gamma_multiply(0.45 + 0.4 * strength.min(1.0))
    } else {
        palette.dim.gamma_multiply(0.08 + 0.3 * strength.min(1.0))
    };
    Stroke::new(width, color)
}

fn paint_blob(
    app: &App,
    ui: &egui::Ui,
    artist: &Artist,
    at: Rect,
    selected: bool,
    response: &egui::Response,
    near: bool,
) {
    if !ui.is_rect_visible(at.expand(6.0)) {
        return;
    }
    let palette = app.palette;
    let center = at.center();
    let radius = at.width() / 2.0;
    // Lines end at the blob, not under a picture that is still loading.
    ui.painter()
        .circle_filled(center, radius + 2.5, palette.window);
    widgets::paint_cover(
        ui,
        &palette,
        pick_image(&artist.images, app.art_px(at.width())),
        at,
        radius,
        Icon::User,
        Some(app.backend.art()),
    );
    let ring = if response.has_focus() {
        Some(ui.visuals().selection.stroke)
    } else if selected {
        Some(Stroke::new(3.0, palette.accent))
    } else if response.hovered() {
        Some(Stroke::new(2.0, palette.text))
    } else {
        None
    };
    if let Some(ring) = ring {
        ui.painter().circle_stroke(center, radius + 3.0, ring);
    } else if !near {
        // Artists away from the lit ones stand back a little.
        ui.painter()
            .circle_filled(center, radius + 0.5, palette.window.gamma_multiply(0.28));
    }
}

/// What a click, a key or a drag on a blob asks for.
fn blob_response(
    app: &mut App,
    map: &Map,
    index: usize,
    response: &egui::Response,
    view: View,
    canvas: Rect,
) {
    let id = &map.blobs()[index].artist.id;
    if response.clicked() {
        app.actions.push(Action::ArtistMap(MapAction::Select {
            id: id.clone(),
            from: view,
        }));
    }
    if response.drag_started() {
        // Held still, or framing the map would move the blob being dragged.
        app.actions.push(Action::ArtistMap(MapAction::Look {
            to: Some(view),
            glide_from: None,
        }));
    }
    if response.dragged()
        && let Some(pointer) = response.interact_pointer_pos()
    {
        app.actions.push(Action::ArtistMap(MapAction::Move {
            id: id.clone(),
            to: view.center + (pointer - canvas.center()) / view.zoom,
        }));
    }
    if response.drag_stopped() {
        app.actions
            .push(Action::ArtistMap(MapAction::Drop { id: id.clone() }));
    }
    // Tab and the arrow keys reach blobs outside the canvas; bring them in.
    if response.gained_focus() && !canvas.shrink(24.0).contains(response.rect.center()) {
        app.actions.push(Action::ArtistMap(MapAction::Look {
            to: Some(View {
                center: view.center + (response.rect.center() - canvas.center()) / view.zoom,
                ..view
            }),
            glide_from: Some(view),
        }));
    }
    if response.hovered() {
        response.ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
    }
}

/// Writes a name under its blob, unless another name or blob is in the way.
fn paint_name(
    ui: &egui::Ui,
    palette: &Palette,
    name: &str,
    (index, blobs): (usize, &[Rect]),
    zoom: f32,
    must: bool,
    taken: &mut Vec<Rect>,
) {
    let blob = blobs[index];
    let size = (13.0 * zoom).clamp(11.5, 15.0);
    let (font, color) = if must {
        (theme::semibold(size), palette.text)
    } else {
        (theme::medium(size), palette.secondary)
    };
    let galley = widgets::ellipsized(ui, name, font, color, NAME_WIDTH, 1);
    // The galley of a right-to-left name hangs left of where it is put.
    let ink = galley.rect;
    let room = Rect::from_min_size(
        pos2(
            blob.center().x - ink.width() / 2.0,
            blob.bottom() + 5.0 * zoom.clamp(0.6, 1.2),
        ),
        ink.size(),
    )
    .expand2(vec2(5.0, 1.0));
    let blocked = taken.iter().any(|other| other.intersects(room))
        || blobs
            .iter()
            .enumerate()
            .any(|(other, at)| other != index && at.shrink(2.0).intersects(room));
    // Half a name says little, so the edge of the canvas counts as well.
    let whole = ui.clip_rect().x_range().contains(room.left())
        && ui.clip_rect().x_range().contains(room.right());
    if !must && (blocked || !whole) || !ui.is_rect_visible(room) {
        return;
    }
    taken.push(room);
    ui.painter()
        .rect_filled(room, 6.0, backing(palette.window, must));
    ui.painter()
        .galley(room.min + vec2(5.0, 1.0) - ink.min.to_vec2(), galley, color);
}

/// Keeps a name readable over the lines behind it.
fn backing(window: Color32, must: bool) -> Color32 {
    window.gamma_multiply(if must { 0.92 } else { 0.72 })
}

/// The chosen artist, and what can be done with them.
fn chosen(
    app: &mut App,
    ui: &mut egui::Ui,
    root: &str,
    maps: &crate::artist_map::ArtistMaps,
    map: &Map,
) {
    let palette = app.palette;
    let locale = app.locale;
    let blob = map.selected();
    let artist = &blob.artist;
    let narrow = ui.available_width() < NARROW;
    let failure = maps.failure(blob);
    let reading = maps.is_reading(blob);
    let detail = if let Some(error) = failure {
        widgets::sanitize_error_message(error, locale).into_owned()
    } else if reading {
        gettext(locale, "Loading…").into_owned()
    } else {
        count_label(
            locale,
            map.index(&artist.id).map_or(0, |index| map.degree(index)),
        )
    };
    let buttons = |app: &mut App, ui: &mut egui::Ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let playing = app.playing_context_uri().as_deref() == Some(artist.uri.as_str());
        let pause = playing && app.believed_playing();
        let (icon, label) = if pause {
            (Icon::PauseFilled, gettext(locale, "Pause"))
        } else {
            (Icon::PlayFilled, gettext(locale, "Play"))
        };
        if app.play_pending(&artist.uri) {
            theme::circle_spinner(
                ui,
                36.0,
                palette.accent,
                palette.on_accent,
                &gettext(locale, "Starting…"),
            );
        } else if theme::circle_button(
            ui,
            icon,
            36.0,
            palette.accent,
            palette.accent_hover,
            palette.on_accent,
            &label,
        )
        .clicked()
        {
            app.actions.push(if playing {
                Action::TogglePlay
            } else {
                Action::PlayContext {
                    uri: artist.uri.clone(),
                    offset_uri: None,
                    offset_index: None,
                }
            });
        }
        if theme::soft_button(ui, &palette, None, &gettext(locale, "Go to artist"), false).clicked()
        {
            app.actions
                .push(Action::Open(Page::Artist(artist.id.clone())));
        }
        if failure.is_some()
            && theme::soft_button(
                ui,
                &palette,
                Some(Icon::Refresh),
                &gettext(locale, "Retry"),
                false,
            )
            .clicked()
        {
            app.actions
                .push(Action::Reload(Page::ArtistMap(root.to_string())));
        } else if failure.is_none()
            && artist.id != root
            && theme::soft_button(ui, &palette, None, &gettext(locale, "Start here"), false)
                .on_hover_text(gettext(locale, "Open a new map around this artist"))
                .clicked()
        {
            app.actions
                .push(Action::Open(Page::ArtistMap(artist.id.clone())));
        }
    };
    let who = |app: &App, ui: &mut egui::Ui, width: f32| {
        let (rect, response) = ui.allocate_exact_size(vec2(width, 44.0), Sense::hover());
        response.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::Role::Label,
                true,
                format!("{}: {detail}", artist.name),
            )
        });
        let face = Rect::from_min_size(rect.min, Vec2::splat(44.0));
        widgets::paint_cover(
            ui,
            &palette,
            pick_image(&artist.images, app.art_px(44.0)),
            face,
            22.0,
            Icon::User,
            Some(app.backend.art()),
        );
        let left = face.right() + 12.0;
        for (text, y, font, color) in [
            (
                artist.name.as_str(),
                3.0,
                theme::semibold(15.0),
                palette.text,
            ),
            (
                detail.as_str(),
                24.0,
                theme::regular(13.0),
                if failure.is_some() {
                    palette.danger
                } else {
                    palette.secondary
                },
            ),
        ] {
            let galley =
                widgets::ellipsized(ui, text, font, color, (rect.right() - left).max(1.0), 1);
            let x = if galley.job.halign == Align::RIGHT {
                rect.right()
            } else {
                left
            };
            ui.painter().galley(pos2(x, rect.top() + y), galley, color);
        }
    };
    if narrow {
        let width = ui.available_width();
        who(app, ui, width);
        ui.horizontal(|ui| buttons(app, ui));
    } else {
        ui.horizontal(|ui| {
            // What the buttons leave: they end at the canvas's edge.
            let last = if failure.is_some() {
                theme::soft_button_width(ui, &gettext(locale, "Retry")) + 23.0 + 8.0
            } else if artist.id != root {
                theme::soft_button_width(ui, &gettext(locale, "Start here")) + 8.0
            } else {
                0.0
            };
            let taken = 36.0
                + 8.0
                + theme::soft_button_width(ui, &gettext(locale, "Go to artist"))
                + last
                + ui.spacing().item_spacing.x;
            let width = (ui.available_width() - taken - 4.0).max(120.0);
            who(app, ui, width);
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| buttons(app, ui));
        });
    }
}
