//! Playlist, album, artist and podcast rooms: the artwork melting into a
//! page of its own colour, and the tracks beside it.

use std::sync::Arc;

use egui::{Align, Color32, Layout, Rect, UiBuilder, pos2, vec2};

use crate::api::models::{Album, PlayableItem, Playlist, pick_image};
use crate::app::App;
use crate::model::{
    Action, DragTrack, Loadable, Page, PagedList, RowContext, SortColumn, TableSort,
};
use crate::theme::{self, Icon};
use crate::util;

use super::widgets::{self, Melt, TrackRow};

pub struct Hero<'a> {
    pub image: Option<&'a str>,
    pub kind: &'a str,
    pub title: &'a str,
    pub description: Option<String>,
    pub byline: Vec<(String, Option<Page>)>,
}

/// Below this a room stacks its artwork over the list.
const SPLIT_WIDTH: f32 = 860.0;
const SPLIT_HEIGHT: f32 = 560.0;
/// Room left under every list for the floating player.
pub const PLAYER_CLEARANCE: f32 = 108.0;
const TITLE_SIZE: f32 = 60.0;

/// The colour a collection, artist or podcast page is set in, washing in
/// once its artwork's is known. Pages without one answer nothing.
pub fn room_hue(app: &mut App, ctx: &egui::Context, page: &Page) -> Option<Color32> {
    let mut named = None;
    let images = match page {
        Page::LikedSongs => return Some(theme::SIGNATURE),
        Page::Queue => return Some(app.playing_hue()),
        Page::TopSongs => app
            .home
            .top_songs
            .get()
            .and_then(|tracks| tracks.first()?.album.as_ref())
            .map(|album| album.images.clone()),
        Page::Playlist(id) => {
            let loaded = app
                .playlist_pages
                .get(id)
                .and_then(|page| page.playlist.get());
            let listed = app
                .library
                .playlists
                .get()
                .and_then(|list| list.iter().find(|playlist| playlist.id == *id));
            loaded.or(listed).map(|playlist| {
                named = Some(playlist.name.clone());
                playlist.images.clone()
            })
        }
        Page::Album(id) => app
            .album_pages
            .get(id)
            .and_then(|page| page.album.get())
            .map(|album| album.images.clone()),
        Page::Artist(id) => app
            .artist_pages
            .get(id)
            .and_then(|page| page.artist.get())
            .map(|artist| artist.images.clone()),
        Page::Show(id) => app
            .show_pages
            .get(id)
            .and_then(|page| page.show.get())
            .map(|show| show.images.clone()),
        _ => return None,
    };
    let hue = match &images {
        Some(images) => {
            let name = named.unwrap_or_else(|| page.encode());
            widgets::hue_of(app, pick_image(images, 300), &name)
        }
        None => Color32::from_gray(90),
    };
    let id = egui::Id::new(("room-hue", page.encode()));
    Some(theme::ease_color(ctx, id, hue))
}

/// A room. Where the window allows, the artwork bleeds off its top left
/// corner and the title stands at its foot, with the list scrolling beside
/// them; a small window stacks the two and scrolls them together.
pub fn room(
    app: &mut App,
    ui: &mut egui::Ui,
    page: &Page,
    hero: Hero<'_>,
    actions: impl FnOnce(&mut App, &mut egui::Ui),
    list: impl FnOnce(&mut App, &mut egui::Ui),
) {
    let rect = ui.max_rect();
    let top = super::content_top(ui.ctx());
    let ground = app.palette.window;
    let split = rect.width() >= SPLIT_WIDTH && rect.height() >= SPLIT_HEIGHT;
    let (list_left, list_right) = if split {
        let width = (rect.width() * 0.42).clamp(360.0, 640.0);
        let field = Rect::from_min_size(rect.min, vec2(width, rect.height()));
        beside(app, ui, field, hero, actions);
        (field.right() + 12.0, rect.right() - 28.0)
    } else {
        let side = widgets::page_side(rect.width());
        stacked(app, ui, page, hero, side, actions, list);
        return;
    };
    let column = Rect::from_min_max(pos2(list_left - 12.0, rect.top()), rect.max);
    let mut child = ui.new_child(
        UiBuilder::new()
            .id_salt("room-list")
            .max_rect(column)
            .layout(Layout::top_down(Align::Min)),
    );
    let scroll = egui::ScrollArea::vertical()
        .id_salt(("page", page.encode()))
        .auto_shrink([false, false])
        .show(&mut child, |ui| {
            ui.add_space(top + 6.0);
            inset(ui, 12.0, list_right - list_left, |ui| list(app, ui));
            ui.add_space(PLAYER_CLEARANCE);
        });
    super::scroll_edge(ui, column, ground, scroll.state.offset.y);
    super::list_foot(ui, column, ground);
}

/// Lays `add` out `left` points in, `width` wide.
fn inset(ui: &mut egui::Ui, left: f32, width: f32, add: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.add_space(left);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            ui.set_width(width.max(0.0));
            add(ui);
        });
    });
}

