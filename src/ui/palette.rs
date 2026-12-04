//! The command palette: a text field over the page, listing places to go, the
//! account's own playlists, and recent searches, filtered by what is typed.
//!
//! Its rows all come from what the app already holds, so a frame that draws the
//! palette never waits for Spotify. Whether it is open is [`Dialog::Palette`],
//! so Esc, a click on the dimmed page and every other path that closes a dialog
//! close it too, and the rest of the window treats it as any other dialog. What
//! is typed and which row is highlighted live in egui's own memory, beside the
//! field they belong to.

use std::borrow::Cow;

use crate::app::App;
use crate::i18n::{Locale, gettext};
use crate::model::{Action, Dialog, Page};
use crate::theme::{self, Icon, Palette};

/// Where the typed text and the highlighted row are kept between frames.
fn state_id() -> egui::Id {
    egui::Id::new("command-palette")
}

/// What the field and the rows are keyed by.
fn field_id() -> egui::Id {
    state_id().with("field")
}

/// A query a `--demo-show` surface asks the palette to open with. Screenshots
/// are the only caller: a capture cannot type into the field.
#[cfg(feature = "demo")]
static DEMO_QUERY: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Opens the demo palette with this text already typed.
#[cfg(feature = "demo")]
pub fn demo_query(query: &str) {
    if let Ok(mut held) = DEMO_QUERY.lock() {
        *held = Some(query.to_string());
    }
}

/// The query the demo asked for, once.
#[cfg(feature = "demo")]
fn take_demo_query() -> Option<String> {
    DEMO_QUERY.lock().ok().and_then(|mut held| held.take())
}

/// The typed text and the highlighted row.
#[derive(Clone, Debug, Default)]
struct State {
    query: String,
    selected: usize,
    /// The rows should scroll to the highlighted one this frame.
    scroll: bool,
}

/// What kind of row this is, and so which heading it is listed under. A row's
/// kind decides the group order, so the headings come out in the same order on
/// every frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    GoTo,
    Playlist,
    RecentSearch,
    SearchFor,
}

/// One row of the palette.
#[derive(Clone, Debug)]
struct Row {
    kind: Kind,
    /// The name the typed text filters by. The search row has no name of its
    /// own, and is only added once nothing matched.
    label: String,
    /// What the row shows.
    shown: String,
    /// What running the row does.
    action: Action,
}

/// Every row the palette offers before the typed text is applied.
fn rows(app: &App) -> Vec<Row> {
    let mut rows = Vec::new();
    for (label, page) in go_to(app.locale) {
        rows.push(Row {
            kind: Kind::GoTo,
            label: label.clone(),
            shown: label,
            action: Action::Open(page),
        });
    }
    if let Some(playlists) = app.library.playlists.get() {
        for playlist in playlists {
            rows.push(Row {
                kind: Kind::Playlist,
                label: playlist.name.clone(),
                shown: playlist.name.clone(),
                action: Action::Open(Page::Playlist(playlist.id.clone())),
            });
        }
    }
    for query in &app.settings.search_history {
        rows.push(Row {
            kind: Kind::RecentSearch,
            label: query.clone(),
            shown: query.clone(),
            action: Action::Search(query.clone()),
        });
    }
    rows
}

/// The places the palette goes, in the order they are listed. Each is a page
/// the app already has, so the Library shelves it can reach are the three with
/// a page of their own: the playlists shelf is not a page, and the palette
/// lists the playlists themselves below Go to instead.
fn go_to(locale: Locale) -> Vec<(String, Page)> {
    vec![
        (gettext(locale, "Home").into_owned(), Page::Home),
        (gettext(locale, "Search").into_owned(), Page::Search),
        (
            gettext(locale, "Liked Songs").into_owned(),
            Page::LikedSongs,
        ),
        (gettext(locale, "Settings").into_owned(), Page::Settings),
        (gettext(locale, "Queue").into_owned(), Page::Queue),
        (gettext(locale, "Albums").into_owned(), Page::Albums),
        (gettext(locale, "Artists").into_owned(), Page::Artists),
        (gettext(locale, "Podcasts").into_owned(), Page::Podcasts),
    ]
}

