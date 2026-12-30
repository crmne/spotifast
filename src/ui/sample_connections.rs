//! A song's samples: the recordings it uses, the songs that use it, its
//! covers, and the people behind it.

use egui::{Align, CornerRadius, Layout, Rect, Sense, Stroke, UiBuilder, Vec2, pos2, vec2};

use super::widgets::ellipsized;
use crate::app::App;
use crate::i18n::{Locale, gettext, ngettext};
use crate::model::{Action, Loadable};
use crate::sample_connections::{Connections, Contributor, List, Related, View};
use crate::theme::{self, Icon, Palette};

const WIDTH: f32 = 760.0;
const PADDING: f32 = 24.0;
/// The strip above the song, with Back and Close.
const BAR: f32 = 44.0;
const COVER: f32 = 96.0;
/// The strip below the list, with where the answer comes from.
const FOOTER: f32 = 44.0;
/// How much shorter than the window the box stays. The dialog keeps 16 points
/// clear above and below, and sets aside 104 more for a header of its own,
/// even without one. What is taller than the rest it cuts off.
const SPARE: f32 = 136.0;
/// A window shorter than this gets a smaller header, so the list keeps most
/// of the box.
const SHORT: f32 = 640.0;
const GAP: f32 = 8.0;
/// A related song's row, the least width two share a line at, and its cover.
const ROW_HEIGHT: f32 = 72.0;
const ROW_MIN: f32 = 320.0;
const ROW_COVER: f32 = 56.0;
/// A list left with less than this takes in the last line rather than have
/// it stay below.
const TIGHT_BODY: f32 = 100.0;
/// The least the list takes while an answer comes in.
const LEAST_BODY: f32 = 380.0;
/// A contributor's tile, and their round photo in it.
const PERSON: Vec2 = vec2(168.0, 156.0);
const PORTRAIT: f32 = 96.0;
/// The button that plays the song the view is about.
const PLAY: f32 = 48.0;

pub(super) fn show(app: &mut App, ctx: &egui::Context, view: &View) {
    let screen = ctx.content_rect();
    let cover = if screen.height() < SHORT || screen.width() < 540.0 {
        64.0
    } else {
        COVER
    };
    let hero_height = BAR + cover + if cover < COVER { 12.0 } else { 24.0 };
    let room = (screen.height() - SPARE - hero_height).max(0.0);
    let answered = matches!(&view.result, Loadable::Loaded(_));
    let footer_below = answered && room - FOOTER >= TIGHT_BODY;
    let footer_height = if footer_below { FOOTER } else { 0.0 };
    // The box is as tall as what it holds, as far as the window allows, and
    // the list scrolls in what is left. Its height is known before it is
    // placed: placed by the last frame's, a box that grew as its answer came
    // in would hang out of the window until the next repaint.
    let content_id = egui::Id::unique("sample-connections-content");
    let content = ctx
        .data(|data| data.get_temp::<f32>(content_id))
        .unwrap_or(LEAST_BODY);
    let least = match view.result {
        Loadable::Failed(_) => 0.0,
        // The same at every stage of the answer, so the box does not jump
        // while it comes in.
        _ => LEAST_BODY,
    };
    let body_height = content.max(least).min(room - footer_height);
    let height = hero_height + body_height + footer_height;
    let top = (screen.height() - height) / 2.0;
    let mut open = true;
    let response = fastframe_ui::Dialog::new("sample-connections")
        .width(WIDTH)
        .padding(0.0)
        .close_button(false)
        .margin_top(top)
        .entrance(fastframe_ui::DialogEntrance::Fade)
        .show(ctx, &mut open, |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            let width = ui.available_width();
            let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
            let (hero_rect, rest) = rect.split_top_bottom_at_y(rect.top() + hero_height);
            let (body_rect, footer_rect) = rest.split_top_bottom_at_y(rest.top() + body_height);
            hero(app, ui, view, hero_rect, cover);
            let mut list = ui.new_child(UiBuilder::new().max_rect(body_rect));
            let scrolled = egui::ScrollArea::vertical()
                // Each recording opens at its top, not where the last was left.
                .id_salt(("sample-relationships", view.request))
                .auto_shrink(false)
                .min_scrolled_height(0.0)
                .max_height(body_height)
                .show(&mut list, |ui| {
                    egui::Frame::new()
                        .inner_margin(egui::Margin::symmetric(PADDING as i8, 20))
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing = Vec2::ZERO;
                            body(app, ui, view);
                            if !footer_below && answered {
                                ui.add_space(20.0);
                                let size = vec2(ui.available_width(), FOOTER);
                                let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                                footer(app, ui, rect);
                            }
                        });
                });
            let now = scrolled.content_size.y;
            if (now - content).abs() > 0.5 {
                ctx.data_mut(|data| data.insert_temp(content_id, now));
                ctx.request_discard("the sample view's content changed height");
            }
            let above = scrolled.state.clamped_offset().y;
            fade_edges(
                ui,
                &app.palette,
                body_rect,
                above,
                now - body_height - above,
            );
            if footer_below {
                ui.painter().hline(
                    footer_rect.x_range(),
                    footer_rect.top(),
                    Stroke::new(1.0, app.palette.outline),
                );
                footer(app, ui, footer_rect.shrink2(vec2(PADDING, 0.0)));
            }
        });
    app.dialog_rect = response.response.map(|response| response.rect);
    // The dialog keeps clear of the bottom by the height it had last frame,
    // so one that just shrank rests too high until it is drawn again.
    if app
        .dialog_rect
        .is_some_and(|rect| (rect.top() - screen.top() - top).abs() > 1.0)
    {
        ctx.request_repaint();
    }
    if !open {
        app.actions.push(Action::CloseDialog);
    }
}