fn stacked(
    app: &mut App,
    ui: &mut egui::Ui,
    page: &Page,
    hero: Hero<'_>,
    side: f32,
    actions: impl FnOnce(&mut App, &mut egui::Ui),
    list: impl FnOnce(&mut App, &mut egui::Ui),
) {
    let rect = ui.max_rect();
    let top = super::content_top(ui.ctx());
    let palette = app.palette;
    let scroll = egui::ScrollArea::vertical()
        .id_salt(("page", page.encode()))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // leave at least one whole track above the player.
            let short = rect.height() < 600.0;
            let height = top + if short { 104.0 } else { 196.0 };
            let origin = ui.cursor().min;
            let band = Rect::from_min_size(origin, vec2(rect.width(), height));
            ui.allocate_rect(band, egui::Sense::hover());
            let narrow = rect.width() < 520.0;
            let art = Rect::from_min_size(
                band.min,
                vec2(if narrow { band.width() } else { height * 1.15 }, height),
            );
            artwork(ui, &palette, &hero, art, band, 0.42, !narrow);
            let left = if narrow {
                band.left() + side
            } else {
                art.left() + art.width() * 0.84
            };
            let words = Rect::from_min_max(
                pos2(left, band.top() + top),
                pos2(band.right() - side, band.bottom() - 6.0),
            );
            let size = if short { 32.0 } else { 46.0 };
            let rows = if short { 1 } else { 2 };
            title_block(app, ui, &hero, words, size, rows, if short { 0 } else { 2 });
            ui.add_space(8.0);
            inset(ui, side, rect.width() - side * 2.0, |ui| {
                actions(app, ui);
                ui.add_space(if short { 2.0 } else { 14.0 });
                list(app, ui);
            });
            ui.add_space(PLAYER_CLEARANCE);
        });
    super::scroll_edge(ui, rect, palette.window, scroll.state.offset.y);
    super::list_foot(ui, rect, palette.window);
}

/// Where a sheet stands to its left the artwork has no window edge to run
/// off, so it dissolves on that side too.
fn melt_from_sheet(ui: &egui::Ui, art: Rect, ground: Color32) {
    if art.left() > ui.ctx().content_rect().left() + 1.0 {
        let edge = art.with_max_x(art.left() + 72.0);
        widgets::paint_melt(ui.painter(), edge, ground, Melt::Left);
    }
}

/// The artwork off the page's own corner, dissolving into its colour below
/// and, where something stands beside it, to the right. Without artwork the
/// room gets its own print over the whole of `field`.
fn artwork(
    ui: &egui::Ui,
    palette: &theme::Palette,
    hero: &Hero<'_>,
    art: Rect,
    field: Rect,
    melt_from: f32,
    beside: bool,
) {
    let painter = ui.painter();
    if !widgets::paint_art(ui, hero.image, art, egui::CornerRadius::ZERO, 1.0) {
        theme::paint_print(
            painter,
            field,
            0.0,
            hero.title,
            palette.print_ink(),
            13.0,
            |x, y| (1.35 - y * 1.2) * (1.0 - x * x),
        );
        return;
    }
    melt_from_sheet(ui, art, palette.window);
    let mut foot = art;
    foot.min.y += art.height() * melt_from;
    foot.max.y += 0.5;
    widgets::paint_melt(painter, foot, palette.window, Melt::Down);
    if beside {
        let mut edge = art;
        edge.min.x += art.width() * 0.5;
        edge.max.x += 0.5;
        widgets::paint_melt(painter, edge, palette.window, Melt::Right);
    }
}

/// The left of a wide room: artwork, title, credits, and actions.
fn beside(
    app: &mut App,
    ui: &mut egui::Ui,
    field: Rect,
    hero: Hero<'_>,
    actions: impl FnOnce(&mut App, &mut egui::Ui),
) {
    let palette = app.palette;
    let left = field.left() + widgets::PAGE_PADDING;
    let right = field.right() - 20.0;
    let buttons = Rect::from_min_max(
        pos2(left, field.bottom() - PLAYER_CLEARANCE - 44.0),
        pos2(right, field.bottom() - PLAYER_CLEARANCE),
    );
    let words = Rect::from_min_max(
        pos2(left, field.top() + super::content_top(ui.ctx())),
        pos2(right, buttons.top() - 22.0),
    );
    // measure the words first, so the artwork can end where they begin.
    let title = fit_title(
        ui.painter(),
        hero.title,
        palette.accent,
        words.width(),
        TITLE_SIZE,
        2,
    );
    let title_top = words.bottom() - block_height(ui, app, &hero, &title, words.width(), 2);
    let art_width = field.width() + 36.0;
    let art = Rect::from_min_size(
        field.min,
        vec2(
            art_width,
            (title_top + title.size().y * 0.7 - field.top()).min(art_width * 1.2),
        ),
    );
    artwork(ui, &palette, &hero, art, field, 0.38, true);
    title_block(app, ui, &hero, words, TITLE_SIZE, 2, 2);
    let mut controls = ui.new_child(
        UiBuilder::new()
            .id_salt("room-actions")
            .max_rect(buttons)
            .layout(Layout::left_to_right(Align::Center)),
    );
    actions(app, &mut controls);
}

/// The title at the largest size that keeps it to `rows` lines without
/// breaking inside a word.
fn fit_title(
    painter: &egui::Painter,
    title: &str,
    ink: Color32,
    width: f32,
    from: f32,
    rows: usize,
) -> Arc<egui::Galley> {
    let longest = title
        .split_whitespace()
        .max_by_key(|word| word.chars().count())
        .unwrap_or("");
    let mut size = from;
    while size > 26.0 {
        let whole = |text: &str, rows: usize, width: f32| {
            theme::title_galley_bold(painter, text, size, ink, width, rows)
        };
        if whole(longest, 1, f32::INFINITY).size().x <= width
            && whole(title, usize::MAX, width).rows.len() <= rows
        {
            break;
        }
        size -= 2.0;
    }
    if crate::bidi::is_rtl(title) {
        return theme::title_galley(painter, title, size, ink, width, rows);
    }
    theme::title_galley_bold(painter, title, size, ink, width, rows)
}

fn description(
    ui: &egui::Ui,
    app: &App,
    hero: &Hero<'_>,
    width: f32,
    rows: usize,
) -> Option<Arc<egui::Galley>> {
    let text = hero
        .description
        .as_deref()
        .filter(|text| !text.is_empty())?;
    (rows > 0).then(|| {
        let font = theme::regular(14.5);
        widgets::ellipsized(ui, text, font, app.palette.secondary, width, rows)
    })
}

