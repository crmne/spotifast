//! The left panel: navigation and Your Library.

use egui::{Align, CornerRadius, Frame, Layout, Margin, Rect, Sense, Vec2, pos2, vec2};

use crate::api::models::pick_image;
use crate::app::App;
use crate::i18n::{Locale, gettext};
use crate::model::{Action, Dialog, DragEntry, DragTrack, Loadable, Page};
use crate::settings::{LIKED_SONGS_KEY, LibraryShelf as Filter, LibrarySort};
use crate::theme::{self, Icon, Palette};

const DEFAULT_ROW_HEIGHT: f32 = 60.0;
/// A compact row is a square cover and nothing else, so it is only as tall
/// as that cover plus the padding either side of it. A sidebar therefore fits
/// about twice the rows per screen that the named rows do.
const COMPACT_ROW_HEIGHT: f32 = 44.0;
/// The cover of a compact row, sized to its height.
const COMPACT_COVER: f32 = 36.0;
/// The sidebar's own margin either side of its content: the panel's inner
/// margin, left and right, as set in `show`.
const SIDEBAR_MARGIN: f32 = 12.0 + 8.0;
/// The width a compact sidebar draws at: the panel's own margin, one cover,
/// and the library's padding either side of it. It is fixed rather than the
/// person's chosen width, so compact mode really is a smaller sidebar; their
/// width stays in the settings for when compact mode is turned off.
const COMPACT_SIDEBAR_WIDTH: f32 =
    SIDEBAR_MARGIN + LIBRARY_ITEM_PADDING + COMPACT_COVER + LIBRARY_ITEM_PADDING;

struct Entry {
    image: Option<String>,
    grid_image: Option<String>,
    name: String,
    subtitle: String,
    grid_subtitle: String,
    page: Page,
    uri: String,
    round: bool,
    liked: bool,
    /// The account's own playlist: the one it may rename and delete.
    owned: bool,
    /// A playlist the account may drop songs on.
    editable: bool,
    playlist_index: Option<usize>,
    /// A folder row: its rootlist id, whether it is rolled up, and how
    /// many playlists it holds.
    folder: Option<(String, bool, usize)>,
    /// How deep inside folders the row sits, for the indent.
    depth: u8,
    added_at: Option<i64>,
}

impl Entry {
    fn ordering_key(&self) -> &str {
        if self.liked {
            LIKED_SONGS_KEY
        } else {
            &self.uri
        }
    }

    /// A row's stable identity, for a widget that must keep pointing at the
    /// same row however the library is reordered under it. A folder has no
    /// URI of its own, so it uses its rootlist id.
    fn menu_key(&self) -> String {
        match &self.folder {
            Some((id, _, _)) => format!("folder:{id}"),
            None => self.ordering_key().to_string(),
        }
    }
}

/// The context a library row plays, matching the cover play button and the
/// right-click menu. Liked Songs has no URI of its own and plays the
/// account's collection instead.
fn entry_play_uri(app: &App, entry: &Entry) -> Option<String> {
    if entry.liked {
        app.user
            .as_ref()
            .map(|user| crate::link::liked_songs_uri(&user.id))
    } else if entry.uri.is_empty() {
        None
    } else {
        Some(entry.uri.clone())
    }
}

fn entry_is_playing_context(entry: &Entry, context: Option<&str>) -> bool {
    if entry.liked {
        context.is_some_and(|context| context.ends_with(":collection"))
    } else {
        !entry.uri.is_empty() && context == Some(entry.uri.as_str())
    }
}

/// The cover's play control. It reports whether it took the click, and its
/// own response: the cover sits over the row, so a right click on it must
/// still reach the row's menu.
fn cover_play_button(
    app: &mut App,
    ui: &mut egui::Ui,
    entry: &Entry,
    cover_rect: Rect,
    parent: &egui::Response,
    current_context: bool,
) -> (bool, Option<egui::Response>) {
    let Some(uri) = entry_play_uri(app, entry) else {
        return (false, None);
    };
    // The control pauses only while this context is actually playing; a
    // paused one keeps the play glyph, but pressing it resumes in place
    // instead of restarting the context.
    let playing = current_context && app.believed_playing();
    // A right click on the cover is not a request to play: it belongs to the
    // row's menu, which is why the cover does not claim the secondary button.
    let play = ui.interact(
        cover_rect,
        // Keyed by the row itself, never by its position, so the menu a right
        // click opens here stays with its row when the library reorders.
        ui.scope_id().with(("library-cover-play", entry.menu_key())),
        Sense::click(),
    );
    let play_hover = play.hovered();
    if play_hover || parent.hovered() {
        let radius = if entry.round {
            (cover_rect.width() / 2.0).min(127.0) as u8
        } else {
            6
        };
        ui.painter().rect_filled(
            cover_rect,
            CornerRadius::same(radius),
            egui::Color32::from_black_alpha(120),
        );
        let icon = if playing {
            Icon::PauseFilled
        } else {
            Icon::PlayFilled
        };
        let icon_size = (cover_rect.width() * 0.24).clamp(18.0, 26.0);
        icon.image(
            if play_hover {
                app.palette.accent
            } else {
                egui::Color32::WHITE
            },
            icon_size,
        )
        .paint_at(
            ui,
            Rect::from_center_size(
                cover_rect.center() + theme::play_glyph_offset(icon, icon_size),
                Vec2::splat(icon_size),
            ),
        );
    }
    if !play.clicked() {
        return (false, Some(play));
    }
    // The first click of a double click plays; the second must not play again.
    if !play.double_clicked() {
        if current_context {
            app.actions.push(Action::TogglePlay);
        } else {
            app.actions.push(Action::PlayContext {
                uri,
                offset_uri: None,
                offset_index: None,
            });
        }
    }
    (true, Some(play))
}

/// The play control of a compact row. The whole row is the cover there, so a
/// full-cover button would swallow the row's own click and drag; this small
/// square in the cover's bottom right corner leaves the rest of the row to
/// the row.
fn compact_play_rect(cover_rect: Rect) -> Rect {
    let size = compact_chip_side(cover_rect.width(), 0.5);
    let centre = cover_rect.right_bottom() - Vec2::splat(size / 2.0 + COMPACT_CHIP_INSET);
    Rect::from_center_size(centre, Vec2::splat(size))
}

/// The kebab of a compact row, wholly inside the cover's top right corner.
fn compact_menu_rect(cover_rect: Rect) -> Rect {
    let size = compact_chip_side(cover_rect.width(), 0.42);
    let centre = pos2(
        cover_rect.right() - size / 2.0 - COMPACT_CHIP_INSET,
        cover_rect.top() + size / 2.0 + COMPACT_CHIP_INSET,
    );
    Rect::from_center_size(centre, Vec2::splat(size))
}

/// How the compact play chip is drawn inside its square: the radius of its
/// dark halo, the radius of the accent disc on it, and the side of the glyph.
/// The chip is a circle on every cover, round or square, and the halo is thin,
/// so the disc stays comfortably wider than the glyph even on the smallest
/// nested cover.
fn compact_play_disc(rect: Rect) -> (f32, f32, f32) {
    let radius = rect.width() / 2.0;
    (radius, radius - COMPACT_PLAY_HALO, rect.width() * 0.42)
}

/// The compact row's play control, drawn only while the pointer is over its
/// row, or the row is playing. The test is the pointer against the row's
/// rectangle rather than the row's `hovered()` flag: the chip is claimed on
/// top of the row, and a control whose existence depended on the row being
/// the topmost widget under the pointer would flicker and drop clicks.
fn compact_play_button(
    app: &mut App,
    ui: &mut egui::Ui,
    entry: &Entry,
    row_rect: Rect,
    cover_rect: Rect,
    current_context: bool,
) -> (bool, Option<egui::Response>) {
    // Keyed by the row itself, never by its position, so the chip and the
    // menu a right click opens on it stay with their row when the library
    // reorders under them.
    let id = ui
        .scope_id()
        .with(("library-compact-play", entry.menu_key()));
    // The chip is what draws its right-click menu, so it stays while that
    // menu is open or it holds the focus, wherever the pointer has gone.
    let menu_open = egui::Popup::is_id_open(ui.ctx(), cover_menu_id(id));
    let focused = ui.memory(|memory| memory.has_focus(id));
    if !(row_under_pointer(ui, row_rect) || current_context || menu_open || focused) {
        return (false, None);
    }
    let Some(uri) = entry_play_uri(app, entry) else {
        return (false, None);
    };
    let rect = compact_play_rect(cover_rect);
    let playing = current_context && app.believed_playing();
    let button = ui.interact(rect, id, Sense::click());
    let label = if playing {
        // Translators: The play button on a Library cover. {name} is the playlist, album, artist, or podcast.
        gettext(app.locale, "Pause {name}")
    } else {
        // Translators: The play button on a Library cover. {name} is the playlist, album, artist, or podcast.
        gettext(app.locale, "Play {name}")
    }
    .replace("{name}", &entry.name);
    button.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label.clone())
    });
    let (radius, disc, icon_size) = compact_play_disc(rect);
    let fill = if button.hovered() {
        app.palette.accent_hover
    } else {
        app.palette.accent
    };
    ui.painter().circle_filled(
        rect.center(),
        radius,
        egui::Color32::from_black_alpha(if button.hovered() { 40 } else { 120 }),
    );
    ui.painter().circle_filled(rect.center(), disc, fill);
    let icon = if playing {
        Icon::PauseFilled
    } else {
        Icon::PlayFilled
    };
    icon.image(app.palette.on_accent, icon_size).paint_at(
        ui,
        Rect::from_center_size(
            rect.center() + theme::play_glyph_offset(icon, icon_size),
            Vec2::splat(icon_size),
        ),
    );
    theme::focus_ring(ui, &button);
    if !button.clicked() {
        return (false, Some(button));
    }
    if !button.double_clicked() {
        if current_context {
            app.actions.push(Action::TogglePlay);
        } else {
            app.actions.push(Action::PlayContext {
                uri,
                offset_uri: None,
                offset_index: None,
            });
        }
    }
    (true, Some(button))
}

fn grid_play_rect(cover_rect: Rect) -> Rect {
    let size = (cover_rect.width() * 0.3).clamp(32.0, 44.0);
    let inset = LIBRARY_ITEM_PADDING + size / 2.0;
    Rect::from_center_size(
        pos2(cover_rect.right() - inset, cover_rect.bottom() - inset),
        Vec2::splat(size),
    )
}

fn grid_pin_rect(cover_rect: Rect) -> Rect {
    Rect::from_center_size(cover_rect.left_top() + Vec2::splat(12.0), Vec2::splat(20.0))
}

fn grid_play_button(
    app: &mut App,
    ui: &mut egui::Ui,
    entry: &Entry,
    cover_rect: Rect,
    parent: &egui::Response,
    playing_here: bool,
) -> bool {
    let Some(uri) = entry_play_uri(app, entry) else {
        return false;
    };
    let rect = grid_play_rect(cover_rect);
    let size = rect.width();
    let button = ui.interact(
        rect,
        ui.scope_id().with("library-grid-play"),
        Sense::click(),
    );
    let playing = playing_here && app.believed_playing();
    let label = if playing {
        // Translators: The play button on a Library card. {name} is the playlist, album, artist, or podcast.
        gettext(app.locale, "Pause {name}")
    } else {
        // Translators: The play button on a Library card. {name} is the playlist, album, artist, or podcast.
        gettext(app.locale, "Play {name}")
    }
    .replace("{name}", &entry.name);
    button.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label.clone())
    });
    if parent.hovered() || playing_here || button.has_focus() {
        let fill = if button.hovered() {
            app.palette.accent_hover
        } else {
            app.palette.accent
        };
        ui.painter().add(
            egui::epaint::Shadow {
                offset: [0, 4],
                blur: 12,
                spread: 0,
                color: egui::Color32::from_black_alpha(90),
            }
            .as_shape(rect, egui::CornerRadius::same(127)),
        );
        ui.painter().circle_filled(rect.center(), size / 2.0, fill);
        let icon = if playing {
            Icon::PauseFilled
        } else {
            Icon::PlayFilled
        };
        let icon_size = size * 0.42;
        icon.image(app.palette.on_accent, icon_size).paint_at(
            ui,
            Rect::from_center_size(
                rect.center() + theme::play_glyph_offset(icon, icon_size),
                Vec2::splat(icon_size),
            ),
        );
    }
    if !button.clicked() {
        return false;
    }
    if playing_here {
        app.actions.push(Action::TogglePlay);
    } else {
        app.actions.push(Action::PlayContext {
            uri,
            offset_uri: None,
            offset_index: None,
        });
    }
    true
}

fn finish_entry_interaction(
    app: &mut App,
    ui: &mut egui::Ui,
    response: &egui::Response,
    entry: &Entry,
    cover_took_click: bool,
    custom_order: bool,
    drop_allowed: bool,
) {
    if response.hovered()
        && let Some(image) = &entry.image
    {
        app.actions.push(Action::PrepareTint(image.clone()));
    }
    if !entry.ordering_key().is_empty() && response.drag_started_by(egui::PointerButton::Primary) {
        egui::DragAndDrop::set_payload(
            ui.ctx(),
            DragEntry {
                uri: entry.ordering_key().to_string(),
                title: entry.name.clone(),
                image: entry.image.clone(),
            },
        );
    }
    if drop_allowed
        && (entry.liked || entry.editable)
        && egui::DragAndDrop::has_payload_of_type::<DragTrack>(ui.ctx())
        && let Some(track) = response.dnd_release_payload::<DragTrack>()
    {
        if entry.liked {
            app.actions.push(Action::SetSavedMany {
                uris: track
                    .items
                    .iter()
                    .map(|item| item.uri().to_string())
                    .collect(),
                saved: true,
            });
        } else if let Page::Playlist(id) = &entry.page {
            app.actions.push(Action::AddToPlaylist {
                playlist_id: id.clone(),
                playlist_name: entry.name.clone(),
                items: track.items.clone(),
            });
        }
    }
    theme::focus_ring(ui, response);
    if response.clicked() && !cover_took_click {
        if let Some((folder_id, _, _)) = &entry.folder {
            app.actions
                .push(Action::ToggleLibraryFolder(folder_id.clone()));
        } else {
            app.actions.push(Action::Open(entry.page.clone()));
        }
    }
    if !app.settings.sidebar_grid
        && response.double_clicked()
        && entry.folder.is_none()
        && !cover_took_click
        && let Some(uri) = entry_play_uri(app, entry)
    {
        app.actions.push(Action::PlayContext {
            uri,
            offset_uri: None,
            offset_index: None,
        });
    }
    entry_menu(app, response, entry, custom_order);
    crate::autoscroll::row(ui, response);
}

fn liked_entry(app: &App) -> Entry {
    let subtitle = match app.library.liked.total {
        Some(total) => app.locale.liked_song_count(total),
        None => gettext(app.locale, "Playlist").into_owned(),
    };
    let grid_subtitle = app
        .library
        .liked
        .total
        .map_or_else(String::new, |total| app.locale.song_count(total));
    Entry {
        image: None,
        grid_image: None,
        name: gettext(app.locale, "Liked Songs").into_owned(),
        subtitle,
        grid_subtitle,
        page: Page::LikedSongs,
        uri: String::new(),
        round: false,
        liked: true,
        owned: false,
        editable: false,
        playlist_index: None,
        folder: None,
        depth: 0,
        added_at: None,
    }
}

pub(crate) fn selected_sort(app: &App, shelf: Filter) -> LibrarySort {
    if let Some(sort) = app.settings.library_sort.get(&shelf).copied()
        && sort.supports(shelf)
    {
        return sort;
    }
    if shelf != Filter::Playlists {
        LibrarySort::Library
    } else if !app.settings.sidebar_order.is_empty() {
        LibrarySort::Local
    } else if app
        .rootlist
        .iter()
        .any(|row| matches!(row, crate::player::RootlistEntry::FolderStart { .. }))
    {
        LibrarySort::Spotify
    } else {
        LibrarySort::RecentlyPlayed
    }
}

/// The sort modes this shelf offers, in the order they are listed.
fn sort_choices(app: &App, shelf: Filter) -> Vec<(LibrarySort, std::borrow::Cow<'static, str>)> {
    let locale = app.locale;
    let mut choices: Vec<(LibrarySort, std::borrow::Cow<'static, str>)> = Vec::new();
    for (sort, label) in [
        (LibrarySort::Library, gettext(locale, "Library order")),
        (
            LibrarySort::RecentlyPlayed,
            gettext(locale, "Recently played"),
        ),
        (LibrarySort::Name, gettext(locale, "Name")),
        (
            LibrarySort::RecentlyAdded,
            gettext(locale, "Recently added"),
        ),
        (LibrarySort::Local, gettext(locale, "Local custom order")),
        (
            LibrarySort::Spotify,
            gettext(locale, "Spotify custom order"),
        ),
    ] {
        if !sort.supports(shelf)
            || (sort == LibrarySort::Library && shelf == Filter::Playlists)
            || (sort == LibrarySort::Local && app.settings.sidebar_order.is_empty())
        {
            continue;
        }
        choices.push((sort, label));
    }
    choices
}

/// The label of the sort currently in use, for the control that shows it.
fn sort_label(app: &App, sort: LibrarySort) -> String {
    let locale = app.locale;
    match sort {
        LibrarySort::Library => gettext(locale, "Library order").into_owned(),
        LibrarySort::RecentlyPlayed => gettext(locale, "Recently played").into_owned(),
        LibrarySort::Name => gettext(locale, "Name").into_owned(),
        LibrarySort::RecentlyAdded => gettext(locale, "Recently added").into_owned(),
        LibrarySort::Local => gettext(locale, "Local custom order").into_owned(),
        LibrarySort::Spotify => gettext(locale, "Spotify custom order").into_owned(),
    }
}

/// Offer only the sort modes supported by this shelf and queue the selected change.
fn sort_menu(app: &mut App, ui: &mut egui::Ui, shelf: Filter, selected: LibrarySort) {
    let label = sort_label(app, selected);
    let response = ui.add(
        egui::Button::image_and_text(
            Icon::ChevronDown.image(app.palette.text, 15.0),
            egui::RichText::new(label).font(theme::medium(13.0)),
        )
        .wrap()
        .fill(app.palette.surface)
        .corner_radius(12)
        .min_size(vec2(0.0, 28.0)),
    );
    fastframe_ui::Menu::new().show(&response, |ui| {
        sort_items(app, ui, shelf, selected);
    });
}

/// The sort choices as menu items, shared by the sort button and the
/// library menu so both offer exactly the same orders.
fn sort_items(
    app: &mut App,
    ui: &mut fastframe_ui::MenuUi<'_>,
    shelf: Filter,
    selected: LibrarySort,
) {
    for (sort, label) in &sort_choices(app, shelf) {
        if ui
            .add(fastframe_ui::MenuItem::new(label.as_ref()).checked(*sort == selected))
            .clicked()
        {
            app.actions
                .push(Action::SetLibrarySort { shelf, sort: *sort });
        }
    }
}

/// The state the library header and its menu read and write.
struct LibraryControls {
    filter: Filter,
    sort: LibrarySort,
    show_search: bool,
    focus_search: bool,
}

/// The library-level controls, as one menu behind the header's kebab.
/// Every entry does what the button it replaces did. A newly chosen shelf
/// is loaded by the caller, which checks the selected shelf every frame.
fn library_menu(app: &mut App, ui: &mut egui::Ui, controls: &mut LibraryControls) {
    let palette = app.palette;
    let locale = app.locale;
    let more = theme::icon_button(
        ui,
        Icon::Ellipsis,
        18.0,
        palette.secondary,
        palette.text,
        &gettext(locale, "Library options"),
    );
    fastframe_ui::Menu::new()
        .min_width(200.0)
        .max_width(300.0)
        .show(&more, |ui| {
            let mut chosen = None;
            for (value, label) in [
                (Filter::Playlists, gettext(locale, "Playlists")),
                (Filter::Albums, gettext(locale, "Albums")),
                (Filter::Artists, gettext(locale, "Artists")),
                (Filter::Podcasts, gettext(locale, "Podcasts")),
            ] {
                if ui
                    .add(
                        fastframe_ui::MenuItem::new(label.as_ref())
                            .checked(controls.filter == value),
                    )
                    .clicked()
                {
                    chosen = Some(value);
                }
            }
            if let Some(value) = chosen {
                controls.filter = value;
                controls.sort = selected_sort(app, value);
            }
            super::widgets::menu_separator(ui, &palette);
            // The sort control reads like the button it replaces: it shows
            // the order in use and opens the orders this shelf offers.
            let current_sort = sort_label(app, controls.sort);
            super::widgets::menu_submenu(
                ui,
                &palette,
                Some(Icon::ChevronDown),
                &current_sort,
                |ui| sort_items(app, ui, controls.filter, controls.sort),
            );
            if controls.filter == Filter::Playlists {
                // Translators: Library filter for playlists created by the signed-in user.
                let label = gettext(locale, "By You");
                let by_you = app.settings.library_by_you;
                if ui
                    .add(fastframe_ui::MenuItem::new(label.as_ref()).checked(by_you))
                    .clicked()
                {
                    app.actions.push(Action::SetLibraryByYou(!by_you));
                }
            }
            if ui
                .add(
                    fastframe_ui::MenuItem::new(gettext(locale, "Search Your Library").as_ref())
                        .checked(controls.show_search),
                )
                .clicked()
            {
                controls.show_search = !controls.show_search;
                if controls.show_search {
                    controls.focus_search = true;
                } else {
                    app.library.filter.clear();
                }
            }
            super::widgets::menu_separator(ui, &palette);
            let mut grid = app.settings.sidebar_grid;
            let (icon, label) = if grid {
                (Icon::LayoutList, gettext(locale, "Show as list"))
            } else {
                (Icon::LayoutGrid, gettext(locale, "Show as grid"))
            };
            if super::widgets::menu_item(ui, &palette, Some(icon), &label) {
                grid = !grid;
                app.actions.push(Action::SetLibraryGrid(grid));
            }
            if super::widgets::menu_item(
                ui,
                &palette,
                Some(Icon::Plus),
                &gettext(locale, "Create a playlist"),
            ) {
                app.actions.push(Action::ShowDialog(Dialog::CreatePlaylist {
                    name: String::new(),
                    public: false,
                    add_uris: Vec::new(),
                }));
            }
            if super::widgets::menu_item(
                ui,
                &palette,
                Some(Icon::PanelLeft),
                super::keys::platform_shortcut(
                    &gettext(locale, "Hide sidebar (Ctrl+B)"),
                    &gettext(locale, "Hide sidebar (Cmd+B)"),
                ),
            ) {
                app.actions.push(Action::ToggleSidebar);
            }
        });
}

/// The Library search field, under the header in both modes.
fn library_search_field(app: &mut App, ui: &mut egui::Ui, focus: bool) {
    let palette = app.palette;
    let response = super::widgets::search_field(
        ui,
        &palette,
        app.locale,
        egui::Id::unique("sidebar-search"),
        &mut app.library.filter,
        &gettext(app.locale, "Search in Your Library"),
        ui.available_width() - 4.0,
    );
    if focus {
        response.request_focus();
    }
}

fn saved_time(value: Option<&str>) -> Option<i64> {
    value
        .and_then(|text| text.parse::<jiff::Timestamp>().ok())
        .map(|time| time.as_millisecond())
}

/// Build the ranks once per frame, keeping the first occurrence just as
/// `position` did. Searching the whole order from a sort comparator makes
/// scrolling a large library quadratic even when only visible rows are drawn.
fn first_ranks<'a>(
    keys: impl Iterator<Item = &'a str>,
) -> std::collections::HashMap<&'a str, usize> {
    let mut ranks = std::collections::HashMap::new();
    for (rank, key) in keys.enumerate() {
        ranks.entry(key).or_insert(rank);
    }
    ranks
}