/// Fades the list into the box where more of it is scrolled out of view, so
/// a row passing under an edge does not look cut off.
fn fade_edges(ui: &egui::Ui, palette: &Palette, rect: Rect, above: f32, below: f32) {
    const REACH: f32 = 28.0;
    let solid = palette.overlay;
    let clear = egui::Color32::TRANSPARENT;
    // It comes in with the distance left, rather than all at once.
    let edge = |hidden: f32| solid.gamma_multiply((hidden / REACH).clamp(0.0, 1.0));
    if above > 0.5 {
        let strip = Rect::from_min_size(rect.min, vec2(rect.width(), REACH));
        super::widgets::paint_vertical_gradient(ui, strip, edge(above), clear);
    }
    if below > 0.5 {
        let strip = Rect::from_min_max(pos2(rect.left(), rect.bottom() - REACH), rect.max);
        super::widgets::paint_vertical_gradient(ui, strip, clear, edge(below));
    }
}

/// Where the answer comes from.
fn footer(app: &App, ui: &egui::Ui, rect: Rect) {
    let palette = app.palette;
    let note = ellipsized(
        ui,
        &gettext(
            app.locale,
            "Samples, covers and contributors from Spotify. Not every song has them.",
        ),
        theme::regular(12.5),
        palette.secondary,
        rect.width(),
        1,
    );
    let at = Rect::from_min_size(
        pos2(rect.left(), rect.center().y - note.size().y / 2.0),
        vec2(rect.width(), note.size().y),
    );
    ui.painter()
        .galley(crate::bidi::galley_pos(at, &note), note, palette.secondary);
}