/// Whether a row goes with the typed text: case-insensitively, anywhere in its
/// name, as the sidebar's own Library search does.
fn matches(label: &str, needle: &str) -> bool {
    needle.is_empty() || label.to_lowercase().contains(needle)
}

/// The rows shown for the typed text, in group order, with the search fallback
/// last when nothing matched and something was typed.
fn matching(app: &App, query: &str) -> Vec<Row> {
    let needle = query.trim().to_lowercase();
    let mut shown: Vec<Row> = rows(app)
        .into_iter()
        .filter(|row| matches(&row.label, &needle))
        .collect();
    if shown.is_empty() && !needle.is_empty() {
        // Translators: {query} is the text typed into the command palette.
        let search =
            gettext(app.locale, "Search Spotify for “{query}”").replace("{query}", query.trim());
        shown.push(Row {
            kind: Kind::SearchFor,
            label: String::new(),
            shown: search,
            action: Action::Search(query.trim().to_string()),
        });
    }
    shown
}

/// The heading a group is listed under, in the interface's language.
fn heading(locale: Locale, kind: Kind) -> Option<Cow<'static, str>> {
    match kind {
        Kind::GoTo => Some(gettext(locale, "Go to")),
        Kind::Playlist => Some(gettext(locale, "Your playlists")),
        Kind::RecentSearch => Some(gettext(locale, "Recent searches")),
        // The search row says what it does, so it needs no heading.
        Kind::SearchFor => None,
    }
}

/// Moves the highlighted row by `step`, wrapping at either end. A list with no
/// rows keeps the highlight where it was.
fn moved(selected: usize, count: usize, step: i32) -> usize {
    if count == 0 {
        return 0;
    }
    let count = i64::try_from(count).unwrap_or(i64::MAX);
    (i64::try_from(selected).unwrap_or(0) + i64::from(step)).rem_euclid(count) as usize
}

/// Draws the palette while it is open, and runs the row its keys or the mouse
/// chose.
pub fn show(app: &mut App, ctx: &egui::Context) {
    if !matches!(app.dialog, Some(Dialog::Palette)) {
        // Closed however it closed, the next opening starts blank. The state
        // is dropped rather than left behind to be found by a later opening.
        ctx.data_mut(|data| data.remove::<State>(state_id()));
        return;
    }
    let remembered = ctx.data(|data| data.get_temp::<State>(state_id()));
    let first = remembered.is_none();
    let mut state = remembered.unwrap_or_default();
    #[cfg(feature = "demo")]
    if first && let Some(query) = take_demo_query() {
        state.query = query;
    }
    let rows = matching(app, &state.query);
    if state.selected >= rows.len() {
        state.selected = 0;
    }
    // Read before drawing, so the highlight moves and Enter runs in the frame
    // the key was pressed, and so the field does not also move its caret on Up
    // and Down or end its edit on Enter.
    let mut chosen = keys(ctx, &mut state, &rows);
    let palette = app.palette;
    let locale = app.locale;
    let frame = super::widgets::menu_frame(&palette)
        .inner_margin(egui::Margin::same(8))
        .corner_radius(egui::CornerRadius::same(theme::RADIUS + 4));
    let response = egui::Modal::new(state_id())
        .frame(frame)
        .backdrop_color(egui::Color32::from_black_alpha(if palette.dark {
            150
        } else {
            80
        }))
        .show(ctx, |ui| -> Option<Action> {
            ui.set_width((ctx.content_rect().width() - 80.0).clamp(260.0, 520.0));
            let field = field(ui, &palette, locale, &mut state.query, first);
            if field.changed() {
                // A new query starts again at the first row that matches it.
                state.selected = 0;
                state.scroll = true;
            }
            ui.add_space(6.0);
            if rows.is_empty() {
                theme::text(
                    ui,
                    gettext(locale, "Nothing to go to"),
                    theme::regular(13.5),
                    palette.secondary,
                );
                return None;
            }
            let scroll = std::mem::replace(&mut state.scroll, false);
            let mut clicked = None;
            let mut hovered = None;
            let mut last_kind = None;
            let heading_h = heading_height(ui);
            let height = rows_height(&rows, heading_h).min(rows_room(ctx));
            let area = egui::ScrollArea::vertical()
                .max_height(height)
                .auto_shrink([false, false]);
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), height),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    crate::autoscroll::show(ui, area, egui::Vec2b::new(false, true), |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for (index, row) in rows.iter().enumerate() {
                            if last_kind != Some(row.kind)
                                && let Some(title) = heading(locale, row.kind)
                            {
                                ui.add_space(HEADING_SPACE);
                                heading_line(ui, &palette, &title, heading_h);
                                ui.add_space(2.0);
                            }
                            last_kind = Some(row.kind);
                            let painted = row_button(ui, &palette, row, index == state.selected);
                            if painted.hovered() {
                                hovered = Some(index);
                            }
                            if painted.clicked() {
                                clicked = Some(index);
                            }
                            if index == state.selected && scroll {
                                painted.scroll_to_me(Some(egui::Align::Center));
                            }
                        }
                    })
                },
            );
            if let Some(index) = hovered
                && index != state.selected
            {
                state.selected = index;
                state.scroll = true;
            }
            clicked
                .and_then(|index| rows.get(index))
                .map(|row| row.action.clone())
        })
        .inner;
    chosen = chosen.or(response);
    if let Some(action) = chosen {
        run(app, action);
        return;
    }
    ctx.data_mut(|data| data.insert_temp(state_id(), state));
}