/// Applies the selected library order, then places pins first in their saved
/// order. New playlists precede a saved local arrangement, and pinned playlists
/// are shown at the top level rather than inside their folders.
fn order_entries(app: &App, shelf: Filter, sort: LibrarySort, entries: &mut [Entry]) {
    match sort {
        LibrarySort::Name => {
            // Each row sorts under the folders that hold it: its key is the
            // path of names down to it, so a folder's rows follow the folder
            // in name order and the folders sort among their siblings.
            let mut folders: Vec<(String, String)> = Vec::new();
            let paths: Vec<Vec<(String, String)>> = entries
                .iter()
                .map(|entry| {
                    folders.truncate(entry.depth as usize);
                    let key = (
                        entry.name.to_lowercase(),
                        match &entry.folder {
                            Some((id, _, _)) => id.clone(),
                            None => entry.uri.clone(),
                        },
                    );
                    let mut path = folders.clone();
                    path.push(key.clone());
                    if entry.folder.is_some() {
                        folders.push(key);
                    }
                    path
                })
                .collect();
            let mut order: Vec<usize> = (0..entries.len()).collect();
            order.sort_by(|a, b| paths[*a].cmp(&paths[*b]));
            permute(entries, &order);
        }
        LibrarySort::RecentlyPlayed => {
            let ranks = first_ranks(app.recent_contexts.iter().map(String::as_str));
            let liked_uri = app.user_id().map(crate::link::liked_songs_uri);
            entries.sort_by_cached_key(|entry| {
                let key = if entry.liked {
                    liked_uri.as_deref()
                } else {
                    Some(entry.uri.as_str())
                };
                key.and_then(|key| ranks.get(key))
                    .copied()
                    .unwrap_or(usize::MAX)
            });
        }
        LibrarySort::RecentlyAdded => entries
            .sort_by_key(|entry| (entry.added_at.is_none(), std::cmp::Reverse(entry.added_at))),
        LibrarySort::Local => {
            let ranks = first_ranks(app.settings.sidebar_order.iter().map(String::as_str));
            entries.sort_by_cached_key(|entry| match ranks.get(entry.ordering_key()) {
                Some(&rank) => (1, rank),
                None => (0, entry.playlist_index.unwrap_or(0)),
            });
        }
        LibrarySort::Spotify if !entries.iter().any(|entry| entry.folder.is_some()) => {
            let ranks = first_ranks(app.rootlist.iter().filter_map(|row| match row {
                crate::player::RootlistEntry::Playlist(uri) => Some(uri.as_str()),
                _ => None,
            }));
            entries.sort_by_cached_key(|entry| {
                (
                    entry.liked,
                    ranks.get(entry.uri.as_str()).copied().unwrap_or(usize::MAX),
                )
            });
        }
        LibrarySort::Spotify => entries.sort_by_key(|entry| entry.liked),
        LibrarySort::Library => {}
    }
    let pins = app.settings.library_pins();
    let ranks = first_ranks(pins.iter().map(String::as_str));
    entries.sort_by_cached_key(|entry| {
        ranks
            .get(entry.ordering_key())
            .copied()
            .unwrap_or(usize::MAX)
    });
    if shelf == Filter::Playlists {
        for entry in entries {
            if app.settings.pinned_contexts.contains(&entry.uri) {
                entry.depth = 0;
            }
        }
    }
}

/// Puts `entries[order[i]]` at position `i`.
fn permute<T>(entries: &mut [T], order: &[usize]) {
    let mut place: Vec<usize> = vec![0; order.len()];
    for (to, &from) in order.iter().enumerate() {
        place[from] = to;
    }
    for start in 0..entries.len() {
        while place[start] != start {
            let to = place[start];
            entries.swap(start, to);
            place.swap(start, to);
        }
    }
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let expanded_art = has_expanded_art(app);
    let floating_art = app.settings.sidebar_grid && expanded_art;
    // A compact sidebar is as narrow as its covers, unless its search field
    // is open: a field needs room to be worth opening. The person's chosen
    // width stays in the settings either way, so turning compact mode off
    // brings back the width they set, and the resize handle never saves the
    // compact width over it.
    let grid = app.settings.sidebar_grid;
    // Grid cards need room for their covers and text. While the library is a
    // grid the sidebar keeps the listener's width and its drag handle, so
    // turning compact mode on cannot combine with grid into tiny cards.
    let compact = app.settings.sidebar_compact && !grid;
    let searching = compact
        && ui
            .data(|data| data.get_temp::<bool>(egui::Id::unique("sidebar-show-search")))
            .unwrap_or(false);
    let chosen_width = if compact && !searching {
        COMPACT_SIDEBAR_WIDTH
    } else {
        app.settings.sidebar_width
    };
    // The traffic lights float over the top-left of the sidebar now, so the
    // first nav row has to start below them.
    let top = 12
        + theme::titlebar_inset(ui.ctx()) as i8
        + super::linux_left_controls_inset(ui.ctx()) as i8;
    let beside = if app.show_queue_panel || app.show_lyrics_panel || app.show_friends_panel {
        theme::SIDE_PANEL_MIN_WIDTH
    } else {
        0.0
    };
    // A covers-only column has no use for width, and no drag handle either.
    // The handle is offered only while the panel draws at the listener's own
    // width: a compact sidebar with its search open borrows that width, so a
    // drag would be undone by `yielding_panel` snapping back to it, and the
    // handle stays off until the field closes.
    let narrow = compact && !searching;
    let range = if narrow {
        COMPACT_SIDEBAR_WIDTH..=COMPACT_SIDEBAR_WIDTH
    } else {
        super::SIDEBAR_MIN_WIDTH..=600.0
    };
    let resizable = !compact;
    let fit = super::yielding_panel(
        ui,
        "sidebar",
        range,
        chosen_width,
        ui.available_width() - super::topbar::least_width(ui.ctx()) - beside,
    );
    let panel = egui::Panel::left("sidebar")
        .resizable(resizable)
        .default_size(chosen_width)
        .size_range(fit.range.clone())
        .show_separator_line(false)
        .frame(Frame::new().fill(palette.panel).inner_margin(Margin {
            left: 12,
            right: 8,
            top,
            bottom: if expanded_art { 0 } else { 8 },
        }));
    let response = panel.show(ui, |ui| {
        let art_rect = expanded_art.then(|| expanded_art_rect(ui));
        if let Some(rect) = art_rect.filter(|_| !floating_art) {
            reserve_expanded_art(ui, rect);
        }
        contents(app, ui, art_rect.filter(|_| floating_art));
        if let Some(rect) = art_rect {
            if floating_art {
                paint_grid_art_mask(app, ui, rect);
            }
            paint_expanded_art(app, ui, rect);
        }
    });
    let width = response.response.rect.width();
    // The compact width is the sidebar's own, not a choice to remember, so it
    // is never written back over the listener's.
    if !compact
        && (width - app.settings.sidebar_width).abs() > 1.0
        && super::panel_width_chosen(ui, "sidebar", &fit)
    {
        app.settings.sidebar_width = width;
        app.actions.push(Action::SettingsChanged);
    }
}

fn expanded_art_rect(ui: &egui::Ui) -> Rect {
    let side = expanded_art_side(ui);
    Rect::from_min_size(
        pos2(
            ui.max_rect().left(),
            ui.max_rect().bottom() - EXPANDED_ART_GAP - side,
        ),
        Vec2::splat(side),
    )
}

fn reserve_expanded_art(ui: &mut egui::Ui, rect: Rect) {
    egui::Panel::bottom("sidebar-art-space")
        .exact_size(rect.height() + EXPANDED_ART_GAP)
        .resizable(false)
        .show_separator_line(false)
        .frame(Frame::new())
        .show(ui, |_| {});
}

/// In grid mode content continues behind the shared fixed artwork.
fn paint_grid_art_mask(app: &App, ui: &egui::Ui, rect: Rect) {
    let bottom_fade_rect = Rect::from_min_max(
        pos2(ui.max_rect().left(), rect.bottom() - 64.0),
        pos2(ui.max_rect().right(), rect.bottom()),
    );
    super::widgets::paint_vertical_gradient(
        ui,
        bottom_fade_rect,
        egui::Color32::TRANSPARENT,
        app.palette.panel,
    );
    ui.painter().rect_filled(
        Rect::from_min_max(
            pos2(ui.max_rect().left(), rect.bottom()),
            ui.max_rect().right_bottom(),
        ),
        0.0,
        app.palette.panel,
    );
}

fn has_expanded_art(app: &App) -> bool {
    app.settings.art_expanded
        && app
            .now_playing()
            .is_some_and(|now| now.art_url.is_some() || now.art_small.is_some())
}

/// The side of the artwork docked at the sidebar's bottom. It fits the rail:
/// a compact sidebar is narrower than the 80 points a named one wants, so the
/// minimum gives way to the width actually available rather than pushing the
/// artwork past the panel's edges.
fn expanded_art_side(ui: &egui::Ui) -> f32 {
    let width = ui.max_rect().width();
    width
        .min(ui.max_rect().height() * 0.45)
        .max(80.0_f32.min(width))
}

fn paint_expanded_art(app: &mut App, ui: &mut egui::Ui, rect: Rect) {
    let Some(now) = app.now_playing() else {
        return;
    };
    let Some(url) = now.art_url.clone().or_else(|| now.art_small.clone()) else {
        return;
    };
    let album_id = now.album_id.clone();
    let show_id = now.show_id.clone();
    let palette = app.palette;
    ui.painter().add(
        egui::epaint::Shadow {
            offset: [0, 0],
            blur: 28,
            spread: 0,
            color: egui::Color32::from_black_alpha(if palette.dark { 120 } else { 40 }),
        }
        .as_shape(rect, egui::CornerRadius::same(8)),
    );
    super::widgets::playing_cover(
        ui,
        &palette,
        app.backend.art(),
        "sidebar-art",
        Some(&url),
        rect,
        8.0,
    );
    let art = ui.interact(rect, egui::Id::unique("sidebar-art"), Sense::click());
    let chevron_rect = Rect::from_center_size(
        pos2(rect.right() - 16.0, rect.top() + 16.0),
        Vec2::splat(20.0),
    );
    let over_chevron = ui.rect_contains_pointer(chevron_rect);
    if art.hovered() || over_chevron {
        let chevron = ui.interact(
            chevron_rect,
            egui::Id::unique("sidebar-art-collapse"),
            Sense::click(),
        );
        ui.painter().circle_filled(
            chevron_rect.center(),
            10.0,
            palette.panel.gamma_multiply(0.9),
        );
        Icon::ChevronDown.image(palette.text, 14.0).paint_at(
            ui,
            Rect::from_center_size(chevron_rect.center(), Vec2::splat(14.0)),
        );
        if chevron.clicked() {
            app.settings.art_expanded = false;
            app.actions.push(Action::SettingsChanged);
        }
    }
    if art.clicked() && !over_chevron {
        if let Some(id) = album_id {
            app.actions.push(Action::Open(Page::Album(id)));
        } else if let Some(id) = show_id {
            app.actions.push(Action::Open(Page::Show(id)));
        }
    }
}

/// Project the playlist shelf without changing its saved order or pins.
/// The Spotify order keeps the folder tree; ownership filtering then hides
/// playlists the account does not own and folders left empty, with counts
/// reflecting the visible rows. Text search stays flat so matches in
/// collapsed folders remain reachable. Liked Songs belongs to the account.
fn playlist_rows(app: &App, sort: LibrarySort, needle: &str, entries: &mut Vec<Entry>) {
    let liked = liked_entry(app);
    if needle.is_empty() || liked.name.to_lowercase().contains(needle) {
        entries.push(liked);
    }
    let user_id = app.user_id().filter(|id| !id.is_empty());
    // Name keeps playlists inside their folders, as Spotify does, and sorts
    // each folder on its own (#651).
    let folders = match sort {
        LibrarySort::Spotify => true,
        LibrarySort::Name => app
            .rootlist
            .iter()
            .any(|row| matches!(row, crate::player::RootlistEntry::FolderStart { .. })),
        _ => false,
    };
    if folders && needle.is_empty() {
        folder_rows(app, user_id.unwrap_or(""), entries);
    } else if let Some(playlists) = app.library.playlists.get() {
        for (index, playlist) in playlists.iter().enumerate() {
            if app.settings.library_by_you && !user_id.is_some_and(|id| playlist.owned_by(id)) {
                continue;
            }
            if !needle.is_empty() && !playlist.name.to_lowercase().contains(needle) {
                continue;
            }
            entries.push(playlist_entry(
                app.locale,
                playlist,
                index,
                user_id.unwrap_or(""),
                app.can_edit_playlist(playlist),
                0,
                EntryArt::of(app),
            ));
        }
    }
}

/// Playlist rows in account order, including collapsible folders (#95).
/// With the By You filter only owned playlists are shown; folders left
/// empty are hidden and their counts reflect the visible rows.
fn folder_rows(app: &App, user_id: &str, entries: &mut Vec<Entry>) {
    use crate::player::RootlistEntry;
    let Some(playlists) = app.library.playlists.get() else {
        return;
    };
    let by_uri: std::collections::HashMap<&str, (usize, &crate::api::models::Playlist)> = playlists
        .iter()
        .enumerate()
        .map(|(index, playlist)| (playlist.uri.as_str(), (index, playlist)))
        .collect();
    let by_you = app.settings.library_by_you;
    let owner = app.user_id().filter(|id| !id.is_empty());
    let visible = |playlist: &crate::api::models::Playlist| {
        !by_you || owner.is_some_and(|id| playlist.owned_by(id))
    };
    let mut depth = 0u8;
    // Rows inside a rolled-up folder stay off the list; the stack knows
    // how deep the rolled-up one sits.
    let mut hidden_from: Option<u8> = None;
    // Folders emptied by the ownership filter are skipped with their whole
    // subtree; the depth below remembers where the skipped folder started.
    let mut skipped_from: Option<u8> = None;
    let mut seen: std::collections::HashSet<&str> = std::collections::HashSet::new();
    for row in &app.rootlist {
        match row {
            RootlistEntry::FolderStart { id, name } => {
                if skipped_from.is_some() || hidden_from.is_some() {
                    depth += 1;
                    continue;
                }
                let count = if by_you {
                    folder_visible_playlists(&app.rootlist, &by_uri, &visible, id)
                } else {
                    folder_playlists(&app.rootlist, id)
                };
                if by_you && count == 0 {
                    skipped_from = Some(depth);
                    depth += 1;
                    continue;
                }
                let collapsed = app.collapsed_folders.contains(id);
                entries.push(Entry {
                    image: None,
                    grid_image: None,
                    name: if name.is_empty() {
                        gettext(app.locale, "Folder").into_owned()
                    } else {
                        name.clone()
                    },
                    subtitle: app.locale.folder_playlist_count(count as u32),
                    grid_subtitle: app.locale.playlist_count(count as u32),
                    page: Page::Home,
                    uri: String::new(),
                    round: false,
                    liked: false,
                    owned: false,
                    editable: false,
                    playlist_index: None,
                    folder: Some((id.clone(), collapsed, count)),
                    depth,
                    added_at: None,
                });
                if collapsed {
                    hidden_from = Some(depth);
                }
                depth += 1;
            }
            RootlistEntry::FolderEnd => {
                depth = depth.saturating_sub(1);
                if skipped_from == Some(depth) {
                    skipped_from = None;
                }
                if hidden_from == Some(depth) {
                    hidden_from = None;
                }
            }
            RootlistEntry::Playlist(uri) => {
                if skipped_from.is_some() {
                    continue;
                }
                let Some((index, playlist)) = by_uri.get(uri.as_str()) else {
                    continue;
                };
                if !visible(playlist) {
                    continue;
                }
                if !seen.insert(uri.as_str()) {
                    continue;
                }
                if hidden_from.is_some() && !app.settings.pinned_contexts.contains(uri) {
                    continue;
                }
                entries.push(playlist_entry(
                    app.locale,
                    playlist,
                    *index,
                    user_id,
                    app.can_edit_playlist(playlist),
                    depth,
                    EntryArt::of(app),
                ));
            }
        }
    }
    // Playlists the rootlist has not met yet, the newly followed, wait at
    // the end rather than vanish.
    for (index, playlist) in playlists.iter().enumerate() {
        if !visible(playlist) {
            continue;
        }
        if !seen.contains(playlist.uri.as_str()) {
            entries.push(playlist_entry(
                app.locale,
                playlist,
                index,
                user_id,
                app.can_edit_playlist(playlist),
                0,
                EntryArt::of(app),
            ));
        }
    }
}

/// How many playlists a folder holds that pass the ownership filter,
/// nested ones included. Counts occurrences like `folder_playlists`.
fn folder_visible_playlists(
    rootlist: &[crate::player::RootlistEntry],
    by_uri: &std::collections::HashMap<&str, (usize, &crate::api::models::Playlist)>,
    visible: &impl Fn(&crate::api::models::Playlist) -> bool,
    id: &str,
) -> usize {
    use crate::player::RootlistEntry;
    let mut counting = false;
    let mut depth = 0usize;
    let mut count = 0;
    for row in rootlist {
        match row {
            RootlistEntry::FolderStart { id: this, .. } => {
                if counting {
                    depth += 1;
                } else if this == id {
                    counting = true;
                    depth = 1;
                }
            }
            RootlistEntry::FolderEnd if counting => {
                depth -= 1;
                if depth == 0 {
                    return count;
                }
            }
            RootlistEntry::Playlist(uri)
                if counting
                    && by_uri
                        .get(uri.as_str())
                        .is_some_and(|(_, playlist)| visible(playlist)) =>
            {
                count += 1;
            }
            _ => {}
        }
    }
    count
}

/// How many playlists a folder holds, nested ones included.
fn folder_playlists(rootlist: &[crate::player::RootlistEntry], id: &str) -> usize {
    use crate::player::RootlistEntry;
    let mut counting = false;
    let mut depth = 0usize;
    let mut count = 0;
    for row in rootlist {
        match row {
            RootlistEntry::FolderStart { id: this, .. } => {
                if counting {
                    depth += 1;
                } else if this == id {
                    counting = true;
                    depth = 1;
                }
            }
            RootlistEntry::FolderEnd if counting => {
                depth -= 1;
                if depth == 0 {
                    return count;
                }
            }
            RootlistEntry::Playlist(_) if counting => count += 1,
            _ => {}
        }
    }
    count
}

/// The artwork widths a row and a grid card ask for on this display.
#[derive(Clone, Copy)]
struct EntryArt {
    row: u32,
    grid: u32,
}

impl EntryArt {
    fn of(app: &App) -> Self {
        Self {
            row: app.art_px(ROW_ART),
            grid: app.art_px(super::widgets::CARD_ART),
        }
    }
}

fn playlist_entry(
    locale: Locale,
    playlist: &crate::api::models::Playlist,
    index: usize,
    user_id: &str,
    editable: bool,
    depth: u8,
    art: EntryArt,
) -> Entry {
    Entry {
        image: pick_image(&playlist.images, art.row).map(str::to_string),
        grid_image: pick_image(&playlist.images, art.grid).map(str::to_string),
        name: playlist.name.clone(),
        // Translators: {owner} is the name of the playlist's owner.
        subtitle: gettext(locale, "Playlist • {owner}").replace("{owner}", playlist.owner_name()),
        grid_subtitle: playlist.owner_name().to_string(),
        page: Page::Playlist(playlist.id.clone()),
        uri: playlist.uri.clone(),
        round: false,
        liked: false,
        owned: playlist.owned_by(user_id),
        editable,
        playlist_index: Some(index),
        folder: None,
        depth,
        added_at: None,
    }
}

/// One of the app's navigation rows. In a compact sidebar there is no room
/// for a name, so the icon sits alone, centred, and a tooltip and its
/// accessible name keep it findable.
fn nav_row(
    ui: &mut egui::Ui,
    palette: &Palette,
    icon: Icon,
    label: &str,
    active: bool,
    compact: bool,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let color = if active || response.hovered() {
            palette.text
        } else {
            palette.secondary
        };
        if compact {
            icon.image(color, 24.0)
                .paint_at(ui, Rect::from_center_size(rect.center(), Vec2::splat(24.0)));
        } else {
            let icon_rect = Rect::from_center_size(
                pos2(rect.left() + 22.0, rect.center().y),
                Vec2::splat(22.0),
            );
            icon.image(color, 22.0).paint_at(ui, icon_rect);
            ui.painter().text(
                pos2(rect.left() + 46.0, rect.center().y),
                egui::Align2::LEFT_CENTER,
                label,
                theme::bold(15.0),
                color,
            );
        }
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), active, label)
    });
    theme::focus_ring(ui, &response);
    if compact {
        response.on_hover_text(label)
    } else {
        response
    }
}