fn block_height(
    ui: &egui::Ui,
    app: &App,
    hero: &Hero<'_>,
    title: &egui::Galley,
    width: f32,
    rows: usize,
) -> f32 {
    let about = description(ui, app, hero, width, rows);
    title.size().y + 8.0 + 22.0 + about.map_or(0.0, |galley| galley.size().y + 8.0)
}

/// Title, credits, and a line or two about it, standing on the foot of
/// `rect`.
fn title_block(
    app: &mut App,
    ui: &mut egui::Ui,
    hero: &Hero<'_>,
    rect: Rect,
    size: f32,
    title_rows: usize,
    about_rows: usize,
) {
    let palette = app.palette;
    let width = rect.width();
    let title = fit_title(
        ui.painter(),
        hero.title,
        palette.accent,
        width,
        size,
        title_rows,
    );
    let mut y = rect.bottom() - block_height(ui, app, hero, &title, width, about_rows);
    let line = Rect::from_min_size(pos2(rect.left() - 2.0, y), vec2(width, title.size().y));
    y = line.bottom() + 8.0;
    ui.painter()
        .galley(crate::bidi::galley_pos(line, &title), title, palette.accent);
    let mut row = ui.new_child(
        UiBuilder::new()
            .id_salt("credits")
            .max_rect(Rect::from_min_size(pos2(rect.left(), y), vec2(width, 22.0)))
            .layout(Layout::left_to_right(Align::Center)),
    );
    credits(app, &mut row, hero);
    y += 22.0 + 8.0;
    if let Some(about) = description(ui, app, hero, width, about_rows) {
        let line = Rect::from_min_size(pos2(rect.left(), y), vec2(width, about.size().y));
        ui.painter().galley(
            crate::bidi::galley_pos(line, &about),
            about,
            palette.secondary,
        );
        ui.interact(line, ui.id().with("about"), egui::Sense::hover())
            .on_hover_text(hero.description.as_deref().unwrap_or_default());
    }
}

/// What it is and who made it, on one line; the linked names open their
/// pages.
fn credits(app: &mut App, ui: &mut egui::Ui, hero: &Hero<'_>) {
    let palette = app.palette;
    ui.spacing_mut().item_spacing.x = 6.0;
    let kind = [(hero.kind.to_string(), None)];
    for (index, (text, page)) in kind.iter().chain(&hero.byline).enumerate() {
        if text.is_empty() {
            continue;
        }
        if index > 0 {
            if ui.available_width() < 48.0 {
                break;
            }
            theme::text(ui, "·", theme::medium(14.5), palette.dim);
        }
        if let Some(page) = page {
            if theme::link(ui, text, theme::semibold(14.5), palette.text).clicked() {
                app.actions.push(Action::Open(page.clone()));
            }
        } else {
            theme::text(ui, text, theme::medium(14.5), palette.secondary);
        }
    }
}

/// The line over a list: what is in it, and how to look through it.
fn list_head(
    app: &mut App,
    ui: &mut egui::Ui,
    page: &Page,
    name: &str,
    summary: &str,
    sorts: &[(SortColumn, &str)],
    filter: Option<&mut String>,
) {
    let palette = app.palette;
    let row = vec2(ui.available_width(), 38.0);
    ui.allocate_ui_with_layout(row, Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        if let Some(text) = filter {
            let id = egui::Id::new(("collection-filter", name));
            let width = (ui.available_width() * 0.4).clamp(120.0, 200.0);
            widgets::search_field(ui, &palette, id, text, "Filter", width);
        }
        let sort = app.table_sorts.get(page).copied();
        if let Some(column) = widgets::sort_menu(ui, &palette, sorts, sort) {
            choose_sort(app, page, column);
        }
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ui.add_space(10.0);
            // a tight row keeps the count and lets the running time go.
            let tight = ui.available_width() < 190.0;
            let count = summary.split(',').next().filter(|_| tight);
            let summary = count.unwrap_or(summary);
            theme::text(ui, summary, theme::medium(14.0), palette.secondary);
        });
    });
    ui.add_space(8.0);
}

/// Ascending, descending, back to the list's own order.
pub(super) fn choose_sort(app: &mut App, page: &Page, column: SortColumn) {
    let next = match app.table_sorts.get(page) {
        Some(sort) if sort.column == column && sort.ascending => Some(TableSort {
            column,
            ascending: false,
        }),
        Some(sort) if sort.column == column => None,
        // the index stands for the list's own order: from any other sort it
        // returns there rather than layering a sort of its own.
        Some(_) if column == SortColumn::Index => None,
        // ascending by it would change nothing, so the first choice of it
        // reverses instead.
        _ => Some(TableSort {
            column,
            ascending: column != SortColumn::Index,
        }),
    };
    match next {
        Some(sort) => {
            app.table_sorts.insert(page.clone(), sort);
            // a sort covers the whole list, so the rest must load.
            app.actions.push(Action::LoadMore(page.clone()));
        }
        None => {
            app.table_sorts.remove(page);
        }
    }
    app.note_session_change();
}

struct Actions<'a> {
    play_uri: Option<String>,
    items: &'a [TableItem],
    saved: Option<(String, bool)>,
    owned_playlist: Option<&'a Playlist>,
    name: &'a str,
}

// calculate the list only on click, not on every frame of a sorted playlist.
fn play_collection(app: &mut App, uri: &str, items: &[TableItem], filter: &str, shuffle: bool) {
    let sort = app.table_sorts.get(app.page()).copied();
    if let Some(action) = collection_action(uri, items, filter, sort, shuffle) {
        app.actions.push(action);
    } else {
        app.toast("No matching tracks to play");
    }
}

