//! A song's samples: the recordings it uses, the ones that use it, and the
//! people behind it.

use egui::{Align, CornerRadius, Layout, Rect, Sense, Stroke, UiBuilder, Vec2, pos2, vec2};

use super::widgets::ellipsized;
use crate::app::App;
use crate::i18n::{Locale, gettext, ngettext};
use crate::model::{Action, Loadable};
use crate::sample_connections::images::{Picture, Target};
use crate::sample_connections::{Connections, Contributor, Found, Query, Recording, View};
use crate::theme::{self, Icon, Palette};

const WIDTH: f32 = 760.0;
const PADDING: f32 = 24.0;
/// The strip above the song, with Back and Close.
const BAR: f32 = 44.0;
const COVER: f32 = 96.0;
const GAP: f32 = 8.0;
/// A related recording's card, and the least width two share a row at.
const CARD_HEIGHT: f32 = 72.0;
const CARD_MIN: f32 = 270.0;
/// A contributor's tile.
const CREDIT_HEIGHT: f32 = 60.0;
const CREDIT_MIN: f32 = 210.0;
const PORTRAIT: f32 = 44.0;

pub(super) fn show(app: &mut App, ctx: &egui::Context, view: &View) {
    let screen = ctx.content_rect();
    let mut open = true;
    let response = fastframe_ui::Dialog::new("sample-connections")
        .width(WIDTH)
        .padding(0.0)
        .close_button(false)
        .centered()
        .entrance(fastframe_ui::DialogEntrance::Fade)
        .show(ctx, &mut open, |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            let width = ui.available_width();
            let hero = hero(app, ui, view);
            // The same height at every stage of the answer, so the window
            // does not jump while the samples, then the credits, come in.
            let room = (screen.height() - hero - 72.0).max(120.0);
            let least = match view.result {
                Loadable::Failed(_) | Loadable::Loaded(Found::Missing) => 0.0,
                _ => 380.0,
            };
            egui::ScrollArea::vertical()
                // Each recording opens at its top, not where the last was left.
                .id_salt(("sample-relationships", view.request))
                .auto_shrink([false, true])
                .min_scrolled_height(120.0)
                .max_height(room)
                .show(ui, |ui| {
                    ui.set_min_height(room.min(least));
                    let inner = Rect::from_min_size(
                        ui.cursor().min + vec2(PADDING, 20.0),
                        vec2(width - 2.0 * PADDING, f32::INFINITY),
                    );
                    let body = ui.scope_builder(UiBuilder::new().max_rect(inner), |ui| {
                        ui.spacing_mut().item_spacing = Vec2::ZERO;
                        body(app, ui, view);
                        ui.add_space(24.0);
                    });
                    ui.expand_to_include_rect(body.response.rect);
                });
        });
    app.dialog_rect = response.response.map(|response| response.rect);
    if !open {
        app.actions.push(Action::CloseDialog);
    }
}

/// The song the view is about over its cover's colour, with what is known
/// of its samples so far. Returns its height.
fn hero(app: &mut App, ui: &mut egui::Ui, view: &View) -> f32 {
    let palette = app.palette;
    let locale = app.locale;
    let connections = match &view.result {
        Loadable::Loaded(Found::Connections(connections)) => Some(connections),
        _ => None,
    };
    let art = match &view.query {
        Query::Song { cover, .. } => cover.clone(),
        Query::Recording(recording) => cover_url(view, recording),
    }
    .or_else(|| cover_url(view, &connections?.recording));
    if art.is_none()
        && let Some(connections) = connections
    {
        request_cover(app, view, &connections.recording);
    }

    let width = ui.available_width();
    let cover = if width < 480.0 { 72.0 } else { COVER };
    let height = BAR + 8.0 + cover + 20.0;
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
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

    let bar = Rect::from_min_size(rect.min, vec2(width, BAR)).shrink2(vec2(12.0, 4.0));
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(bar)
            .layout(Layout::right_to_left(Align::Center)),
    );
    bar_buttons(app, &mut child, view);

    let cover_rect = Rect::from_min_size(rect.min + vec2(PADDING, BAR + 8.0), Vec2::splat(cover));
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

    let left = cover_rect.right() + 20.0;
    let room = (rect.right() - PADDING - left).max(0.0);
    let title = ellipsized(
        ui,
        view.query.title(),
        theme::bold(if cover < COVER { 19.0 } else { 24.0 }),
        palette.text,
        room,
        2,
    );
    let year = connections.and_then(|c| c.recording.year.as_deref());
    let artist = ellipsized(
        ui,
        &joined([Some(view.query.artist()), year]),
        theme::regular(14.0),
        palette.text,
        room,
        1,
    );
    let pending = view.result.is_loading() || connections.is_some_and(|c| c.searching);
    let status = if pending {
        gettext(locale, "Looking up sample information…").into_owned()
    } else {
        connections
            .and_then(|c| summary(locale, c.samples_from.len(), c.sampled_by.len()))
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
    paint(artist, 0.0, 8.0);
    let centre = paint(status, indent, 0.0);
    if pending {
        let at = Rect::from_center_size(pos2(left + 7.0, centre), Vec2::splat(14.0));
        let mut child = ui.new_child(UiBuilder::new().max_rect(at));
        theme::spinner(&mut child, 14.0, palette.accent);
    }
    height
}