/// Draw Library navigation, shelf controls, search, and the visible rows.
/// Playlist ownership and text filters are applied before ordering and pin placement.
fn contents(app: &mut App, ui: &mut egui::Ui, grid_art: Option<Rect>) {
    let palette = app.palette;
    let page = app.page().clone();
    let locale = app.locale;
    // Grid wins over compact, as in `show`: a grid sidebar keeps the
    // listener's width, so it keeps its labels and its header buttons too.
    let compact = app.settings.sidebar_compact && !app.settings.sidebar_grid;
    ui.add_space(4.0);
    if nav_row(
        ui,
        &palette,
        Icon::House,
        &gettext(locale, "Home"),
        page == Page::Home,
        compact,
    )
    .clicked()
    {
        app.actions.push(Action::Open(Page::Home));
    }
    if nav_row(
        ui,
        &palette,
        Icon::Search,
        &gettext(locale, "Search"),
        page == Page::Search,
        compact,
    )
    .clicked()
    {
        app.actions.push(Action::FocusSearch);
    }
    ui.add_space(10.0);
    ui.painter().hline(
        ui.max_rect().x_range().shrink(4.0),
        ui.cursor().top(),
        egui::Stroke::new(1.0, palette.outline),
    );
    ui.add_space(10.0);

    let filter_id = egui::Id::unique("sidebar-filter");
    let mut filter = ui
        .data(|data| data.get_temp::<Filter>(filter_id))
        .unwrap_or_default();
    let show_search_id = egui::Id::unique("sidebar-show-search");
    let mut show_search = ui
        .data(|data| data.get_temp::<bool>(show_search_id))
        .unwrap_or(false);

    let mut focus_search = false;

    let mut sort = selected_sort(app, filter);
    if compact {
        // One header row and nothing else: the library controls live behind
        // the kebab, which sits at the sidebar's right edge.
        let mut menu = LibraryControls {
            filter,
            sort,
            show_search,
            focus_search: false,
        };
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                library_menu(app, ui, &mut menu);
            });
        });
        filter = menu.filter;
        sort = menu.sort;
        show_search = menu.show_search;
        focus_search = menu.focus_search;
    } else {
        ui.horizontal(|ui| {
            ui.add_space(6.0);
            theme::icon(ui, Icon::Library, 22.0, palette.secondary);
            ui.add_space(2.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                if theme::icon_button(
                    ui,
                    Icon::PanelLeft,
                    16.0,
                    palette.secondary,
                    palette.text,
                    super::keys::platform_shortcut(
                        &gettext(locale, "Hide sidebar (Ctrl+B)"),
                        &gettext(locale, "Hide sidebar (Cmd+B)"),
                    ),
                )
                .clicked()
                {
                    app.actions.push(Action::ToggleSidebar);
                }
                let grid = app.settings.sidebar_grid;
                let (icon, label) = if grid {
                    (Icon::LayoutList, gettext(locale, "Show as list"))
                } else {
                    (Icon::LayoutGrid, gettext(locale, "Show as grid"))
                };
                if theme::icon_button(ui, icon, 16.0, palette.secondary, palette.text, &label)
                    .clicked()
                {
                    app.actions.push(Action::SetLibraryGrid(!grid));
                }
                // One item never deserved a menu: the plus creates directly.
                if theme::icon_button(
                    ui,
                    Icon::Plus,
                    16.0,
                    palette.secondary,
                    palette.text,
                    &gettext(locale, "Create a playlist"),
                )
                .clicked()
                {
                    app.actions.push(Action::ShowDialog(Dialog::CreatePlaylist {
                        name: String::new(),
                        public: false,
                        add_uris: Vec::new(),
                    }));
                }
                if theme::icon_button(
                    ui,
                    Icon::Search,
                    16.0,
                    palette.secondary,
                    palette.text,
                    &gettext(locale, "Search Your Library"),
                )
                .clicked()
                {
                    show_search = !show_search;
                    if show_search {
                        focus_search = true;
                    } else {
                        app.library.filter.clear();
                    }
                }
                // The buttons come first; the heading takes the space left,
                // a little smaller where a translation runs long, and gives way
                // to them in the narrowest sidebar, where the icon still names
                // the section.
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let heading = gettext(locale, "Library");
                    let room = ui.available_width() - 6.0;
                    let fits = [15.0, 14.0, 13.0].into_iter().find(|&size| {
                        ui.painter()
                            .layout_no_wrap(heading.to_string(), theme::bold(size), palette.text)
                            .size()
                            .x
                            <= room
                    });
                    if let Some(size) = fits {
                        theme::text(ui, heading, theme::bold(size), palette.text);
                    }
                });
            });
        });
        ui.add_space(6.0);

        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            for (value, label) in [
                (Filter::Playlists, gettext(locale, "Playlists")),
                (Filter::Albums, gettext(locale, "Albums")),
                (Filter::Artists, gettext(locale, "Artists")),
                (Filter::Podcasts, gettext(locale, "Podcasts")),
            ] {
                if theme::soft_button(ui, &palette, None, &label, filter == value).clicked() {
                    filter = value;
                }
            }
        });
        // A shelf chosen above brings its own sort, for the sort button, the
        // load below and the order of the rows, all in this frame.
        sort = selected_sort(app, filter);
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            sort_menu(app, ui, filter, sort);
            if filter == Filter::Playlists {
                // Translators: Library filter for playlists created by the signed-in user.
                let label = gettext(locale, "By You");
                let by_you = app.settings.library_by_you;
                let response = theme::soft_button(ui, &palette, None, &label, by_you);
                response.widget_info(|| {
                    egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), by_you, &*label)
                });
                if response.clicked() {
                    app.actions.push(Action::SetLibraryByYou(!by_you));
                }
            }
        });
    }
    ui.data_mut(|data| {
        data.insert_temp(filter_id, filter);
        data.insert_temp(show_search_id, show_search);
    });
    // One field for both modes, drawn once, after the branches.
    if show_search {
        ui.add_space(4.0);
        library_search_field(app, ui, focus_search);
    }
    ui.add_space(6.0);

    // Make sure the selected shelf is loading.
    match filter {
        Filter::Playlists => {}
        Filter::Albums => {
            if !app.library.albums.loading
                && app.library.albums.error.is_none()
                && (!app.library.albums.loaded_once
                    || (sort != LibrarySort::Library && app.library.albums.can_load_more()))
            {
                app.actions.push(Action::LoadMore(Page::Albums));
            }
        }
        Filter::Artists => {
            if !app.library.artists.loading
                && app.library.artists.error.is_none()
                && (!app.library.artists.loaded_once
                    || (sort != LibrarySort::Library && app.library.artists.can_load_more()))
            {
                app.actions.push(Action::LoadMore(Page::Artists));
            }
        }
        Filter::Podcasts => {
            if !app.library.shows.loading
                && app.library.shows.error.is_none()
                && (!app.library.shows.loaded_once
                    || (sort != LibrarySort::Library && app.library.shows.can_load_more()))
            {
                app.actions.push(Action::LoadMore(Page::Podcasts));
            }
        }
    }

    let needle = app.library.filter.trim().to_lowercase();
    let mut entries: Vec<Entry> = Vec::new();
    let art = EntryArt::of(app);
    let mut loading = false;
    let mut error: Option<String> = None;
    let mut more_page: Option<Page> = None;
    match filter {
        Filter::Playlists => {
            playlist_rows(app, sort, &needle, &mut entries);
            match &app.library.playlists {
                Loadable::Loaded(_) => {}
                Loadable::Loading | Loadable::NotLoaded => loading = true,
                Loadable::Failed(message) => error = Some(message.clone()),
            }
        }
        Filter::Albums => {
            for saved in &app.library.albums.items {
                let album = &saved.album;
                if !needle.is_empty()
                    && !album.name.to_lowercase().contains(&needle)
                    && !album
                        .artists
                        .iter()
                        .any(|a| a.name.to_lowercase().contains(&needle))
                {
                    continue;
                }
                let artists = crate::api::models::join_names(
                    album.artists.iter().map(|artist| artist.name.as_str()),
                );
                entries.push(Entry {
                    image: pick_image(&album.images, art.row).map(str::to_string),
                    grid_image: pick_image(&album.images, art.grid).map(str::to_string),
                    name: album.name.clone(),
                    subtitle: format!("{} • {artists}", app.album_kind_label(album)),
                    grid_subtitle: artists,
                    page: Page::Album(album.id.clone()),
                    uri: album.uri.clone(),
                    round: false,
                    liked: false,
                    owned: false,
                    editable: false,
                    playlist_index: None,
                    folder: None,
                    depth: 0,
                    added_at: saved_time(saved.added_at.as_deref()),
                });
            }
            loading = app.library.albums.loading && app.library.albums.items.is_empty();
            error = app.library.albums.error.clone();
            if app.library.albums.error.is_none() && app.library.albums.can_load_more() {
                more_page = Some(Page::Albums);
            }
        }
        Filter::Artists => {
            for artist in &app.library.artists.items {
                if !needle.is_empty() && !artist.name.to_lowercase().contains(&needle) {
                    continue;
                }
                entries.push(Entry {
                    image: pick_image(&artist.images, art.row).map(str::to_string),
                    grid_image: pick_image(&artist.images, art.grid).map(str::to_string),
                    name: artist.name.clone(),
                    subtitle: gettext(locale, "Artist").into_owned(),
                    grid_subtitle: String::new(),
                    page: Page::Artist(artist.id.clone()),
                    uri: artist.uri.clone(),
                    round: true,
                    liked: false,
                    owned: false,
                    editable: false,
                    playlist_index: None,
                    folder: None,
                    depth: 0,
                    added_at: None,
                });
            }
            loading = app.library.artists.loading && app.library.artists.items.is_empty();
            error = app.library.artists.error.clone();
            if app.library.artists.error.is_none() && app.library.artists.can_load_more() {
                more_page = Some(Page::Artists);
            }
        }
        Filter::Podcasts => {
            for saved in &app.library.shows.items {
                let show = &saved.show;
                // Audiobooks arrive as shows, but librespot can't play them.
                if app.audiobook_shows.contains(&show.uri) {
                    continue;
                }
                if !needle.is_empty() && !show.name.to_lowercase().contains(&needle) {
                    continue;
                }
                entries.push(Entry {
                    image: pick_image(&show.images, art.row).map(str::to_string),
                    grid_image: pick_image(&show.images, art.grid).map(str::to_string),
                    name: show.name.clone(),
                    // Translators: {publisher} is the podcast's publisher.
                    subtitle: gettext(locale, "Podcast • {publisher}")
                        .replace("{publisher}", &show.publisher),
                    grid_subtitle: show.publisher.clone(),
                    page: Page::Show(show.id.clone()),
                    uri: show.uri.clone(),
                    round: false,
                    liked: false,
                    owned: false,
                    editable: false,
                    playlist_index: None,
                    folder: None,
                    depth: 0,
                    added_at: saved_time(saved.added_at.as_deref()),
                });
            }
            loading = app.library.shows.loading && app.library.shows.items.is_empty();
            error = app.library.shows.error.clone();
            if app.library.shows.error.is_none() && app.library.shows.can_load_more() {
                more_page = Some(Page::Podcasts);
            }
        }
    }

    order_entries(app, filter, sort, &mut entries);
    let custom_order = filter == Filter::Playlists && sort == LibrarySort::Local;
    let pins = app.settings.library_pins();
    let pinned_rows = entries
        .iter()
        .take_while(|entry| pins.iter().any(|key| key == entry.ordering_key()))
        .count();
    let playing_context = app.playing_context_uri();
    let context_playing = app.believed_playing();
    let current_page = app.page().clone();

    crate::autoscroll::show(
        ui,
        "sidebar-list",
        egui::ScrollArea::vertical().auto_shrink([false, false]),
        egui::Vec2b::new(false, true),
        |ui| {
            if egui::DragAndDrop::has_payload_of_type::<DragTrack>(ui.ctx())
                || egui::DragAndDrop::has_payload_of_type::<DragEntry>(ui.ctx())
            {
                super::widgets::scroll_during_drag(ui);
            }
            if loading {
                super::widgets::loading_row(ui, &palette, app.locale);
            }
            if let Some(error) = &error {
                super::widgets::error_row(ui, app, error, None);
            }
            if entries.is_empty() && !loading && error.is_none() {
                ui.add_space(12.0);
                theme::subtle(
                    ui,
                    &palette,
                    &if needle.is_empty() {
                        gettext(app.locale, "Nothing here yet.")
                    } else {
                        gettext(app.locale, "No matches.")
                    },
                );
            }
            if app.settings.sidebar_grid {
                library_grid(
                    app,
                    ui,
                    &entries,
                    filter,
                    custom_order,
                    pinned_rows,
                    grid_art,
                );
                if let Some(page) = more_page {
                    super::widgets::load_more_when_near_end(ui, app, page, true);
                }
                ui.add_space(grid_art.map_or(0.0, |rect| ui.max_rect().bottom() - rect.top()));
                return;
            }

            let compact = app.settings.sidebar_compact;
            let row_height = if compact {
                COMPACT_ROW_HEIGHT
            } else {
                DEFAULT_ROW_HEIGHT
            };
            // Calculate drop positions from fixed row height because rows shift
            // before drawing.
            let list_top = ui.cursor().top();
            let pointer = ui.ctx().pointer_latest_pos().filter(|pos| {
                ui.clip_rect().contains(*pos) && ui.rect_contains_pointer(ui.clip_rect())
            });
            // Tracks may drop on Liked Songs or playlists that take songs
            // from this account.
            let dragging_song = egui::DragAndDrop::has_payload_of_type::<DragTrack>(ui.ctx());
            let drop_target = dragging_song
                .then_some(pointer)
                .flatten()
                .map(|pos| ((pos.y - list_top) / row_height).floor())
                .filter(|row| *row >= 0.0 && *row < entries.len() as f32)
                .map(|row| row as usize)
                .filter(|row| entries[*row].liked || entries[*row].editable);
            // Sidebar entries, including Liked Songs, drop between rows.
            let reordering = egui::DragAndDrop::has_payload_of_type::<DragEntry>(ui.ctx());
            let reorder_slot = reordering.then_some(pointer).flatten().map(|pos| {
                (((pos.y - list_top) / row_height).round().max(0.0) as usize).min(entries.len())
            });
            let art = app.backend.art().clone();
            super::widgets::virtual_rows(ui, entries.len(), row_height, |ui, index| {
                let entry = &entries[index];
                if !app.settings.sidebar_compact
                    && let Some(image) = &entry.image
                {
                    // Prepare the enlarged preview before this row is opened.
                    app.softened_covers.texture(ui.ctx(), &art, image);
                }
                let droppable = entry.liked || entry.editable;
                let drop_hover = drop_target == Some(index);
                let active = entry.folder.is_none() && entry.page == current_page;
                // Liked Songs has no URI of its own here; Spotify plays it
                // as the account's collection context.
                let current = entry_is_playing_context(entry, playing_context.as_deref());
                let playing = context_playing && current;
                let pinned = pins.iter().any(|key| key == entry.ordering_key());
                let (_, rect) = ui.allocate_space(vec2(ui.available_width(), row_height));
                let id = ui.scope_id().with((
                    "library-row",
                    &entry.uri,
                    entry.liked,
                    entry.folder.as_ref().map(|(id, _, _)| id),
                ));
                let response = ui.interact(rect, id, Sense::click_and_drag());
                response.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::Role::Button,
                        ui.is_enabled(),
                        active,
                        if let Some((_, collapsed, _)) = &entry.folder {
                            app.locale.folder_state_label(&entry.name, *collapsed)
                        } else {
                            entry.name.clone()
                        },
                    )
                });
                // Animate rows around the current track or entry drop target.
                let shift = ui.ctx().animate_value_with_time(
                    ui.scope_id().with(("drop-shift", index)),
                    if let Some(slot) = reorder_slot {
                        if index < slot { -4.0 } else { 4.0 }
                    } else {
                        match drop_target {
                            Some(target) if index < target => -4.0,
                            Some(target) if index > target => 4.0,
                            _ => 0.0,
                        }
                    },
                    crate::motion::seconds(ui.ctx(), 0.12),
                );
                let rect = rect.translate(vec2(0.0, shift));
                // Set when the cover play button takes a click, so a double
                // click on it does not also play from the row.
                let mut cover_took_click = false;
                // The cover's own control, when the row drew one, so its
                // right click can open the row's menu.
                let mut cover: Option<egui::Response> = None;
                if ui.is_rect_visible(rect) {
                    if active {
                        ui.painter()
                            .rect_filled(rect, CornerRadius::same(6), palette.surface);
                    } else if response.hovered() {
                        ui.painter().rect_filled(
                            rect,
                            CornerRadius::same(6),
                            palette.surface_hover.gamma_multiply(0.6),
                        );
                    }
                    if drop_hover {
                        ui.painter().rect_filled(
                            rect,
                            CornerRadius::same(6),
                            palette.accent.gamma_multiply(0.18),
                        );
                        ui.painter().rect_stroke(
                            rect,
                            CornerRadius::same(6),
                            egui::Stroke::new(1.5, palette.accent),
                            egui::StrokeKind::Inside,
                        );
                    }
                    let name_color = if playing {
                        palette.accent
                    } else {
                        palette.text
                    };
                    let indent = f32::from(entry.depth) * 14.0;
                    if entry.folder.is_some() && compact {
                        // A folder is a cover-shaped tile with the library
                        // mark on it, still one click to roll it up or open.
                        let cover_rect = compact_cover_rect(rect, entry.depth);
                        ui.painter().rect_filled(
                            cover_rect,
                            CornerRadius::same(6),
                            palette.surface,
                        );
                        Icon::Library
                            .image(palette.secondary, COMPACT_COVER * 0.5)
                            .paint_at(
                                ui,
                                Rect::from_center_size(
                                    cover_rect.center(),
                                    Vec2::splat(COMPACT_COVER * 0.5),
                                ),
                            );
                        // The tile has no chevron beside it as a named row
                        // does, so a badge in its bottom left corner says
                        // whether the folder is open, opposite the pin's.
                        if let Some((_, collapsed, _)) = &entry.folder {
                            let icon_rect = compact_folder_state_rect(cover_rect);
                            ui.painter().circle_filled(
                                icon_rect.center(),
                                icon_rect.width() / 2.0,
                                egui::Color32::from_black_alpha(170),
                            );
                            compact_folder_state_icon(*collapsed)
                                .image(egui::Color32::WHITE, 9.0)
                                .paint_at(
                                    ui,
                                    Rect::from_center_size(icon_rect.center(), Vec2::splat(9.0)),
                                );
                        }
                        if pinned {
                            let icon_rect = Rect::from_center_size(
                                pos2(cover_rect.right() - 5.0, cover_rect.bottom() - 5.0),
                                Vec2::splat(11.0),
                            );
                            ui.painter().circle_filled(
                                icon_rect.center(),
                                icon_rect.width() / 2.0,
                                egui::Color32::from_black_alpha(170),
                            );
                            Icon::Pin.image(egui::Color32::WHITE, 9.0).paint_at(
                                ui,
                                Rect::from_center_size(icon_rect.center(), Vec2::splat(9.0)),
                            );
                        }
                        if playing {
                            let icon_rect = Rect::from_center_size(
                                pos2(cover_rect.right() - 6.0, cover_rect.top() + 6.0),
                                Vec2::splat(12.0),
                            );
                            ui.painter().circle_filled(
                                icon_rect.center(),
                                icon_rect.width() / 2.0,
                                egui::Color32::from_black_alpha(170),
                            );
                            Icon::Volume2.image(palette.accent, 10.0).paint_at(
                                ui,
                                Rect::from_center_size(icon_rect.center(), Vec2::splat(10.0)),
                            );
                        }
                    } else if let Some((_, collapsed, _)) = &entry.folder {
                        let chevron = if *collapsed {
                            Icon::ChevronRight
                        } else {
                            Icon::ChevronDown
                        };
                        let left = rect.left() + LIBRARY_ITEM_PADDING + indent;
                        chevron.image(palette.secondary, 16.0).paint_at(
                            ui,
                            Rect::from_center_size(
                                pos2(left + 8.0, rect.center().y),
                                Vec2::splat(16.0),
                            ),
                        );
                        Icon::Library.image(palette.secondary, 20.0).paint_at(
                            ui,
                            Rect::from_center_size(
                                pos2(left + 30.0, rect.center().y),
                                Vec2::splat(20.0),
                            ),
                        );
                        let text_left = left + 46.0;
                        let text_right = rect.right() - LIBRARY_ITEM_PADDING;
                        let painter = ui.painter().with_clip_rect(Rect::from_min_max(
                            pos2(text_left, rect.top()),
                            pos2(text_right, rect.bottom()),
                        ));
                        crate::bidi::paint_line(
                            &painter,
                            text_left,
                            text_right,
                            rect.center().y - 9.0,
                            &entry.name,
                            theme::medium(14.0),
                            name_color,
                        );
                        crate::bidi::paint_line(
                            &painter,
                            text_left,
                            text_right,
                            rect.center().y + 10.0,
                            &entry.subtitle,
                            theme::regular(12.5),
                            palette.secondary,
                        );
                    } else if compact {
                        // A compact row is its cover: no name, no subtitle,
                        // no chevron. The accessible name still carries it.
                        let cover_rect = compact_cover_rect(rect, entry.depth);
                        if entry.liked {
                            liked_cover(ui, cover_rect, 6.0);
                        } else {
                            super::widgets::paint_cover(
                                ui,
                                &palette,
                                entry.image.as_deref(),
                                cover_rect,
                                if entry.round {
                                    cover_rect.width() / 2.0
                                } else {
                                    6.0
                                },
                                if entry.round { Icon::User } else { Icon::Music },
                                Some(app.backend.art()),
                            );
                        }
                        if playing {
                            ui.painter().rect_stroke(
                                cover_rect,
                                CornerRadius::same(if entry.round {
                                    (cover_rect.width() / 2.0).min(127.0) as u8
                                } else {
                                    6
                                }),
                                egui::Stroke::new(2.0, palette.accent),
                                egui::StrokeKind::Inside,
                            );
                        }
                        if pinned {
                            let icon_rect = Rect::from_center_size(
                                pos2(cover_rect.right() - 5.0, cover_rect.bottom() - 5.0),
                                Vec2::splat(11.0),
                            );
                            ui.painter().circle_filled(
                                icon_rect.center(),
                                icon_rect.width() / 2.0,
                                egui::Color32::from_black_alpha(170),
                            );
                            Icon::Pin.image(egui::Color32::WHITE, 9.0).paint_at(
                                ui,
                                Rect::from_center_size(icon_rect.center(), Vec2::splat(9.0)),
                            );
                        }
                        let (took_click, play) =
                            compact_play_button(app, ui, entry, rect, cover_rect, current);
                        cover_took_click = took_click;
                        cover = play;
                    } else {
                        let cover_rect = Rect::from_center_size(
                            pos2(
                                rect.left() + LIBRARY_ITEM_PADDING + indent + 22.0,
                                rect.center().y,
                            ),
                            Vec2::splat(ROW_ART),
                        );
                        if entry.liked {
                            liked_cover(ui, cover_rect, 6.0);
                        } else {
                            super::widgets::paint_cover(
                                ui,
                                &palette,
                                entry.image.as_deref(),
                                cover_rect,
                                if entry.round { 22.0 } else { 6.0 },
                                if entry.round { Icon::User } else { Icon::Music },
                                Some(app.backend.art()),
                            );
                        }
                        let text_left = cover_rect.right() + 12.0;
                        let text_right = rect.right()
                            - if playing || pinned {
                                28.0
                            } else {
                                LIBRARY_ITEM_PADDING
                            };
                        let painter = ui.painter().with_clip_rect(Rect::from_min_max(
                            pos2(text_left, rect.top()),
                            pos2(text_right, rect.bottom()),
                        ));
                        crate::bidi::paint_line(
                            &painter,
                            text_left,
                            text_right,
                            rect.center().y - 9.0,
                            &entry.name,
                            theme::medium(14.0),
                            name_color,
                        );
                        crate::bidi::paint_line(
                            &painter,
                            text_left,
                            text_right,
                            rect.center().y + 10.0,
                            &entry.subtitle,
                            theme::regular(12.5),
                            palette.secondary,
                        );
                        // Hovering the art offers to play right from here.
                        let (took_click, play) =
                            cover_play_button(app, ui, entry, cover_rect, &response, current);
                        cover_took_click = took_click;
                        cover = play;
                    }
                    // A compact row marks its playing and pinned state on the
                    // cover, so the kebab keeps the right edge to itself.
                    if !compact {
                        if playing {
                            let icon_rect = Rect::from_center_size(
                                pos2(rect.right() - 16.0, rect.center().y),
                                Vec2::splat(16.0),
                            );
                            Icon::Volume2
                                .image(palette.accent, 16.0)
                                .paint_at(ui, icon_rect);
                        } else if pinned {
                            let icon_rect = Rect::from_center_size(
                                pos2(rect.right() - 16.0, rect.center().y),
                                Vec2::splat(13.0),
                            );
                            Icon::Pin
                                .image(palette.secondary, 13.0)
                                .paint_at(ui, icon_rect);
                        }
                    }
                    // Rows that cannot take the song step back a little.
                    if dragging_song && !droppable {
                        ui.painter().rect_filled(
                            rect,
                            CornerRadius::same(6),
                            palette.panel.gamma_multiply(0.5),
                        );
                    }
                }
                if let Some(cover) = &cover {
                    cover_right_click(app, cover, entry, custom_order);
                }
                let menu_took_click =
                    compact && row_menu_button(app, ui, rect, &response, entry, custom_order);
                finish_entry_interaction(
                    app,
                    ui,
                    &response,
                    entry,
                    cover_took_click || menu_took_click,
                    custom_order,
                    true,
                );
            });
            if let Some(slot) = reorder_slot {
                // A line in the gap the rows opened, so the eye lands
                // where the row will.
                let y = list_top + slot as f32 * row_height;
                ui.painter().hline(
                    ui.max_rect().x_range().shrink(6.0),
                    y,
                    egui::Stroke::new(2.0, palette.accent),
                );
                if ui.input(|input| input.pointer.button_released(egui::PointerButton::Primary))
                    && let Some(drag) = egui::DragAndDrop::take_payload::<DragEntry>(ui.ctx())
                {
                    if filter == Filter::Playlists {
                        drop_playlist_row(app, &entries, pinned_rows, slot, &drag.uri);
                    } else {
                        drop_row(app, &entries, pinned_rows, slot, &drag.uri);
                    }
                }
            }
            if let Some(page) = more_page {
                super::widgets::load_more_when_near_end(ui, app, page, true);
            }
        },
    );
}