fn collection_action(
    uri: &str,
    items: &[TableItem],
    filter: &str,
    sort: Option<TableSort>,
    shuffle: bool,
) -> Option<Action> {
    let needle = filter.trim().to_lowercase();
    let view = (sort.is_some() || !needle.is_empty()).then(|| {
        let indices = view_indices(items, &needle, sort);
        view_uris(items, &indices)
    });
    if view.as_ref().is_some_and(Vec::is_empty) {
        return None;
    }
    let uri = uri.to_owned();
    Some(if shuffle {
        Action::ShufflePlay { uri, view }
    } else if let Some(uris) = view {
        Action::PlayFromRow {
            context: RowContext::View {
                uris,
                context_uri: uri,
                editable_playlist: None,
            },
            uri: String::new(),
            index: 0,
        }
    } else {
        Action::PlayContext {
            uri,
            offset_uri: None,
            offset_index: None,
        }
    })
}

fn actions_row(app: &mut App, ui: &mut egui::Ui, actions: Actions<'_>, query: &str) {
    let palette = app.palette;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        if let Some(uri) = &actions.play_uri {
            let needle = query.trim().to_lowercase();
            let context_here = app.playing_context_uri().as_deref() == Some(uri.as_str())
                && (needle.is_empty()
                    || app
                        .now_playing_item()
                        .is_some_and(|item| matches_filter(&item, &needle)));
            let now_playing_here = context_here && app.believed_playing();
            let (icon, label) = if now_playing_here {
                (Icon::PauseFilled, "Pause")
            } else if context_here {
                (Icon::PlayFilled, "Resume")
            } else {
                (Icon::PlayFilled, "Play")
            };
            if app.play_pending(uri) {
                theme::circle_spinner(ui, 44.0, palette.text, palette.on_text(), "Starting…");
            } else if theme::ink_pill(ui, &palette, icon, label).clicked() {
                // the context this page belongs to resumes where it was, paused
                // or playing; only another context starts over.
                if context_here {
                    app.actions.push(Action::TogglePlay);
                } else {
                    play_collection(app, uri, actions.items, query, false);
                }
            }
            let shuffling_here = context_here && app.playing_context_shuffle();
            let tip = if shuffling_here {
                "Shuffle off"
            } else if context_here {
                "Shuffle"
            } else {
                "Shuffle play"
            };
            let ink = if shuffling_here {
                palette.accent
            } else {
                palette.secondary
            };
            let shuffle = theme::round_icon(ui, &palette, Icon::Shuffle, ink, tip);
            if shuffle.clicked() {
                if context_here {
                    app.actions.push(Action::SetShuffle(!shuffling_here));
                } else {
                    play_collection(app, uri, actions.items, query, true);
                }
            }
        }
        if let Some((uri, saved)) = &actions.saved {
            let (icon, tooltip, color) = if *saved {
                (
                    Icon::CircleCheck,
                    "Remove from Your Library",
                    palette.accent,
                )
            } else {
                (Icon::CirclePlus, "Save to Your Library", palette.secondary)
            };
            if theme::round_icon(ui, &palette, icon, color, tooltip).clicked() {
                app.actions.push(Action::ToggleSaved(uri.clone()));
            }
        }
        if let Some(uri) = &actions.play_uri {
            let more = theme::round_icon(ui, &palette, Icon::Ellipsis, palette.secondary, "More");
            egui::Popup::menu(&more)
                .frame(widgets::menu_frame(&palette))
                .show(|ui| {
                    widgets::context_menu_items(ui, app, uri, actions.name, actions.owned_playlist)
                });
        }
    });
}

/// One table row's data: the item, when it was added, who added it.
pub type TableItem = (PlayableItem, Option<String>, Option<String>);

/// A track table with virtualised rows and paging.
pub struct Table<'a> {
    pub items: &'a [TableItem],
    pub context: RowContext,
    pub show_album: bool,
    pub show_cover: bool,
    pub show_added: bool,
    pub show_added_by: bool,
    pub page: Page,
    pub loading: bool,
    pub error: Option<&'a str>,
    pub can_load_more: bool,
    pub filter: &'a str,
}

impl Table<'_> {
    /// What this list can be sorted by. `own` names its own order.
    fn sorts(&self, own: &'static str) -> Vec<(SortColumn, &'static str)> {
        [
            (true, SortColumn::Index, own),
            (true, SortColumn::Title, "Title"),
            (self.show_album, SortColumn::Album, "Album"),
            (self.show_added, SortColumn::Added, "Date added"),
            (self.show_added_by, SortColumn::AddedBy, "Added by"),
            (true, SortColumn::Duration, "Length"),
        ]
        .into_iter()
        .filter_map(|(shown, column, label)| shown.then_some((column, label)))
        .collect()
    }
}