/// The song the view is about over its cover's colour, with what is known
/// of its samples so far.
fn hero(app: &mut App, ui: &mut egui::Ui, view: &View, rect: Rect, cover: f32) {
    let palette = app.palette;
    let locale = app.locale;
    let connections = view.result.get();
    let own = connections.and_then(|connections| connections.links.own.as_ref());
    let art = view
        .query
        .cover
        .clone()
        .or_else(|| own.and_then(|own| own.cover.clone()));

    let tint = app
        .tint_for(art.as_deref())
        .unwrap_or(palette.surface_active);
    let strength = if palette.dark { 0.75 } else { 0.45 };
    let top = palette.overlay.lerp_to_gamma(tint, strength);
    let round = CornerRadius {
        nw: theme::RADIUS,
        ne: theme::RADIUS,
        sw: 0,
        se: 0,
    };
    let edge = f32::from(theme::RADIUS);
    let (cap, rest) = rect.split_top_bottom_at_y(rect.top() + edge);
    ui.painter().rect_filled(cap, round, top);
    super::widgets::paint_vertical_gradient(ui, rest, top, palette.overlay);

    let bar = Rect::from_min_size(rect.min, vec2(rect.width(), BAR)).shrink2(vec2(12.0, 4.0));
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(bar)
            .layout(Layout::right_to_left(Align::Center)),
    );
    bar_buttons(app, &mut child, view);

    let cover_rect = Rect::from_min_size(
        rect.min + vec2(PADDING, BAR + if cover < COVER { 0.0 } else { 4.0 }),
        Vec2::splat(cover),
    );
    super::widgets::paint_shadow(ui, &palette, cover_rect, 6.0);
    super::widgets::paint_cover(
        ui,
        &palette,
        art.as_deref(),
        cover_rect,
        6.0,
        Icon::Music,
        Some(app.backend.art()),
    );

    let button = Rect::from_center_size(
        pos2(rect.right() - PADDING - PLAY / 2.0, cover_rect.center().y),
        Vec2::splat(PLAY),
    );
    if own.is_none_or(|own| own.playable) {
        let id = ui.scope_id().with("sample-play");
        play_button(app, ui, id, button, PLAY, &view.query.uri);
    }

    let left = cover_rect.right() + 20.0;
    let room = (button.left() - 16.0 - left).max(0.0);
    let title = ellipsized(
        ui,
        &view.query.title,
        theme::bold(if cover < COVER { 19.0 } else { 24.0 }),
        palette.text,
        room,
        if cover < COVER { 1 } else { 2 },
    );
    let year = own.and_then(|own| own.year.as_deref());
    let badge = if view.query.explicit { 21.0 } else { 0.0 };
    let artist = ellipsized(
        ui,
        &joined([year, Some(&*view.query.artist)]),
        theme::regular(14.0),
        palette.text,
        room - badge,
        1,
    );
    let pending = view.result.is_loading() || view.rereading;
    let status = if pending {
        gettext(locale, "Looking up sample information…").into_owned()
    } else {
        connections
            .and_then(|c| summary(locale, c))
            .unwrap_or_default()
    };
    let indent = if pending { 22.0 } else { 0.0 };
    let status = ellipsized(
        ui,
        &status,
        theme::semibold(13.0),
        palette.secondary,
        room - indent,
        1,
    );
    let words = title.size().y + 4.0 + artist.size().y + 8.0 + status.size().y;
    let mut line = Rect::from_min_size(
        pos2(left, cover_rect.center().y - words / 2.0),
        vec2(room, 0.0),
    );
    let mut paint = |galley: std::sync::Arc<egui::Galley>, indent: f32, gap: f32| {
        let mut at = line;
        at.min.x += indent;
        let height = galley.size().y;
        ui.painter()
            .galley(crate::bidi::galley_pos(at, &galley), galley, palette.text);
        line = line.translate(vec2(0.0, height + gap));
        at.top() + height / 2.0
    };
    paint(title, 0.0, 4.0);
    let credit = paint(artist, badge, 8.0);
    let centre = paint(status, indent, 0.0);
    if view.query.explicit {
        let at = Rect::from_center_size(pos2(left + 7.5, credit), Vec2::splat(15.0));
        let id = ui.scope_id().with("sample-explicit");
        super::widgets::explicit_badge(&mut super::line::Line::new(ui, id, at, 0.0), &palette);
    }
    if pending {
        let at = Rect::from_center_size(pos2(left + 7.0, centre), Vec2::splat(14.0));
        let mut child = ui.new_child(UiBuilder::new().max_rect(at));
        theme::spinner(&mut child, 14.0, palette.accent);
    }
}

/// Close, and Back once another song has been explored.
fn bar_buttons(app: &mut App, ui: &mut egui::Ui, view: &View) {
    let palette = app.palette;
    let locale = app.locale;
    let button = |ui: &mut egui::Ui, icon, label: &str| {
        theme::icon_button(ui, icon, 18.0, palette.secondary, palette.text, label).clicked()
    };
    if button(ui, Icon::X, &gettext(locale, "Close")) {
        app.actions.push(Action::CloseDialog);
    }
    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
        if view.history.is_empty() {
            ui.add_space(PADDING - 12.0);
        } else {
            if button(ui, Icon::ChevronLeft, &gettext(locale, "Back")) {
                app.actions.push(Action::SampleBack);
            }
            ui.add_space(4.0);
        }
        theme::text(
            ui,
            gettext(locale, "Sample connections"),
            theme::semibold(13.0),
            palette.secondary,
        );
    });
}