const EXPANDED_ART_GAP: f32 = 10.0;
const LIBRARY_ITEM_PADDING: f32 = 8.0;
/// The cover of a list row.
const ROW_ART: f32 = 44.0;

/// How far a compact row's cover steps in for each folder it sits inside.
/// The rail is only as wide as one cover, so nesting cannot be shown by
/// stepping the art aside alone: a nested row's cover also shrinks by the
/// same amount, which keeps it fully inside its row however deep the folder
/// goes.
const COMPACT_INDENT_STEP: f32 = 3.0;
/// The smallest a compact row's play chip or kebab may be drawn, so both stay
/// reachable however small the cover gets.
const COMPACT_CHIP_MIN: f32 = 14.0;
/// How much of the compact play chip's radius is its dark halo.
const COMPACT_PLAY_HALO: f32 = 1.5;
/// The gap between a chip and the cover's edge.
const COMPACT_CHIP_INSET: f32 = 1.0;
/// The clear space the two stacked chips keep between them.
const COMPACT_CHIP_GAP: f32 = 2.0;
/// The smallest a nested compact cover may shrink to: enough for both chips at
/// their smallest, the insets around them and the gap between them. Any less
/// and the play chip and the kebab would have to share a corner.
const COMPACT_COVER_MIN: f32 = COMPACT_CHIP_MIN * 2.0 + COMPACT_CHIP_INSET * 2.0 + COMPACT_CHIP_GAP;

/// Where a compact folder tile shows whether it is open: its bottom left
/// corner, the size of the pin badge in the corner opposite.
fn compact_folder_state_rect(cover_rect: Rect) -> Rect {
    Rect::from_center_size(
        pos2(cover_rect.left() + 5.0, cover_rect.bottom() - 5.0),
        Vec2::splat(11.0),
    )
}

/// The chevron a compact folder tile shows, as a named folder row does.
fn compact_folder_state_icon(collapsed: bool) -> Icon {
    if collapsed {
        Icon::ChevronRight
    } else {
        Icon::ChevronDown
    }
}

/// The square cover of a compact row, centred on the row. A row inside
/// folders steps in by one `COMPACT_INDENT_STEP` per level and shrinks by the
/// same amount, down to `COMPACT_COVER_MIN`, so the indent never pushes it
/// outside the row and its two chips always have room.
fn compact_cover_rect(row: Rect, depth: u8) -> Rect {
    let step = f32::from(depth) * COMPACT_INDENT_STEP;
    let side = (COMPACT_COVER - step).max(COMPACT_COVER_MIN);
    let room = (row.width() - LIBRARY_ITEM_PADDING * 2.0 - side).max(0.0);
    let indent = step.min(room);
    Rect::from_center_size(
        pos2(
            row.left() + LIBRARY_ITEM_PADDING + indent + side / 2.0,
            row.center().y,
        ),
        Vec2::splat(side),
    )
}

/// The side of a chip drawn on a compact cover: half the cover for the play
/// chip, a little less for the kebab, never under the tap target and never
/// more than the cover's own half, so two of them still fit one on top of the
/// other.
fn compact_chip_side(cover_side: f32, share: f32) -> f32 {
    // Two stacked chips need `2 * side + 2 * inset + gap` of the cover's
    // height, so neither may outgrow what that leaves for it.
    let room = (cover_side - COMPACT_CHIP_INSET * 2.0 - COMPACT_CHIP_GAP) / 2.0;
    (cover_side * share)
        .max(COMPACT_CHIP_MIN)
        .min(room)
        .max(0.0)
}

const GRID_MIN_CARD_WIDTH: f32 = 108.0;
const GRID_MAX_COLUMNS: usize = 4;
const GRID_TEXT_HEIGHT: f32 = 44.0;

#[derive(Clone, Copy)]
struct GridLayout {
    columns: usize,
    card_width: f32,
    card_height: f32,
    row_height: f32,
}

fn grid_layout(width: f32) -> GridLayout {
    let columns = ((width / GRID_MIN_CARD_WIDTH).floor() as usize).clamp(2, GRID_MAX_COLUMNS);
    let card_width = (width / columns as f32).max(1.0);
    let card_height = card_width + GRID_TEXT_HEIGHT;
    GridLayout {
        columns,
        card_width,
        card_height,
        row_height: card_height,
    }
}

fn paint_grid_text(
    ui: &egui::Ui,
    rect: Rect,
    text: &str,
    font: egui::FontId,
    color: egui::Color32,
) {
    let galley = crate::bidi::layout(
        ui.painter(),
        text,
        font,
        color,
        rect.width(),
        1,
        Some(crate::bidi::ELLIPSIS),
    );
    ui.painter()
        .galley(crate::bidi::galley_pos(rect, &galley), galley, color);
}

fn grid_reorder_slot(
    pointer: egui::Pos2,
    origin: egui::Pos2,
    layout: GridLayout,
    count: usize,
) -> usize {
    let row = ((pointer.y - origin.y) / layout.row_height)
        .floor()
        .max(0.0) as usize;
    let column = ((pointer.x - origin.x) / layout.card_width)
        .floor()
        .max(0.0)
        .min((layout.columns - 1) as f32) as usize;
    let after = pointer.x - origin.x - column as f32 * layout.card_width > layout.card_width / 2.0;
    (row * layout.columns + column + usize::from(after)).min(count)
}

fn library_grid(
    app: &mut App,
    ui: &mut egui::Ui,
    entries: &[Entry],
    filter: Filter,
    custom_order: bool,
    pinned_rows: usize,
    grid_art: Option<Rect>,
) {
    if entries.is_empty() {
        return;
    }
    let palette = app.palette;
    let pins = app.settings.library_pins();
    let playing_context = app.playing_context_uri();
    let context_playing = app.believed_playing();
    let current_page = app.page().clone();
    let layout = grid_layout(ui.available_width());
    let origin = ui.cursor().min;
    let pointer = ui.ctx().pointer_latest_pos().filter(|pos| {
        ui.clip_rect().contains(*pos)
            && ui.rect_contains_pointer(ui.clip_rect())
            && !grid_art.is_some_and(|art| art.contains(*pos))
    });
    let dragging_song = egui::DragAndDrop::has_payload_of_type::<DragTrack>(ui.ctx());
    let reordering = egui::DragAndDrop::has_payload_of_type::<DragEntry>(ui.ctx());
    let reorder_slot = reordering
        .then_some(pointer)
        .flatten()
        .map(|pointer| grid_reorder_slot(pointer, origin, layout, entries.len()));
    let row_count = entries.len().div_ceil(layout.columns);
    let grid_id = ui.unique_id().with("library-grid");

    super::widgets::virtual_rows(ui, row_count, layout.row_height, |ui, row| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let start = row * layout.columns;
            let end = (start + layout.columns).min(entries.len());
            for index in start..end {
                let entry = &entries[index];
                let entry_id = (
                    entry.ordering_key(),
                    entry.liked,
                    entry.folder.as_ref().map(|(id, _, _)| id.as_str()),
                );
                ui.scope_builder(
                    egui::UiBuilder::new().scope_id(grid_id.with(entry_id)),
                    |ui| {
                        let active = entry.folder.is_none() && entry.page == current_page;
                        let playing_here =
                            entry_is_playing_context(entry, playing_context.as_deref());
                        let playing = context_playing && playing_here;
                        let pinned = pins.iter().any(|key| key == entry.ordering_key());
                        let droppable = entry.liked || entry.editable;
                        let (rect, response) = ui.allocate_exact_size(
                            vec2(layout.card_width, layout.card_height),
                            Sense::click_and_drag(),
                        );
                        response.widget_info(|| {
                            egui::WidgetInfo::selected(
                                egui::Role::Button,
                                ui.is_enabled(),
                                active,
                                if let Some((_, collapsed, _)) = &entry.folder {
                                    app.locale.folder_state_label(&entry.name, *collapsed)
                                } else {
                                    entry.name.clone()
                                },
                            )
                        });
                        let cover_rect = Rect::from_min_size(
                            rect.min + Vec2::splat(LIBRARY_ITEM_PADDING),
                            Vec2::splat(layout.card_width - LIBRARY_ITEM_PADDING * 2.0),
                        );
                        let mut cover_took_click = false;
                        if ui.is_rect_visible(rect) {
                            if active {
                                ui.painter().rect_filled(
                                    rect,
                                    CornerRadius::same(6),
                                    palette.surface,
                                );
                            } else if response.hovered() {
                                ui.painter().rect_filled(
                                    rect,
                                    CornerRadius::same(6),
                                    palette.surface_hover.gamma_multiply(0.6),
                                );
                            }
                            if entry.liked {
                                liked_cover(ui, cover_rect, 6.0);
                            } else if entry.folder.is_some() {
                                ui.painter().rect_filled(
                                    cover_rect,
                                    CornerRadius::same(6),
                                    palette.surface,
                                );
                                Icon::Library
                                    .image(palette.secondary, layout.card_width * 0.3)
                                    .paint_at(
                                        ui,
                                        Rect::from_center_size(
                                            cover_rect.center(),
                                            Vec2::splat(layout.card_width * 0.3),
                                        ),
                                    );
                            } else {
                                super::widgets::paint_cover(
                                    ui,
                                    &palette,
                                    entry.grid_image.as_deref().or(entry.image.as_deref()),
                                    cover_rect,
                                    if entry.round {
                                        layout.card_width / 2.0
                                    } else {
                                        6.0
                                    },
                                    if entry.round { Icon::User } else { Icon::Music },
                                    Some(app.backend.art()),
                                );
                            }

                            cover_took_click = grid_play_button(
                                app,
                                ui,
                                entry,
                                cover_rect,
                                &response,
                                playing_here,
                            );

                            let text_left = rect.left() + LIBRARY_ITEM_PADDING;
                            let text_width = (rect.width() - LIBRARY_ITEM_PADDING * 2.0).max(0.0);
                            paint_grid_text(
                                ui,
                                Rect::from_min_size(
                                    pos2(text_left, cover_rect.bottom() + 4.0),
                                    vec2(text_width, 18.0),
                                ),
                                &entry.name,
                                theme::medium(13.5),
                                if playing {
                                    palette.accent
                                } else {
                                    palette.text
                                },
                            );
                            paint_grid_text(
                                ui,
                                Rect::from_min_size(
                                    pos2(text_left, cover_rect.bottom() + 23.0),
                                    vec2(text_width, 17.0),
                                ),
                                &entry.grid_subtitle,
                                theme::regular(12.0),
                                palette.secondary,
                            );

                            if pinned {
                                let pin_rect = grid_pin_rect(cover_rect);
                                ui.painter().circle_filled(
                                    pin_rect.center(),
                                    pin_rect.width() / 2.0,
                                    egui::Color32::from_black_alpha(170),
                                );
                                Icon::Pin.image(egui::Color32::WHITE, 12.0).paint_at(
                                    ui,
                                    Rect::from_center_size(pin_rect.center(), Vec2::splat(12.0)),
                                );
                            }
                            if dragging_song && !droppable {
                                ui.painter().rect_filled(
                                    rect,
                                    CornerRadius::same(6),
                                    palette.panel.gamma_multiply(0.5),
                                );
                            } else if dragging_song
                                && droppable
                                && pointer.is_some_and(|pos| rect.contains(pos))
                            {
                                ui.painter().rect_stroke(
                                    cover_rect,
                                    CornerRadius::same(6),
                                    egui::Stroke::new(2.0, palette.accent),
                                    egui::StrokeKind::Inside,
                                );
                            }
                            if reorder_slot == Some(index) {
                                ui.painter().vline(
                                    rect.left(),
                                    rect.y_range(),
                                    egui::Stroke::new(2.0, palette.accent),
                                );
                            }
                            if index + 1 == entries.len() && reorder_slot == Some(entries.len()) {
                                ui.painter().vline(
                                    rect.right(),
                                    rect.y_range(),
                                    egui::Stroke::new(2.0, palette.accent),
                                );
                            }
                        }

                        finish_entry_interaction(
                            app,
                            ui,
                            &response,
                            entry,
                            cover_took_click,
                            custom_order,
                            pointer.is_some(),
                        );
                    },
                );
            }
        });
    });

    if let Some(slot) = reorder_slot
        && ui.input(|input| input.pointer.button_released(egui::PointerButton::Primary))
        && let Some(drag) = egui::DragAndDrop::take_payload::<DragEntry>(ui.ctx())
    {
        if filter == Filter::Playlists {
            drop_playlist_row(app, entries, pinned_rows, slot, &drag.uri);
        } else {
            drop_row(app, entries, pinned_rows, slot, &drag.uri);
        }
    }
}

/// A row's menu, opened by a right click on the row or by its kebab button.
/// The two take the same path, so nothing is reachable only by right click.
fn entry_menu(app: &mut App, response: &egui::Response, entry: &Entry, custom_order: bool) {
    if !entry_has_menu(entry) {
        return;
    }
    fastframe_ui::Menu::new().show_context(response, |ui| {
        entry_menu_items(ui, app, entry, custom_order);
    });
}

/// The id of the menu a right click on a cover's play control opens, from
/// that control's own id, so the control can tell whether its menu is open.
fn cover_menu_id(cover: egui::Id) -> egui::Id {
    cover.with("library-cover-menu")
}

/// The cover sits over its row, so a right click on it would otherwise be
/// swallowed by the play control. This opens the row's menu at the pointer,
/// which is what a right click anywhere on the row does.
fn cover_right_click(app: &mut App, cover: &egui::Response, entry: &Entry, custom_order: bool) {
    if !entry_has_menu(entry) {
        return;
    }
    fastframe_ui::Menu::new()
        .id(cover_menu_id(cover.id))
        .show_context(cover, |ui| {
            entry_menu_items(ui, app, entry, custom_order);
        });
}

/// Whether a row offers a menu at all: every row with a URI, and Liked
/// Songs, which has none of its own.
fn entry_has_menu(entry: &Entry) -> bool {
    !entry.uri.is_empty() || entry.liked || entry.folder.is_some()
}

/// The entries of a row's menu, shared by the right click and the kebab.
fn entry_menu_items(
    ui: &mut fastframe_ui::MenuUi<'_>,
    app: &mut App,
    entry: &Entry,
    custom_order: bool,
) {
    if let Some((folder_id, collapsed, _)) = &entry.folder {
        // A folder holds no context of its own, so it offers the one thing it
        // can do: open or close it. The guide promises every compact row a
        // menu, and this is the action that keeps that promise true.
        ui.ui().set_min_width(200.0);
        ui.ui().set_max_width(300.0);
        let label = if *collapsed {
            gettext(app.locale, "Expand folder")
        } else {
            gettext(app.locale, "Collapse folder")
        };
        if super::widgets::menu_item(
            ui,
            &app.palette,
            // The chevron the folder shows once the item is chosen.
            Some(compact_folder_state_icon(!*collapsed)),
            &label,
        ) {
            app.actions
                .push(Action::ToggleLibraryFolder(folder_id.clone()));
        }
    } else if !entry.uri.is_empty() {
        let owned_playlist = entry
            .owned
            .then_some(entry.playlist_index)
            .flatten()
            .and_then(|index| {
                app.library
                    .playlists
                    .get()
                    .and_then(|list| list.get(index))
                    .cloned()
            });
        super::widgets::context_menu_items(
            ui,
            app,
            &entry.uri,
            &entry.name,
            owned_playlist.as_ref(),
        );
        pin_menu(app, ui, entry.ordering_key());
        if custom_order
            && super::widgets::menu_item(
                ui,
                &app.palette,
                Some(Icon::Clock),
                &gettext(app.locale, "Sort by recently played"),
            )
        {
            app.actions.push(Action::SetLibrarySort {
                shelf: Filter::Playlists,
                sort: LibrarySort::RecentlyPlayed,
            });
        }
    } else if entry.liked {
        // The same width as every other menu; without it the menu
        // stretches as wide as the window.
        ui.ui().set_min_width(200.0);
        ui.ui().set_max_width(300.0);
        if super::widgets::menu_item(
            ui,
            &app.palette,
            Some(Icon::Play),
            &gettext(app.locale, "Play"),
        ) && let Some(user) = &app.user
        {
            app.actions.push(Action::PlayContext {
                uri: crate::link::liked_songs_uri(&user.id),
                offset_uri: None,
                offset_index: None,
            });
        }
        pin_menu(app, ui, entry.ordering_key());
    }
}

/// Whether the pointer is over the row itself, from the row rectangle the
/// list already knows, so the kebab can show while the pointer is there.
fn row_under_pointer(ui: &egui::Ui, rect: Rect) -> bool {
    ui.is_enabled() && ui.rect_contains_pointer(rect)
}

/// The kebab at a compact row's right edge. It stays out of the way until
/// the row is hovered or focused, or its own menu is open, and then opens
/// the same menu a right click on the row does.
fn row_menu_button(
    app: &mut App,
    ui: &mut egui::Ui,
    row_rect: Rect,
    row: &egui::Response,
    entry: &Entry,
    custom_order: bool,
) -> bool {
    let cover = compact_cover_rect(row_rect, entry.depth);
    let rect = compact_menu_rect(cover);
    // Keyed by the row itself, never by its position: a background update can
    // reorder the list while a menu is open, and a menu keyed to an index
    // would then act on whichever playlist moved into that place.
    let id = ui.scope_id().with(("library-row-menu", entry.menu_key()));
    // The menu's id is also its egui popup id; reading it back lets the
    // button stay put while its own menu is open.
    let menu_id = id.with("menu");
    let focused = ui.memory(|memory| memory.has_focus(id));
    let open = egui::Popup::is_id_open(ui.ctx(), menu_id);
    let over_row = row_under_pointer(ui, row_rect);
    // An idle row claims nothing here: its corner stays the row's own, for
    // clicks and drag starts, and holds no unnamed target. The button exists
    // while the row shows it, while it has the focus and while its menu is
    // open, so the focus and the menu outlive the pointer leaving the row.
    if !(over_row || row.hovered() || focused || open || row.has_focus()) {
        return false;
    }
    let button = ui.interact(rect, id, Sense::click());
    // Translators: The button that opens a Library row's menu. {name} is the playlist, album, artist, or podcast.
    let label = gettext(app.locale, "More options for {name}").replace("{name}", &entry.name);
    button.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label.clone())
    });
    // It sits on the artwork, so it keeps its own dark disc to read against
    // whatever the cover shows.
    let disc = if button.hovered() || open || button.has_focus() {
        egui::Color32::from_black_alpha(200)
    } else {
        egui::Color32::from_black_alpha(150)
    };
    ui.painter()
        .circle_filled(rect.center(), rect.width() / 2.0, disc);
    // The glyph scales with its chip, so a smaller chip is not all glyph.
    let glyph = (rect.width() * 0.75).min(12.0);
    Icon::Ellipsis.image(egui::Color32::WHITE, glyph).paint_at(
        ui,
        Rect::from_center_size(rect.center(), Vec2::splat(glyph)),
    );
    theme::focus_ring(ui, &button);
    fastframe_ui::Menu::new().id(menu_id).show(&button, |ui| {
        entry_menu_items(ui, app, entry, custom_order);
    });
    // The chip sits on the row it belongs to, so a click on it must not also
    // open the page, exactly as with the cover's play button.
    button.clicked()
}

fn pin_menu(app: &mut App, ui: &mut fastframe_ui::MenuUi<'_>, key: &str) {
    let mut pins = app.settings.library_pins();
    let pinned = pins.iter().any(|held| held == key);
    let label = if pinned {
        gettext(app.locale, "Unpin")
    } else {
        gettext(app.locale, "Pin to top")
    };
    if super::widgets::menu_item(
        ui,
        &app.palette,
        Some(if pinned { Icon::PinOff } else { Icon::Pin }),
        &label,
    ) {
        if pinned {
            pins.retain(|held| held != key);
        } else {
            pins.push(key.to_string());
        }
        app.actions.push(Action::ArrangeLibrary {
            pinned: pins,
            playlist_order: None,
        });
    }
}

/// Drops within the pin block arrange pins. Below it, a drop unpins the
/// moved row and saves the full playlist arrangement at the chosen gap.
fn drop_playlist_row(app: &mut App, entries: &[Entry], pinned_rows: usize, slot: usize, key: &str) {
    if key != LIKED_SONGS_KEY
        && !app
            .library
            .playlists
            .get()
            .is_some_and(|playlists| playlists.iter().any(|playlist| playlist.uri == key))
    {
        return;
    }
    let was_pinned = app.settings.library_pins().iter().any(|held| held == key);
    if slot < pinned_rows || (was_pinned && slot == pinned_rows) {
        drop_row(app, entries, pinned_rows, slot, key);
        return;
    }
    let mut pins = app.settings.library_pins();
    pins.retain(|held| held != key);
    let mut order = full_playlist_order(app);
    let anchor = entries
        .iter()
        .skip(slot)
        .find_map(|entry| {
            if let Some((id, _, _)) = &entry.folder {
                // A drop before a collapsed folder precedes its first child
                // when switching to the flat local arrangement.
                let start = app.rootlist.iter().position(|row| matches!(row, crate::player::RootlistEntry::FolderStart { id: found, .. } if found == id))?;
                app.rootlist[start + 1..].iter().find_map(|row| match row {
                    crate::player::RootlistEntry::Playlist(held) if held != key && order.contains(held) => Some(held.as_str()),
                    _ => None,
                })
            } else {
                let held = entry.ordering_key();
                (!held.is_empty() && held != key).then_some(held)
            }
        })
        .map(str::to_string);
    order.retain(|held| held != key);
    let at = anchor
        .and_then(|anchor| order.iter().position(|held| *held == anchor))
        .unwrap_or(order.len());
    order.insert(at, key.to_string());
    app.actions.push(Action::ArrangeLibrary {
        pinned: pins,
        playlist_order: Some(order),
    });
}

/// Every unpinned loaded playlist in the selected shelf order, including
/// rows hidden by a search or collapsed folder. A drag snapshots this
/// whole arrangement before applying its new local position.
fn full_playlist_order(app: &App) -> Vec<String> {
    let Some(playlists) = app.library.playlists.get() else {
        return Vec::new();
    };
    let mut entries: Vec<_> = playlists
        .iter()
        .enumerate()
        .map(|(index, playlist)| {
            playlist_entry(
                app.locale,
                playlist,
                index,
                app.user_id().unwrap_or(""),
                false,
                0,
                EntryArt::of(app),
            )
        })
        .collect();
    entries.push(liked_entry(app));
    order_entries(
        app,
        Filter::Playlists,
        selected_sort(app, Filter::Playlists),
        &mut entries,
    );
    let pins = app.settings.library_pins();
    entries
        .iter()
        .map(|entry| entry.ordering_key().to_string())
        .filter(|key| !pins.contains(key))
        .collect()
}

/// Reorders the pin block without disturbing pins on another shelf.
fn drop_row(app: &mut App, entries: &[Entry], pinned_rows: usize, slot: usize, key: &str) {
    let mut pins = app.settings.library_pins();
    pins.retain(|held| held != key);
    if slot <= pinned_rows {
        let anchor = entries[..pinned_rows]
            .iter()
            .skip(slot)
            .map(Entry::ordering_key)
            .find(|held| *held != key);
        let at = anchor
            .and_then(|anchor| pins.iter().position(|held| held == anchor))
            .unwrap_or(pins.len());
        pins.insert(at, key.to_string());
    }
    app.actions.push(Action::ArrangeLibrary {
        pinned: pins,
        playlist_order: None,
    });
}