/// Close, and Back once another recording has been explored.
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
    let locale = app.locale;
    match &view.result {
        Loadable::NotLoaded | Loadable::Loading => {
            skeletons(ui, &palette, 4, CARD_MIN, 2, CARD_HEIGHT, 56.0, 6.0);
            ui.add_space(28.0);
            skeletons(
                ui,
                &palette,
                6,
                CREDIT_MIN,
                3,
                CREDIT_HEIGHT,
                PORTRAIT,
                22.0,
            );
        }
        Loadable::Failed(_) => {
            note(
                ui,
                &palette,
                &gettext(
                    locale,
                    "Couldn't load sample information. MusicBrainz may be busy. Please try again later.",
                ),
            );
            ui.add_space(14.0);
            if theme::pill_button(ui, &palette, &gettext(locale, "Try again"), false).clicked() {
                app.actions
                    .push(Action::SampleConnections(view.query.clone()));
            }
        }
        Loadable::Loaded(Found::Missing) => {
            note(
                ui,
                &palette,
                &gettext(locale, "No matching recording found on MusicBrainz."),
            );
        }
        Loadable::Loaded(Found::Connections(connections)) => {
            samples(app, ui, view, connections);
            contributors(app, ui, view, &connections.contributors);
            ui.add_space(24.0);
            note_small(
                ui,
                &palette,
                &gettext(
                    locale,
                    "Community metadata from MusicBrainz. Coverage varies by recording.",
                ),
            );
            ui.add_space(4.0);
            if theme::link(
                ui,
                gettext(locale, "View recording on MusicBrainz"),
                theme::semibold(12.5),
                palette.text,
            )
            .clicked()
            {
                app.actions
                    .push(Action::OpenUrl(connections.recording.source_url()));
            }
        }
    }
}