pub fn table(app: &mut App, ui: &mut egui::Ui, table: Table<'_>) {
    let palette = app.palette;
    let needle = table.filter.trim().to_lowercase();
    let sort = app.table_sorts.get(&table.page).copied();
    let visible = view_indices(table.items, &needle, sort);

    let thin = app.settings.tracklist_compact;
    let show_cover = !thin && table.show_cover;
    let row_height = if thin {
        theme::THIN_ROW_HEIGHT
    } else {
        theme::ROW_HEIGHT
    };

    let custom_order = sort.is_some() || !needle.is_empty();
    let context = if custom_order {
        let uris = view_uris(table.items, &visible);
        match &table.context {
            RowContext::Context {
                uri,
                editable_playlist,
            } => RowContext::View {
                uris,
                context_uri: uri.clone(),
                editable_playlist: editable_playlist.clone(),
            },
            _ => RowContext::Uris(uris),
        }
    } else {
        table.context.clone()
    };
    // Dragging a row within an owned playlist moves it, but only while
    // the rows on screen sit at their server positions: no sort and no
    // filter, the same rule the menu's move items live by.
    let move_playlist = (sort.is_none() && needle.is_empty())
        .then(|| match &table.context {
            RowContext::Context {
                editable_playlist: Some(id),
                ..
            } => Some(id.clone()),
            _ => None,
        })
        .flatten();
    // While one of this table's own rows is in hand, the slot nearest the
    // pointer: neighbours shift before that row draws, so the spot cannot
    // be discovered row by row, but the fixed row height makes it
    // arithmetic even through the virtualised rows.
    let list_top = ui.cursor().top();
    let move_slot = move_playlist.as_ref().and_then(|playlist_id| {
        let track = egui::DragAndDrop::payload::<DragTrack>(ui.ctx())?;
        let (origin, _) = track.from.as_ref()?;
        if origin != playlist_id {
            return None;
        }
        let pos = ui
            .ctx()
            .pointer_latest_pos()
            .filter(|pos| ui.clip_rect().contains(*pos))?;
        let row = (pos.y - list_top) / row_height;
        (row >= 0.0 && row <= visible.len() as f32)
            .then(|| (row.round() as usize).min(visible.len()))
    });
    widgets::virtual_rows(ui, visible.len(), row_height, |ui, row| {
        let index = visible[row];
        let (item, added_at, added_by) = &table.items[index];
        // Neighbours part at the slot the dragged row would land in, the
        // same eased few pixels the sidebar uses, and ease back after.
        let shift = ui.ctx().animate_value_with_time(
            ui.id().with(("table-move-shift", row)),
            match move_slot {
                Some(slot) if row < slot => -4.0,
                Some(_) => 4.0,
                None => 0.0,
            },
            0.12,
        );
        widgets::track_row(
            ui,
            app,
            TrackRow {
                index: row,
                number: Some(row + 1),
                item,
                context: &context,
                show_cover,
                show_album: table.show_album,
                added_at: added_at.as_deref(),
                added_by: added_by.as_deref(),
                show_added_by: table.show_added_by,
                compact: false,
                thin,
                shift,
            },
        );
    });
    if let Some(slot) = move_slot {
        // A line in the gap the rows opened, so the eye lands where the
        // row will.
        let y = list_top + slot as f32 * row_height;
        ui.painter().hline(
            ui.max_rect().x_range().shrink(8.0),
            y,
            egui::Stroke::new(2.0, palette.accent),
        );
        // Gated on this table's own payload: taking a payload of the
        // wrong type, or another list's row, would silently discard it.
        if ui.input(|input| input.pointer.any_released())
            && let Some(track) = egui::DragAndDrop::take_payload::<DragTrack>(ui.ctx())
            && let Some((playlist_id, from)) = track.from.clone()
        {
            let to = slot as u32;
            // The slot is Spotify's insert_before, exactly what the
            // action's handler sends; a row dropped back on its own
            // edges moves nothing.
            if to != from && to != from + 1 {
                app.actions.push(Action::MoveInPlaylist {
                    playlist_id,
                    from,
                    to,
                });
            }
        }
    }
    if table.loading {
        ui.add_space(8.0);
        widgets::loading_row(ui, &palette);
    }
    if let Some(error) = table.error {
        ui.add_space(8.0);
        widgets::error_row(ui, app, error, Some(table.page.clone()));
    }
    if table.items.is_empty() && !table.loading && table.error.is_none() {
        widgets::empty_state(
            ui,
            &palette,
            Icon::Music,
            "Nothing here yet",
            "Songs you add will show up here.",
        );
    } else if visible.is_empty() && !needle.is_empty() && !table.loading && table.error.is_none() {
        if table.can_load_more {
            app.actions.push(Action::LoadMore(table.page));
        } else {
            widgets::empty_state(
                ui,
                &palette,
                Icon::Search,
                "No matching songs",
                "Try another title, artist, or album.",
            );
        }
    } else {
        widgets::load_more_when_near_end(
            ui,
            app,
            table.page,
            table.can_load_more && !table.loading,
        );
    }
}

fn matches_filter(item: &PlayableItem, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    let haystack = match item {
        PlayableItem::Track(track) => format!(
            "{} {} {}",
            track.name,
            track.artist_names(),
            track
                .album
                .as_ref()
                .map(|album| album.name.as_str())
                .unwrap_or("")
        ),
        PlayableItem::Episode(episode) => episode.name.clone(),
    };
    haystack.to_lowercase().contains(needle)
}

fn view_uris(items: &[TableItem], indices: &[usize]) -> Vec<String> {
    indices
        .iter()
        .map(|&index| items[index].0.uri().to_owned())
        .collect()
}

