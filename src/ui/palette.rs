//! The Go to palette: a text field over the page, listing places to go, the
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
    egui::Id::unique("command-palette")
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
    /// What held the keyboard when the palette opened, and takes it back when
    /// the palette closes without going anywhere.
    came_from: Option<egui::Id>,
    /// The palette closed that way, so the next frame gives the keyboard back.
    give_back: bool,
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

/// Whether a row goes with the typed text, whatever its case and accents,
/// anywhere in its name, as the sidebar's own Library search does.
fn matches(label: &str, needle: &str) -> bool {
    needle.is_empty() || crate::util::search_key(label).contains(needle)
}

/// The rows shown for the typed text, in group order, with the search fallback
/// last when nothing matched and something was typed.
fn matching(app: &App, query: &str) -> Vec<Row> {
    let needle = crate::util::search_key(query.trim());
    let mut shown: Vec<Row> = rows(app)
        .into_iter()
        .filter(|row| matches(&row.label, &needle))
        .collect();
    if shown.is_empty() && !needle.is_empty() {
        // Translators: {query} is the text typed into the Go to box.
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

/// Whether the row at `index` opens a group and so is drawn under a heading,
/// with air above that heading. The drawing loop and [`rows_height`] both ask
/// this, so the panel is exactly as tall as the rows it draws.
fn starts_group(rows: &[Row], index: usize) -> bool {
    let Some(row) = rows.get(index) else {
        return false;
    };
    // The search row is the only kind without a heading, and it is always
    // alone at the end, so its presence is the whole question.
    row.kind != Kind::SearchFor && (index == 0 || rows[index - 1].kind != row.kind)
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
        if let Some(state) = ctx.data_mut(|data| data.remove_temp::<State>(state_id()))
            && state.give_back
            && let Some(id) = state.came_from
        {
            ctx.memory_mut(|memory| memory.request_focus(id));
            ctx.request_repaint();
        }
        return;
    }
    let remembered = ctx.data(|data| data.get_temp::<State>(state_id()));
    let first = remembered.is_none();
    let mut state = remembered.unwrap_or_else(|| State {
        came_from: ctx.memory(|memory| memory.focused()),
        ..State::default()
    });
    #[cfg(feature = "demo")]
    if first && let Some(query) = take_demo_query() {
        state.query = query;
    }
    // The rows for the text the palette already holds. They are built again
    // below only when the field takes new text this frame, so a frame that
    // types nothing filters the library once.
    let mut rows = matching(app, &state.query);
    let shown_before = rows.len();
    if state.selected >= shown_before {
        state.selected = 0;
    }
    // Up and Down are read before drawing, so the highlight moves in the frame
    // the key was pressed and the field does not also move its caret. Enter is
    // only noted here: what it runs is settled from the rows the field's own
    // text produces, so a character or a paste that arrives with Enter
    // searches what was just typed.
    let entered = keys(ctx, &mut state, shown_before);
    // A pointer that is merely resting over a row must not take the highlight
    // back from the keyboard, so only a pointer that moved this frame does.
    let pointer_moved = ctx.input(|input| input.pointer.delta() != egui::Vec2::ZERO);
    // Where the pointer is this frame, for checking a hover against the row's
    // own rectangle rather than against the id egui resolved last frame.
    let pointer_pos = ctx.input(|input| input.pointer.latest_pos());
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
            // The one list this frame draws, measures and runs. New text
            // rebuilds it here, after the field has taken that text, so a
            // row's index always belongs to the list it is drawn in: a pointer
            // move onto a row of the longer list from before this frame cannot
            // leave an index behind that means a different row now.
            if field.changed() {
                rows = matching(app, &state.query);
            }
            if field.changed() || state.selected >= rows.len() {
                // A new query starts again at the first row that matches it.
                state.selected = 0;
                state.scroll = true;
            }
            ui.add_space(6.0);
            let scroll = std::mem::replace(&mut state.scroll, false);
            let mut clicked = None;
            let mut hovered = None;
            let heading_h = heading_height(ui);
            let height = rows_height(&rows, heading_h).min(rows_room(ctx));
            let area = egui::ScrollArea::vertical()
                .max_height(height)
                .auto_shrink([false, false]);
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), height),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    crate::autoscroll::show(
                        ui,
                        "command-palette-rows",
                        area,
                        egui::Vec2b::new(false, true),
                        |ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            for (index, row) in rows.iter().enumerate() {
                                // The same question `rows_height` asked, so the
                                // drawing and the panel's height cannot disagree.
                                if starts_group(&rows, index)
                                    && let Some(title) = heading(locale, row.kind)
                                {
                                    ui.add_space(HEADING_SPACE);
                                    heading_line(ui, &palette, &title, heading_h);
                                    ui.add_space(2.0);
                                }
                                let (painted, rect) =
                                    row_button(ui, &palette, row, index == state.selected);
                                // Three things must hold before the pointer takes
                                // the highlight: it moved this frame, egui calls
                                // the row hovered, and the pointer is inside the
                                // rectangle this row was just drawn in. The last
                                // is not redundant: `hovered()` comes from the
                                // previous frame's rectangles by id, so after a
                                // filter shortens the list a row's id can be
                                // hovered while it is drawn somewhere else.
                                if pointer_chooses(
                                    pointer_moved,
                                    painted.hovered(),
                                    rect,
                                    pointer_pos,
                                ) {
                                    hovered = Some(index);
                                }
                                if painted.clicked() {
                                    clicked = Some(index);
                                }
                                if index == state.selected && scroll {
                                    painted.scroll_to_me(Some(egui::Align::Center));
                                }
                            }
                        },
                    )
                },
            );
            // The pointer takes the highlight without scrolling the list: the
            // row it is over is already in view, and a list that moved under a
            // still pointer would put a different row beneath the click.
            if let Some(index) = hovered {
                state.selected = index;
            }
            clicked
                .and_then(|index| rows.get(index))
                .map(|row| row.action.clone())
        });
    // Where the palette drew itself, as every other dialog records it.
    app.dialog_rect = Some(response.response.rect);
    // Esc, and a click on the dimmed page, close the palette the same way the
    // other dialogs close: through the modal's own answer.
    let closed = response.should_close();
    // Enter runs the row the list settled on: the same filtered rows the
    // frame drew, with the highlight already moved by the keys, the field's
    // text and a pointer that moved. It is not clamped into the list, so an
    // index that belonged to a list from before this frame cannot resolve to a
    // different row now.
    let chosen = response.inner.or_else(|| {
        entered
            .then(|| rows.get(state.selected))
            .flatten()
            .map(|row| row.action.clone())
    });
    if let Some(action) = chosen {
        run(app, action);
        return;
    }
    if closed {
        // Only marked here: under the modal egui takes the keyboard from
        // anything else that asks for it.
        state.give_back = true;
        ctx.data_mut(|data| data.insert_temp(state_id(), state));
        app.actions.push(Action::CloseDialog);
        return;
    }
    ctx.data_mut(|data| data.insert_temp(state_id(), state));
}