fn samples(app: &mut App, ui: &mut egui::Ui, view: &View, connections: &Connections) {
    let palette = app.palette;
    let locale = app.locale;
    if !connections.has_samples() {
        if connections.searching {
            skeletons(ui, &palette, 2, CARD_MIN, 2, CARD_HEIGHT, 56.0, 6.0);
        } else {
            note(
                ui,
                &palette,
                &gettext(locale, "No samples are listed for this song yet."),
            );
        }
        ui.add_space(28.0);
        return;
    }
    let playing = app
        .now_playing()
        .map(|now| (now.uri, now.playing))
        .unwrap_or_default();
    for (heading, list) in [
        (gettext(locale, "Samples used"), &connections.samples_from),
        (gettext(locale, "Sampled by"), &connections.sampled_by),
    ] {
        // A direction with nothing in it says nothing: the header counts both.
        if list.is_empty() {
            continue;
        }
        section(ui, &palette, &heading, list.len());
        grid(ui, list, CARD_MIN, 2, CARD_HEIGHT, |ui, rect, recording| {
            card(app, ui, view, recording, rect, &playing);
        });
        ui.add_space(28.0);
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

/// How many cells of at least `least` points fit side by side, up to `most`.
fn columns(width: f32, least: f32, most: usize) -> usize {
    (((width + GAP) / (least + GAP)) as usize).clamp(1, most)
}

/// Equal cells in rows. Only the ones in view are drawn, so a song sampled
/// hundreds of times costs no more than one sampled ten times.
fn grid<T>(
    ui: &mut egui::Ui,
    items: &[T],
    least: f32,
    most: usize,
    height: f32,
    mut cell: impl FnMut(&mut egui::Ui, Rect, &T),
) {
    let width = ui.available_width();
    let columns = columns(width, least, most);
    let cell_width = (width - GAP * (columns - 1) as f32) / columns as f32;
    let rows = items.len().div_ceil(columns);
    let total = rows as f32 * (height + GAP) - GAP;
    let (rect, _) = ui.allocate_exact_size(vec2(width, total.max(0.0)), Sense::hover());
    for (index, item) in items.iter().enumerate() {
        let at = Rect::from_min_size(
            rect.min
                + vec2(
                    (index % columns) as f32 * (cell_width + GAP),
                    (index / columns) as f32 * (height + GAP),
                ),
            vec2(cell_width, height),
        );
        if ui.is_rect_visible(at) {
            cell(ui, at, item);
        }
    }
}

/// Placeholders where the cards or tiles will be. They do not move.
#[allow(
    clippy::too_many_arguments,
    reason = "the grid's own measures and the picture's"
)]
fn skeletons(
    ui: &mut egui::Ui,
    palette: &Palette,
    count: usize,
    least: f32,
    most: usize,
    height: f32,
    picture: f32,
    radius: f32,
) {
    let fill = palette.surface_active;
    let cells = vec![(); count];
    grid(ui, &cells, least, most, height, |ui, rect, ()| {
        let inset = (height - picture) / 2.0;
        // Portraits line up with their heading; covers sit inside a card.
        let left = if radius < picture / 2.0 { inset } else { 0.0 };
        let at = Rect::from_min_size(rect.min + vec2(left, inset), Vec2::splat(picture));
        ui.painter().rect_filled(at, radius, fill);
        let left = at.right() + 12.0;
        let room = (rect.right() - left - 24.0).max(0.0);
        for (y, share) in [(-9.0, 0.7), (9.0, 0.45)] {
            let bar = Rect::from_min_size(
                pos2(left, rect.center().y + y - 5.0),
                vec2(room * share, 10.0),
            );
            ui.painter().rect_filled(bar, 4.0, fill);
        }
    });
}

/// A related recording. The card explores its own samples; the button plays
/// the track MusicBrainz links, or searches Spotify for it without one.
fn card(
    app: &mut App,
    ui: &mut egui::Ui,
    view: &View,
    recording: &Recording,
    rect: Rect,
    playing: &(String, bool),
) {
    let palette = app.palette;
    let locale = app.locale;
    let id = ui.scope_id().with(("sample-card", &recording.id));
    let response = ui.interact(rect, id, Sense::click());
    let explore = gettext(locale, "Explore samples");
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Button,
            ui.is_enabled(),
            format!("{explore}: {}, {}", recording.title, recording.artist),
        )
    });
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    let hovered = ui.rect_contains_pointer(rect) || response.has_focus();
    fill(ui, &palette, rect, hovered);

    let cover = Rect::from_min_size(rect.min + Vec2::splat(8.0), Vec2::splat(56.0));
    let url = cover_url(view, recording);
    if url.is_none() {
        request_cover(app, view, recording);
    }
    super::widgets::paint_cover(
        ui,
        &palette,
        url.as_deref(),
        cover,
        5.0,
        Icon::Music,
        Some(app.backend.art()),
    );

    let button = Rect::from_center_size(
        pos2(rect.right() - 26.0, rect.center().y),
        Vec2::splat(36.0),
    );
    let duration = recording.duration_ms.map(crate::util::format_duration_ms);
    let note = (!recording.disambiguation.is_empty()).then_some(&*recording.disambiguation);
    words(
        ui,
        Rect::from_min_max(
            pos2(cover.right() + 12.0, rect.top()),
            pos2(button.left() - 6.0, rect.bottom()),
        ),
        [
            (&recording.title, theme::semibold(14.0), palette.text),
            (&recording.artist, theme::regular(13.0), palette.secondary),
            (
                &joined([recording.year.as_deref(), duration.as_deref(), note]),
                theme::regular(12.0),
                palette.dim,
            ),
        ],
    );
    theme::focus_ring(ui, &response);

    let button_id = id.with("spotify");
    if let Some(uri) = &recording.spotify {
        let current = playing.0 == *uri;
        let (icon, label) = if current && playing.1 {
            (Icon::PauseFilled, gettext(locale, "Pause"))
        } else {
            (Icon::PlayFilled, gettext(locale, "Play"))
        };
        if theme::circle_button_in_cell(
            ui,
            button_id,
            button,
            icon,
            32.0,
            palette.accent,
            palette.accent_hover,
            palette.on_accent,
            &label,
        )
        .clicked()
        {
            app.actions.push(if current {
                Action::TogglePlay
            } else {
                Action::PlayUris {
                    uris: vec![uri.clone()],
                    index: 0,
                }
            });
        }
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
        app.actions.push(Action::Search(recording.spotify_query()));
    }

    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let clicked = response.clicked();
    let picture = recording.cover.as_ref().or_else(|| {
        view.pictures
            .get(&Target::Recording(recording.id.clone()))
            .and_then(Option::as_ref)
    });
    response.on_hover_ui(|ui| {
        ui.set_max_width(320.0);
        let song = joined([Some(&*recording.title), Some(&*recording.artist)]);
        label(ui, &song, theme::semibold(13.0), palette.text);
        label(ui, &explore, theme::regular(12.5), palette.secondary);
        credit_line(ui, &palette, picture);
    });
    if clicked {
        app.actions.push(Action::SampleConnections(Query::Recording(
            recording.clone(),
        )));
    }
}