/// The indices of `items` as a view presents them: filtered by `needle`
/// (already lowercased), then ordered by `sort`.
fn view_indices(items: &[TableItem], needle: &str, sort: Option<TableSort>) -> Vec<usize> {
    let mut visible: Vec<usize> = items
        .iter()
        .enumerate()
        .filter(|(_, (item, _, _))| matches_filter(item, needle))
        .map(|(index, _)| index)
        .collect();
    if let Some(sort) = sort {
        let album_of = |item: &PlayableItem| match item {
            PlayableItem::Track(track) => track
                .album
                .as_ref()
                .map(|album| album.name.to_lowercase())
                .unwrap_or_default(),
            PlayableItem::Episode(_) => String::new(),
        };
        let duration_of = |item: &PlayableItem| match item {
            PlayableItem::Track(track) => track.duration_ms,
            PlayableItem::Episode(episode) => episode.duration_ms,
        };
        visible.sort_by(|a, b| {
            let (item_a, added_a, adder_a) = &items[*a];
            let (item_b, added_b, adder_b) = &items[*b];
            let ordering = match sort.column {
                SortColumn::Title => item_a
                    .name()
                    .to_lowercase()
                    .cmp(&item_b.name().to_lowercase()),
                SortColumn::Album => album_of(item_a).cmp(&album_of(item_b)),
                SortColumn::Added => added_a.cmp(added_b),
                SortColumn::Index => a.cmp(b),
                SortColumn::AddedBy => adder_a
                    .as_deref()
                    .unwrap_or_default()
                    .to_lowercase()
                    .cmp(&adder_b.as_deref().unwrap_or_default().to_lowercase()),
                SortColumn::Duration => duration_of(item_a).cmp(&duration_of(item_b)),
            };
            if sort.ascending {
                ordering
            } else {
                ordering.reverse()
            }
        });
    }
    visible
}

fn total_duration(items: &[TableItem]) -> u64 {
    items
        .iter()
        .map(|(item, _, _)| item.duration_ms() as u64)
        .sum()
}

fn items_of(
    list: &PagedList<crate::api::models::PlaylistItem>,
    owner_id: Option<&str>,
    owner_name: &str,
    names: &std::collections::HashMap<String, Option<String>>,
) -> Vec<TableItem> {
    list.items
        .iter()
        .filter_map(|item| {
            let playable = item.playable().cloned()?;
            let adder = item
                .added_by
                .as_ref()
                .and_then(|user| user.id.as_deref())
                .map(|id| {
                    if Some(id) == owner_id {
                        owner_name.to_string()
                    } else {
                        names
                            .get(id)
                            .and_then(|name| name.clone())
                            .unwrap_or_else(|| id.to_string())
                    }
                });
            Some((playable, item.added_at.clone(), adder))
        })
        .collect()
}

/// A complete, ranked view of the listener's current top tracks, in the
/// colour of the first of them.
pub fn top_songs(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let tracks = match &app.home.top_songs {
        Loadable::Loaded(tracks) => tracks.clone(),
        Loadable::Loading | Loadable::NotLoaded => {
            waiting(ui, |ui| widgets::loading_row(ui, &palette));
            return;
        }
        Loadable::Failed(error) => {
            let error = error.clone();
            waiting(ui, |ui| {
                widgets::error_row(ui, app, &error, Some(Page::TopSongs))
            });
            return;
        }
    };
    let items: Vec<TableItem> = tracks
        .iter()
        .cloned()
        .map(|track| (PlayableItem::Track(track), None, None))
        .collect();
    let uris: Vec<String> = tracks.iter().map(|track| track.uri.clone()).collect();
    let hero = Hero {
        image: tracks.first().and_then(|track| track.image(640)),
        kind: "Your last four weeks",
        title: "Top songs",
        description: None,
        byline: Vec::new(),
    };
    let play = uris.clone();
    room(
        app,
        ui,
        &Page::TopSongs,
        hero,
        |app, ui| {
            if theme::ink_pill(ui, &palette, Icon::PlayFilled, "Play").clicked() {
                app.actions.push(Action::PlayUris {
                    uris: play,
                    index: 0,
                });
            }
        },
        |app, ui| {
            let table = Table {
                items: &items,
                context: RowContext::Uris(uris),
                show_album: true,
                show_cover: true,
                show_added: false,
                show_added_by: false,
                page: Page::TopSongs,
                loading: app.home.top_songs_loading,
                error: None,
                can_load_more: false,
                filter: "",
            };
            let summary = format!("{} songs", items.len());
            let sorts = table.sorts("Most played");
            list_head(app, ui, &Page::TopSongs, "", &summary, &sorts, None);
            self::table(app, ui, table);
        },
    );
}

/// A room whose list is one track table, with its actions, count, sort and
/// filter.
#[allow(clippy::too_many_arguments)]
fn collection(
    app: &mut App,
    ui: &mut egui::Ui,
    hero: Hero<'_>,
    actions: Actions<'_>,
    summary: &str,
    own_order: &'static str,
    mut filter: Option<&mut String>,
    table: Table<'_>,
    after: impl FnOnce(&mut egui::Ui),
) {
    let page = table.page.clone();
    let name = actions.name;
    let query = filter.as_deref().cloned().unwrap_or_default();
    room(
        app,
        ui,
        &page,
        hero,
        |app, ui| actions_row(app, ui, actions, &query),
        |app, ui| {
            if !table.items.is_empty() {
                let sorts = table.sorts(own_order);
                let filter = filter.as_deref_mut();
                list_head(app, ui, &page, name, summary, &sorts, filter);
            }
            let query = filter.as_deref().cloned().unwrap_or_default();
            let filter = query.as_str();
            self::table(app, ui, Table { filter, ..table });
            after(ui);
        },
    );
}