/// The purple-to-blue Liked Songs tile.
pub fn liked_cover(ui: &egui::Ui, rect: Rect, radius: f32) {
    let texture_id = egui::Id::unique("liked-cover-gradient");
    let texture = ui
        .data(|data| data.get_temp::<egui::TextureHandle>(texture_id))
        .unwrap_or_else(|| {
            let size = 64;
            let lerp = |a: u8, b: u8, t: f32| (a as f32 + (b as f32 - a as f32) * t) as u8;
            let top_left = [0x45, 0x0a, 0xf5];
            let top_right = [0x6a, 0x3a, 0xe8];
            let bottom_left = [0x8e, 0x9f, 0xe5];
            let bottom_right = [0xc4, 0xef, 0xd9];
            let pixels = (0..size)
                .flat_map(|y| {
                    let y = y as f32 / (size - 1) as f32;
                    (0..size).map(move |x| {
                        let x = x as f32 / (size - 1) as f32;
                        egui::Color32::from_rgb(
                            lerp(
                                lerp(top_left[0], top_right[0], x),
                                lerp(bottom_left[0], bottom_right[0], x),
                                y,
                            ),
                            lerp(
                                lerp(top_left[1], top_right[1], x),
                                lerp(bottom_left[1], bottom_right[1], x),
                                y,
                            ),
                            lerp(
                                lerp(top_left[2], top_right[2], x),
                                lerp(bottom_left[2], bottom_right[2], x),
                                y,
                            ),
                        )
                    })
                })
                .collect();
            let texture = ui.ctx().load_texture(
                "liked-cover-gradient",
                egui::ColorImage::new([size, size], pixels),
                egui::TextureOptions::LINEAR,
            );
            ui.data_mut(|data| data.insert_temp(texture_id, texture.clone()));
            texture
        });
    egui::Image::new(&texture)
        .corner_radius(CornerRadius::same(radius.min(127.0) as u8))
        .paint_at(ui, rect);
    let size = rect.width() * 0.45;
    let icon_rect = Rect::from_center_size(rect.center(), Vec2::splat(size));
    Icon::HeartFilled
        .image(egui::Color32::WHITE, size)
        .paint_at(ui, icon_rect);
}

#[cfg(all(test, feature = "demo"))]
mod ordering_tests {
    use super::*;
    use crate::api::models::Playlist;
    use crate::settings::Settings;

    const TEST_ART: EntryArt = EntryArt { row: 64, grid: 300 };

    /// Create an isolated demo application with deliberately nonalphabetical rows
    /// and known recent plays so ordering tests can distinguish each sort mode.
    fn app(name: &str) -> App {
        let root =
            std::env::temp_dir().join(format!("spotifast-order-{name}-{}", std::process::id()));
        let mut app = App::new(
            &crate::backend::Waker::default(),
            crate::paths::AppDirs {
                config: root.join("config"),
                state: root.join("state"),
                cache: root.join("cache"),
            },
            Settings::default(),
            crate::app::AppOptions {
                media_controls: false,
                restore_sign_in: false,
                tray: false,
                autostart: false,
            },
        );
        crate::demo::populate(&mut app);
        app.library.playlists = Loadable::Loaded(
            [
                ("a", "Zebra"),
                ("b", "Alpha"),
                ("c", "alpha"),
                ("d", "Beta"),
            ]
            .into_iter()
            .map(|(id, name)| Playlist {
                id: id.into(),
                name: name.into(),
                uri: format!("spotify:playlist:{id}"),
                ..Default::default()
            })
            .collect(),
        );
        app.recent_contexts = vec![uri("d"), uri("a")];
        app
    }

    /// Drain queued UI actions through the real handler before checking the
    /// resulting saved order, pin state, or filter preference.
    fn apply_actions(app: &mut App) {
        for action in std::mem::take(&mut app.actions) {
            app.apply(action, &egui::Context::default());
        }
    }

    /// Give a fixture playlist the same URI key used by rootlist order and pins.
    fn uri(id: &str) -> String {
        format!("spotify:playlist:{id}")
    }

    /// Project every fixture playlist as a flat row, retaining its library index
    /// and leaving ownership and edit permissions disabled for ordering-only tests.
    fn rows(app: &App) -> Vec<Entry> {
        app.library
            .playlists
            .get()
            .unwrap()
            .iter()
            .enumerate()
            .map(|(index, playlist)| {
                playlist_entry(Locale::English, playlist, index, "", false, 0, TEST_ART)
            })
            .collect()
    }

    /// Extract compact playlist IDs in display order for assertions.
    /// Liked Songs has an empty URI, so its position is represented by an empty ID.
    fn ids(entries: &[Entry]) -> Vec<&str> {
        entries
            .iter()
            .map(|entry| entry.uri.rsplit(':').next().unwrap())
            .collect()
    }

    /// Build a mixed library with two owned playlists, a foreign collaborative
    /// playlist, and an unknown owner, retaining their original library indices.
    fn ownership_app(name: &str) -> App {
        let mut app = app(name);
        let id = app.user_id().unwrap().to_string();
        let playlists = app.library.playlists.get_mut().unwrap();
        playlists[0].owner.id = Some(id.clone());
        playlists[1].owner.id = Some("someone-else".into());
        playlists[1].collaborative = true;
        playlists[2].owner.id = Some(id);
        // The last playlist has no known owner.
        app
    }

    /// Run the production playlist projection and ordering together so assertions
    /// observe the same filtered, sorted, and pinned rows as the sidebar.
    fn projected(app: &App, needle: &str) -> Vec<Entry> {
        let mut entries = Vec::new();
        playlist_rows(
            app,
            selected_sort(app, Filter::Playlists),
            needle,
            &mut entries,
        );
        order_entries(
            app,
            Filter::Playlists,
            selected_sort(app, Filter::Playlists),
            &mut entries,
        );
        entries
    }

    /// Verify that ownership filtering composes with search and pins while
    /// retaining source indices, sort selection, and the saved local arrangement.
    #[test]
    fn by_you_uses_account_ownership_and_composes_with_search_sort_and_pins() {
        let mut app = ownership_app("by-you");
        app.settings.sidebar_order = [uri("b"), uri("c"), uri("a"), uri("d")].to_vec();
        app.settings.pinned_contexts = [uri("b"), uri("a")].to_vec();
        app.apply(Action::SetLibraryByYou(true), &egui::Context::default());
        let entries = projected(&app, "");
        assert!(entries.iter().any(|entry| entry.liked));
        assert_eq!(
            ids(&entries)
                .into_iter()
                .filter(|id| !id.is_empty())
                .collect::<Vec<_>>(),
            ["a", "c"]
        );
        assert_eq!(
            entries
                .iter()
                .find(|entry| entry.uri == uri("c"))
                .unwrap()
                .playlist_index,
            Some(2)
        );
        assert_eq!(ids(&projected(&app, "alpha")), ["c"]);
        assert!(projected(&app, "no match").is_empty());
        app.settings
            .library_sort
            .insert(Filter::Playlists, LibrarySort::Name);
        assert_eq!(ids(&projected(&app, "alpha")), ["c"]);
        app.settings.pinned_contexts.clear();
        let named = projected(&app, "");
        assert_eq!(
            named
                .iter()
                .filter(|entry| !entry.liked)
                .map(|entry| entry.uri.as_str())
                .collect::<Vec<_>>(),
            [uri("c"), uri("a")]
        );
        app.apply(Action::SetLibraryByYou(false), &egui::Context::default());
        assert_eq!(projected(&app, "").len(), 5);
        assert_eq!(
            app.settings.sidebar_order,
            [uri("b"), uri("c"), uri("a"), uri("d")]
        );
        assert_eq!(selected_sort(&app, Filter::Playlists), LibrarySort::Name);
        app.backend.shutdown();
    }

    /// Ensure changing accounts reevaluates ownership and that missing or empty
    /// account identities never match playlists whose owners are unknown.
    #[test]
    fn by_you_rechecks_ownership_after_account_changes_and_keeps_missing_owners_out() {
        let mut app = ownership_app("by-you-account");
        app.settings.library_by_you = true;
        app.user.as_mut().unwrap().id = "someone-else".into();
        assert_eq!(ids(&projected(&app, "alpha")), ["b"]);
        app.user = None;
        assert!(projected(&app, "").iter().all(|entry| entry.liked));
        app.library.playlists.get_mut().unwrap()[3].owner.id = Some(String::new());
        assert!(projected(&app, "beta").is_empty());
        app.backend.shutdown();
    }

    /// Ensure the owned view keeps collapsed folders collapsed, hides folders
    /// left empty, and disabling it restores the tree without changing
    /// folder expansion state.
    #[test]
    fn by_you_keeps_collapsed_folders_and_hides_emptied_ones() {
        use crate::player::RootlistEntry;
        let mut app = ownership_app("by-you-folders");
        app.rootlist = vec![
            RootlistEntry::FolderStart {
                id: "folder".into(),
                name: "Folder".into(),
            },
            RootlistEntry::Playlist(uri("c")),
            RootlistEntry::FolderEnd,
            RootlistEntry::FolderStart {
                id: "empty".into(),
                name: "Empty".into(),
            },
            RootlistEntry::Playlist(uri("b")),
            RootlistEntry::FolderEnd,
        ];
        app.collapsed_folders = vec!["folder".into()];
        app.settings
            .library_sort
            .insert(Filter::Playlists, LibrarySort::Spotify);
        assert!(
            projected(&app, "")
                .iter()
                .any(|entry| entry.folder.is_some())
        );
        assert!(
            !projected(&app, "")
                .iter()
                .any(|entry| entry.uri == uri("c"))
        );
        app.settings.library_by_you = true;
        let entries = projected(&app, "");
        let folder = entries
            .iter()
            .find(|entry| {
                entry
                    .folder
                    .as_ref()
                    .is_some_and(|folder| folder.0 == "folder")
            })
            .expect("owned folder stays");
        assert_eq!(folder.folder.as_ref().unwrap().2, 1);
        assert_eq!(folder.depth, 0);
        assert!(!entries.iter().any(|entry| {
            entry
                .folder
                .as_ref()
                .is_some_and(|folder| folder.0 == "empty")
        }));
        // The collapsed folder keeps hiding its owned playlist; the other
        // owned playlist waits at the top level.
        assert!(
            !entries.iter().any(|entry| entry.uri == uri("c")),
            "collapsed folders stay collapsed"
        );
        let top = entries
            .iter()
            .find(|entry| entry.uri == uri("a"))
            .expect("owned top-level playlist stays");
        assert_eq!(top.depth, 0);
        assert!(entries.iter().any(|entry| entry.liked));
        // Expanding reveals the owned playlist inside its folder.
        app.collapsed_folders.clear();
        let expanded = projected(&app, "");
        let inside = expanded
            .iter()
            .find(|entry| entry.uri == uri("c"))
            .expect("owned playlist in its folder");
        assert_eq!(inside.depth, 1);
        app.collapsed_folders = vec!["folder".into()];
        app.settings.library_by_you = false;
        let restored = projected(&app, "");
        assert!(restored.iter().any(|entry| {
            entry
                .folder
                .as_ref()
                .is_some_and(|folder| folder.0 == "empty")
        }));
        assert_eq!(app.collapsed_folders, ["folder"]);
        app.backend.shutdown();
    }

    /// Verify the owned Spotify order keeps folders, uses the first duplicate
    /// rootlist entry, keeps unlisted playlists visible, and applies pins
    /// without rewriting data.
    #[test]
    fn by_you_spotify_order_keeps_folders_first_occurrences_missing_rows_and_pins() {
        use crate::player::RootlistEntry;
        let mut app = ownership_app("by-you-rootlist-index");
        let owner = app.user_id().unwrap().to_string();
        app.library.playlists.get_mut().unwrap()[3].owner.id = Some(owner);
        app.settings.library_by_you = true;
        app.settings.liked_songs_pinned = false;
        app.settings
            .library_sort
            .insert(Filter::Playlists, LibrarySort::Spotify);
        app.rootlist = vec![
            RootlistEntry::FolderStart {
                id: "folder".into(),
                name: "Folder".into(),
            },
            RootlistEntry::Playlist(uri("c")),
            RootlistEntry::Playlist(uri("b")),
            RootlistEntry::FolderEnd,
            RootlistEntry::Playlist(uri("a")),
            RootlistEntry::Playlist(uri("c")),
        ];
        let rootlist = app.rootlist.clone();
        let entries = projected(&app, "");
        let folder = entries
            .iter()
            .find(|entry| entry.folder.is_some())
            .expect("folder stays with the filter on");
        assert_eq!(folder.folder.as_ref().unwrap().2, 1);
        assert_eq!(folder.depth, 0);
        assert_eq!(
            entries
                .iter()
                .find(|entry| entry.uri == uri("c"))
                .expect("owned playlist stays in its folder")
                .depth,
            1
        );
        assert!(!entries.iter().any(|entry| entry.uri == uri("b")));
        assert_eq!(ids(&entries), ["", "c", "a", "d", ""]);
        app.settings.pinned_contexts = vec![uri("a")];
        assert_eq!(ids(&projected(&app, "")), ["a", "", "c", "d", ""]);
        assert_eq!(app.rootlist, rootlist);
        assert_eq!(
            app.library
                .playlists
                .get()
                .unwrap()
                .iter()
                .map(|p| p.id.as_str())
                .collect::<Vec<_>>(),
            ["a", "b", "c", "d"]
        );
        app.backend.shutdown();
    }

    /// Check that pre-filter settings load with By You disabled and an enabled
    /// preference survives serialization without requiring a settings migration.
    #[test]
    fn by_you_defaults_off_in_older_settings_and_round_trips() {
        let mut settings: Settings = serde_json::from_str("{}").unwrap();
        assert!(!settings.library_by_you);
        settings.library_by_you = true;
        let restored: Settings =
            serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
        assert!(restored.library_by_you);
    }

    #[test]
    fn grid_cards_use_smaller_art_than_page_headers() {
        let images = [64, 300, 640]
            .map(|width| crate::api::models::Image {
                url: width.to_string(),
                width: Some(width),
                height: Some(width),
            })
            .to_vec();
        let playlist = Playlist {
            images: images.clone(),
            ..Default::default()
        };
        let entry = playlist_entry(Locale::English, &playlist, 0, "", false, 0, TEST_ART);
        assert_eq!(entry.image.as_deref(), Some("64"));
        assert_eq!(entry.grid_image.as_deref(), Some("300"));
        assert_eq!(pick_image(&images, 640), Some("640"));
    }

    #[test]
    fn library_grid_adds_columns_as_the_sidebar_grows() {
        let narrow = grid_layout(230.0);
        let medium = grid_layout(360.0);
        let wide = grid_layout(500.0);
        assert_eq!(narrow.columns, 2);
        assert_eq!(medium.columns, 3);
        assert_eq!(wide.columns, 4);
        for (width, layout) in [(230.0, narrow), (360.0, medium), (500.0, wide)] {
            let filled = layout.card_width * layout.columns as f32;
            assert!((filled - width).abs() < f32::EPSILON);
        }
    }

    #[test]
    fn grid_pin_and_play_controls_keep_opposite_corners() {
        let cover = Rect::from_min_size(pos2(10.0, 20.0), Vec2::splat(GRID_MIN_CARD_WIDTH));
        let pin = grid_pin_rect(cover);
        let play = grid_play_rect(cover);
        assert!(pin.center().x < cover.center().x && pin.center().y < cover.center().y);
        assert!(play.center().x > cover.center().x && play.center().y > cover.center().y);
        assert!(!pin.intersects(play));
    }

    #[test]
    fn grid_drop_positions_follow_visual_row_order() {
        let layout = grid_layout(360.0);
        let origin = pos2(20.0, 40.0);
        assert_eq!(grid_reorder_slot(pos2(21.0, 41.0), origin, layout, 8), 0);
        assert_eq!(
            grid_reorder_slot(
                pos2(origin.x + layout.card_width, origin.y + 1.0),
                origin,
                layout,
                8,
            ),
            1
        );
        assert_eq!(
            grid_reorder_slot(
                pos2(origin.x + 1.0, origin.y + layout.row_height + 1.0),
                origin,
                layout,
                8,
            ),
            3
        );
    }

    #[test]
    fn name_and_recent_sorts_keep_pins_and_do_not_rewrite_library_data() {
        let mut app = app("sorts");
        let mut entries = rows(&app);
        order_entries(
            &app,
            Filter::Playlists,
            LibrarySort::RecentlyPlayed,
            &mut entries,
        );
        assert_eq!(ids(&entries), ["d", "a", "b", "c"]);
        order_entries(&app, Filter::Playlists, LibrarySort::Name, &mut entries);
        assert_eq!(ids(&entries), ["b", "c", "d", "a"]);
        app.settings.pinned_contexts = vec![uri("a")];
        order_entries(&app, Filter::Playlists, LibrarySort::Name, &mut entries);
        assert_eq!(ids(&entries), ["a", "b", "c", "d"]);
        assert_eq!(ids(&rows(&app)), ["a", "b", "c", "d"]);
        app.backend.shutdown();
    }

    /// Duplicate saved keys keep their first rank, while rows absent from
    /// the saved order keep their relative positions without changing source data.
    #[test]
    fn ranked_sorts_keep_first_duplicate_and_stable_order_for_missing_entries() {
        use crate::player::RootlistEntry;

        let mut app = app("ranked-sorts");
        app.settings.liked_songs_pinned = false;
        app.settings.pinned_contexts.clear();
        app.recent_contexts = ["c", "a", "c"].map(uri).to_vec();
        app.settings.sidebar_order = ["c", "a", "c"].map(uri).to_vec();
        app.rootlist = ["c", "a", "c"]
            .map(|id| RootlistEntry::Playlist(uri(id)))
            .to_vec();

        for (sort, expected) in [
            (LibrarySort::RecentlyPlayed, ["c", "a", "b", "d"]),
            (LibrarySort::Local, ["b", "d", "c", "a"]),
            (LibrarySort::Spotify, ["c", "a", "b", "d"]),
        ] {
            let mut entries = rows(&app);
            order_entries(&app, Filter::Playlists, sort, &mut entries);
            assert_eq!(ids(&entries), expected, "{sort:?}");
        }

        app.settings.pinned_contexts = ["c", "a", "c"].map(uri).to_vec();
        let mut entries = rows(&app);
        order_entries(&app, Filter::Playlists, LibrarySort::Library, &mut entries);
        assert_eq!(ids(&entries), ["c", "a", "b", "d"]);
        assert_eq!(ids(&rows(&app)), ["a", "b", "c", "d"]);
        app.backend.shutdown();
    }

    #[test]
    fn switching_sort_and_filtered_drag_preserve_the_full_local_arrangement() {
        let mut app = app("saved");
        app.settings.sidebar_order = ["c", "a", "b", "d"].map(uri).to_vec();
        let saved = app.settings.sidebar_order.clone();
        assert_eq!(selected_sort(&app, Filter::Playlists), LibrarySort::Local);
        app.settings
            .library_sort
            .insert(Filter::Playlists, LibrarySort::Name);
        assert_eq!(full_playlist_order(&app), ["b", "c", "d", "a"].map(uri));
        assert_eq!(app.settings.sidebar_order, saved);
        app.rootlist = vec![crate::player::RootlistEntry::Playlist(uri("d"))];
        app.settings
            .library_sort
            .insert(Filter::Playlists, LibrarySort::Local);
        assert_eq!(
            full_playlist_order(&app),
            saved,
            "a late rootlist cannot replace the chosen local order"
        );
        app.settings
            .library_sort
            .insert(Filter::Playlists, LibrarySort::Name);
        let filtered: Vec<_> = rows(&app)
            .into_iter()
            .filter(|row| row.uri == uri("c") || row.uri == uri("a"))
            .rev()
            .collect();
        drop_playlist_row(&mut app, &filtered, 0, 0, &uri("a"));
        apply_actions(&mut app);
        assert_eq!(app.settings.sidebar_order, ["b", "a", "c", "d"].map(uri));
        assert_eq!(selected_sort(&app, Filter::Playlists), LibrarySort::Local);
        app.settings
            .library_sort
            .insert(Filter::Playlists, LibrarySort::Name);
        drop_playlist_row(&mut app, &filtered, 0, 0, &uri("a"));
        apply_actions(&mut app);
        assert_eq!(app.settings.sidebar_order, ["b", "a", "c", "d"].map(uri));
        assert_eq!(
            selected_sort(&app, Filter::Playlists),
            LibrarySort::Local,
            "recreating a saved arrangement still leaves the automatic sort"
        );
        app.backend.shutdown();
    }

    #[test]
    fn spotify_order_keeps_nested_folders_and_pins_visible_when_collapsed() {
        use crate::player::RootlistEntry::{FolderEnd, FolderStart, Playlist};
        let mut app = app("folders");
        app.rootlist = vec![
            FolderStart {
                id: "outer".into(),
                name: "Outer".into(),
            },
            Playlist(uri("a")),
            FolderStart {
                id: "inner".into(),
                name: "Inner".into(),
            },
            Playlist(uri("b")),
            Playlist(uri("c")),
            FolderEnd,
            FolderEnd,
            Playlist(uri("d")),
            Playlist(uri("b")),
        ];
        app.collapsed_folders = vec!["inner".into()];
        app.settings.pinned_contexts = vec![uri("b")];
        let mut entries = vec![];
        folder_rows(&app, "", &mut entries);
        order_entries(&app, Filter::Playlists, LibrarySort::Spotify, &mut entries);
        assert_eq!(
            entries
                .iter()
                .map(|row| (row.name.as_str(), row.depth))
                .collect::<Vec<_>>(),
            [
                ("Alpha", 0),
                ("Outer", 0),
                ("Zebra", 1),
                ("Inner", 1),
                ("Beta", 0)
            ]
        );
        app.collapsed_folders.clear();
        let mut entries = vec![];
        folder_rows(&app, "", &mut entries);
        order_entries(&app, Filter::Playlists, LibrarySort::Spotify, &mut entries);
        assert_eq!(
            entries
                .iter()
                .map(|row| (row.name.as_str(), row.depth))
                .collect::<Vec<_>>(),
            [
                ("Alpha", 0),
                ("Outer", 0),
                ("Zebra", 1),
                ("Inner", 1),
                ("alpha", 2),
                ("Beta", 0)
            ]
        );
        app.backend.shutdown();
    }

    /// Name keeps playlists in their folders, as Spotify does: each folder's
    /// rows follow it in name order, folders sort among their siblings by
    /// name, and a pin still comes out of its folder to the top (#651).
    #[test]
    fn name_order_sorts_within_each_folder() {
        use crate::player::RootlistEntry::{FolderEnd, FolderStart, Playlist};
        let mut app = app("name-folders");
        app.settings.liked_songs_pinned = false;
        app.settings.pinned_contexts.clear();
        app.settings
            .library_sort
            .insert(Filter::Playlists, LibrarySort::Name);
        app.rootlist = vec![
            FolderStart {
                id: "outer".into(),
                name: "Outer".into(),
            },
            Playlist(uri("a")),
            FolderStart {
                id: "inner".into(),
                name: "Inner".into(),
            },
            Playlist(uri("c")),
            Playlist(uri("b")),
            FolderEnd,
            FolderEnd,
            Playlist(uri("d")),
        ];
        let rows = |app: &App| {
            projected(app, "")
                .iter()
                .map(|row| (row.name.clone(), row.depth))
                .collect::<Vec<_>>()
        };
        let expected = |rows: &[(&str, u8)]| {
            rows.iter()
                .map(|(name, depth)| (name.to_string(), *depth))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            rows(&app),
            expected(&[
                ("Beta", 0),
                ("Liked Songs", 0),
                ("Outer", 0),
                ("Inner", 1),
                ("Alpha", 2),
                ("alpha", 2),
                ("Zebra", 1),
            ])
        );
        app.settings.pinned_contexts = vec![uri("b")];
        assert_eq!(
            rows(&app),
            expected(&[
                ("Alpha", 0),
                ("Beta", 0),
                ("Liked Songs", 0),
                ("Outer", 0),
                ("Inner", 1),
                ("alpha", 2),
                ("Zebra", 1),
            ])
        );
        // A search still lists matching playlists flat.
        assert!(projected(&app, "a").iter().all(|row| row.depth == 0));
        app.backend.shutdown();
    }