fn contributors(app: &mut App, ui: &mut egui::Ui, view: &View, credits: &[Contributor]) {
    let palette = app.palette;
    let locale = app.locale;
    if credits.is_empty() {
        note(
            ui,
            &palette,
            &gettext(locale, "No contributor information found."),
        );
        return;
    }
    section(
        ui,
        &palette,
        &gettext(locale, "Contributors"),
        credits.len(),
    );
    grid(
        ui,
        credits,
        CREDIT_MIN,
        3,
        CREDIT_HEIGHT,
        |ui, rect, credit| tile(app, ui, view, credit, rect),
    );
}

/// A contributor: their photo, name and roles. It opens their Spotify page.
fn tile(app: &mut App, ui: &mut egui::Ui, view: &View, credit: &Contributor, rect: Rect) {
    let palette = app.palette;
    let locale = app.locale;
    let id = ui.scope_id().with(("sample-credit", &credit.id));
    // The portrait lines up with the heading, and the highlight reaches past it.
    let inset = (CREDIT_HEIGHT - PORTRAIT) / 2.0;
    let portrait = Rect::from_min_size(rect.min + vec2(0.0, inset), Vec2::splat(PORTRAIT));
    let rect = Rect::from_min_max(rect.min - vec2(inset, 0.0), rect.max);
    let response = ui.interact(rect, id, Sense::click());
    let roles = credit
        .roles
        .iter()
        .map(|role| role_name(locale, role))
        .collect::<Vec<_>>()
        .join(" · ");
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Link,
            ui.is_enabled(),
            format!("{}, {roles}", credit.name),
        )
    });
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    if ui.rect_contains_pointer(rect) || response.has_focus() {
        fill(ui, &palette, rect, true);
    }
    let target = Target::Artist(credit.id.clone());
    let picture = view.pictures.get(&target).and_then(Option::as_ref);
    if !view.pictures.contains_key(&target) {
        app.actions.push(Action::SamplePicture {
            request: view.request,
            target,
        });
    }
    super::widgets::paint_cover(
        ui,
        &palette,
        picture.map(|picture| picture.url.as_str()),
        portrait,
        PORTRAIT / 2.0,
        Icon::User,
        Some(app.backend.art()),
    );
    let opening = view.opening.as_deref() == Some(credit.id.as_str());
    if opening {
        ui.painter().circle_filled(
            portrait.center(),
            PORTRAIT / 2.0,
            egui::Color32::from_black_alpha(140),
        );
        let at = Rect::from_center_size(portrait.center(), Vec2::splat(18.0));
        let mut child = ui.new_child(UiBuilder::new().max_rect(at));
        theme::spinner(&mut child, 18.0, egui::Color32::WHITE);
    }
    words(
        ui,
        Rect::from_min_max(
            pos2(portrait.right() + 12.0, rect.top()),
            pos2(rect.right() - 8.0, rect.bottom()),
        ),
        [
            (&credit.name, theme::semibold(14.0), palette.text),
            (&roles, theme::regular(12.5), palette.secondary),
        ],
    );
    theme::focus_ring(ui, &response);
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if response.clicked() {
        app.actions.push(Action::SampleArtist(credit.id.clone()));
    }
    // The tile cuts long names and roles short; the tooltip has them whole,
    // and credits the photo.
    response.on_hover_ui(|ui| {
        ui.set_max_width(320.0);
        theme::text(ui, &credit.name, theme::semibold(13.0), palette.text);
        label(ui, &roles, theme::regular(12.5), palette.secondary);
        credit_line(ui, &palette, picture);
    });
}