/// Reads Up, Down and Enter while the palette is open, returning the action of
/// the row Enter ran.
fn keys(ctx: &egui::Context, state: &mut State, shown: usize) -> bool {
    let (mut step, mut run_row) = (0, false);
    ctx.input_mut(|input| {
        if input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown) {
            step = 1;
        } else if input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp) {
            step = -1;
        }
        run_row = input.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
    });
    if step != 0 && shown > 0 {
        let selected = moved(state.selected, shown, step);
        if selected != state.selected {
            state.selected = selected;
            state.scroll = true;
        }
    }
    run_row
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
    // Translators: The hint in the text field of the box Ctrl+K opens.
    gettext(locale, "Go to a page, playlist or recent search").into_owned()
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
/// one. The rectangle it drew in comes back with the response: `hovered()` is
/// answered from the previous frame's rectangles by widget id, so a caller
/// that means "the pointer is over this row now" has to check this frame's
/// rect itself.
fn row_button(
    ui: &mut egui::Ui,
    palette: &Palette,
    row: &Row,
    selected: bool,
) -> (egui::Response, egui::Rect) {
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
        egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), selected, &row.shown)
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
    (response, rect)
}

/// Whether the pointer, rather than the keyboard, chooses this row.
///
/// All three must hold. It moved this frame, so a pointer merely resting over
/// a row cannot take the highlight back after Up or Down. egui calls it
/// hovered. And the pointer is inside the rectangle the row was drawn in this
/// frame, which is the part `hovered()` cannot answer: that comes from the
/// previous frame's rectangles by widget id, so after a filter shortens the
/// list an id can still be hovered while its row is drawn somewhere else.
fn pointer_chooses(
    moved: bool,
    hovered: bool,
    rect: egui::Rect,
    pointer: Option<egui::Pos2>,
) -> bool {
    moved && hovered && pointer.is_some_and(|pos| rect.contains(pos))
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
    for index in 0..rows.len() {
        if starts_group(rows, index) {
            height += HEADING_SPACE + heading_height + 2.0;
        }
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
        app.locale = Locale::Turkish;
        assert_eq!(
            shown(&matching(&app, "sanatcilar")),
            ["Sanatçılar"],
            "a name is found without typing its accents"
        );
        app.locale = Locale::English;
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
        painted(ctx, app, events)
            .into_iter()
            .map(|(text, _)| text)
            .collect()
    }

    /// Where each painted line of text was drawn, in screen points.
    fn painted(
        ctx: &egui::Context,
        app: &mut App,
        events: Vec<egui::Event>,
    ) -> Vec<(String, egui::Rect)> {
        painted_in(ctx, app, egui::vec2(1280.0, 800.0), events)
    }

    /// The same, in a window of this size.
    fn painted_in(
        ctx: &egui::Context,
        app: &mut App,
        size: egui::Vec2,
        events: Vec<egui::Event>,
    ) -> Vec<(String, egui::Rect)> {
        app.actions.clear();
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                events,
                ..Default::default()
            },
            |ui| app.frame_ui(ui),
        );
        output.textures_delta.clear();
        let mut found = Vec::new();
        fn texts(shape: &egui::epaint::Shape, found: &mut Vec<(String, egui::Rect)>) {
            match shape {
                egui::epaint::Shape::Text(text) => found.push((
                    text.galley.job.text.clone(),
                    text.galley.rect.translate(text.pos.to_vec2()),
                )),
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
            "Go to a page, playlist or recent search",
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

    /// #1: a pointer resting over a row must not take the highlight back from
    /// the keyboard.
    #[test]
    fn a_parked_pointer_does_not_override_the_keyboard() {
        let (ctx, mut app) = window("palette-parked-pointer");
        app.dialog = Some(Dialog::Palette);
        for _ in 0..2 {
            frame(&ctx, &mut app, Vec::new());
        }
        // Park the pointer over the first row and leave it there.
        let rows = painted(&ctx, &mut app, Vec::new());
        let home = rows
            .iter()
            .find(|(text, _)| text == "Home")
            .map(|(_, rect)| rect.center())
            .expect("the first row is drawn");
        frame(&ctx, &mut app, vec![egui::Event::PointerMoved(home)]);
        frame(&ctx, &mut app, Vec::new());
        let state = || {
            ctx.data(|data| data.get_temp::<State>(state_id()))
                .expect("the palette keeps its state")
        };
        assert_eq!(state().selected, 0, "the parked pointer sits on row 0");

        // Three Down presses with the pointer still parked over row 0: the
        // highlight moves to row 3, and Enter runs row 3, not row 0.
        for _ in 0..3 {
            frame(&ctx, &mut app, key(egui::Key::ArrowDown));
            frame(&ctx, &mut app, Vec::new());
        }
        assert_eq!(
            state().selected,
            3,
            "a still pointer must not drag the highlight back to row 0"
        );
        let expected = matching(&app, "").get(3).map(|row| row.action.clone());
        frame(&ctx, &mut app, key(egui::Key::Enter));
        assert_eq!(
            app.page(),
            &Page::Settings,
            "Enter runs row 3, which is Settings: {:?}",
            expected
        );
        assert!(app.dialog.is_none());
        app.backend.shutdown();
    }

    /// #2: Enter must run the text that arrives with it, not the text from
    /// before.
    #[test]
    fn enter_runs_the_text_that_arrives_in_the_same_frame() {
        let (ctx, mut app) = window("palette-enter-text");
        app.dialog = Some(Dialog::Palette);
        for _ in 0..2 {
            frame(&ctx, &mut app, Vec::new());
        }
        // One frame carrying both a text event and Enter.
        frame(
            &ctx,
            &mut app,
            vec![
                egui::Event::Text("zzzz".into()),
                egui::Event::Key {
                    key: egui::Key::Enter,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        assert_eq!(
            app.search.query, "zzzz",
            "the search runs the text that arrived with Enter, not the empty field before it"
        );
        assert_eq!(app.page(), &Page::Search);
        assert!(app.dialog.is_none());
        app.backend.shutdown();
    }

    /// #3: the immersive branch draws the same overlays as the ordinary
    /// window, from one function, so the palette cannot be missing from full
    /// screen MilkDrop. The branch itself needs MilkDrop, which this build
    /// leaves out, so what is checked is the call inside it.
    ///
    /// The source is split into lines before matching, because a Windows
    /// checkout writes these files with CRLF line endings and a pattern
    /// containing `\n` would match nothing there.
    #[test]
    fn the_palette_is_drawn_where_the_immersive_branch_cannot_skip_it() {
        let source = include_str!("mod.rs").replace("\r\n", "\n");
        let immersive = source
            .find("    if app.immersive() {")
            .expect("ui::show has an immersive branch");
        let branch = &source[immersive..];
        let branch_end = branch
            .find("\n    if titlebar_spans_window")
            .expect("the immersive branch ends before the ordinary window");
        assert!(
            branch[..branch_end].contains("        modals(app, ctx);"),
            "the immersive branch draws the shared overlays before it returns"
        );
        // And the shared function really does draw the palette, once.
        assert_eq!(
            source.matches("    palette::show(app, ctx);\n").count(),
            1,
            "the palette is drawn from exactly one place"
        );
        assert_eq!(
            source.matches("    dialogs::show(app, ctx);\n").count(),
            1,
            "and so is the dialog"
        );
    }

    /// #4: one palette means one dimmed backdrop, not the ordinary dialog's
    /// empty frame underneath it as well.
    #[test]
    fn the_palettes_modal_is_the_only_one_drawn() {
        let (ctx, mut app) = window("palette-one-modal");
        app.dialog = Some(Dialog::Palette);
        for _ in 0..2 {
            frame(&ctx, &mut app, Vec::new());
        }
        // egui records every area it drew. The ordinary dialog builds its
        // modal under `egui::Id::unique("dialog")`, and the palette under its own
        // id, so exactly one of the two may be among them.
        let dialog_area = egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("dialog"));
        let palette_area = egui::LayerId::new(egui::Order::Foreground, state_id());
        let (dialog_drawn, palette_drawn) = ctx.memory(|memory| {
            (
                memory.areas().visible_last_frame(&dialog_area),
                memory.areas().visible_last_frame(&palette_area),
            )
        });
        assert!(
            palette_drawn,
            "the palette's own modal is the one that drew"
        );
        assert!(
            !dialog_drawn,
            "the ordinary dialog's modal must not be drawn for the palette"
        );
        // Esc still closes it, so the palette's own modal carries the close.
        frame(
            &ctx,
            &mut app,
            vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert!(app.dialog.is_none());
        app.backend.shutdown();
    }

    /// #5: the panel's height counts the same headings the drawing loop draws.
    #[test]
    fn the_height_counts_exactly_the_headings_that_are_drawn() {
        let mut app = app("heights");
        let heading = 17.0;
        // Only the search row: no heading, so one row and nothing more.
        let search = matching(&app, "zzzz");
        assert_eq!(search.len(), 1);
        assert_eq!(rows_height(&search, heading), ROW_HEIGHT);
        // One Go to row plus the search row: the Go to heading, then two rows.
        let mut mixed = vec![Row {
            kind: Kind::GoTo,
            label: "Home".into(),
            shown: "Home".into(),
            action: Action::Open(Page::Home),
        }];
        mixed.extend(search.iter().cloned());
        assert_eq!(
            rows_height(&mixed, heading),
            HEADING_SPACE + heading + 2.0 + ROW_HEIGHT + ROW_HEIGHT,
            "Go to does take the air above its heading, and the search row takes none"
        );
        // An unfiltered list: three headings, each with its air.
        let all = matching(&app, "");
        let headings = all
            .iter()
            .enumerate()
            .filter(|(index, _)| starts_group(&all, *index))
            .count();
        assert_eq!(headings, 3, "Go to, Your playlists and Recent searches");
        assert_eq!(
            rows_height(&all, heading),
            all.len() as f32 * ROW_HEIGHT + headings as f32 * (HEADING_SPACE + heading + 2.0)
        );
        app.backend.shutdown();
    }

    /// CodeRabbit's case: text, pointer movement and Enter in one frame. The
    /// rows the pointer landed in are the ones from before the text, so their
    /// index means a different row in the filtered list. Building the list
    /// once, after the field, keeps the index honest.
    #[test]
    fn a_pointer_move_arriving_with_text_cannot_pick_a_stale_row() {
        let (ctx, mut app) = window("palette-stale-index");
        app.dialog = Some(Dialog::Palette);
        for _ in 0..2 {
            frame(&ctx, &mut app, Vec::new());
        }
        // Where "Settings" sits in the unfiltered list: index 3, after Home,
        // Search and Liked Songs. This is the row the pointer is about to move
        // onto, and index 3 means something else once "night" is typed.
        let unfiltered = painted(&ctx, &mut app, Vec::new());
        let settings = unfiltered
            .iter()
            .filter(|(text, _)| text == "Settings")
            .map(|(_, rect)| rect.center())
            .find(|centre| centre.x > 300.0)
            .expect("Settings is drawn in the palette");
        let unfiltered_rows = matching(&app, "");
        assert_eq!(unfiltered_rows[3].shown, "Settings");
        let filtered = matching(&app, "night");
        assert_eq!(
            filtered
                .iter()
                .map(|row| row.shown.as_str())
                .collect::<Vec<_>>(),
            ["Late night focus", "Berlin nights"],
            "the filtered list is two rows, so index 3 is not in it"
        );

        // The pointer settles over Settings, and the frame that draws it there
        // is the one that matters. Then the text and Enter arrive in one frame
        // with the pointer nudged a pixel, so it counts as having moved: the
        // row under it is Settings, whose index 3 is "Berlin nights" once
        // "night" is typed.
        // Park the pointer over Settings and let a frame draw it there.
        frame(&ctx, &mut app, vec![egui::Event::PointerMoved(settings)]);
        frame(&ctx, &mut app, Vec::new());
        // Nudge it so this frame counts as a move, and send text and Enter.
        frame(
            &ctx,
            &mut app,
            vec![
                egui::Event::Text("night".into()),
                egui::Event::PointerMoved(settings + egui::vec2(1.0, 0.0)),
                egui::Event::Key {
                    key: egui::Key::Enter,
                    physical_key: None,
                    repeat: false,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        // The highlight stays at index 0, the first row of the filtered list,
        // so Enter opens "Late night focus". The stale index 3, clamped into
        // the two-row list, would have opened "Berlin nights" instead.
        assert_eq!(
            app.page(),
            &Page::Playlist("pl1".into()),
            "Enter ran the row at index 0 of the filtered list, not a stale index"
        );
        assert!(app.dialog.is_none());
        app.backend.shutdown();
    }

    /// CodeRabbit's stale-hover case, as the decision itself sees it. egui
    /// answers `hovered()` from the previous frame's rectangles by widget id,
    /// so a row whose id survives a filter can report itself hovered on a
    /// frame where it is drawn somewhere else. The rectangle check is what
    /// refuses that, and it also refuses a pointer that is over no row.
    #[test]
    fn a_hover_from_a_previous_frame_cannot_select_a_row_it_is_not_over() {
        let row = egui::Rect::from_min_size(egui::pos2(380.0, 440.0), egui::vec2(520.0, 30.0));
        // A stale id, hovered by egui, with the pointer outside the row's
        // current rectangle (below it, where the row used to be drawn before
        // the list shortened).
        let below = egui::pos2(row.center().x, row.bottom() + 24.0);
        assert!(
            !pointer_chooses(true, true, row, Some(below)),
            "a stale hover must not be adopted from outside the row"
        );
        // A pointer that did not move cannot take the highlight either, even
        // when it is inside the row: that is the keyboard's frame.
        assert!(
            !pointer_chooses(false, true, row, Some(row.center())),
            "a resting pointer must not override the keyboard"
        );
        // The pointer really over the row, and moving, does choose it.
        assert!(
            pointer_chooses(true, true, row, Some(row.center())),
            "a pointer over the row chooses it"
        );
        // No pointer at all never chooses anything.
        assert!(!pointer_chooses(true, true, row, None));
        // And a row egui does not call hovered is not chosen, however the
        // pointer sits: the rect alone is not enough.
        assert!(!pointer_chooses(true, false, row, Some(row.center())));
    }

    /// The same guard end to end in the window: a pointer resting where a row
    /// used to be does not take the highlight after a filter shortens the
    /// list, and Enter runs the first row of the filtered list. This pins the
    /// behaviour; the rectangle check above is what pins the mechanism, since
    /// in the window the moved guard already refuses a resting pointer before
    /// the rectangle is consulted.
    #[test]
    fn a_resting_pointer_never_takes_the_highlight_after_a_filter() {
        let (ctx, mut app) = window("palette-stale-hover-window");
        app.dialog = Some(Dialog::Palette);
        for _ in 0..2 {
            frame(&ctx, &mut app, Vec::new());
        }
        // Rest the pointer on the palette's row 1, "Search".
        let rows = painted(&ctx, &mut app, Vec::new());
        let search = rows
            .iter()
            .filter(|(text, _)| text == "Search")
            .map(|(_, rect)| rect.center())
            .find(|centre| centre.x > 300.0)
            .expect("Search is drawn in the palette");
        frame(&ctx, &mut app, vec![egui::Event::PointerMoved(search)]);
        frame(&ctx, &mut app, Vec::new());
        let state = || {
            ctx.data(|data| data.get_temp::<State>(state_id()))
                .expect("the palette keeps its state")
        };
        // Filter to a shorter list with the pointer left where it was.
        frame(&ctx, &mut app, vec![egui::Event::Text("night".into())]);
        frame(&ctx, &mut app, Vec::new());
        frame(&ctx, &mut app, Vec::new());
        assert_eq!(
            state().selected,
            0,
            "the highlight stays on the first row of the filtered list"
        );
        frame(&ctx, &mut app, key(egui::Key::Enter));
        assert_eq!(
            app.page(),
            &Page::Playlist("pl1".into()),
            "Enter runs the highlighted row, not one the pointer is no longer over"
        );
        app.backend.shutdown();
    }

    /// The primary button going down or coming up at `pos`.
    fn button(pos: egui::Pos2, pressed: bool) -> Vec<egui::Event> {
        vec![egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }]
    }

    /// Moves the pointer to `pos`, lets a frame draw it there, and clicks.
    fn click(ctx: &egui::Context, app: &mut App, pos: egui::Pos2) {
        frame(ctx, app, vec![egui::Event::PointerMoved(pos)]);
        frame(ctx, app, Vec::new());
        frame(ctx, app, button(pos, true));
        frame(ctx, app, button(pos, false));
    }

    /// Where the palette drew this row's name. The sidebar and the page list
    /// the same playlists, some of them behind the palette, so what counts is
    /// text inside the palette's own panel that starts where its rows start,
    /// at the panel's leading edge.
    fn row_text(app: &App, painted: &[(String, egui::Rect)], name: &str) -> Option<egui::Rect> {
        let panel = app.dialog_rect.expect("the palette drew itself");
        painted
            .iter()
            .rfind(|(text, rect)| {
                text == name && panel.contains_rect(*rect) && rect.left() - panel.left() < 32.0
            })
            .map(|(_, rect)| *rect)
    }

    /// Hovering a row takes the highlight and nothing else. When it also
    /// scrolled the list to centre that row, the list moved under a still
    /// pointer, and the click that followed landed on a different row.
    #[test]
    fn hovering_a_row_does_not_scroll_the_list_from_under_the_pointer() {
        let (ctx, mut app) = window("palette-hover-scroll");
        // Enough playlists that the rows overflow the room they are given.
        let mut playlists = app.library.playlists.get().cloned().unwrap_or_default();
        playlists.extend((0..30).map(|index| crate::api::models::Playlist {
            id: format!("more{index}"),
            name: format!("Overflow {index:02}"),
            ..Default::default()
        }));
        app.library.playlists = crate::model::Loadable::Loaded(playlists);
        app.dialog = Some(Dialog::Palette);
        for _ in 0..2 {
            frame(&ctx, &mut app, Vec::new());
        }
        let before = painted(&ctx, &mut app, Vec::new());
        let rows = matching(&app, "");
        let panel = app.dialog_rect.expect("the palette drew itself");
        assert!(
            rows_height(&rows, 17.0) > panel.height(),
            "the list is longer than the palette, so it scrolls"
        );
        // The lowest row drawn whole: far from the middle of the list, so
        // centring it would move every row.
        let (index, rect) = rows
            .iter()
            .enumerate()
            .filter_map(|(index, row)| {
                row_text(&app, &before, &row.shown)
                    .filter(|rect| panel.shrink(12.0).contains_rect(*rect))
                    .map(|rect| (index, rect))
            })
            .last()
            .expect("the palette draws rows");
        assert!(
            index > 8 && index + 1 < rows.len(),
            "row {index} is a playlist with more rows below it"
        );
        let name = rows[index].shown.clone();
        let pointer = rect.center();
        // Two moves: the first only tells egui where the pointer is, and the
        // second is the one that counts as moving onto the row.
        let beside = pointer - egui::vec2(1.0, 0.0);
        frame(&ctx, &mut app, vec![egui::Event::PointerMoved(beside)]);
        frame(&ctx, &mut app, vec![egui::Event::PointerMoved(pointer)]);
        // Long enough for an animated scroll to have finished.
        for _ in 0..30 {
            frame(&ctx, &mut app, Vec::new());
        }
        assert_eq!(
            ctx.data(|data| data.get_temp::<State>(state_id()))
                .expect("the palette keeps its state")
                .selected,
            index,
            "the pointer took the highlight"
        );
        let after = painted(&ctx, &mut app, Vec::new());
        assert_eq!(
            row_text(&app, &after, &name),
            Some(rect),
            "{name} stays where it was under the pointer"
        );
        frame(&ctx, &mut app, button(pointer, true));
        frame(&ctx, &mut app, button(pointer, false));
        let Action::Open(page) = &rows[index].action else {
            panic!("{name} opens a playlist");
        };
        assert_eq!(app.page(), page, "the click opens the row it was over");
        assert!(app.dialog.is_none());
        app.backend.shutdown();
    }

    /// A search run from the palette opens the Search page, so it leaves full
    /// screen lyrics as opening any other page does. Staying there left the
    /// results behind the lyrics.
    #[test]
    fn a_search_from_the_palette_leaves_full_screen_lyrics() {
        // A recent search, reached by Up from the first row, which wraps to
        // the last.
        let (ctx, mut app) = window("palette-lyrics-recent");
        app.lyrics_fullscreen = Some(false);
        app.dialog = Some(Dialog::Palette);
        for _ in 0..2 {
            frame(&ctx, &mut app, Vec::new());
        }
        let rows = matching(&app, "");
        let last = rows.last().expect("the palette has rows");
        assert_eq!(last.kind, Kind::RecentSearch);
        frame(&ctx, &mut app, key(egui::Key::ArrowUp));
        frame(&ctx, &mut app, key(egui::Key::Enter));
        assert_eq!(app.search.query, last.shown, "the recent search ran");
        assert!(
            app.lyrics_fullscreen.is_none(),
            "a recent search leaves full screen lyrics"
        );
        assert_eq!(app.page(), &Page::Search);
        assert!(app.dialog.is_none());
        app.backend.shutdown();

        // The fallback row, for text nothing matched.
        let (ctx, mut app) = window("palette-lyrics-fallback");
        app.lyrics_fullscreen = Some(false);
        app.dialog = Some(Dialog::Palette);
        for _ in 0..2 {
            frame(&ctx, &mut app, Vec::new());
        }
        frame(&ctx, &mut app, vec![egui::Event::Text("zzzz".into())]);
        frame(&ctx, &mut app, key(egui::Key::Enter));
        assert_eq!(app.search.query, "zzzz", "the fallback search ran");
        assert!(
            app.lyrics_fullscreen.is_none(),
            "the fallback search leaves full screen lyrics"
        );
        assert_eq!(app.page(), &Page::Search);
        assert!(app.dialog.is_none());
        app.backend.shutdown();
    }

    #[test]
    fn clicking_a_row_closes_the_palette_and_runs_it() {
        let (ctx, mut app) = window("palette-click-row");
        app.dialog = Some(Dialog::Palette);
        for _ in 0..2 {
            frame(&ctx, &mut app, Vec::new());
        }
        let rows = painted(&ctx, &mut app, Vec::new());
        let row = row_text(&app, &rows, "Late night focus").expect("the playlist's row is drawn");
        click(&ctx, &mut app, row.center());
        assert_eq!(
            app.page(),
            &Page::Playlist("pl1".into()),
            "the click runs the row it landed on"
        );
        assert!(app.dialog.is_none(), "and the palette closes");
        app.backend.shutdown();
    }

    #[test]
    fn clicking_the_dimmed_page_closes_the_palette() {
        let (ctx, mut app) = window("palette-click-outside");
        app.dialog = Some(Dialog::Palette);
        for _ in 0..3 {
            frame(&ctx, &mut app, Vec::new());
        }
        let page = app.page().clone();
        let outside = egui::pos2(24.0, 776.0);
        assert!(
            !app.dialog_rect
                .expect("the palette drew itself")
                .contains(outside),
            "the click is on the dimmed page, not the palette"
        );
        click(&ctx, &mut app, outside);
        assert!(app.dialog.is_none(), "the palette closes");
        assert_eq!(app.page(), &page, "and nothing behind it took the click");
        app.backend.shutdown();
    }

    /// Opened from the search field, the palette takes the keyboard without
    /// the field losing its text to egui's own Ctrl+K, and Esc gives it back.
    #[test]
    fn closing_the_palette_returns_the_keyboard_to_where_it_was() {
        let (ctx, mut app) = window("palette-focus");
        app.apply(Action::FocusSearch, &ctx);
        for _ in 0..3 {
            frame(&ctx, &mut app, Vec::new());
        }
        let search = ctx.memory(|memory| memory.focused());
        assert!(search.is_some(), "the search field holds the keyboard");
        frame(&ctx, &mut app, vec![egui::Event::Text("ambient".into())]);
        frame(&ctx, &mut app, key(egui::Key::Home));
        assert_eq!(app.search.query, "ambient");

        let mut press = key(egui::Key::K);
        if let egui::Event::Key { modifiers, .. } = &mut press[0] {
            *modifiers = egui::Modifiers::CTRL | egui::Modifiers::COMMAND;
        }
        frame(&ctx, &mut app, press);
        for _ in 0..2 {
            frame(&ctx, &mut app, Vec::new());
        }
        assert!(matches!(app.dialog, Some(Dialog::Palette)));
        assert!(ctx.memory(|memory| memory.has_focus(field_id())));

        frame(&ctx, &mut app, key(egui::Key::Escape));
        for _ in 0..3 {
            frame(&ctx, &mut app, Vec::new());
        }
        assert!(app.dialog.is_none());
        assert_eq!(ctx.memory(|memory| memory.focused()), search);
        assert_eq!(app.search.query, "ambient", "the field keeps its text");
        app.backend.shutdown();
    }

    /// The palette is narrower than a narrow window and no taller than a short
    /// one, in light and in dark.
    #[test]
    fn the_palette_fits_narrow_and_short_windows() {
        for (width, height) in [(400.0, 360.0), (360.0, 500.0)] {
            for light in [false, true] {
                let (ctx, mut app) = window("palette-small-window");
                if light {
                    app.settings.theme = crate::settings::ThemeChoice::Light;
                    app.actions.push(Action::SettingsChanged);
                }
                app.dialog = Some(Dialog::Palette);
                for _ in 0..3 {
                    painted_in(&ctx, &mut app, egui::vec2(width, height), Vec::new());
                }
                let rect = app.dialog_rect.expect("the palette drew itself");
                assert!(
                    rect.left() >= 0.0 && rect.top() >= 0.0,
                    "{rect:?} starts inside a {width}x{height} window"
                );
                assert!(
                    rect.right() <= width && rect.bottom() <= height,
                    "{rect:?} ends inside a {width}x{height} window"
                );
                app.backend.shutdown();
            }
        }
    }

    /// The palette's key through the whole window: it leaves a dialog that is
    /// open alone, and opens nothing over the sign-in screen.
    #[test]
    fn the_shortcut_opens_nothing_over_a_dialog_or_the_sign_in_screen() {
        let command_k = || {
            vec![egui::Event::Key {
                key: egui::Key::K,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::COMMAND,
            }]
        };
        let (ctx, mut app) = window("palette-over-dialog");
        let edit = Dialog::EditPlaylist {
            id: "pl1".into(),
            name: "Late night focus".into(),
            description: String::new(),
            public: Some(false),
            cover: Default::default(),
        };
        app.dialog = Some(edit);
        for _ in 0..2 {
            frame(&ctx, &mut app, Vec::new());
        }
        frame(&ctx, &mut app, command_k());
        frame(&ctx, &mut app, Vec::new());
        assert!(
            matches!(&app.dialog, Some(Dialog::EditPlaylist { id, .. }) if id == "pl1"),
            "the playlist being edited keeps its dialog"
        );
        app.backend.shutdown();

        let (ctx, mut app) = window("palette-signed-out");
        app.user = None;
        frame(&ctx, &mut app, Vec::new());
        frame(&ctx, &mut app, command_k());
        frame(&ctx, &mut app, Vec::new());
        assert!(
            app.dialog.is_none(),
            "nothing opens over the sign-in screen"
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