    #[test]
    fn permute_places_each_entry_at_its_rank() {
        let mut items = ['a', 'b', 'c', 'd', 'e'];
        permute(&mut items, &[3, 0, 4, 1, 2]);
        assert_eq!(items, ['d', 'a', 'e', 'b', 'c']);
    }

    #[test]
    fn dragging_before_a_collapsed_folder_and_unpinning_keep_the_drop_position() {
        use crate::player::RootlistEntry::{FolderEnd, FolderStart, Playlist};
        let mut app = app("folder-drop");
        app.rootlist = vec![
            FolderStart {
                id: "folder".into(),
                name: "Folder".into(),
            },
            Playlist(uri("b")),
            Playlist(uri("c")),
            FolderEnd,
            Playlist(uri("d")),
            Playlist(uri("a")),
        ];
        app.collapsed_folders = vec!["folder".into()];
        let mut entries = vec![];
        folder_rows(&app, "", &mut entries);
        order_entries(&app, Filter::Playlists, LibrarySort::Spotify, &mut entries);
        drop_playlist_row(&mut app, &entries, 0, 0, &uri("a"));
        apply_actions(&mut app);
        assert_eq!(app.settings.sidebar_order, ["a", "b", "c", "d"].map(uri));
        app.settings.sidebar_order.clear();
        app.settings
            .library_sort
            .insert(Filter::Playlists, LibrarySort::Name);
        app.settings.pinned_contexts = vec![uri("a")];
        let mut entries = rows(&app);
        order_entries(&app, Filter::Playlists, LibrarySort::Name, &mut entries);
        drop_playlist_row(&mut app, &entries, 1, 2, &uri("a"));
        apply_actions(&mut app);
        assert_eq!(app.settings.library_pins(), [LIKED_SONGS_KEY]);
        assert_eq!(app.settings.sidebar_order, ["b", "a", "c", "d"].map(uri));
        app.backend.shutdown();
    }

    #[test]
    fn folder_names_and_subtitles_follow_the_locale() {
        use crate::i18n::Locale;
        use crate::player::RootlistEntry::{FolderEnd, FolderStart, Playlist};
        let mut app = app("folder-locale");
        app.locale = Locale::German;
        app.rootlist = vec![
            FolderStart {
                id: "folder".into(),
                name: String::new(),
            },
            Playlist(uri("a")),
            Playlist(uri("b")),
            FolderEnd,
        ];
        let mut entries = vec![];
        folder_rows(&app, "", &mut entries);
        assert_eq!(entries[0].name, "Ordner");
        assert_eq!(entries[0].subtitle, "Ordner • 2 Playlists");
        assert_eq!(entries[0].grid_subtitle, "2 Playlists");
        app.backend.shutdown();
    }

    #[test]
    fn added_sort_uses_actual_instants_and_keeps_missing_dates_last() {
        let mut app = app("dates");
        let mut entries = rows(&app);
        for (row, value) in entries.iter_mut().zip([
            Some("2026-09-09T09:00:00Z"),
            Some("2026-09-09T10:00:00+02:00"),
            None,
            Some("unknown"),
        ]) {
            row.added_at = saved_time(value);
        }
        entries.swap(0, 1);
        order_entries(
            &app,
            Filter::Albums,
            LibrarySort::RecentlyAdded,
            &mut entries,
        );
        assert_eq!(ids(&entries), ["a", "b", "c", "d"]);
        assert!(!LibrarySort::RecentlyAdded.supports(Filter::Playlists));
        assert!(!LibrarySort::RecentlyAdded.supports(Filter::Artists));
        assert!(LibrarySort::RecentlyAdded.supports(Filter::Podcasts));
        app.backend.shutdown();
    }

    #[test]
    fn preferences_round_trip_and_new_playlists_still_precede_saved_order() {
        let mut app = app("migration");
        app.settings = serde_json::from_str(
            r#"{"sidebar_order":["spotify:playlist:c","spotify:playlist:a","spotify:playlist:b"]}"#,
        )
        .unwrap();
        assert_eq!(selected_sort(&app, Filter::Playlists), LibrarySort::Local);
        assert_eq!(selected_sort(&app, Filter::Albums), LibrarySort::Library);
        assert_eq!(full_playlist_order(&app), ["d", "c", "a", "b"].map(uri));
        app.settings
            .library_sort
            .insert(Filter::Playlists, LibrarySort::Spotify);
        app.settings
            .library_sort
            .insert(Filter::Albums, LibrarySort::RecentlyAdded);
        let restored: Settings =
            serde_json::from_str(&serde_json::to_string(&app.settings).unwrap()).unwrap();
        assert_eq!(restored, app.settings);
        app.backend.shutdown();
    }

    #[test]
    fn dropping_at_the_end_of_the_pin_block_keeps_the_item_pinned() {
        let mut app = app("pin-boundary");
        app.settings.pinned_contexts = [uri("d"), uri("a")].to_vec();
        let mut entries = rows(&app);
        entries.push(liked_entry(&app));
        order_entries(
            &app,
            Filter::Playlists,
            selected_sort(&app, Filter::Playlists),
            &mut entries,
        );

        drop_playlist_row(&mut app, &entries, 3, 3, LIKED_SONGS_KEY);
        apply_actions(&mut app);

        assert_eq!(
            app.settings.library_pins(),
            [uri("d"), uri("a"), LIKED_SONGS_KEY.into()]
        );
        app.backend.shutdown();
    }

    #[test]
    fn liked_songs_moves_among_pins_and_retains_its_local_position() {
        let mut app = app("liked-position");
        app.settings.pinned_contexts = [uri("d"), uri("a")].to_vec();
        let ordered = |app: &App| {
            let mut entries = rows(app);
            entries.push(liked_entry(app));
            order_entries(
                app,
                Filter::Playlists,
                selected_sort(app, Filter::Playlists),
                &mut entries,
            );
            entries
        };
        let entries = ordered(&app);
        assert_eq!(entries[0].ordering_key(), LIKED_SONGS_KEY);
        drop_playlist_row(&mut app, &entries, 3, 2, LIKED_SONGS_KEY);
        assert_eq!(
            app.settings.library_pins()[0],
            LIKED_SONGS_KEY,
            "the view only emits an action"
        );
        apply_actions(&mut app);
        assert_eq!(
            app.settings.library_pins(),
            [uri("d"), LIKED_SONGS_KEY.into(), uri("a")]
        );
        assert!(app.settings.sidebar_order.is_empty());
        let entries = ordered(&app);
        drop_playlist_row(&mut app, &entries, 3, 4, LIKED_SONGS_KEY);
        apply_actions(&mut app);
        assert!(!app.settings.liked_songs_pinned);
        let saved = [uri("b"), LIKED_SONGS_KEY.into(), uri("c")];
        assert_eq!(full_playlist_order(&app), saved);
        app.settings
            .library_sort
            .insert(Filter::Playlists, LibrarySort::Name);
        assert_eq!(
            full_playlist_order(&app),
            [uri("b"), uri("c"), LIKED_SONGS_KEY.into()]
        );
        app.settings
            .library_sort
            .insert(Filter::Playlists, LibrarySort::Local);
        app.rootlist = vec![crate::player::RootlistEntry::Playlist(uri("c"))];
        app.user.as_mut().unwrap().id = "another-account".into();
        app.settings =
            serde_json::from_str(&serde_json::to_string(&app.settings).unwrap()).unwrap();
        assert_eq!(
            full_playlist_order(&app),
            saved,
            "restart and account/rootlist changes preserve the local placement"
        );
        let filtered: Vec<_> = ordered(&app)
            .into_iter()
            .filter(|entry| entry.uri == uri("c") || entry.uri == uri("b"))
            .collect();
        drop_playlist_row(&mut app, &filtered, 0, 0, &uri("c"));
        apply_actions(&mut app);
        assert_eq!(
            full_playlist_order(&app),
            [uri("c"), uri("b"), LIKED_SONGS_KEY.into()],
            "a hidden Liked Songs keeps its place in the full arrangement"
        );
        assert!(
            liked_entry(&app).uri.is_empty(),
            "the ordering key is never a Spotify URI"
        );
        app.backend.shutdown();
    }

    #[test]
    fn unpinned_liked_songs_follows_recent_play_and_spotify_order_without_entering_folders() {
        use crate::player::RootlistEntry::{FolderEnd, FolderStart, Playlist};
        let mut app = app("liked-sorts");
        app.settings.liked_songs_pinned = false;
        app.recent_contexts = vec![
            uri("a"),
            format!("spotify:user:{}:collection", app.user_id().unwrap()),
            uri("c"),
        ];
        app.settings
            .library_sort
            .insert(Filter::Playlists, LibrarySort::RecentlyPlayed);
        assert_eq!(
            full_playlist_order(&app),
            [
                uri("a"),
                LIKED_SONGS_KEY.into(),
                uri("c"),
                uri("b"),
                uri("d")
            ]
        );
        app.rootlist = vec![
            FolderStart {
                id: "folder".into(),
                name: "Folder".into(),
            },
            Playlist(uri("c")),
            FolderEnd,
            Playlist(uri("a")),
        ];
        app.collapsed_folders = vec!["folder".into()];
        app.settings
            .library_sort
            .insert(Filter::Playlists, LibrarySort::Spotify);
        let mut entries = vec![liked_entry(&app)];
        folder_rows(&app, "", &mut entries);
        order_entries(&app, Filter::Playlists, LibrarySort::Spotify, &mut entries);
        assert!(entries.last().unwrap().liked);
        assert_eq!(entries.last().unwrap().depth, 0);
        drop_playlist_row(&mut app, &entries, 0, 0, LIKED_SONGS_KEY);
        apply_actions(&mut app);
        assert_eq!(
            full_playlist_order(&app),
            [
                LIKED_SONGS_KEY.into(),
                uri("c"),
                uri("a"),
                uri("b"),
                uri("d")
            ]
        );
        let mut entries = rows(&app);
        entries.push(liked_entry(&app));
        let end = entries.len();
        drop_playlist_row(&mut app, &entries, 0, end, LIKED_SONGS_KEY);
        apply_actions(&mut app);
        assert_eq!(full_playlist_order(&app).last().unwrap(), LIKED_SONGS_KEY);
        app.backend.shutdown();
    }

    /// A compact row is only as tall as its cover plus its padding, so a
    /// sidebar fits roughly twice as many rows per screen as the named rows.
    #[test]
    fn compact_rows_reserve_the_compact_height_and_cover() {
        assert_eq!(COMPACT_ROW_HEIGHT, 44.0);
        assert_eq!(COMPACT_COVER, 36.0);
        // Named rows are 60 points, compact ones 44, so a screen of each
        // shows roughly a third more compact rows.
        let per_screen = |row_height: f32| 800.0 / row_height;
        assert!(per_screen(DEFAULT_ROW_HEIGHT) < per_screen(COMPACT_ROW_HEIGHT) * 0.9);
        let row = Rect::from_min_size(pos2(12.0, 100.0), vec2(240.0, COMPACT_ROW_HEIGHT));
        let root = compact_cover_rect(row, 0);
        assert_eq!(root.size(), Vec2::splat(COMPACT_COVER));
        assert_eq!(root.center().y, row.center().y);
        assert_eq!(root.left(), row.left() + LIBRARY_ITEM_PADDING);
        assert!(root.top() >= row.top() && root.bottom() <= row.bottom());
        let nested = compact_cover_rect(row, 1);
        assert!(nested.left() > root.left(), "a folder child steps in");
    }

    /// A compact row is only as wide as its cover, so the folder indent has
    /// to be bounded: however deep the nesting, the cover stays inside its
    /// row, both of its chips stay inside the cover, and the two chips never
    /// cover each other.
    #[test]
    fn nested_compact_covers_keep_both_chips_inside_and_apart() {
        // The row the rail really gives a compact listing.
        let content = COMPACT_SIDEBAR_WIDTH - SIDEBAR_MARGIN;
        let row = Rect::from_min_size(pos2(12.0, 100.0), vec2(content, COMPACT_ROW_HEIGHT));
        for depth in 0..=6u8 {
            let cover = compact_cover_rect(row, depth);
            assert!(
                cover.left() >= row.left() && cover.right() <= row.right(),
                "depth {depth}: the cover leaves its row ({cover:?} in {row:?})"
            );
            assert!(
                cover.top() >= row.top() && cover.bottom() <= row.bottom(),
                "depth {depth}: the cover leaves its row vertically"
            );
            assert!(
                cover.width() >= COMPACT_COVER_MIN,
                "depth {depth}: the cover shrank to {}, under the {} minimum",
                cover.width(),
                COMPACT_COVER_MIN
            );

            let play = compact_play_rect(cover);
            let menu = compact_menu_rect(cover);
            for (name, chip) in [("play", play), ("menu", menu)] {
                assert!(
                    cover.contains_rect(chip),
                    "depth {depth}: the {name} chip {chip:?} is outside its cover {cover:?}"
                );
                assert!(
                    row.contains_rect(chip),
                    "depth {depth}: the {name} chip {chip:?} is outside its row {row:?}"
                );
                assert!(
                    chip.width() >= COMPACT_CHIP_MIN && chip.height() >= COMPACT_CHIP_MIN,
                    "depth {depth}: the {name} chip is {} by {}, under the {} tap target",
                    chip.width(),
                    chip.height(),
                    COMPACT_CHIP_MIN
                );
            }
            assert!(
                !play.intersects(menu),
                "depth {depth}: the play chip {play:?} overlaps the menu chip {menu:?}"
            );
        }
        // Nesting still reads: the first folder steps the cover in.
        let root = compact_cover_rect(row, 0);
        let child = compact_cover_rect(row, 1);
        assert!(child.left() > root.left(), "a folder child steps in");
        let named_indent = 14.0;
        assert!(COMPACT_INDENT_STEP < named_indent);
    }

    /// The menu and the sort button offer the same orders for the same
    /// shelf, so neither can drift from the other.
    #[test]
    fn the_library_menu_offers_the_same_sorts_as_the_sort_button() {
        let mut app = app("shelf-sorts");
        app.settings.sidebar_order = ["a", "b"].map(uri).to_vec();
        for shelf in [
            Filter::Playlists,
            Filter::Albums,
            Filter::Artists,
            Filter::Podcasts,
        ] {
            let chosen: Vec<LibrarySort> = sort_choices(&app, shelf)
                .into_iter()
                .map(|(sort, _)| sort)
                .collect();
            for sort in [
                LibrarySort::Library,
                LibrarySort::RecentlyPlayed,
                LibrarySort::Name,
                LibrarySort::RecentlyAdded,
                LibrarySort::Local,
                LibrarySort::Spotify,
            ] {
                let offered = chosen.contains(&sort);
                let supported = sort.supports(shelf)
                    && !(sort == LibrarySort::Library && shelf == Filter::Playlists)
                    && !(sort == LibrarySort::Local && app.settings.sidebar_order.is_empty());
                assert_eq!(offered, supported, "{shelf:?} offers {sort:?}");
            }
            assert!(!chosen.is_empty(), "{shelf:?} offers an order");
            for (sort, label) in sort_choices(&app, shelf) {
                assert_eq!(label, sort_label(&app, sort));
            }
        }
        app.backend.shutdown();
    }

    /// Every row the library can show offers its menu, and the same one from
    /// the right click and the kebab, so nothing is reachable only by right
    /// click. That includes folder rows, whose one action is opening or
    /// closing the folder, which is what the guide promises a compact row.
    #[test]
    fn every_library_row_offers_its_menu_to_the_kebab() {
        let mut app = app("row-menu");
        let mut entries = rows(&app);
        entries.push(liked_entry(&app));
        for entry in &entries {
            assert!(entry_has_menu(entry), "{} must offer its menu", entry.name);
        }
        for collapsed in [false, true] {
            let folder = Entry {
                folder: Some(("folder".into(), collapsed, 2)),
                uri: String::new(),
                liked: false,
                ..liked_entry(&app)
            };
            assert!(
                entry_has_menu(&folder),
                "a folder offers its menu whether it is open or closed"
            );
        }
        app.backend.shutdown();
    }

    /// Draw one frame of the sidebar alone and return the text it painted
    /// and the screen-reader tree it produced.
    fn sidebar_frame(
        ctx: &egui::Context,
        app: &mut App,
        events: Vec<egui::Event>,
    ) -> (Vec<(String, Rect)>, egui::accesskit::TreeUpdate) {
        sidebar_passes(ctx, app, events).0
    }