fn role_name(locale: Locale, role: &str) -> std::borrow::Cow<'static, str> {
    match role {
        "main artist" => gettext(locale, "Main artist"),
        "producer" => gettext(locale, "Producer"),
        "engineer" => gettext(locale, "Engineer"),
        "mix" => gettext(locale, "Mixing"),
        "composer" => gettext(locale, "Composer"),
        "lyricist" => gettext(locale, "Lyricist"),
        "writer" => gettext(locale, "Writer"),
        "instrument" => gettext(locale, "Instrumentalist"),
        "vocal" => gettext(locale, "Vocals"),
        other => {
            let mut letters = other.chars();
            letters
                .next()
                .map(|first| first.to_uppercase().chain(letters).collect::<String>())
                .unwrap_or_default()
                .into()
        }
    }
}

fn fill(ui: &egui::Ui, palette: &Palette, rect: Rect, hovered: bool) {
    ui.painter().rect(
        rect,
        theme::RADIUS,
        if hovered {
            palette.surface_hover
        } else {
            palette.surface
        },
        Stroke::new(1.0, palette.outline),
        egui::StrokeKind::Inside,
    );
}

/// Lines of text, each cut to the width, centred in `rect`'s height. Empty
/// ones take no room.
fn words<const N: usize>(
    ui: &egui::Ui,
    rect: Rect,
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
        let at = Rect::from_min_size(pos2(rect.left(), top), vec2(rect.width(), line.size().y));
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

/// "Uses 2 samples · Sampled by 4 songs", or nothing without either.
fn summary(locale: Locale, used: usize, by: usize) -> Option<String> {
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
    let text = joined([
        (used > 0).then_some(used_text.as_str()),
        (by > 0).then_some(by_text.as_str()),
    ]);
    (!text.is_empty()).then_some(text)
}

fn count(number: usize) -> u32 {
    u32::try_from(number).unwrap_or(u32::MAX)
}

fn cover_url(view: &View, recording: &Recording) -> Option<String> {
    recording
        .cover
        .as_ref()
        .or_else(|| {
            view.pictures
                .get(&Target::Recording(recording.id.clone()))?
                .as_ref()
        })
        .map(|picture| picture.url.clone())
}

/// Asks for a cover the bulk lookup did not have, once per view and only for
/// a card in view. Like any request, it is applied after drawing.
fn request_cover(app: &mut App, view: &View, recording: &Recording) {
    let Loadable::Loaded(Found::Connections(connections)) = &view.result else {
        return;
    };
    let target = Target::Recording(recording.id.clone());
    if connections.detailed && !view.pictures.contains_key(&target) {
        app.actions.push(Action::SamplePicture {
            request: view.request,
            target,
        });
    }
}

fn credit_line(ui: &mut egui::Ui, palette: &Palette, picture: Option<&Picture>) {
    if let Some(picture) = picture {
        label(ui, &picture.credit, theme::regular(12.0), palette.secondary);
    }
}

/// Wrapped text laid out in reading order; see [`crate::bidi::layout`].
fn label(ui: &mut egui::Ui, text: &str, font: egui::FontId, color: egui::Color32) {
    let galley = ellipsized(ui, text, font, color, ui.available_width(), usize::MAX);
    ui.add(egui::Label::new(galley).selectable(false));
}

fn note(ui: &mut egui::Ui, palette: &Palette, text: &str) {
    label(ui, text, theme::regular(14.0), palette.secondary);
}

fn note_small(ui: &mut egui::Ui, palette: &Palette, text: &str) {
    label(ui, text, theme::regular(12.5), palette.secondary);
}

/// A card beneath Now playing. It counts the samples once the lookup made
/// ahead of time has them.
pub(super) fn entry(app: &mut App, ui: &mut egui::Ui, track: &crate::api::models::Track) {
    // The tile sits where a song row's cover does, the words where its title does.
    const TILE_LEFT: f32 = 10.0;
    const TILE: f32 = 36.0;
    const WORDS_LEFT: f32 = TILE_LEFT + TILE + 6.0;
    const CHEVRON: f32 = 16.0;
    const WORDS_RIGHT: f32 = 12.0 + CHEVRON + 8.0;
    let Some(query) = Query::from_track(track) else {
        return;
    };
    let palette = app.palette;
    let title = gettext(app.locale, "Sample connections");
    let subtitle = match app.known_samples(&query) {
        Some(known) => summary(app.locale, known.samples_from.len(), known.sampled_by.len()),
        None => None,
    }
    .unwrap_or_else(|| {
        gettext(
            app.locale,
            "Explore samples and the people behind this song",
        )
        .into_owned()
    });
    let width = ui.available_width();
    let words_width = (width - WORDS_LEFT - WORDS_RIGHT).max(0.0);
    let line = |text: &str, font, color, rows| {
        crate::bidi::layout(
            ui.painter(),
            text,
            font,
            color,
            words_width,
            rows,
            Some(crate::bidi::ELLIPSIS),
        )
    };
    let title_galley = line(&title, theme::semibold(14.0), palette.text, 1);
    // A narrow side panel wraps the subtitle rather than cutting it short.
    let subtitle_galley = line(&subtitle, theme::regular(12.5), palette.secondary, 2);
    let words_height = title_galley.size().y + 2.0 + subtitle_galley.size().y;
    let height = theme::ROW_HEIGHT.max(words_height + 20.0);
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Button,
            ui.is_enabled(),
            format!("{title}, {subtitle}"),
        )
    });
    if ui.is_rect_visible(rect) {
        let hovered = response.hovered() || response.has_focus();
        let painter = ui.painter();
        painter.rect_filled(
            rect,
            theme::RADIUS,
            if hovered {
                palette.surface_hover
            } else {
                palette.surface
            },
        );
        let tile = Rect::from_min_size(
            pos2(rect.left() + TILE_LEFT, rect.center().y - TILE / 2.0),
            vec2(TILE, TILE),
        );
        painter.rect_filled(
            tile,
            4.0,
            if palette.dark {
                palette.surface_active
            } else {
                palette.surface_hover
            },
        );
        theme::paint_icon(ui, Icon::Disc, tile, 18.0, palette.accent);
        let chevron = Rect::from_center_size(
            pos2(rect.right() - 12.0 - CHEVRON / 2.0, rect.center().y),
            vec2(CHEVRON, CHEVRON),
        );
        theme::paint_icon(
            ui,
            Icon::ChevronRight,
            chevron,
            CHEVRON,
            if hovered {
                palette.text
            } else {
                palette.secondary
            },
        );
        let top = rect.center().y - words_height / 2.0;
        let title_rect = Rect::from_min_max(
            pos2(rect.left() + WORDS_LEFT, top),
            pos2(rect.left() + WORDS_LEFT + words_width, top),
        );
        let subtitle_rect = title_rect.translate(vec2(0.0, title_galley.size().y + 2.0));
        let subtitle_pos = crate::bidi::galley_pos(subtitle_rect, &subtitle_galley);
        painter.galley(
            crate::bidi::galley_pos(title_rect, &title_galley),
            title_galley,
            palette.text,
        );
        if hovered {
            painter.galley_with_override_text_color(subtitle_pos, subtitle_galley, palette.text);
        } else {
            painter.galley(subtitle_pos, subtitle_galley, palette.secondary);
        }
    }
    theme::focus_ring(ui, &response);
    if response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
    {
        app.actions.push(Action::SampleConnections(query));
    }
}