/// Reads Up, Down and Enter while the palette is open, returning the action of
/// the row Enter ran.
fn keys(ctx: &egui::Context, state: &mut State, rows: &[Row]) -> Option<Action> {
    let (mut step, mut run_row) = (0, false);
    ctx.input_mut(|input| {
        if input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown) {
            step = 1;
        } else if input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp) {
            step = -1;
        }
        run_row = input.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
    });
    if step != 0 && !rows.is_empty() {
        let selected = moved(state.selected, rows.len(), step);
        if selected != state.selected {
            state.selected = selected;
            state.scroll = true;
        }
    }
    run_row
        .then(|| rows.get(state.selected))
        .flatten()
        .map(|row| row.action.clone())
}

/// Closes the palette and then does what the row said, in that order: the
/// action is applied after this frame is drawn, so a row that opens a page
/// never leaves the palette over it.
fn run(app: &mut App, action: Action) {
    app.actions.push(Action::CloseDialog);
    app.actions.push(action);
}

/// The text field, which takes the keyboard as soon as the palette opens and
/// takes it again whenever nothing else holds it.
fn field(
    ui: &mut egui::Ui,
    palette: &Palette,
    locale: Locale,
    query: &mut String,
    first: bool,
) -> egui::Response {
    let id = field_id();
    let hint = hint(locale);
    let text_color = palette.text;
    let response = egui::Frame::new()
        .fill(palette.surface)
        .corner_radius(egui::CornerRadius::same(6))
        .inner_margin(egui::Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                theme::icon(ui, Icon::Search, 15.0, palette.secondary);
                let mut layouter = |ui: &egui::Ui, buffer: &dyn egui::TextBuffer, _wrap: f32| {
                    let mut galley =
                        ui.painter()
                            .layout_job(egui::text::LayoutJob::simple_singleline(
                                buffer.as_str().to_owned(),
                                theme::regular(15.0),
                                text_color,
                            ));
                    crate::bidi::reorder(&mut galley);
                    galley
                };
                super::widgets::text_edit(
                    ui,
                    locale,
                    egui::TextEdit::singleline(query)
                        .id(id)
                        .hint_text(
                            egui::RichText::new(hint.clone())
                                .font(theme::regular(15.0))
                                .color(palette.dim),
                        )
                        .font(theme::regular(15.0))
                        .text_color(palette.text)
                        .frame(egui::Frame::NONE)
                        .desired_width(ui.available_width())
                        .layouter(&mut layouter),
                )
            })
            .inner
        })
        .inner;
    ui.ctx()
        .accesskit_node_builder(id, |node| node.set_description(hint));
    if first || ui.memory(|memory| memory.focused().is_none()) {
        response.request_focus();
    }
    response
}

/// The field's hint, which a screen reader reads out with the field.
fn hint(locale: Locale) -> String {
    // Translators: The hint in the command palette's text field.
    gettext(locale, "Go to anything").into_owned()
}

/// How tall a row is drawn.
const ROW_HEIGHT: f32 = 30.0;