pub fn playlist(app: &mut App, ui: &mut egui::Ui, id: &str) {
    let Some(mut page) = app.playlist_pages.remove(id) else {
        app.ensure_loaded(Page::Playlist(id.to_string()));
        return;
    };
    let palette = app.palette;
    let user_id = app.user_id().unwrap_or("").to_string();
    match &page.playlist {
        Loadable::Loaded(playlist) => {
            let items = items_of(
                &page.items,
                playlist.owner.id.as_deref(),
                playlist.owner_name(),
                &app.user_names,
            );
            let count = playlist.track_total().max(items.len() as u32);
            // Spotify's collaborative flag covers secret collaborations; a
            // playlist made together today is recognised by who added songs.
            let owner_id = playlist.owner.id.as_deref();
            // Spotify's own playlists carry adder ids of their machinery;
            // nothing about them is a collaboration.
            let editorial = owner_id == Some("spotify");
            let others = if editorial {
                0
            } else {
                page.contributors
                    .iter()
                    .filter(|id| !id.is_empty() && Some(id.as_str()) != owner_id)
                    .count()
            };
            let made_together = playlist.collaborative || others > 0;
            let mut byline = vec![(playlist.owner_name().to_string(), None)];
            if others > 0 {
                let named: Vec<String> = page
                    .contributors
                    .iter()
                    .filter(|id| Some(id.as_str()) != owner_id)
                    .filter_map(|id| app.user_names.get(id)?.clone())
                    .collect();
                byline.push((
                    if named.len() == others && others <= 2 {
                        format!("with {}", named.join(" and "))
                    } else if others == 1 {
                        "and 1 other".to_string()
                    } else {
                        format!("and {others} others")
                    },
                    None,
                ));
            }
            let count_text = if page.items.is_complete() {
                format!(
                    "{} songs, {}",
                    util::format_count(count as u64),
                    util::format_total_ms(total_duration(&items))
                )
            } else {
                format!("{} songs", util::format_count(count as u64))
            };
            let info = Hero {
                image: pick_image(&playlist.images, 640),
                kind: if made_together {
                    "Collaborative playlist"
                } else if playlist.public == Some(true) {
                    "Public playlist"
                } else {
                    "Playlist"
                },
                title: &playlist.name,
                description: playlist.description.as_deref().map(util::strip_html),
                byline,
            };
            let owned = playlist.owned_by(&user_id);
            let saved = app.is_saved(&playlist.uri).unwrap_or(false);
            let editable = (owned || playlist.collaborative).then(|| playlist.id.clone());
            let here = Page::Playlist(id.to_string());
            let (loading, error, can_load_more) = (
                page.items.loading,
                page.items.error.clone(),
                page.items.can_load_more(),
            );
            collection(
                app,
                ui,
                info,
                Actions {
                    play_uri: Some(playlist.uri.clone()),
                    items: &items,
                    saved: (!owned).then(|| (playlist.uri.clone(), saved)),
                    owned_playlist: owned.then_some(playlist),
                    name: &playlist.name,
                },
                &count_text,
                "Custom order",
                Some(&mut page.filter),
                Table {
                    items: &items,
                    context: RowContext::Context {
                        uri: playlist.uri.clone(),
                        editable_playlist: editable,
                    },
                    show_album: true,
                    show_cover: true,
                    show_added: true,
                    show_added_by: made_together,
                    page: here,
                    loading,
                    error: error.as_deref(),
                    can_load_more,
                    filter: "",
                },
                |_| {},
            );
        }
        Loadable::Loading | Loadable::NotLoaded => {
            waiting(ui, |ui| widgets::loading_row(ui, &palette));
        }
        Loadable::Failed(error) => {
            let error = error.clone();
            waiting(ui, |ui| {
                widgets::error_row(ui, app, &error, Some(Page::Playlist(id.to_string())))
            });
        }
    }
    app.playlist_pages.insert(id.to_string(), page);
}

pub fn album(app: &mut App, ui: &mut egui::Ui, id: &str) {
    let Some(page) = app.album_pages.remove(id) else {
        app.ensure_loaded(Page::Album(id.to_string()));
        return;
    };
    let palette = app.palette;
    match &page.album {
        Loadable::Loaded(album) => {
            let (info, count_text) = album_hero(album, &page.tracks);
            let items: Vec<TableItem> = page
                .tracks
                .items
                .iter()
                .cloned()
                .map(|mut track| {
                    if track.album.is_none() {
                        track.album = Some(Album {
                            id: album.id.clone(),
                            name: album.name.clone(),
                            uri: album.uri.clone(),
                            images: album.images.clone(),
                            ..Album::default()
                        });
                    }
                    (PlayableItem::Track(track), None, None)
                })
                .collect();
            let saved = app.is_saved(&album.uri).unwrap_or(false);
            collection(
                app,
                ui,
                info,
                Actions {
                    play_uri: Some(album.uri.clone()),
                    items: &items,
                    saved: Some((album.uri.clone(), saved)),
                    owned_playlist: None,
                    name: &album.name,
                },
                &count_text,
                "Track order",
                None,
                Table {
                    items: &items,
                    context: RowContext::Context {
                        uri: album.uri.clone(),
                        editable_playlist: None,
                    },
                    show_album: false,
                    show_cover: false,
                    show_added: false,
                    show_added_by: false,
                    page: Page::Album(id.to_string()),
                    loading: page.tracks.loading,
                    error: page.tracks.error.as_deref(),
                    can_load_more: page.tracks.can_load_more(),
                    filter: "",
                },
                |ui| album_credits(ui, &palette, album),
            );
        }
        Loadable::Loading | Loadable::NotLoaded => {
            waiting(ui, |ui| widgets::loading_row(ui, &palette));
        }
        Loadable::Failed(error) => {
            let error = error.clone();
            waiting(ui, |ui| {
                widgets::error_row(ui, app, &error, Some(Page::Album(id.to_string())))
            });
        }
    }
    app.album_pages.insert(id.to_string(), page);
}

/// A room still on its way, or one that failed to load.
pub fn waiting(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    let width = ui.available_width();
    let side = widgets::page_side(width);
    ui.add_space(super::content_top(ui.ctx()) + 24.0);
    inset(ui, side, width - side * 2.0, add);
}