fn body(app: &mut App, ui: &mut egui::Ui, view: &View) {
    let palette = app.palette;
    match &view.result {
        Loadable::NotLoaded | Loadable::Loading => {
            people_skeleton(ui, &palette);
            ui.add_space(28.0);
            row_skeletons(ui, &palette);
        }
        Loadable::Failed(_) => samples_unread(app, ui, view),
        Loadable::Loaded(connections) => {
            contributors(app, ui, view, &connections.credits);
            ui.add_space(28.0);
            samples(app, ui, view, connections);
        }
    }
}

/// Says why there are no lists. They come over the playback session, so
/// without one trying again is no use until there is.
fn samples_unread(app: &mut App, ui: &mut egui::Ui, view: &View) {
    let text = if app.local_ready {
        gettext(
            app.locale,
            "Couldn't load sample information. Please try again later.",
        )
    } else {
        gettext(
            app.locale,
            "Sample connections need playback on this computer.",
        )
    };
    unread(app, ui, view, &text);
}

/// Says that the lookup, or part of it, failed, with a way to try again.
fn unread(app: &mut App, ui: &mut egui::Ui, view: &View, text: &str) {
    let palette = app.palette;
    let locale = app.locale;
    note(ui, &palette, text);
    ui.add_space(14.0);
    if theme::pill_button(ui, &palette, &gettext(locale, "Try again"), false).clicked() {
        app.actions
            .push(Action::SampleConnections(view.query.clone()));
    }
}

fn samples(app: &mut App, ui: &mut egui::Ui, view: &View, connections: &Connections) {
    let palette = app.palette;
    let locale = app.locale;
    if !connections.has_links() {
        if view.rereading {
            row_skeletons(ui, &palette);
        } else if connections.links.incomplete() {
            // Not that there are none: nobody knows yet.
            samples_unread(app, ui, view);
        } else {
            note(
                ui,
                &palette,
                &gettext(locale, "No samples are listed for this song yet."),
            );
        }
        return;
    }
    let links = &connections.links;
    if links.incomplete() && !view.rereading {
        // A list with nothing read of it would pass for an empty one.
        let text = gettext(
            locale,
            "Some samples and covers couldn't be loaded. Please try again later.",
        );
        unread(app, ui, view, &text);
        ui.add_space(28.0);
    }
    let (replayed, sampled): (Vec<_>, Vec<_>) = links
        .samples
        .rows
        .iter()
        .partition(|related| related.interpolation);
    let used = links.samples.total.saturating_sub(replayed.len());
    let replays = replayed.len();
    let sections = [
        ("used", gettext(locale, "Samples used"), sampled, used),
        (
            "replayed",
            // Translators: Heading over the songs this one plays or sings again, rather than samples from the recording.
            gettext(locale, "Interpolations"),
            replayed,
            replays,
        ),
        (
            "by",
            gettext(locale, "Sampled by"),
            links.sampled_by.rows.iter().collect(),
            links.sampled_by.total,
        ),
        (
            "covers",
            gettext(locale, "Covers"),
            links.covers.rows.iter().collect(),
            links.covers.total,
        ),
    ];
    // A section with nothing in it says nothing: the header counts them all.
    let shown = sections
        .into_iter()
        .filter(|(.., rows, _)| !rows.is_empty());
    for (index, (key, heading, rows, total)) in shown.enumerate() {
        if index > 0 {
            ui.add_space(24.0);
        }
        section(ui, &palette, &heading, total);
        // One song can be in two sections.
        ui.push_id(key, |ui| {
            grid(ui, &rows, |ui, rect, related| {
                related_row(app, ui, related, rect);
            });
        });
    }
}

fn section(ui: &mut egui::Ui, palette: &Palette, heading: &str, count: usize) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        theme::text(ui, heading, theme::bold(16.0), palette.text);
        theme::text(
            ui,
            count.to_string(),
            theme::semibold(14.0),
            palette.secondary,
        );
    });
    ui.add_space(10.0);
}

/// Equal rows, two to a line where they fit. Only the ones in view are drawn,
/// so a song sampled hundreds of times costs no more than one sampled ten
/// times.
fn grid<T>(ui: &mut egui::Ui, items: &[T], mut cell: impl FnMut(&mut egui::Ui, Rect, &T)) {
    let width = ui.available_width();
    let columns = if width >= ROW_MIN * 2.0 + GAP { 2 } else { 1 };
    let cell_width = (width - GAP * (columns - 1) as f32) / columns as f32;
    let lines = items.len().div_ceil(columns);
    let total = lines as f32 * ROW_HEIGHT;
    let (rect, _) = ui.allocate_exact_size(vec2(width, total), Sense::hover());
    for (index, item) in items.iter().enumerate() {
        let at = Rect::from_min_size(
            rect.min
                + vec2(
                    (index % columns) as f32 * (cell_width + GAP),
                    (index / columns) as f32 * ROW_HEIGHT,
                ),
            vec2(cell_width, ROW_HEIGHT),
        );
        if ui.is_rect_visible(at) {
            cell(ui, at, item);
        }
    }
}