/// How much air sits above a group's heading. Its own height is the drawn
/// text's, measured when the rows are counted.
const HEADING_SPACE: f32 = 8.0;

/// A group's heading, drawn at exactly the height [`rows_height`] counts.
fn heading_line(ui: &mut egui::Ui, palette: &Palette, title: &str, height: f32) {
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), height),
        egui::Sense::hover(),
    );
    if !ui.is_rect_visible(rect) {
        return;
    }
    let galley = crate::bidi::layout(
        ui.painter(),
        title,
        theme::bold(12.0),
        palette.secondary,
        rect.width(),
        1,
        Some(crate::bidi::ELLIPSIS),
    );
    let pos = crate::bidi::galley_pos(rect, &galley)
        + egui::vec2(0.0, (rect.height() - galley.size().y) / 2.0);
    ui.painter().galley(pos, galley, palette.secondary);
}

/// One row, with a tinted band and an accent bar while it is the highlighted
/// one.
fn row_button(ui: &mut egui::Ui, palette: &Palette, row: &Row, selected: bool) -> egui::Response {
    let galley = crate::bidi::layout(
        ui.painter(),
        &row.shown,
        theme::regular(14.0),
        palette.text,
        (ui.available_width() - 18.0).max(0.0),
        1,
        Some(crate::bidi::ELLIPSIS),
    );
    let height = ROW_HEIGHT.max(galley.size().y + 10.0);
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), height),
        egui::Sense::click(),
    );
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::Button,
            ui.is_enabled(),
            selected,
            &row.shown,
        )
    });
    if ui.is_rect_visible(rect) {
        // The keyboard's choice wears the same tint a menu item takes under
        // the pointer, with the accent as a bar down its leading edge so the
        // highlight is unmistakable in light and in dark alike.
        let band = egui::CornerRadius::same(theme::RADIUS_SMALL + 2);
        if selected || response.hovered() {
            ui.painter().rect_filled(rect, band, palette.surface_hover);
        }
        if selected {
            let bar = egui::Rect::from_min_size(
                egui::pos2(rect.left(), rect.top() + 4.0),
                egui::vec2(3.0, (rect.height() - 8.0).max(0.0)),
            );
            ui.painter().rect_filled(bar, 1, palette.accent);
        }
        let text = egui::Rect::from_min_max(
            egui::pos2(rect.left() + 10.0, rect.top()),
            egui::pos2(rect.right() - 8.0, rect.bottom()),
        );
        let pos = crate::bidi::galley_pos(text, &galley)
            + egui::vec2(0.0, (text.height() - galley.size().y) / 2.0);
        ui.painter().galley(pos, galley, palette.text);
    }
    theme::focus_ring(ui, &response);
    response
}

/// The most room the rows may take: 60 percent of the window, and never more
/// than it has left below the field. The list scrolls past that, so the palette
/// stays as small as its rows allow and never runs past the window's edge.
fn rows_room(ctx: &egui::Context) -> f32 {
    let window = ctx.content_rect().height();
    let most = window * 0.6;
    most.min((window - 190.0).max(1.0))
}

/// The rows' own height with their headings: every row is drawn at
/// [`ROW_HEIGHT`] and every heading at its text's height, so the panel can be
/// sized to fit them exactly instead of standing at a guessed size with an
/// empty tail.
fn rows_height(rows: &[Row], heading_height: f32) -> f32 {
    let mut height = 0.0;
    let mut last_kind = None;
    for row in rows {
        if last_kind != Some(row.kind) {
            if row.kind != Kind::GoTo {
                height += HEADING_SPACE;
            }
            height += heading_height + 2.0;
        }
        last_kind = Some(row.kind);
        height += ROW_HEIGHT;
    }
    height
}