    /// `sidebar_frame`, with how many times egui drew the sidebar to settle
    /// the frame: a frame that opens or closes a menu is laid out again, and
    /// every pass queues its own actions.
    fn sidebar_passes(
        ctx: &egui::Context,
        app: &mut App,
        events: Vec<egui::Event>,
    ) -> ((Vec<(String, Rect)>, egui::accesskit::TreeUpdate), usize) {
        let mut passes = 0;
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 2200.0))),
                events,
                ..Default::default()
            },
            |ui| {
                passes += 1;
                show(app, ui);
            },
        );
        output.textures_delta.clear();
        fn walk(shape: &egui::epaint::Shape, text: &mut Vec<(String, Rect)>) {
            match shape {
                egui::epaint::Shape::Text(shape) => text.push((
                    shape.galley.job.text.clone(),
                    shape.galley.rect.translate(shape.pos.to_vec2()),
                )),
                egui::epaint::Shape::Vec(shapes) => {
                    shapes.iter().for_each(|shape| walk(shape, text));
                }
                _ => {}
            }
        }
        let mut painted = Vec::new();
        for shape in &output.shapes {
            walk(&shape.shape, &mut painted);
        }
        let tree = output
            .platform_output
            .accesskit_update
            .expect("screen-reader tree");
        ((painted, tree), passes)
    }

    /// A sidebar frame on a context that reports focus, which a bare
    /// `Context::default` does not.
    fn accessible_app(name: &str) -> (egui::Context, App) {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let waker = crate::backend::Waker::default();
        waker.attach(&ctx);
        let root =
            std::env::temp_dir().join(format!("spotifast-sidebar-{name}-{}", std::process::id()));
        let mut app = App::new(
            &waker,
            crate::paths::AppDirs {
                config: root.join("config"),
                state: root.join("state"),
                cache: root.join("cache"),
            },
            Settings::default(),
            crate::app::AppOptions {
                media_controls: false,
                restore_sign_in: false,
                tray: false,
                autostart: false,
            },
        );
        app.attach(&ctx);
        crate::demo::populate(&mut app);
        app.reveal_theme_changes = false;
        app.settings.art_expanded = false;
        (ctx, app)
    }

    fn accessible_action(
        target: egui::accesskit::NodeId,
        action: egui::accesskit::Action,
    ) -> egui::Event {
        egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
            target_tree: egui::accesskit::TreeId::ROOT,
            target_node: target,
            action,
            data: None,
        })
    }

    fn node_bounds(tree: &egui::accesskit::TreeUpdate, label: &str) -> Rect {
        let bounds = tree
            .nodes
            .iter()
            .find(|(_, node)| {
                node.role() == egui::accesskit::Role::Button && node.label() == Some(label)
            })
            .and_then(|(_, node)| node.bounds())
            .unwrap_or_else(|| panic!("missing sidebar control {label}"));
        Rect::from_min_max(
            pos2(bounds.x0 as f32, bounds.y0 as f32),
            pos2(bounds.x1 as f32, bounds.y1 as f32),
        )
    }

    /// A row of an open menu: fastframe-ui reports it as a menu item, checked
    /// or not, never as a button.
    fn is_menu_item(node: &egui::accesskit::Node) -> bool {
        matches!(
            node.role(),
            egui::accesskit::Role::MenuItem
                | egui::accesskit::Role::MenuItemCheckBox
                | egui::accesskit::Role::MenuItemRadio
        )
    }

    fn button(tree: &egui::accesskit::TreeUpdate, label: &str) -> Option<egui::accesskit::NodeId> {
        tree.nodes
            .iter()
            .find(|(_, node)| {
                node.role() == egui::accesskit::Role::Button && node.label() == Some(label)
            })
            .map(|(id, _)| *id)
    }

    fn menu_row(
        tree: &egui::accesskit::TreeUpdate,
        label: &str,
    ) -> Option<egui::accesskit::NodeId> {
        tree.nodes
            .iter()
            .find(|(_, node)| is_menu_item(node) && node.label() == Some(label))
            .map(|(id, _)| *id)
    }

    fn click(target: egui::accesskit::NodeId) -> Vec<egui::Event> {
        vec![accessible_action(target, egui::accesskit::Action::Click)]
    }

    fn pointer_click(pos: egui::Pos2, button: egui::PointerButton) -> Vec<egui::Event> {
        let mut events = vec![egui::Event::PointerMoved(pos)];
        for pressed in [true, false] {
            events.push(egui::Event::PointerButton {
                pos,
                button,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
        }
        events
    }

    fn loads(app: &App, page: &Page) -> usize {
        app.actions
            .iter()
            .filter(|action| matches!(action, Action::LoadMore(found) if found == page))
            .count()
    }

    /// Compact mode draws covers and no titles, and its rows are the compact
    /// height, so a screen holds clearly more of them. The names stay in the
    /// screen-reader tree, and the header is the kebab alone.
    #[test]
    fn compact_rows_are_covers_without_titles_and_more_fit_per_screen() {
        let (ctx, mut app) = accessible_app("covers-only");
        app.settings.sidebar_compact = true;
        sidebar_frame(&ctx, &mut app, vec![]);
        let (painted, tree) = sidebar_frame(&ctx, &mut app, vec![]);
        for name in ["Discover Weekly", "Late night focus", "Sunday morning"] {
            assert!(
                !painted.iter().any(|(text, _)| text == name),
                "{name} must not be drawn in compact mode"
            );
            assert!(
                tree.nodes.iter().any(|(_, node)| {
                    node.role() == egui::accesskit::Role::Button && node.label() == Some(name)
                }),
                "{name} must stay readable to screen readers"
            );
        }
        for label in ["Show as grid", "Search Your Library", "Create a playlist"] {
            assert!(
                !tree
                    .nodes
                    .iter()
                    .any(|(_, node)| node.label() == Some(label)),
                "{label} moves into the menu in compact mode"
            );
        }
        assert!(
            tree.nodes
                .iter()
                .any(|(_, node)| node.label() == Some("Library options")),
            "the header offers the library menu"
        );
        let compact_height = node_bounds(&tree, "Discover Weekly").height();
        assert!(
            (compact_height - COMPACT_ROW_HEIGHT).abs() < 1.0,
            "compact rows reserve {COMPACT_ROW_HEIGHT}, got {compact_height}"
        );

        app.settings.sidebar_compact = false;
        sidebar_frame(&ctx, &mut app, vec![]);
        let (painted, tree) = sidebar_frame(&ctx, &mut app, vec![]);
        assert!(
            painted.iter().any(|(text, _)| text == "Discover Weekly"),
            "the named rows draw their titles"
        );
        let named_height = node_bounds(&tree, "Discover Weekly").height();
        assert!(
            (named_height - DEFAULT_ROW_HEIGHT).abs() < 1.0,
            "named rows stay {DEFAULT_ROW_HEIGHT} tall, got {named_height}"
        );
        assert!(
            compact_height < named_height,
            "compact rows must be shorter than the named ones"
        );
        app.backend.shutdown();
    }

    /// The header menu's shelf choice queues the same page load the shelf
    /// button does, and its other entries queue what their buttons did.
    #[test]
    fn the_header_menu_queues_what_the_buttons_it_replaced_did() {
        use egui::accesskit::{Action as AccessibleAction, Role};
        let (ctx, mut app) = accessible_app("header-menu");
        app.settings.sidebar_compact = true;
        app.library.albums = Default::default();
        // Nothing further to page in as the list scrolls, so the shelf's
        // first load is the only one there can be.
        app.library.albums.next_offset = None;
        sidebar_frame(&ctx, &mut app, vec![]);
        let (_, tree) = sidebar_frame(&ctx, &mut app, vec![]);
        let more = tree
            .nodes
            .iter()
            .find(|(_, node)| {
                node.role() == Role::Button && node.label() == Some("Library options")
            })
            .map(|(id, _)| *id)
            .expect("the header kebab");
        sidebar_frame(
            &ctx,
            &mut app,
            vec![accessible_action(more, AccessibleAction::Click)],
        );
        let (_, tree) = sidebar_frame(&ctx, &mut app, vec![]);
        for label in [
            "Playlists",
            "Albums",
            "Artists",
            "Podcasts",
            "Recently played",
            "By You",
            "Search Your Library",
            "Show as grid",
            "Create a playlist",
        ] {
            assert!(
                tree.nodes
                    .iter()
                    .any(|(_, node)| is_menu_item(node) && node.label() == Some(label)),
                "the header menu must offer {label}"
            );
        }
        let albums = tree
            .nodes
            .iter()
            .find(|(_, node)| is_menu_item(node) && node.label() == Some("Albums"))
            .map(|(id, _)| *id)
            .unwrap();
        app.actions.clear();
        let (_, passes) = sidebar_passes(&ctx, &mut app, click(albums));
        // The sidebar only emits actions; the app applies them. Each pass of
        // the frame asks once, as a frame on the shelf's own button does.
        assert_eq!(
            loads(&app, &Page::Albums),
            passes,
            "choosing Albums must ask once a pass for the page its button asks for: {:?}",
            app.actions
        );
        // Choosing a shelf closes the menu. The shelf is the last thing this
        // test changes, so back to Playlists for the menu's By You entry.
        sidebar_frame(&ctx, &mut app, vec![]);
        let (_, tree) = sidebar_frame(&ctx, &mut app, vec![]);
        let more = tree
            .nodes
            .iter()
            .find(|(_, node)| {
                node.role() == Role::Button && node.label() == Some("Library options")
            })
            .map(|(id, _)| *id)
            .unwrap();
        sidebar_frame(
            &ctx,
            &mut app,
            vec![accessible_action(more, AccessibleAction::Click)],
        );
        let (_, tree) = sidebar_frame(&ctx, &mut app, vec![]);
        let playlists = tree
            .nodes
            .iter()
            .find(|(_, node)| is_menu_item(node) && node.label() == Some("Playlists"))
            .map(|(id, _)| *id)
            .unwrap();
        sidebar_frame(
            &ctx,
            &mut app,
            vec![accessible_action(playlists, AccessibleAction::Click)],
        );
        sidebar_frame(&ctx, &mut app, vec![]);
        let (_, tree) = sidebar_frame(&ctx, &mut app, vec![]);
        let more = tree
            .nodes
            .iter()
            .find(|(_, node)| {
                node.role() == Role::Button && node.label() == Some("Library options")
            })
            .map(|(id, _)| *id)
            .unwrap();
        sidebar_frame(
            &ctx,
            &mut app,
            vec![accessible_action(more, AccessibleAction::Click)],
        );
        let (_, tree) = sidebar_frame(&ctx, &mut app, vec![]);
        let by_you = tree
            .nodes
            .iter()
            .find(|(_, node)| is_menu_item(node) && node.label() == Some("By You"))
            .map(|(id, _)| *id)
            .unwrap();
        app.actions.clear();
        sidebar_frame(
            &ctx,
            &mut app,
            vec![accessible_action(by_you, AccessibleAction::Click)],
        );
        assert!(
            app.actions
                .iter()
                .any(|action| matches!(action, Action::SetLibraryByYou(true))),
            "the menu toggles By You: {:?}",
            app.actions
        );
        app.backend.shutdown();
    }

    /// A compact row's kebab opens the menu its right click opens, and the
    /// kebab stays hidden until the row is pointed at.
    #[test]
    fn a_compact_rows_kebab_opens_the_same_menu_as_a_right_click() {
        use egui::accesskit::{Action as AccessibleAction, Role};
        let (ctx, mut app) = accessible_app("row-kebab");
        app.settings.sidebar_compact = true;
        app.settings.liked_songs_pinned = false;
        sidebar_frame(&ctx, &mut app, vec![]);
        let (_, tree) = sidebar_frame(&ctx, &mut app, vec![]);
        assert!(
            !tree
                .nodes
                .iter()
                .any(|(_, node)| { node.label() == Some("More options for Sunday morning") }),
            "the kebab stays out of the way until the row is pointed at"
        );
        let row = node_bounds(&tree, "Sunday morning").center();
        sidebar_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(row)]);
        let (_, tree) = sidebar_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(row)]);
        let kebab = tree
            .nodes
            .iter()
            .find(|(_, node)| {
                node.role() == Role::Button
                    && node.label() == Some("More options for Sunday morning")
            })
            .map(|(id, _)| *id)
            .expect("the row kebab on hover");
        sidebar_frame(
            &ctx,
            &mut app,
            vec![accessible_action(kebab, AccessibleAction::Click)],
        );
        let (_, tree) = sidebar_frame(&ctx, &mut app, vec![]);
        for label in ["Play", "Shuffle play", "Pin to top"] {
            assert!(
                tree.nodes
                    .iter()
                    .any(|(_, node)| is_menu_item(node) && node.label() == Some(label)),
                "the kebab's menu must offer {label}"
            );
        }
        let play = tree
            .nodes
            .iter()
            .find(|(_, node)| is_menu_item(node) && node.label() == Some("Play"))
            .map(|(id, _)| *id)
            .unwrap();
        app.actions.clear();
        sidebar_frame(
            &ctx,
            &mut app,
            vec![accessible_action(play, AccessibleAction::Click)],
        );
        assert!(
            app.actions.iter().any(|action| matches!(
                action,
                Action::PlayContext { uri, .. } if uri == "spotify:playlist:pl2"
            )),
            "the kebab's Play plays the row: {:?}",
            app.actions
        );
        // The chip sits on the row it belongs to, so choosing from its menu
        // must not also open the page underneath it.
        assert!(
            !app.actions
                .iter()
                .any(|action| matches!(action, Action::Open(_))),
            "a click on the kebab must not open the row's page: {:?}",
            app.actions
        );

        // The right click still opens the same menu on the same row.
        sidebar_frame(&ctx, &mut app, vec![]);
        sidebar_frame(
            &ctx,
            &mut app,
            vec![
                egui::Event::PointerMoved(row),
                egui::Event::PointerButton {
                    pos: row,
                    button: egui::PointerButton::Secondary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos: row,
                    button: egui::PointerButton::Secondary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        let (_, tree) = sidebar_frame(&ctx, &mut app, vec![]);
        for label in ["Play", "Pin to top"] {
            assert!(
                tree.nodes
                    .iter()
                    .any(|(_, node)| is_menu_item(node) && node.label() == Some(label)),
                "the right click must still offer {label}"
            );
        }
        app.backend.shutdown();
    }

    /// A compact sidebar draws at its own narrow width, sized from one cover
    /// plus its padding, and never at the wider column the person chose.
    #[test]
    fn a_compact_sidebar_draws_narrow_and_keeps_the_chosen_width() {
        assert_eq!(
            COMPACT_SIDEBAR_WIDTH,
            SIDEBAR_MARGIN + LIBRARY_ITEM_PADDING * 2.0 + COMPACT_COVER
        );
        let narrowest_named = super::super::SIDEBAR_MIN_WIDTH;
        let cover_plus_margins = SIDEBAR_MARGIN + LIBRARY_ITEM_PADDING * 2.0 + COMPACT_COVER;
        assert!(
            COMPACT_SIDEBAR_WIDTH < narrowest_named,
            "compact mode must be narrower than the narrowest named sidebar"
        );
        // The cover, the padding either side of it and the panel's margin fit
        // inside the width exactly, so nothing is clipped.
        assert!(
            COMPACT_SIDEBAR_WIDTH >= cover_plus_margins,
            "the covers must fit inside the compact width"
        );
    }

    /// Compact mode leaves the person's sidebar width alone: it neither reads
    /// it for drawing nor writes its own width back over it.
    #[test]
    fn compact_mode_neither_uses_nor_overwrites_the_chosen_sidebar_width() {
        let (ctx, mut app) = accessible_app("compact-width");
        app.settings.sidebar_width = 420.0;
        app.settings.sidebar_compact = true;
        sidebar_frame(&ctx, &mut app, vec![]);
        sidebar_frame(&ctx, &mut app, vec![]);
        let drawn =
            egui::containers::panel::PanelState::load(&ctx, super::super::root_panel_id("sidebar"))
                .expect("the sidebar panel")
                .size()
                .x;
        assert!(
            (drawn - COMPACT_SIDEBAR_WIDTH).abs() < 1.0,
            "compact mode draws at {COMPACT_SIDEBAR_WIDTH}, got {drawn}"
        );
        assert_eq!(
            app.settings.sidebar_width, 420.0,
            "compact mode must not save its own width over the chosen one"
        );

        // Turning compact mode off brings the chosen width straight back.
        app.settings.sidebar_compact = false;
        sidebar_frame(&ctx, &mut app, vec![]);
        sidebar_frame(&ctx, &mut app, vec![]);
        let widened =
            egui::containers::panel::PanelState::load(&ctx, super::super::root_panel_id("sidebar"))
                .expect("the sidebar panel")
                .size()
                .x;
        assert!(
            (widened - 420.0).abs() < 1.0,
            "the chosen width comes back, got {widened}"
        );
        assert_eq!(app.settings.sidebar_width, 420.0);
        app.backend.shutdown();
    }

    /// The library search field needs room, so opening it in compact mode
    /// borrows the person's width and closing it goes back to the narrow one.
    #[test]
    fn opening_the_compact_searches_field_widens_the_sidebar_again() {
        let (ctx, mut app) = accessible_app("compact-search-width");
        app.settings.sidebar_width = 380.0;
        app.settings.sidebar_compact = true;
        let width = |ctx: &egui::Context| {
            egui::containers::panel::PanelState::load(ctx, super::super::root_panel_id("sidebar"))
                .expect("the sidebar panel")
                .size()
                .x
        };
        sidebar_frame(&ctx, &mut app, vec![]);
        sidebar_frame(&ctx, &mut app, vec![]);
        assert!((width(&ctx) - COMPACT_SIDEBAR_WIDTH).abs() < 1.0);

        ctx.data_mut(|data| data.insert_temp(egui::Id::unique("sidebar-show-search"), true));
        sidebar_frame(&ctx, &mut app, vec![]);
        sidebar_frame(&ctx, &mut app, vec![]);
        assert!(
            (width(&ctx) - 380.0).abs() < 1.0,
            "the field borrows the chosen width, got {}",
            width(&ctx)
        );

        ctx.data_mut(|data| data.insert_temp(egui::Id::unique("sidebar-show-search"), false));
        sidebar_frame(&ctx, &mut app, vec![]);
        sidebar_frame(&ctx, &mut app, vec![]);
        assert!(
            (width(&ctx) - COMPACT_SIDEBAR_WIDTH).abs() < 1.0,
            "closing the field returns to the narrow width, got {}",
            width(&ctx)
        );
        assert_eq!(app.settings.sidebar_width, 380.0);
        app.backend.shutdown();
    }

    /// Compact nav rows are their icons alone, spanning the narrow sidebar,
    /// and keep their accessible name and their active marking.
    #[test]
    fn compact_nav_rows_keep_their_names_and_mark_the_current_page() {
        use egui::accesskit::{Role, Toggled};
        let (ctx, mut app) = accessible_app("compact-nav");
        app.settings.sidebar_compact = true;
        app.open(crate::model::Page::Home);
        sidebar_frame(&ctx, &mut app, vec![]);
        let (painted, tree) = sidebar_frame(&ctx, &mut app, vec![]);
        for name in ["Home", "Search"] {
            assert!(
                !painted.iter().any(|(text, _)| text == name),
                "compact nav rows draw no {name} label"
            );
            let bounds = node_bounds(&tree, name);
            assert!(
                (bounds.width() - (COMPACT_SIDEBAR_WIDTH - SIDEBAR_MARGIN)).abs() < 2.0,
                "{name} spans the compact sidebar, got {}",
                bounds.width()
            );
        }
        let toggled = |tree: &egui::accesskit::TreeUpdate, name: &str| {
            tree.nodes
                .iter()
                .find(|(_, n)| n.role() == Role::Button && n.label() == Some(name))
                .and_then(|(_, n)| n.toggled())
        };
        assert_eq!(
            toggled(&tree, "Home"),
            Some(Toggled::True),
            "the current page's nav row stays marked"
        );
        assert_ne!(
            toggled(&tree, "Search"),
            Some(Toggled::True),
            "the row for another page is not marked"
        );

        // The named sidebar still draws the labels.
        app.settings.sidebar_compact = false;
        sidebar_frame(&ctx, &mut app, vec![]);
        let (painted, _) = sidebar_frame(&ctx, &mut app, vec![]);
        for name in ["Home", "Search"] {
            assert!(
                painted.iter().any(|(text, _)| text == name),
                "the named sidebar keeps its {name} label"
            );
        }
        app.backend.shutdown();
    }

    /// The library search field is drawn once, in both modes. A second copy
    /// sharing the same id drew two overlapping fields in normal mode.
    #[test]
    fn the_library_search_field_is_drawn_once_in_both_modes() {
        use egui::accesskit::Role;
        for compact in [false, true] {
            let (ctx, mut app) = accessible_app(&format!("search-once-{compact}"));
            app.settings.sidebar_compact = compact;
            ctx.data_mut(|data| data.insert_temp(egui::Id::unique("sidebar-show-search"), true));
            sidebar_frame(&ctx, &mut app, vec![]);
            let (painted, tree) = sidebar_frame(&ctx, &mut app, vec![]);
            // The field places its hint as a painted line, and allocates its
            // height in the layout, so a second copy both paints the hint
            // again and pushes every row below it down.
            let hints = painted
                .iter()
                .filter(|(text, _)| text == "Search in Your Library")
                .count();
            assert_eq!(
                hints, 1,
                "compact={compact}: one search field must be painted, not {hints}"
            );
            assert!(
                tree.nodes.iter().any(|(_, node)| {
                    node.role() == Role::TextInput && node.label() == Some("Search in Your Library")
                }),
                "compact={compact}: the field must stay accessible"
            );
            app.backend.shutdown();
        }
    }

    /// Grid needs room for its cards, so while the library is a grid the
    /// sidebar keeps the listener's width and compact mode gives way. The two
    /// together used to make 26 point cards with clipped covers.
    #[test]
    fn grid_takes_precedence_over_compact_so_cards_keep_their_minimum_width() {
        let (ctx, mut app) = accessible_app("grid-and-compact");
        app.settings.sidebar_width = 380.0;
        app.settings.sidebar_compact = true;
        app.settings.sidebar_grid = true;
        sidebar_frame(&ctx, &mut app, vec![]);
        sidebar_frame(&ctx, &mut app, vec![]);
        let drawn =
            egui::containers::panel::PanelState::load(&ctx, super::super::root_panel_id("sidebar"))
                .expect("the sidebar panel")
                .size()
                .x;
        assert!(
            (drawn - 380.0).abs() < 1.0,
            "grid mode draws at the listener's width, got {drawn}"
        );
        assert_ne!(drawn, COMPACT_SIDEBAR_WIDTH);
        assert_eq!(
            app.settings.sidebar_width, 380.0,
            "grid mode does not save its width over the chosen one"
        );
        // Every grid card keeps its minimum width, and so does its cover.
        let layout = grid_layout(drawn - SIDEBAR_MARGIN);
        assert!(
            layout.card_width >= GRID_MIN_CARD_WIDTH,
            "a card is {} wide, under the {GRID_MIN_CARD_WIDTH} minimum",
            layout.card_width
        );
        let cover = layout.card_width - LIBRARY_ITEM_PADDING * 2.0;
        assert!(
            cover > 60.0,
            "the card's cover is only {cover}, too small to hold its play control"
        );
        app.backend.shutdown();
    }

    /// Expanded artwork fits the rail: a compact sidebar is narrower than the
    /// 80 points a named one asks for, so the artwork must shrink to the width
    /// available rather than be clipped by the panel.
    #[test]
    fn expanded_artwork_fits_inside_a_compact_sidebar() {
        for width in [COMPACT_SIDEBAR_WIDTH - SIDEBAR_MARGIN, 210.0, 420.0] {
            let ctx = egui::Context::default();
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 800.0))),
                ..Default::default()
            };
            // The raw side, not clamped by the test: a `.min(width)` here
            // would hide exactly the overflow this test exists to catch.
            let mut measured = (0.0_f32, 0.0_f32);
            let mut output = ctx.run_ui(raw, |ui| {
                measured = (expanded_art_side(ui), ui.max_rect().width());
            });
            output.textures_delta.clear();
            let (side, available) = measured;
            assert!(
                side > 0.0,
                "the artwork collapsed to nothing at a {width} wide rail"
            );
            assert!(
                side <= available,
                "the artwork is {side} wide but only {available} fits the {width} wide rail"
            );
        }
    }

    /// A row's menu is keyed by the row, not by its position, so a background
    /// reorder with a menu open cannot make it act on a different playlist.
    /// This opens the menu, reorders the library underneath it, and checks the
    /// menu still names the playlist that opened it and plays that one.
    #[test]
    fn an_open_row_menu_keeps_its_playlist_when_the_library_reorders() {
        use egui::accesskit::{Action as AccessibleAction, Role};
        let (ctx, mut app) = accessible_app("menu-stable-row");
        app.settings.sidebar_compact = true;
        app.settings.liked_songs_pinned = false;
        // Recently played order, so the order comes from data that can change.
        // The menu is opened on Late night focus, which is pl1.
        let opened_on = "spotify:playlist:pl1";
        let moves_up = "spotify:playlist:pl2";
        app.settings
            .library_sort
            .insert(Filter::Playlists, LibrarySort::RecentlyPlayed);
        app.recent_contexts = vec![opened_on.to_string(), moves_up.to_string()];
        sidebar_frame(&ctx, &mut app, vec![]);
        let (_, tree) = sidebar_frame(&ctx, &mut app, vec![]);
        let row = node_bounds(&tree, "Late night focus").center();
        sidebar_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(row)]);
        let (_, tree) = sidebar_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(row)]);
        let kebab = tree
            .nodes
            .iter()
            .find(|(_, node)| {
                node.role() == Role::Button
                    && node.label() == Some("More options for Late night focus")
            })
            .map(|(id, _)| *id)
            .expect("the row kebab on hover");
        sidebar_frame(
            &ctx,
            &mut app,
            vec![accessible_action(kebab, AccessibleAction::Click)],
        );
        let (_, tree) = sidebar_frame(&ctx, &mut app, vec![]);
        assert!(
            tree.nodes
                .iter()
                .any(|(_, node)| is_menu_item(node) && node.label() == Some("Play")),
            "the menu is open before the order changes"
        );

        // A background update puts the other playlist first, so the row the
        // menu was opened from moves down one place.
        app.recent_contexts = vec![moves_up.to_string(), opened_on.to_string()];
        sidebar_frame(&ctx, &mut app, vec![]);
        let (_, tree) = sidebar_frame(&ctx, &mut app, vec![]);
        let play = tree
            .nodes
            .iter()
            .find(|(_, node)| is_menu_item(node) && node.label() == Some("Play"))
            .map(|(id, _)| *id)
            .expect("the menu is still open after the reorder");
        app.actions.clear();
        sidebar_frame(
            &ctx,
            &mut app,
            vec![accessible_action(play, AccessibleAction::Click)],
        );
        assert!(
            app.actions.iter().any(
                |action| matches!(action, Action::PlayContext { uri, .. } if uri == opened_on)
            ),
            "the open menu must play the playlist that opened it, not the one \
             that moved into its place: {:?}",
            app.actions
        );
        assert!(
            !app.actions
                .iter()
                .any(|action| matches!(action, Action::PlayContext { uri, .. } if uri == moves_up)),
            "the menu must not act on the playlist that moved up: {:?}",
            app.actions
        );
        app.backend.shutdown();
    }

    /// A row's menu id comes from the row's identity, so two playlists never
    /// share one and reordering does not change it.
    #[test]
    fn row_menu_ids_follow_the_row_and_never_the_position() {
        let mut app = app("menu-ids");
        let entries = rows(&app);
        let keys: Vec<String> = entries.iter().map(Entry::menu_key).collect();
        let unique: std::collections::HashSet<&String> = keys.iter().collect();
        assert_eq!(
            unique.len(),
            keys.len(),
            "every playlist needs its own menu id: {keys:?}"
        );
        // Liked Songs has no URI and uses its own key.
        let liked = liked_entry(&app);
        assert_eq!(liked.menu_key(), LIKED_SONGS_KEY);
        assert!(!keys.contains(&LIKED_SONGS_KEY.to_string()));
        // A folder uses its rootlist id, which no playlist can collide with.
        let folder = Entry {
            folder: Some(("folder-1".into(), false, 2)),
            uri: String::new(),
            liked: false,
            ..liked_entry(&app)
        };
        assert_eq!(folder.menu_key(), "folder:folder-1");
        assert!(!keys.contains(&folder.menu_key()));
        // The key is the ordering key for a playlist, which is stable across
        // any reordering of the list.
        for entry in &entries {
            assert_eq!(entry.menu_key(), entry.ordering_key());
        }
        app.backend.shutdown();
    }

    /// Compact search borrows the listener's width, but keeps the resize
    /// handle off because compact mode never saves a dragged width back.
    #[test]
    fn compact_search_keeps_the_resize_handle_disabled() {
        let drag_edge = |ctx: &egui::Context, app: &mut App, from_x: f32, to_x: f32| {
            let start = pos2(from_x, 400.0);
            let end = pos2(to_x, 400.0);
            sidebar_frame(ctx, app, vec![egui::Event::PointerMoved(start)]);
            sidebar_frame(
                ctx,
                app,
                vec![egui::Event::PointerButton {
                    pos: start,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
            sidebar_frame(ctx, app, vec![egui::Event::PointerMoved(end)]);
            sidebar_frame(
                ctx,
                app,
                vec![egui::Event::PointerButton {
                    pos: end,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
            egui::containers::panel::PanelState::load(ctx, super::super::root_panel_id("sidebar"))
                .expect("the sidebar panel")
                .size()
                .x
        };

        let (ctx, mut app) = accessible_app("compact-search-no-resize");
        app.settings.sidebar_width = 380.0;
        app.settings.sidebar_compact = true;
        ctx.data_mut(|data| data.insert_temp(egui::Id::unique("sidebar-show-search"), true));
        sidebar_frame(&ctx, &mut app, vec![]);
        sidebar_frame(&ctx, &mut app, vec![]);

        let after_compact_drag = drag_edge(&ctx, &mut app, 380.0, 460.0);
        assert!(
            (after_compact_drag - 380.0).abs() < 1.0,
            "compact search must not be resizable, got width {after_compact_drag}"
        );
        assert_eq!(app.settings.sidebar_width, 380.0);

        // The same drag resizes the sidebar once compact mode is off, proving
        // the drag hits the panel's resize handle.
        app.settings.sidebar_compact = false;
        sidebar_frame(&ctx, &mut app, vec![]);
        let after_normal_drag = drag_edge(&ctx, &mut app, 380.0, 460.0);
        assert!(
            (after_normal_drag - 460.0).abs() < 2.0,
            "normal mode should still resize on drag, got width {after_normal_drag}"
        );
        app.backend.shutdown();
    }

    /// Switching shelves from the compact header menu carries the newly
    /// selected shelf's sort into the rest of that very frame, rather than
    /// rendering one frame under the previous shelf's sort.
    #[test]
    fn switching_shelf_in_compact_menu_uses_its_sort_in_the_same_frame() {
        use egui::accesskit::{Action as AccessibleAction, Role};
        let (ctx, mut app) = accessible_app("compact-menu-shelf-sort");
        app.settings.sidebar_compact = true;
        app.settings.liked_songs_pinned = false;
        let (first_name, second_name, second_uri, first_uri) = match &app.library.playlists {
            Loadable::Loaded(list) => (
                list[0].name.clone(),
                list[1].name.clone(),
                list[1].uri.clone(),
                list[0].uri.clone(),
            ),
            _ => panic!("demo populates playlists"),
        };
        // Albums uses Library order, while Playlists uses RecentlyPlayed with
        // the second playlist ahead of the first.
        app.settings
            .library_sort
            .insert(Filter::Albums, LibrarySort::Library);
        app.settings
            .library_sort
            .insert(Filter::Playlists, LibrarySort::RecentlyPlayed);
        app.recent_contexts = vec![second_uri, first_uri];
        ctx.data_mut(|data| data.insert_temp(egui::Id::unique("sidebar-filter"), Filter::Albums));

        sidebar_frame(&ctx, &mut app, vec![]);
        let (_, tree) = sidebar_frame(&ctx, &mut app, vec![]);
        let options = tree
            .nodes
            .iter()
            .find(|(_, node)| {
                node.role() == Role::Button && node.label() == Some("Library options")
            })
            .map(|(id, _)| *id)
            .expect("the compact header menu button");
        sidebar_frame(
            &ctx,
            &mut app,
            vec![accessible_action(options, AccessibleAction::Click)],
        );
        let (_, tree) = sidebar_frame(&ctx, &mut app, vec![]);
        let playlists = tree
            .nodes
            .iter()
            .find(|(_, node)| is_menu_item(node) && node.label() == Some("Playlists"))
            .map(|(id, _)| *id)
            .expect("the Playlists entry in the compact menu");

        // The very frame that clicks Playlists must draw it in Playlists'
        // RecentlyPlayed order (second_name above first_name).
        let (_, tree) = sidebar_frame(
            &ctx,
            &mut app,
            vec![accessible_action(playlists, AccessibleAction::Click)],
        );
        let first_y = node_bounds(&tree, &first_name).top();
        let second_y = node_bounds(&tree, &second_name).top();
        assert!(
            second_y < first_y,
            "switching to Playlists must use its RecentlyPlayed sort in the same frame: \
             {second_name} at y={second_y}, {first_name} at y={first_y}"
        );
        app.backend.shutdown();
    }

    /// Choosing a shelf in the library menu asks for its first page exactly
    /// once each time the sidebar is drawn, through the one check the shelf
    /// buttons go through, and a shelf that is already loaded, loading or
    /// failed is not asked for at all. The menu used to add a load of its
    /// own on top.
    #[test]
    fn choosing_a_shelf_in_the_library_menu_loads_it_exactly_once() {
        for (state, expected) in [
            ("unloaded", 1),
            ("loaded", 0),
            ("loading", 0),
            ("failed", 0),
        ] {
            let (ctx, mut app) = accessible_app(&format!("menu-shelf-{state}"));
            app.settings.sidebar_compact = true;
            match state {
                "unloaded" => {
                    app.library.albums = Default::default();
                    // Nothing further to page in as the list scrolls, so the
                    // shelf's first load is the only one there can be.
                    app.library.albums.next_offset = None;
                }
                "loaded" => {
                    assert!(app.library.albums.loaded_once, "the demo loads Albums");
                    assert!(!app.library.albums.can_load_more());
                }
                "loading" => {
                    app.library.albums = Default::default();
                    app.library.albums.loading = true;
                }
                _ => {
                    app.library.albums = Default::default();
                    app.library.albums.error = Some("Try again later".into());
                }
            }
            sidebar_frame(&ctx, &mut app, vec![]);
            let (_, tree) = sidebar_frame(&ctx, &mut app, vec![]);
            let more = button(&tree, "Library options").expect("the header kebab");
            sidebar_frame(&ctx, &mut app, click(more));
            let (_, tree) = sidebar_frame(&ctx, &mut app, vec![]);
            let albums = menu_row(&tree, "Albums").expect("the Albums entry");
            app.actions.clear();
            let (_, passes) = sidebar_passes(&ctx, &mut app, click(albums));
            assert_eq!(
                loads(&app, &Page::Albums),
                expected * passes,
                "{state}: choosing Albums queues {expected} load(s) a pass: {:?}",
                app.actions
            );
            app.backend.shutdown();
        }
    }

    /// A shelf button brings its shelf's sort into the frame that clicks it:
    /// the rows are ordered by it, and the load check does not run on the
    /// sort of the shelf just left.
    #[test]
    fn switching_shelf_in_normal_mode_uses_its_sort_in_the_same_frame() {
        let (ctx, mut app) = accessible_app("normal-shelf-sort");
        app.settings.liked_songs_pinned = false;
        let (first_name, second_name, second_uri, first_uri) = match &app.library.playlists {
            Loadable::Loaded(list) => (
                list[0].name.clone(),
                list[1].name.clone(),
                list[1].uri.clone(),
                list[0].uri.clone(),
            ),
            _ => panic!("demo populates playlists"),
        };
        app.settings
            .library_sort
            .insert(Filter::Albums, LibrarySort::Library);
        app.settings
            .library_sort
            .insert(Filter::Playlists, LibrarySort::RecentlyPlayed);
        app.recent_contexts = vec![second_uri, first_uri];
        // More of Albums waits on Spotify. In Library order that is fetched
        // as the list scrolls, and all at once only for another order.
        app.library.albums.next_offset = Some(app.library.albums.items.len() as u32);
        assert!(app.library.albums.can_load_more());

        // From Playlists to Albums: the load check must not see Recently
        // played, which would fetch every page. The frame that clicks queues
        // exactly what a settled Albums frame queues.
        sidebar_frame(&ctx, &mut app, vec![]);
        let (_, tree) = sidebar_frame(&ctx, &mut app, vec![]);
        let albums = button(&tree, "Albums").expect("the Albums shelf button");
        app.actions.clear();
        sidebar_frame(&ctx, &mut app, click(albums));
        let switching = loads(&app, &Page::Albums);
        app.actions.clear();
        sidebar_frame(&ctx, &mut app, vec![]);
        let settled = loads(&app, &Page::Albums);
        assert_eq!(
            switching, settled,
            "the frame that switches to Albums must not load on the Playlists sort"
        );

        // And back: the frame that clicks Playlists draws them in their own
        // Recently played order, the second playlist above the first.
        let (_, tree) = sidebar_frame(&ctx, &mut app, vec![]);
        let playlists = button(&tree, "Playlists").expect("the Playlists shelf button");
        let (_, tree) = sidebar_frame(&ctx, &mut app, click(playlists));
        let first_y = node_bounds(&tree, &first_name).top();
        let second_y = node_bounds(&tree, &second_name).top();
        assert!(
            second_y < first_y,
            "switching to Playlists must use its Recently played sort in the same frame: \
             {second_name} at y={second_y}, {first_name} at y={first_y}"
        );
        app.backend.shutdown();
    }

    /// A right click on a compact row's play chip opens the row's menu, and
    /// the menu outlives the pointer leaving the row: the chip that draws it
    /// stays while it is open, so its items can still be chosen.
    #[test]
    fn a_right_click_on_the_compact_play_chip_keeps_its_menu_open() {
        let (ctx, mut app) = accessible_app("chip-menu");
        app.settings.sidebar_compact = true;
        app.settings.liked_songs_pinned = false;
        sidebar_frame(&ctx, &mut app, vec![]);
        let (_, tree) = sidebar_frame(&ctx, &mut app, vec![]);
        let row = node_bounds(&tree, "Sunday morning");
        sidebar_frame(
            &ctx,
            &mut app,
            vec![egui::Event::PointerMoved(row.center())],
        );
        let (_, tree) = sidebar_frame(&ctx, &mut app, vec![]);
        let chip = node_bounds(&tree, "Play Sunday morning").center();
        sidebar_frame(
            &ctx,
            &mut app,
            pointer_click(chip, egui::PointerButton::Secondary),
        );
        let (_, tree) = sidebar_frame(&ctx, &mut app, vec![]);
        assert!(
            menu_row(&tree, "Play").is_some(),
            "a right click on the chip opens the row's menu"
        );

        // The pointer leaves the row, as it does on its way to the menu.
        let away = pos2(700.0, row.center().y + 600.0);
        assert!(!row.contains(away));
        sidebar_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(away)]);
        sidebar_frame(&ctx, &mut app, vec![]);
        let (_, tree) = sidebar_frame(&ctx, &mut app, vec![]);
        let play = menu_row(&tree, "Play").expect("the menu stays open with the pointer away");
        app.actions.clear();
        sidebar_frame(&ctx, &mut app, click(play));
        assert!(
            app.actions.iter().any(|action| matches!(
                action,
                Action::PlayContext { uri, .. } if uri == "spotify:playlist:pl2"
            )),
            "the menu's Play plays the row it opened on: {:?}",
            app.actions
        );
        app.backend.shutdown();
    }

    /// The menu a right click on a cover opens is keyed by the row, like the
    /// kebab's: when Recently played reorders the library under an open one,
    /// it still acts on the playlist it was opened on, in both modes.
    #[test]
    fn an_open_cover_menu_keeps_its_playlist_when_the_library_reorders() {
        for compact in [false, true] {
            let (ctx, mut app) = accessible_app(&format!("cover-menu-stable-{compact}"));
            app.settings.sidebar_compact = compact;
            app.settings.liked_songs_pinned = false;
            let opened_on = "spotify:playlist:pl1";
            let moves_up = "spotify:playlist:pl2";
            app.settings
                .library_sort
                .insert(Filter::Playlists, LibrarySort::RecentlyPlayed);
            app.recent_contexts = vec![opened_on.to_string(), moves_up.to_string()];
            sidebar_frame(&ctx, &mut app, vec![]);
            let (_, tree) = sidebar_frame(&ctx, &mut app, vec![]);
            let row = node_bounds(&tree, "Late night focus");
            let cover = if compact {
                sidebar_frame(
                    &ctx,
                    &mut app,
                    vec![egui::Event::PointerMoved(row.center())],
                );
                let (_, tree) = sidebar_frame(&ctx, &mut app, vec![]);
                // The demo is playing this playlist, so its chip pauses.
                node_bounds(&tree, "Pause Late night focus").center()
            } else {
                pos2(
                    row.left() + LIBRARY_ITEM_PADDING + ROW_ART / 2.0,
                    row.center().y,
                )
            };
            sidebar_frame(
                &ctx,
                &mut app,
                pointer_click(cover, egui::PointerButton::Secondary),
            );
            let (_, tree) = sidebar_frame(&ctx, &mut app, vec![]);
            assert!(
                menu_row(&tree, "Play").is_some(),
                "compact={compact}: a right click on the cover opens the menu"
            );

            // A background update puts the other playlist in this place.
            app.recent_contexts = vec![moves_up.to_string(), opened_on.to_string()];
            sidebar_frame(&ctx, &mut app, vec![]);
            let (_, tree) = sidebar_frame(&ctx, &mut app, vec![]);
            let play = menu_row(&tree, "Play")
                .unwrap_or_else(|| panic!("compact={compact}: the menu survives the reorder"));
            app.actions.clear();
            sidebar_frame(&ctx, &mut app, click(play));
            let played: Vec<&str> = app
                .actions
                .iter()
                .filter_map(|action| match action {
                    Action::PlayContext { uri, .. } => Some(uri.as_str()),
                    _ => None,
                })
                .collect();
            assert_eq!(
                played,
                [opened_on],
                "compact={compact}: the open menu plays the playlist it was opened on"
            );
            app.backend.shutdown();
        }
    }

    /// The compact play chip is a circle on every cover, and its accent disc
    /// stays clearly wider than the glyph on it, down to the smallest cover a
    /// nested row shrinks to. A square cover's chip used to draw a disc
    /// narrower than its glyph.
    #[test]
    fn the_compact_play_disc_holds_its_glyph_at_every_depth() {
        let row = Rect::from_min_size(
            pos2(0.0, 0.0),
            vec2(COMPACT_SIDEBAR_WIDTH - SIDEBAR_MARGIN, COMPACT_ROW_HEIGHT),
        );
        for depth in 0..=6u8 {
            let chip = compact_play_rect(compact_cover_rect(row, depth));
            let (halo, disc, icon_size) = compact_play_disc(chip);
            assert_eq!(halo, chip.width() / 2.0, "depth {depth}: the chip is round");
            assert!(
                disc < halo && halo - disc >= 1.0,
                "depth {depth}: the disc keeps a halo around it"
            );
            assert!(
                disc * 2.0 > icon_size * 1.5,
                "depth {depth}: a {} wide disc must hold a {icon_size} glyph with room",
                disc * 2.0
            );
        }
        // The deepest rows reach the smallest chip there is.
        let smallest = compact_play_rect(compact_cover_rect(row, 6));
        assert_eq!(smallest.width(), COMPACT_CHIP_MIN);
    }

    /// Grid wins over compact inside the sidebar too: a grid sidebar is wide,
    /// so it names Home and Search and keeps the Library header's buttons
    /// rather than the compact kebab.
    #[test]
    fn a_compact_grid_sidebar_keeps_its_nav_labels_and_header_buttons() {
        let (ctx, mut app) = accessible_app("grid-compact-header");
        app.settings.sidebar_width = 380.0;
        app.settings.sidebar_compact = true;
        app.settings.sidebar_grid = true;
        sidebar_frame(&ctx, &mut app, vec![]);
        let (painted, tree) = sidebar_frame(&ctx, &mut app, vec![]);
        for name in ["Home", "Search", "Library"] {
            assert!(
                painted.iter().any(|(text, _)| text == name),
                "a grid sidebar draws its {name} label"
            );
        }
        for label in ["Show as list", "Search Your Library", "Create a playlist"] {
            assert!(
                button(&tree, label).is_some(),
                "a grid sidebar keeps its {label} button"
            );
        }
        for shelf in ["Playlists", "Albums", "Artists", "Podcasts"] {
            assert!(
                button(&tree, shelf).is_some(),
                "a grid sidebar keeps its {shelf} shelf button"
            );
        }
        assert!(
            button(&tree, "Library options").is_none(),
            "the compact kebab stays out of a grid sidebar"
        );
        app.backend.shutdown();
    }

    /// A compact folder tile says whether it is open, and its kebab opens and
    /// closes it, which a click on the tile does too.
    #[test]
    fn a_compact_folders_kebab_expands_and_collapses_it() {
        use crate::player::RootlistEntry;
        assert_eq!(compact_folder_state_icon(true), Icon::ChevronRight);
        assert_eq!(compact_folder_state_icon(false), Icon::ChevronDown);
        let cover = compact_cover_rect(
            Rect::from_min_size(pos2(0.0, 0.0), vec2(60.0, COMPACT_ROW_HEIGHT)),
            0,
        );
        let state = compact_folder_state_rect(cover);
        assert!(
            cover.expand(1.0).contains_rect(state),
            "the badge sits in the tile's corner, as the pin's does"
        );
        assert!(
            !state.intersects(compact_play_rect(cover))
                && !state.intersects(compact_menu_rect(cover)),
            "the badge keeps clear of the chips"
        );

        let (ctx, mut app) = accessible_app("compact-folder");
        app.settings.sidebar_compact = true;
        app.settings
            .library_sort
            .insert(Filter::Playlists, LibrarySort::Spotify);
        app.rootlist = vec![
            RootlistEntry::FolderStart {
                id: "f1".into(),
                name: "Focus".into(),
            },
            RootlistEntry::Playlist("spotify:playlist:pl1".into()),
            RootlistEntry::Playlist("spotify:playlist:pl2".into()),
            RootlistEntry::FolderEnd,
            RootlistEntry::Playlist("spotify:playlist:pl3".into()),
        ];
        for (collapsed, row_label, item) in [
            (true, "Focus, folder, collapsed", "Expand folder"),
            (false, "Focus, folder, expanded", "Collapse folder"),
        ] {
            app.collapsed_folders = if collapsed {
                vec!["f1".into()]
            } else {
                Vec::new()
            };
            sidebar_frame(&ctx, &mut app, vec![]);
            let (_, tree) = sidebar_frame(&ctx, &mut app, vec![]);
            assert_eq!(
                button(&tree, "Late night focus").is_none(),
                collapsed,
                "a collapsed folder hides its playlists"
            );
            let row = node_bounds(&tree, row_label).center();
            sidebar_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(row)]);
            let (_, tree) = sidebar_frame(&ctx, &mut app, vec![]);
            let kebab = button(&tree, "More options for Focus").expect("the folder's kebab");
            sidebar_frame(&ctx, &mut app, click(kebab));
            let (_, tree) = sidebar_frame(&ctx, &mut app, vec![]);
            let toggle =
                menu_row(&tree, item).unwrap_or_else(|| panic!("the folder's menu offers {item}"));
            app.actions.clear();
            sidebar_frame(&ctx, &mut app, click(toggle));
            assert!(
                app.actions
                    .iter()
                    .any(|action| matches!(action, Action::ToggleLibraryFolder(id) if id == "f1")),
                "{item} toggles the folder: {:?}",
                app.actions
            );
            assert!(
                !app.actions
                    .iter()
                    .any(|action| matches!(action, Action::Open(_))),
                "{item} opens no page: {:?}",
                app.actions
            );
            sidebar_frame(&ctx, &mut app, vec![]);
        }
        app.backend.shutdown();
    }

    /// An idle compact row claims nothing in its kebab's corner: no unnamed
    /// target sits there, and a press there belongs to the row.
    #[test]
    fn an_idle_compact_row_keeps_its_kebab_corner_for_itself() {
        let (ctx, mut app) = accessible_app("idle-kebab");
        app.settings.sidebar_compact = true;
        app.settings.liked_songs_pinned = false;
        sidebar_frame(&ctx, &mut app, vec![]);
        let (_, tree) = sidebar_frame(&ctx, &mut app, vec![]);
        let row = node_bounds(&tree, "Sunday morning");
        let corner = compact_menu_rect(compact_cover_rect(row, 0));
        let unnamed = tree.nodes.iter().any(|(_, node)| {
            node.label().is_none()
                && node.bounds().is_some_and(|bounds| {
                    (bounds.x0 as f32 - corner.left()).abs() < 0.5
                        && (bounds.y0 as f32 - corner.top()).abs() < 0.5
                        && (bounds.x1 as f32 - corner.right()).abs() < 0.5
                        && (bounds.y1 as f32 - corner.bottom()).abs() < 0.5
                })
        });
        assert!(
            !unnamed,
            "an idle row holds no unnamed target in its corner"
        );

        // The pointer lands on the corner and clicks in one frame, before the
        // kebab has been drawn: the click is the row's, and opens its page.
        app.actions.clear();
        sidebar_frame(
            &ctx,
            &mut app,
            pointer_click(corner.center(), egui::PointerButton::Primary),
        );
        sidebar_frame(&ctx, &mut app, vec![]);
        assert!(
            app.actions
                .iter()
                .any(|action| matches!(action, Action::Open(Page::Playlist(id)) if id == "pl2")),
            "a click on an idle row's corner opens the row: {:?}",
            app.actions
        );

        // Reached from the keyboard, the kebab appears with its name and
        // takes the focus after its row.
        let (ctx, mut app) = accessible_app("idle-kebab-keys");
        app.settings.sidebar_compact = true;
        app.settings.liked_songs_pinned = false;
        sidebar_frame(&ctx, &mut app, vec![]);
        let (_, tree) = sidebar_frame(&ctx, &mut app, vec![]);
        let row = button(&tree, "Sunday morning").expect("the row");
        sidebar_frame(
            &ctx,
            &mut app,
            vec![accessible_action(row, egui::accesskit::Action::Focus)],
        );
        let (_, tree) = sidebar_frame(&ctx, &mut app, vec![]);
        let kebab = button(&tree, "More options for Sunday morning")
            .expect("a focused row shows its kebab");
        sidebar_frame(
            &ctx,
            &mut app,
            vec![accessible_action(kebab, egui::accesskit::Action::Focus)],
        );
        let (_, tree) = sidebar_frame(&ctx, &mut app, vec![]);
        assert_eq!(
            button(&tree, "More options for Sunday morning"),
            Some(kebab),
            "the kebab stays while it holds the focus"
        );
        assert_eq!(tree.focus, kebab, "the kebab takes the focus");
        app.backend.shutdown();
    }

    /// A song dragged onto a compact row lands as it does on a named one: in
    /// the playlist, or in Liked Songs.
    #[test]
    fn a_dragged_song_drops_on_a_compact_playlist_and_on_liked_songs() {
        let (ctx, mut app) = accessible_app("compact-drop");
        app.settings.sidebar_compact = true;
        let mut entries = Vec::new();
        playlist_rows(&app, LibrarySort::Name, "", &mut entries);
        let playlist = entries
            .iter()
            .find(|entry| entry.editable)
            .expect("the demo has a playlist that takes songs");
        let (playlist_name, Page::Playlist(playlist_id)) =
            (playlist.name.clone(), playlist.page.clone())
        else {
            panic!("an editable row is a playlist");
        };
        let items: Vec<crate::api::models::PlayableItem> = app
            .queue
            .get()
            .expect("the demo has a queue")
            .queue
            .iter()
            .take(1)
            .cloned()
            .collect();
        let dragged = items[0].uri().to_string();
        let liked_name = liked_entry(&app).name;
        for target in [playlist_name.as_str(), liked_name.as_str()] {
            sidebar_frame(&ctx, &mut app, vec![]);
            let (_, tree) = sidebar_frame(&ctx, &mut app, vec![]);
            let row = node_bounds(&tree, target);
            // The cover's top left quarter, clear of both chips.
            let pos = compact_cover_rect(row, 0).left_top() + Vec2::splat(8.0);
            egui::DragAndDrop::set_payload(
                &ctx,
                DragTrack {
                    title: items[0].name().into(),
                    image: None,
                    items: items.clone(),
                    from: None,
                    source_playlist: None,
                },
            );
            sidebar_frame(
                &ctx,
                &mut app,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
            app.actions.clear();
            sidebar_frame(
                &ctx,
                &mut app,
                vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
            let dropped = app.actions.iter().any(|action| match action {
                Action::AddToPlaylist {
                    playlist_id: id,
                    items,
                    ..
                } => {
                    target == playlist_name
                        && *id == playlist_id
                        && items
                            .iter()
                            .map(crate::api::models::PlayableItem::uri)
                            .eq([dragged.as_str()])
                }
                Action::SetSavedMany { uris, saved } => {
                    target == liked_name && *saved && *uris == [dragged.clone()]
                }
                _ => false,
            });
            assert!(
                dropped,
                "a song dropped on {target} must land there: {:?}",
                app.actions
            );
            egui::DragAndDrop::clear_payload(&ctx);
            sidebar_frame(&ctx, &mut app, vec![]);
        }
        app.backend.shutdown();
    }
}