/// Placeholders where the rows will be. They do not move.
fn row_skeletons(ui: &mut egui::Ui, palette: &Palette) {
    grid(ui, &[(); 4], |ui, rect, ()| {
        let cover = row_cover(rect);
        ui.painter().rect_filled(cover, 6.0, palette.surface_active);
        let left = cover.right() + 12.0;
        let room = (rect.right() - left - 24.0).max(0.0);
        for (y, share) in [(-9.0, 0.7), (9.0, 0.45)] {
            let size = vec2(room * share, 10.0);
            let bar = Rect::from_min_size(pos2(left, rect.center().y + y - 5.0), size);
            ui.painter().rect_filled(bar, 4.0, palette.surface_active);
        }
    });
}

/// Placeholders where the contributors will be.
fn people_skeleton(ui: &mut egui::Ui, palette: &Palette) {
    let size = vec2(ui.available_width(), PERSON.y);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let count = (rect.width() / PERSON.x) as usize;
    for index in 0..count {
        let tile = Rect::from_min_size(rect.min + vec2(index as f32 * PERSON.x, 0.0), PERSON);
        let portrait = portrait_rect(tile);
        ui.painter()
            .circle_filled(portrait.center(), PORTRAIT / 2.0, palette.surface_active);
        for (y, width) in [(18.0, 90.0), (36.0, 60.0)] {
            let at = pos2(tile.center().x, portrait.bottom() + y);
            let bar = Rect::from_center_size(at, vec2(width, 10.0));
            ui.painter().rect_filled(bar, 4.0, palette.surface_active);
        }
    }
}

fn row_cover(rect: Rect) -> Rect {
    Rect::from_min_size(
        rect.min + vec2(0.0, (ROW_HEIGHT - ROW_COVER) / 2.0),
        Vec2::splat(ROW_COVER),
    )
}

/// The row under the pointer or the keyboard. It reaches past its cover,
/// which lines up with the heading.
fn highlight(ui: &egui::Ui, palette: &Palette, rect: Rect, response: &egui::Response) {
    if ui.rect_contains_pointer(rect) || response.has_focus() {
        ui.painter()
            .rect_filled(rect, theme::RADIUS, palette.surface_hover);
    }
}

/// Plays or pauses the song at `uri`.
fn play_button(
    app: &mut App,
    ui: &mut egui::Ui,
    id: egui::Id,
    cell: Rect,
    diameter: f32,
    uri: &str,
) {
    let palette = app.palette;
    let locale = app.locale;
    let current = app
        .now_playing()
        .filter(|now| now.uri == uri)
        .map(|now| now.playing);
    let (icon, label) = if current == Some(true) {
        (Icon::PauseFilled, gettext(locale, "Pause"))
    } else {
        (Icon::PlayFilled, gettext(locale, "Play"))
    };
    let button = theme::circle_button_in_cell(
        ui,
        id,
        cell,
        icon,
        diameter,
        palette.accent,
        palette.accent_hover,
        palette.on_accent,
        &label,
    );
    if button.clicked() {
        app.actions.push(if current.is_some() {
            Action::TogglePlay
        } else {
            Action::PlayUris {
                uris: vec![uri.to_owned()],
                index: 0,
            }
        });
    }
}