/// The release date and the label's lines under an album's tracks.
fn album_credits(ui: &mut egui::Ui, palette: &theme::Palette, album: &Album) {
    ui.add_space(24.0);
    if let Some(date) = &album.release_date {
        theme::text(
            ui,
            util::format_date(date),
            theme::regular(12.5),
            palette.secondary,
        );
    }
    // Labels file the same line under both kinds of copyright;
    // one line wearing both marks reads better than the line twice.
    let mut credits: Vec<(String, Vec<&str>)> = Vec::new();
    for copyright in &album.copyrights {
        let core = copyright
            .text
            .trim_start_matches(['©', '℗'])
            .trim_start_matches("(C)")
            .trim_start_matches("(P)")
            .trim()
            .to_string();
        let mark = if copyright.kind == "P" { "℗" } else { "©" };
        match credits.iter_mut().find(|(held, _)| *held == core) {
            Some((_, marks)) => {
                if !marks.contains(&mark) {
                    marks.push(mark);
                }
            }
            None => credits.push((core, vec![mark])),
        }
    }
    for (core, marks) in credits {
        theme::text(
            ui,
            format!("{} {core}", marks.join(" ")),
            theme::regular(11.5),
            palette.dim,
        );
    }
}

fn album_hero<'a>(
    album: &'a Album,
    tracks: &PagedList<crate::api::models::Track>,
) -> (Hero<'a>, String) {
    let mut byline: Vec<(String, Option<Page>)> = album
        .artists
        .iter()
        .map(|artist| (artist.name.clone(), artist.id.clone().map(Page::Artist)))
        .collect();
    if let Some(year) = album.year() {
        byline.push((year.to_string(), None));
    }
    let count = album.total_tracks.unwrap_or(tracks.items.len() as u32);
    let duration: u64 = tracks
        .items
        .iter()
        .map(|track| track.duration_ms as u64)
        .sum();
    let count_text = if tracks.is_complete() {
        format!("{count} songs, {}", util::format_total_ms(duration))
    } else {
        format!("{count} songs")
    };
    let hero = Hero {
        image: pick_image(&album.images, 640),
        kind: album.kind_label(),
        title: &album.name,
        description: None,
        byline,
    };
    (hero, count_text)
}

pub fn liked(app: &mut App, ui: &mut egui::Ui) {
    let items: Vec<TableItem> = app
        .library
        .liked
        .items
        .iter()
        .map(|saved| {
            (
                PlayableItem::Track(saved.track.clone()),
                saved.added_at.clone(),
                None,
            )
        })
        .collect();
    let total = app.library.liked.total.unwrap_or(items.len() as u32);
    let user = app
        .user
        .as_ref()
        .map(|user| user.name().to_string())
        .unwrap_or_default();
    let count_text = if app.library.liked.is_complete() {
        format!(
            "{} songs, {}",
            util::format_count(total as u64),
            util::format_total_ms(total_duration(&items))
        )
    } else {
        format!("{} songs", util::format_count(total as u64))
    };
    let info = Hero {
        image: None,
        kind: "Playlist",
        title: widgets::LIKED_SONGS,
        description: None,
        byline: vec![(user, None)],
    };
    let collection_uri = app
        .user
        .as_ref()
        .map(|user| format!("spotify:user:{}:collection", user.id));
    let filter_id = egui::Id::new("liked-filter");
    let mut filter = ui
        .data(|data| data.get_temp::<String>(filter_id))
        .unwrap_or_default();
    let uris: Vec<String> = items
        .iter()
        .map(|(item, _, _)| item.uri().to_string())
        .collect();
    let context = match collection_uri.clone() {
        Some(uri) if app.library.liked.is_complete() => RowContext::Context {
            uri,
            editable_playlist: None,
        },
        _ => RowContext::Uris(uris),
    };
    let loading = app.library.liked.loading;
    let error = app.library.liked.error.clone();
    let can_load_more = app.library.liked.can_load_more();
    collection(
        app,
        ui,
        info,
        Actions {
            play_uri: collection_uri,
            items: &items,
            saved: None,
            owned_playlist: None,
            name: widgets::LIKED_SONGS,
        },
        &count_text,
        "Last saved",
        Some(&mut filter),
        Table {
            items: &items,
            context,
            show_album: true,
            show_cover: true,
            show_added: true,
            show_added_by: false,
            page: Page::LikedSongs,
            loading,
            error: error.as_deref(),
            can_load_more,
            filter: "",
        },
        |_| {},
    );
    ui.data_mut(|data| data.insert_temp(filter_id, filter));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::models::Track;

    #[test]
    fn filtered_play_and_shuffle_only_queue_the_visible_tracks() {
        let items: Vec<_> = ["Sunset", "Midnight", "Sunrise"]
            .map(|name| {
                let track = Track {
                    uri: format!("spotify:track:{name}"),
                    name: name.to_owned(),
                    ..Track::default()
                };
                (PlayableItem::Track(track), None, None)
            })
            .into();
        let uri = "spotify:playlist:days";
        let play = |filter, sort, shuffle| collection_action(uri, &items, filter, sort, shuffle);
        assert!(matches!(
            play("", None, false),
            Some(Action::PlayContext { .. })
        ));
        for shuffle in [false, true] {
            assert!(play("no matches", None, shuffle).is_none());
        }
        let Some(Action::PlayFromRow {
            context: RowContext::View {
                uris, context_uri, ..
            },
            index: 0,
            ..
        }) = play(" SUN ", None, false)
        else {
            panic!("expected the matching tracks")
        };
        assert_eq!(context_uri, uri);
        assert_eq!(uris, ["spotify:track:Sunset", "spotify:track:Sunrise"]);
        let sort = TableSort {
            column: SortColumn::Title,
            ascending: true,
        };
        let Some(Action::ShufflePlay {
            view: Some(shuffled),
            ..
        }) = play("sun", Some(sort), true)
        else {
            panic!("expected the matching tracks")
        };
        assert_eq!(shuffled, ["spotify:track:Sunrise", "spotify:track:Sunset"]);
    }
}