/// The height a heading is drawn at, from the same font the headings use.
fn heading_height(ui: &egui::Ui) -> f32 {
    ui.painter()
        .layout_no_wrap("Ag".to_owned(), theme::bold(12.0), egui::Color32::WHITE)
        .size()
        .y
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::AppOptions;
    use crate::paths::AppDirs;
    use crate::settings::Settings;

    fn app(name: &str) -> App {
        let root =
            std::env::temp_dir().join(format!("spotifast-palette-{name}-{}", std::process::id()));
        let mut app = App::new(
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
        );
        crate::demo::populate(&mut app);
        app
    }

    fn shown(rows: &[Row]) -> Vec<&str> {
        rows.iter().map(|row| row.shown.as_str()).collect()
    }

    #[test]
    fn the_groups_come_out_go_to_then_playlists_then_recent_searches() {
        let mut app = app("groups");
        let rows = matching(&app, "");
        let kinds: Vec<Kind> = rows.iter().map(|row| row.kind).collect();
        assert!(
            !kinds.contains(&Kind::SearchFor),
            "an empty field offers no search row"
        );
        let last_go_to = kinds.iter().rposition(|kind| *kind == Kind::GoTo).unwrap();
        let first_playlist = kinds
            .iter()
            .position(|kind| *kind == Kind::Playlist)
            .unwrap();
        let last_playlist = kinds
            .iter()
            .rposition(|kind| *kind == Kind::Playlist)
            .unwrap();
        let first_recent = kinds
            .iter()
            .position(|kind| *kind == Kind::RecentSearch)
            .unwrap();
        assert_eq!(
            last_go_to + 1,
            first_playlist,
            "nothing sits between Go to and the playlists"
        );
        assert!(first_recent > last_playlist);
        assert_eq!(
            kinds.len() - 1 - last_playlist,
            3,
            "the demo holds three recent searches"
        );
        let go_to: Vec<String> = rows
            .iter()
            .filter(|row| row.kind == Kind::GoTo)
            .map(|row| row.shown.clone())
            .collect();
        assert_eq!(
            go_to,
            [
                "Home",
                "Search",
                "Liked Songs",
                "Settings",
                "Queue",
                "Albums",
                "Artists",
                "Podcasts"
            ]
        );
        app.backend.shutdown();
    }

    #[test]
    fn typing_filters_case_insensitively_anywhere_in_a_name() {
        let mut app = app("filtering");
        assert_eq!(
            shown(&matching(&app, "GHT F")),
            ["Late night focus"],
            "a match in the middle of a name counts, whatever its case"
        );
        assert_eq!(
            shown(&matching(&app, "weekly")),
            ["Discover Weekly"],
            "a match at the end of a name counts"
        );
        assert_eq!(shown(&matching(&app, "liked")), ["Liked Songs"]);
        assert_eq!(
            shown(&matching(&app, "  home  ")),
            ["Home"],
            "surrounding space is ignored"
        );
        let expected: Vec<String> = matching(&app, "")
            .into_iter()
            .filter(|row| row.label.to_lowercase().contains('e'))
            .map(|row| row.shown)
            .collect();
        assert_eq!(
            shown(&matching(&app, "E")),
            expected,
            "every row that matched stays in group order"
        );
        app.backend.shutdown();
    }

    #[test]
    fn the_search_row_appears_only_when_nothing_matches_and_something_is_typed() {
        let mut app = app("fallback");
        for query in ["", "   ", "home", "Home", "que", "ambient"] {
            assert!(
                !matching(&app, query)
                    .iter()
                    .any(|row| row.kind == Kind::SearchFor),
                "{query:?} matched something, so no search row belongs"
            );
        }
        let rows = matching(&app, "cantfindthis");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].kind, Kind::SearchFor);
        assert_eq!(
            rows[0].shown,
            "Search Spotify for \u{201c}cantfindthis\u{201d}"
        );
        assert!(
            matches!(&rows[0].action, Action::Search(query) if query == "cantfindthis"),
            "the search row runs the typed text"
        );
        let rows = matching(&app, "  spaced  ");
        assert!(matches!(&rows[0].action, Action::Search(query) if query == "spaced"));
        app.backend.shutdown();
    }

    #[test]
    fn up_and_down_move_the_highlight_and_wrap_at_the_ends() {
        assert_eq!(moved(0, 3, 1), 1);
        assert_eq!(moved(2, 3, 1), 0, "past the last row wraps to the first");
        assert_eq!(moved(0, 3, -1), 2, "above the first row wraps to the last");
        assert_eq!(moved(1, 3, -1), 0);
        assert_eq!(moved(4, 0, 1), 0, "an empty list keeps the highlight");
        assert_eq!(moved(0, 1, 1), 0, "one row stays highlighted");
    }

    #[test]
    fn rows_run_the_actions_the_app_already_has() {
        let mut app = app("actions");
        let rows = matching(&app, "");
        let search = rows.iter().find(|row| row.shown == "Search").unwrap();
        assert!(matches!(search.action, Action::Open(Page::Search)));
        let queue = rows.iter().find(|row| row.shown == "Queue").unwrap();
        assert!(matches!(queue.action, Action::Open(Page::Queue)));
        let playlist = rows
            .iter()
            .find(|row| row.shown == "Late night focus")
            .unwrap();
        assert!(matches!(&playlist.action, Action::Open(Page::Playlist(id)) if id == "pl1"));
        let recent = rows
            .iter()
            .find(|row| row.kind == Kind::RecentSearch)
            .unwrap();
        assert!(matches!(&recent.action, Action::Search(query) if query == &recent.shown));
        app.backend.shutdown();
    }

    /// A demo app attached to a context of its own, as the window does it.
    fn window(name: &str) -> (egui::Context, App) {
        let ctx = egui::Context::default();
        let waker = crate::backend::Waker::default();
        waker.attach(&ctx);
        let mut app = App::new(
            &waker,
            AppDirs {
                config: std::env::temp_dir().join(format!("spotifast-palette-{name}-c")),
                state: std::env::temp_dir().join(format!("spotifast-palette-{name}-s")),
                cache: std::env::temp_dir().join(format!("spotifast-palette-{name}-a")),
            },
            Settings::default(),
            AppOptions {
                media_controls: false,
                restore_sign_in: false,
                tray: false,
                autostart: false,
            },
        );
        app.attach(&ctx);
        crate::demo::populate(&mut app);
        app.reveal_theme_changes = false;
        (ctx, app)
    }

    /// Draws frames of the whole window with the palette open, so its keys,
    /// its field and the rows meet as they do in the app.
    fn frame(ctx: &egui::Context, app: &mut App, events: Vec<egui::Event>) -> Vec<String> {
        app.actions.clear();
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280.0, 800.0),
                )),
                events,
                ..Default::default()
            },
            |ui| app.frame_ui(ui),
        );
        output.textures_delta.clear();
        let mut found = Vec::new();
        fn texts(shape: &egui::epaint::Shape, found: &mut Vec<String>) {
            match shape {
                egui::epaint::Shape::Text(text) => found.push(text.galley.job.text.clone()),
                egui::epaint::Shape::Vec(shapes) => {
                    shapes.iter().for_each(|shape| texts(shape, found));
                }
                _ => {}
            }
        }
        output
            .shapes
            .iter()
            .for_each(|clipped| texts(&clipped.shape, &mut found));
        found
    }

    fn key(key: egui::Key) -> Vec<egui::Event> {
        vec![egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]
    }

    #[test]
    fn the_palette_draws_its_field_its_headings_and_its_first_row_highlighted() {
        let (ctx, mut app) = window("palette-draws");
        app.dialog = Some(Dialog::Palette);
        for _ in 0..2 {
            frame(&ctx, &mut app, Vec::new());
        }
        let painted = frame(&ctx, &mut app, Vec::new());
        for expected in [
            "Go to anything",
            "Go to",
            "Home",
            "Your playlists",
            "Discover Weekly",
        ] {
            assert!(
                painted.iter().any(|text| text == expected),
                "{expected} is not drawn"
            );
        }
        assert!(
            ctx.memory(|memory| memory.has_focus(field_id())),
            "the field holds the keyboard as soon as the palette opens"
        );
        // The first row is the highlighted one.
        assert_eq!(
            ctx.data(|data| data.get_temp::<State>(state_id()))
                .unwrap()
                .selected,
            0
        );
        app.backend.shutdown();
    }

    #[test]
    fn typing_filters_the_rows_and_up_and_down_move_the_highlight() {
        let (ctx, mut app) = window("palette-keys");
        app.dialog = Some(Dialog::Palette);
        for _ in 0..2 {
            frame(&ctx, &mut app, Vec::new());
        }
        // The field takes what is typed, and the rows follow it.
        frame(&ctx, &mut app, vec![egui::Event::Text("night".into())]);
        let painted = frame(&ctx, &mut app, Vec::new());
        assert!(
            painted.iter().any(|text| text == "Late night focus")
                && painted.iter().any(|text| text == "Berlin nights"),
            "both matching rows stay"
        );
        let state = || {
            ctx.data(|data| data.get_temp::<State>(state_id()))
                .expect("the palette keeps its state")
        };
        assert_eq!(state().query, "night", "the field holds the typed text");
        assert_eq!(state().selected, 0, "a new query starts at the first row");
        // Down and Up move the highlight, and Enter runs the row it is on.
        frame(&ctx, &mut app, key(egui::Key::ArrowDown));
        frame(&ctx, &mut app, Vec::new());
        assert_eq!(state().selected, 1);
        frame(&ctx, &mut app, key(egui::Key::ArrowUp));
        frame(&ctx, &mut app, Vec::new());
        assert_eq!(state().selected, 0, "Up goes back to the row above");
        frame(&ctx, &mut app, key(egui::Key::ArrowUp));
        frame(&ctx, &mut app, Vec::new());
        assert_eq!(
            state().selected,
            1,
            "Up above the first row wraps round to the last"
        );
        frame(&ctx, &mut app, key(egui::Key::ArrowDown));
        frame(&ctx, &mut app, Vec::new());
        assert_eq!(state().selected, 0);
        frame(&ctx, &mut app, key(egui::Key::Enter));
        assert_eq!(
            app.page(),
            &Page::Playlist("pl1".into()),
            "Enter runs the highlighted row"
        );
        assert!(
            app.dialog.is_none(),
            "the palette closes before the row acts"
        );
        app.backend.shutdown();
    }

    #[test]
    fn an_unmatched_query_offers_the_search_last_and_enter_runs_it() {
        let (ctx, mut app) = window("palette-search");
        app.dialog = Some(Dialog::Palette);
        for _ in 0..2 {
            frame(&ctx, &mut app, Vec::new());
        }
        frame(&ctx, &mut app, vec![egui::Event::Text("zzzz".into())]);
        let painted = frame(&ctx, &mut app, Vec::new());
        assert!(
            painted
                .iter()
                .any(|text| text == "Search Spotify for \u{201c}zzzz\u{201d}"),
            "the search row is drawn: {painted:?}"
        );
        frame(&ctx, &mut app, key(egui::Key::Enter));
        assert_eq!(
            app.search.query, "zzzz",
            "the fallback searches for what was typed"
        );
        assert_eq!(app.page(), &Page::Search);
        assert!(app.dialog.is_none(), "the palette closes as it searches");
        app.backend.shutdown();
    }

    #[test]
    fn opening_the_palette_while_it_is_open_keeps_the_one_palette() {
        let (ctx, mut app) = window("palette-again");
        app.dialog = Some(Dialog::Palette);
        for _ in 0..2 {
            frame(&ctx, &mut app, Vec::new());
        }
        frame(&ctx, &mut app, vec![egui::Event::Text("berlin".into())]);
        frame(&ctx, &mut app, Vec::new());
        // Cmd+K again asks for the palette it already has.
        frame(
            &ctx,
            &mut app,
            vec![egui::Event::Key {
                key: egui::Key::K,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::COMMAND,
            }],
        );
        let painted = frame(&ctx, &mut app, Vec::new());
        // A heading only the palette draws, so the page behind cannot add one.
        assert_eq!(
            painted
                .iter()
                .filter(|text| *text == "Your playlists")
                .count(),
            1,
            "one palette, not two stacked over each other"
        );
        assert!(
            !painted.iter().any(|text| *text == "Go to"),
            "the filtered list draws no Go to heading"
        );
        assert_eq!(
            ctx.data(|data| data.get_temp::<State>(state_id()))
                .unwrap()
                .query,
            "berlin",
            "the open palette keeps what is typed"
        );
        app.backend.shutdown();
    }

    #[test]
    fn the_shortcut_names_the_platform_command_key() {
        let expected = if cfg!(target_os = "macos") {
            "Cmd+K"
        } else {
            "Ctrl+K"
        };
        assert_eq!(super::super::keys::PALETTE_SHORTCUT, expected);
    }
}