/// A song in one of the lists. The row explores its own samples; the button
/// plays it, or searches Spotify for a sample that is on no Spotify track.
fn related_row(app: &mut App, ui: &mut egui::Ui, related: &Related, rect: Rect) {
    let palette = app.palette;
    let locale = app.locale;
    let id = ui.scope_id().with(("sample-row", &related.id));
    let explore = related
        .song
        .as_ref()
        .map(|song| (song, gettext(locale, "Explore samples")));
    let cover = row_cover(rect);
    let rect = Rect::from_min_max(rect.min - vec2(8.0, 0.0), rect.max);
    let response = ui.interact(
        rect,
        id,
        if explore.is_some() {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    // The words are painted, so this is all a screen reader has of the row.
    response.widget_info(|| {
        let song = joined_name(related);
        let (role, label) = match &explore {
            Some((_, explore)) => (egui::Role::Button, format!("{explore}: {song}")),
            None => (egui::Role::Label, song),
        };
        egui::WidgetInfo::labeled(role, ui.is_enabled(), label)
    });
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    highlight(ui, &palette, rect, &response);
    super::widgets::paint_cover(
        ui,
        &palette,
        related.cover.as_deref(),
        cover,
        6.0,
        Icon::Music,
        Some(app.backend.art()),
    );

    // An arrow says that the row leads on to another song's samples.
    let arrow = Rect::from_center_size(
        pos2(rect.right() - 16.0, rect.center().y),
        Vec2::splat(16.0),
    );
    if explore.is_some() {
        Icon::ChevronRight
            .image(palette.secondary, 16.0)
            .paint_at(ui, arrow);
    }
    let button = Rect::from_center_size(
        pos2(arrow.left() - 22.0, rect.center().y),
        Vec2::splat(36.0),
    );
    let plays = related.plays.map(|plays| {
        ngettext(
            locale,
            // Translators: How often a song was played. {count} is a number.
            "{count} play",
            "{count} plays",
            u32::try_from(plays).unwrap_or(u32::MAX),
        )
        .replace("{count}", &crate::util::format_count(plays))
    });
    let credit = joined([plays.as_deref(), Some(&*related.artist)]);
    let detail = usage(locale, related);
    words(
        ui,
        Rect::from_min_max(
            pos2(cover.right() + 12.0, rect.top()),
            pos2(button.left() - 6.0, rect.bottom()),
        ),
        Align::Min,
        [
            (&related.title, theme::semibold(14.5), palette.text),
            (&credit, theme::regular(13.0), palette.secondary),
            (&detail, theme::regular(12.0), palette.dim),
        ],
    );
    theme::focus_ring(ui, &response);

    let button_id = id.with("spotify");
    if let Some(song) = related.song.as_ref().filter(|_| related.playable) {
        play_button(app, ui, button_id, button, 32.0, &song.uri);
    } else if theme::icon_button_in_cell(
        ui,
        button_id,
        button,
        Icon::Search,
        17.0,
        palette.secondary,
        palette.text,
        false,
        &gettext(locale, "Find on Spotify"),
    )
    .clicked()
    {
        app.actions.push(Action::CloseDialog);
        app.actions.push(Action::Search(related.spotify_query()));
    }

    let clicked = response.clicked();
    let response = if explore.is_some() {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    };
    // The row cuts long lines short; the tooltip has them whole.
    response.on_hover_ui(|ui| {
        ui.set_max_width(320.0);
        let song = joined([Some(&*related.title), Some(&*related.artist)]);
        label(ui, &song, theme::semibold(13.0), palette.text);
        if !detail.is_empty() {
            label(ui, &detail, theme::regular(12.5), palette.secondary);
        }
        if let Some((_, explore)) = &explore {
            label(ui, explore, theme::regular(12.5), palette.secondary);
        }
    });
    if clicked && let Some((song, _)) = explore {
        app.actions.push(Action::SampleConnections(song.clone()));
    }
}

fn joined_name(related: &Related) -> String {
    if related.artist.is_empty() {
        related.title.clone()
    } else {
        format!("{}, {}", related.title, related.artist)
    }
}

/// How the song was used, as far as Spotify says, and its year.
fn usage(locale: Locale, related: &Related) -> String {
    let kind = related
        .interpolation
        // Translators: A sample played or sung again, not taken from the recording.
        .then(|| gettext(locale, "Interpolation"));
    let starts = related.starts.map(|seconds| {
        let time = crate::util::format_duration_ms(seconds.saturating_mul(1000));
        // Translators: Where in a song a sample is. {time} is a time such as 0:32.
        gettext(locale, "At {time}").replace("{time}", &time)
    });
    joined([
        kind.as_deref(),
        related.part.as_deref(),
        starts.as_deref(),
        related.year.as_deref(),
    ])
}

fn contributors(
    app: &mut App,
    ui: &mut egui::Ui,
    view: &View,
    credits: &Loadable<Vec<Contributor>>,
) {
    let palette = app.palette;
    let locale = app.locale;
    let people = match credits {
        Loadable::NotLoaded | Loadable::Loading => {
            people_skeleton(ui, &palette);
            return;
        }
        Loadable::Failed(_) => {
            let text = gettext(
                locale,
                "Couldn't load contributors. Please try again later.",
            );
            unread(app, ui, view, &text);
            return;
        }
        Loadable::Loaded(people) => people,
    };
    if people.is_empty() {
        note(
            ui,
            &palette,
            &gettext(locale, "No contributor information found."),
        );
        return;
    }
    let heading = gettext(locale, "Contributors");
    section(ui, &palette, &heading, people.len());
    // More than fit side by side go in two rows, the lower one half a tile
    // along, that scroll sideways together. Down one column and up to the
    // next keeps Spotify's order from left to right.
    let rows = if people.len() as f32 * PERSON.x > ui.available_width() {
        2
    } else {
        1
    };
    let columns = people.len().div_ceil(rows) as f32;
    let stagger = if rows == 2 { 0.5 } else { 0.0 };
    // An odd last tile leaves the lower row without one there.
    let width = if people.len().is_multiple_of(rows) {
        columns + stagger
    } else {
        columns
    } * PERSON.x;
    super::widgets::shelf_cards(ui, &palette, locale, "sample-people", |ui| {
        let size = vec2(width, rows as f32 * PERSON.y);
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        for (index, contributor) in people.iter().enumerate() {
            let (column, row) = ((index / rows) as f32, (index % rows) as f32);
            let at = vec2((column + row * stagger) * PERSON.x, row * PERSON.y);
            let tile = Rect::from_min_size(rect.min + at, PERSON);
            if ui.is_rect_visible(tile) {
                person(app, ui, index, contributor, tile);
            }
        }
    });
}

fn portrait_rect(tile: Rect) -> Rect {
    Rect::from_center_size(
        pos2(tile.center().x, tile.top() + 10.0 + PORTRAIT / 2.0),
        Vec2::splat(PORTRAIT),
    )
}

/// A contributor: their photo, name and roles. It opens their Spotify page,
/// for those who have one.
fn person(app: &mut App, ui: &mut egui::Ui, index: usize, person: &Contributor, tile: Rect) {
    let palette = app.palette;
    let locale = app.locale;
    let rect = tile.shrink2(vec2(4.0, 0.0));
    let response = ui.interact(
        rect,
        ui.scope_id().with(("sample-person", index)),
        if person.uri.is_some() {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let roles: Vec<_> = person
        .roles
        .iter()
        .map(|role| role_name(locale, role))
        .collect();
    let every_role = roles.join(" · ");
    let summary = match roles.as_slice() {
        [first, _, ..] => {
            let more = roles.len() - 1;
            ngettext(
                locale,
                // Translators: What a contributor did, such as "Main artist + 2 roles". {role} is the first role and {count} how many more they have.
                "{role} + {count} role",
                "{role} + {count} roles",
                count(more),
            )
            .replace("{count}", &more.to_string())
            .replace("{role}", first)
        }
        _ => every_role.clone(),
    };
    response.widget_info(|| {
        let role = if person.uri.is_some() {
            egui::Role::Link
        } else {
            egui::Role::Label
        };
        let label = if every_role.is_empty() {
            person.name.clone()
        } else {
            format!("{}, {every_role}", person.name)
        };
        egui::WidgetInfo::labeled(role, ui.is_enabled(), label)
    });
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    if person.uri.is_some() {
        highlight(ui, &palette, rect, &response);
    }
    let portrait = portrait_rect(tile);
    super::widgets::paint_cover(
        ui,
        &palette,
        person.photo.as_deref(),
        portrait,
        PORTRAIT / 2.0,
        Icon::User,
        Some(app.backend.art()),
    );
    words(
        ui,
        Rect::from_min_max(
            pos2(rect.left() + 6.0, portrait.bottom() + 4.0),
            pos2(rect.right() - 6.0, rect.bottom() - 2.0),
        ),
        Align::Center,
        [
            (&person.name, theme::semibold(14.0), palette.text),
            (&summary, theme::regular(12.5), palette.secondary),
        ],
    );
    theme::focus_ring(ui, &response);
    if response.clicked()
        && let Some(uri) = &person.uri
    {
        app.actions.push(Action::CloseDialog);
        app.actions.push(Action::OpenLink(uri.clone()));
    }
    let response = if person.uri.is_some() {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    };
    // The tile cuts long names short and counts roles; the tooltip has all.
    response.on_hover_ui(|ui| {
        ui.set_max_width(320.0);
        label(ui, &person.name, theme::semibold(13.0), palette.text);
        if !every_role.is_empty() {
            label(ui, &every_role, theme::regular(12.5), palette.secondary);
        }
    });
}

/// A role in the app's language where it has the word, or as Spotify wrote it.
fn role_name(locale: Locale, role: &str) -> std::borrow::Cow<'static, str> {
    match role.to_lowercase().as_str() {
        "main artist" => gettext(locale, "Main artist"),
        "producer" => gettext(locale, "Producer"),
        "engineer" => gettext(locale, "Engineer"),
        "mixer" | "mixing engineer" => gettext(locale, "Mixing"),
        "composer" => gettext(locale, "Composer"),
        "lyricist" => gettext(locale, "Lyricist"),
        "writer" | "songwriter" => gettext(locale, "Writer"),
        "instrumentalist" => gettext(locale, "Instrumentalist"),
        "vocals" | "vocalist" => gettext(locale, "Vocals"),
        _ => role.to_owned().into(),
    }
}

/// Lines of text, each cut to the width, centred in `rect`'s height. Empty
/// ones take no room.
fn words<const N: usize>(
    ui: &egui::Ui,
    rect: Rect,
    align: Align,
    lines: [(&str, egui::FontId, egui::Color32); N],
) {
    const LEADING: f32 = 1.0;
    let lines: Vec<_> = lines
        .into_iter()
        .filter(|(text, ..)| !text.is_empty())
        .map(|(text, font, color)| (ellipsized(ui, text, font, color, rect.width(), 1), color))
        .collect();
    let height: f32 = lines.iter().map(|(line, _)| line.size().y + LEADING).sum();
    let mut top = rect.center().y - (height - LEADING) / 2.0;
    for (line, color) in lines {
        let mut at = Rect::from_min_size(pos2(rect.left(), top), vec2(rect.width(), line.size().y));
        if align == Align::Center {
            at = Rect::from_center_size(at.center(), line.size());
        }
        top = at.bottom() + LEADING;
        ui.painter()
            .galley(crate::bidi::galley_pos(at, &line), line, color);
    }
}

fn joined<const N: usize>(parts: [Option<&str>; N]) -> String {
    parts
        .into_iter()
        .flatten()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

/// "Uses 2 samples · Sampled by 4 songs · 3 covers", or nothing without any.
fn summary(locale: Locale, connections: &Connections) -> Option<String> {
    let total = |list: &List| if list.rows.is_empty() { 0 } else { list.total };
    let links = &connections.links;
    let (used, by, covers) = (
        total(&links.samples),
        total(&links.sampled_by),
        total(&links.covers),
    );
    let used_text = ngettext(
        locale,
        // Translators: How many recordings a song samples. {count} is a number.
        "Uses {count} sample",
        "Uses {count} samples",
        count(used),
    )
    .replace("{count}", &used.to_string());
    let by_text = ngettext(
        locale,
        // Translators: How many songs sample this one. {count} is a number.
        "Sampled by {count} song",
        "Sampled by {count} songs",
        count(by),
    )
    .replace("{count}", &by.to_string());
    let covers_text = ngettext(
        locale,
        // Translators: How many covers a song has. {count} is a number.
        "{count} cover",
        "{count} covers",
        count(covers),
    )
    .replace("{count}", &covers.to_string());
    let text = joined([
        (used > 0).then_some(used_text.as_str()),
        (by > 0).then_some(by_text.as_str()),
        (covers > 0).then_some(covers_text.as_str()),
    ]);
    (!text.is_empty()).then_some(text)
}

fn count(number: usize) -> u32 {
    u32::try_from(number).unwrap_or(u32::MAX)
}

/// Wrapped text laid out in reading order; see [`crate::bidi::layout`].
fn label(ui: &mut egui::Ui, text: &str, font: egui::FontId, color: egui::Color32) {
    let galley = ellipsized(ui, text, font, color, ui.available_width(), usize::MAX);
    ui.add(egui::Label::new(galley).selectable(false));
}

fn note(ui: &mut egui::Ui, palette: &Palette, text: &str) {
    label(ui, text, theme::regular(14.0), palette.secondary);
}
