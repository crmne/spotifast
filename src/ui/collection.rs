//! Playlist, album, and Liked Songs pages: a hero, actions, and a track table.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use egui::{Align, Layout, Rect, Sense, Vec2, pos2, vec2};

use crate::api::models::{Album, Image, PlayableItem, Playlist, pick_image};
use crate::app::App;
use crate::i18n::{Locale, gettext, ngettext, pgettext};
use crate::model::{
    Action, Adder, Dialog, DragTrack, Loadable, Page, PagedList, RowContext, RowPick, SortColumn,
    TableItem, TableRowsCache, TableSort, TopPeriod,
};
use crate::theme::{self, Icon, Palette};
use crate::util;
use fastframe_ui::UiExt as _;

use super::widgets::{self, TrackRow};

pub(super) enum Avatar {
    /// The user placeholder, drawn when Spotify gives no picture.
    Placeholder,
    Url(String),
}

pub(super) struct Hero<'a> {
    pub images: HeroImages<'a>,
    pub album_uri: Option<&'a str>,
    pub liked: bool,
    pub kind: Cow<'a, str>,
    pub title: &'a str,
    /// Spotify's description, HTML whose links stay clickable.
    pub description: Option<String>,
    pub byline: Vec<(String, Option<Page>)>,
    /// A tooltip for the byline entry at an index
    pub byline_tooltip: Option<(usize, String)>,
    /// The owner's picture, drawn before the byline's first entry. A hero
    /// without an owner, an album or an artist say, draws nothing.
    pub avatar: Option<Avatar>,
    pub round: bool,
}

#[derive(Default)]
pub(super) struct HeroImages<'a> {
    pub image: Option<&'a str>,
    /// The largest artwork Spotify has, which clicking the cover shows.
    pub enlarged: Option<&'a str>,
    pub previous: Option<&'a str>,
    pub thumbnail: Option<&'a str>,
    pub align_thumbnail: bool,
}

/// The larger of the hero's two cover sizes.
const HERO_ART: f32 = 212.0;

/// The artwork widths a page header asks for on this display: its own
/// cover, and the card's, which the page was likely opened from and so is
/// already loaded.
#[derive(Clone, Copy)]
pub(super) struct HeroArt {
    pub hero: u32,
    pub card: u32,
}

impl HeroArt {
    pub fn of(app: &App) -> Self {
        Self {
            hero: app.art_px(HERO_ART),
            card: app.art_px(widgets::CARD_ART),
        }
    }
}

pub(super) fn hero_images<'a>(
    images: &'a [Image],
    preview: Option<&'a [Image]>,
    align_thumbnail: bool,
    art: HeroArt,
) -> HeroImages<'a> {
    let image = pick_image(images, art.hero);
    let thumbnail = crate::api::models::SMALL_ART_WIDTH;
    HeroImages {
        image,
        enlarged: pick_image(images, u32::MAX),
        previous: image.and_then(|image| {
            preview
                .and_then(|images| pick_image(images, art.card))
                .filter(|previous| *previous != image)
                .or_else(|| pick_image(images, art.card).filter(|smaller| *smaller != image))
        }),
        thumbnail: image
            .and_then(|_| preview.and_then(|images| pick_image(images, thumbnail)))
            .or_else(|| pick_image(images, thumbnail)),
        align_thumbnail,
    }
}

pub(super) fn hero(app: &mut App, ui: &mut egui::Ui, hero: Hero<'_>) {
    hero_with_note(app, ui, hero, None);
}

/// Draws the hero, and `note` at full opacity after the description or,
/// when there is none, after the byline. A page that dims itself keeps its
/// status pill in the text column this way, beside the facts it belongs to.
pub(super) fn hero_with_note(
    app: &mut App,
    ui: &mut egui::Ui,
    hero: Hero<'_>,
    mut note: Option<&mut dyn FnMut(&mut egui::Ui)>,
) {
    let palette = app.palette;
    let art = app.backend.art().clone();
    let softened = hero
        .images
        .thumbnail
        .and_then(|uri| app.softened_covers.texture(ui.ctx(), &art, uri));
    ui.add_space(12.0);
    let cover_size = if ui.available_width() > 720.0 {
        HERO_ART
    } else {
        160.0
    };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 24.0;
        // Clicking the cover shows it enlarged (#586).
        let enlarged = hero.images.enlarged.filter(|_| !hero.liked);
        let sense = if hero.album_uri.is_some() {
            Sense::click_and_drag()
        } else if enlarged.is_some() {
            Sense::click()
        } else {
            Sense::hover()
        };
        let (rect, response) = ui.allocate_exact_size(Vec2::splat(cover_size), sense);
        if let Some(uri) = hero.album_uri {
            widgets::set_album_drag(ui.ctx(), &response, uri, hero.title, hero.images.image);
        }
        if let Some(url) = enlarged {
            let label = gettext(app.locale, "Enlarge cover");
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, true, label.as_ref())
            });
            theme::focus_ring(ui, &response);
            if response
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                app.actions.push(Action::ShowDialog(Dialog::CoverArt {
                    url: url.to_string(),
                    shown: hero.images.image.map(str::to_string),
                    title: hero.title.to_string(),
                }));
            }
        }
        let radius = if hero.round { cover_size / 2.0 } else { 6.0 };
        widgets::paint_shadow(ui, &palette, rect, radius);
        if hero.liked {
            super::sidebar::liked_cover(ui, rect, radius);
        } else {
            widgets::paint_cover_with_thumbnail(
                ui,
                &palette,
                widgets::CoverSources {
                    requested: hero.images.image,
                    previous: hero.images.previous,
                    softened: softened.as_ref(),
                    thumbnail: hero.images.thumbnail,
                    align_thumbnail: hero.images.align_thumbnail,
                },
                rect,
                radius,
                if hero.round { Icon::User } else { Icon::Music },
                Some(app.backend.art()),
            );
        }
        ui.vertical(|ui| {
            let width = ui.available_width();
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.add_space(cover_size * 0.08);
            theme::text(ui, hero.kind.as_ref(), theme::medium(12.5), palette.text);
            let mut size = if cover_size > 200.0 { 56.0 } else { 40.0 };
            loop {
                let galley = ui.painter().layout_no_wrap(
                    hero.title.to_string(),
                    theme::bold(size),
                    palette.text,
                );
                if galley.size().x <= width || size <= 22.0 {
                    break;
                }
                size -= 6.0;
            }
            if let Some(uri) = hero.album_uri {
                let response =
                    theme::draggable_text(ui, hero.title, theme::bold(size), palette.text);
                widgets::set_album_drag(ui.ctx(), &response, uri, hero.title, hero.images.image);
            } else {
                theme::text(ui, hero.title, theme::bold(size), palette.text);
            }
            let has_description = hero
                .description
                .as_ref()
                .is_some_and(|description| !description.is_empty());
            if let Some(description) = &hero.description
                && !description.is_empty()
            {
                hero_description(app, ui, &palette, description);
            }
            if has_description && let Some(note) = note.as_mut() {
                note(ui);
            }
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                if let Some(avatar) = &hero.avatar {
                    let size = 18.0;
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
                    let url = match avatar {
                        Avatar::Placeholder => None,
                        Avatar::Url(url) => Some(url.as_str()),
                    };
                    widgets::paint_cover(
                        ui,
                        &palette,
                        url,
                        rect,
                        size / 2.0,
                        Icon::User,
                        Some(&art),
                    );
                }
                for (index, (text, page)) in hero.byline.iter().enumerate() {
                    if index > 0 {
                        theme::text(ui, "•", theme::regular(13.5), palette.secondary);
                    }
                    let response = match page {
                        Some(page) => {
                            let response =
                                theme::link(ui, text, theme::semibold(13.5), palette.text);
                            if response.clicked() {
                                app.actions.push(Action::Open(page.clone()));
                            }
                            response
                        }
                        None => theme::text(ui, text, theme::regular(13.5), palette.secondary),
                    };
                    if let Some((at, tooltip)) = &hero.byline_tooltip
                        && *at == index
                    {
                        response.on_hover_text(tooltip);
                    }
                }
            });
            if !has_description && let Some(note) = note.as_mut() {
                note(ui);
            }
        });
    });
    ui.add_space(20.0);
}

/// A description on one line, its links clickable as in Spotify: a Spotify
/// link opens here, a web link in the browser.
fn hero_description(app: &mut App, ui: &mut egui::Ui, palette: &Palette, html: &str) {
    let (text, links) = util::html_links(html);
    let links: Vec<_> = links
        .into_iter()
        .filter_map(|(range, href)| Some((range, link_action(&href)?)))
        .collect();
    let font = theme::regular(13.5);
    if links.is_empty() || fastframe_ui::bidi::has_rtl(&text) {
        theme::text(ui, text, font, palette.secondary);
        return;
    }
    let mut job = egui::text::LayoutJob::default();
    let mut at = 0;
    for (range, _) in &links {
        let plain = egui::TextFormat::simple(font.clone(), palette.secondary);
        job.append(&text[at..range.start], 0.0, plain);
        let link = egui::TextFormat::simple(font.clone(), palette.text);
        job.append(&text[range.clone()], 0.0, link);
        at = range.end;
    }
    job.append(
        &text[at..],
        0.0,
        egui::TextFormat::simple(font, palette.secondary),
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(ui.available_width());
    let galley = ui.painter().layout_job(job);
    let response = ui.add(
        egui::Label::new(galley.clone())
            .selectable(false)
            .sense(Sense::click()),
    );
    let Some(pointer) = response.hover_pos() else {
        return;
    };
    // The character under the pointer, not the nearest gap between two.
    let origin = response.rect.left_top();
    let cursor = galley.cursor_from_pos(pointer - origin);
    let mut index = cursor.index.0;
    if index > 0 && pointer.x < origin.x + galley.pos_from_cursor(cursor).min.x {
        index -= 1;
    }
    let Some((byte, _)) = text.char_indices().nth(index) else {
        return;
    };
    let Some((range, action)) = links.iter().find(|(range, _)| range.contains(&byte)) else {
        return;
    };
    let edge = |byte: usize| {
        let cursor = egui::text::CCursor::new(text[..byte].chars().count());
        origin.x + galley.pos_from_cursor(cursor).min.x
    };
    ui.painter().hline(
        edge(range.start)..=edge(range.end),
        response.rect.bottom() - 1.0,
        egui::Stroke::new(1.0, palette.text),
    );
    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    if response.clicked() {
        app.actions.push(action.clone());
    }
}

/// What clicking a description's link does, if it goes anywhere.
fn link_action(href: &str) -> Option<Action> {
    if let Some(uri) = crate::link::parse(href) {
        return Some(Action::OpenLink(uri));
    }
    (href.starts_with("https://") || href.starts_with("http://"))
        .then(|| Action::OpenUrl(href.to_string()))
}

pub struct Actions<'a> {
    pub play_uri: Option<String>,
    /// Playable songs in the sorted or filtered view, in displayed order.
    pub view: Option<Arc<[String]>>,
    pub saved: Option<(String, bool)>,
    pub saved_icons: (Icon, Icon),
    pub saved_tooltips: (Cow<'a, str>, Cow<'a, str>),
    pub owned_playlist: Option<Playlist>,
    /// A playlist page can be refreshed from its More menu.
    pub reload: Option<(Page, bool)>,
    pub name: &'a str,
    /// A radio page offers to save its songs as a playlist, by the seed's
    /// URI, in place of the Spotify item's own menu.
    pub save_radio: Option<String>,
    /// Play the songs on screen even with Shuffle on: some of the context's
    /// songs are hidden (#779).
    pub plays_shown_rows: bool,
    /// More pages of songs are still loading before this view can say none
    /// are playable.
    pub view_loading: bool,
}

/// The big play button and its neighbours; returns the filter text if a
/// filter field was shown.
pub fn actions_row(
    app: &mut App,
    ui: &mut egui::Ui,
    actions: Actions<'_>,
    filter: Option<&mut String>,
) {
    let palette = app.palette;
    let locale = app.locale;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 18.0;
        if let Some(uri) = &actions.play_uri {
            let context_here = app.playing_context_uri().as_deref() == Some(uri.as_str());
            let now_playing_here = context_here && app.believed_playing();
            let is_filtered = filter.as_ref().is_some_and(|f| !f.trim().is_empty());
            // A radio is mixed afresh each time Spotify is asked, so it
            // always plays the songs on screen.
            let play_view = actions.view.is_some()
                && (!app.playing_context_shuffle()
                    || is_filtered
                    || actions.save_radio.is_some()
                    || actions.plays_shown_rows);
            let can_start = actions.view.as_ref().is_none_or(|uris| !uris.is_empty());
            let icon = if now_playing_here {
                Icon::PauseFilled
            } else {
                Icon::PlayFilled
            };
            if app.play_pending(uri) || (!context_here && actions.view_loading) {
                theme::circle_spinner(
                    ui,
                    56.0,
                    palette.accent,
                    palette.on_accent,
                    &gettext(
                        locale,
                        if app.play_pending(uri) {
                            "Starting…"
                        } else {
                            "Loading…"
                        },
                    ),
                );
            } else if ui
                .add_enabled_ui(context_here || can_start, |ui| {
                    theme::circle_button(
                        ui,
                        icon,
                        56.0,
                        palette.accent,
                        palette.accent_hover,
                        palette.on_accent,
                        &if now_playing_here {
                            gettext(locale, "Pause")
                        } else {
                            gettext(locale, "Play")
                        },
                    )
                })
                .inner
                .on_disabled_hover_text(gettext(locale, "No playable songs in this view").as_ref())
                .clicked()
            {
                // The context this page belongs to resumes where it was,
                // paused or playing; only another context starts over.
                if context_here {
                    app.actions.push(Action::TogglePlay);
                } else if let Some(uris) = actions.view.clone()
                    && play_view
                {
                    app.actions.push(Action::PlayFromRow {
                        context: RowContext::View {
                            uris: Arc::clone(&uris),
                            context_uri: uri.clone(),
                            // Header playback needs no edit rights; row
                            // menus carry theirs via the table conversion.
                            editable_playlist: None,
                        },
                        uri: String::new(),
                        index: 0,
                    });
                } else {
                    app.actions.push(Action::PlayContext {
                        uri: uri.clone(),
                        offset_uri: None,
                        offset_index: None,
                    });
                }
            }
            let shuffle = app.playing_context_shuffle();
            if theme::icon_button(
                ui,
                Icon::Shuffle,
                26.0,
                if shuffle {
                    palette.accent
                } else {
                    palette.secondary
                },
                // Keep shuffle green under the pointer, or turning it on
                // looks like nothing happened until the pointer leaves.
                if shuffle {
                    palette.accent_hover
                } else {
                    palette.text
                },
                &if shuffle {
                    gettext(locale, "Shuffle off")
                } else {
                    gettext(locale, "Shuffle")
                },
            )
            .clicked()
            {
                app.actions.push(Action::SetShuffle(!shuffle));
            }
        }
        if let Some((uri, saved)) = &actions.saved {
            // A saved button stays green under the pointer, like shuffle.
            let (icon, tooltip, color, hover) = if *saved {
                (
                    actions.saved_icons.1,
                    &actions.saved_tooltips.1,
                    palette.accent,
                    palette.accent_hover,
                )
            } else {
                (
                    actions.saved_icons.0,
                    &actions.saved_tooltips.0,
                    palette.secondary,
                    palette.text,
                )
            };
            if theme::icon_button(ui, icon, 26.0, color, hover, tooltip).clicked() {
                app.actions.push(Action::ToggleSaved(uri.clone()));
            }
        }
        if let Some(seed) = &actions.save_radio
            && theme::icon_button(
                ui,
                Icon::CirclePlus,
                26.0,
                palette.secondary,
                palette.text,
                &gettext(locale, "Save as playlist"),
            )
            .clicked()
        {
            app.actions.push(Action::SaveRadio(seed.clone()));
        }
        if let Some(uri) = &actions.play_uri
            && (!uri.starts_with("spotifast:")
                || actions.save_radio.is_some()
                || actions.reload.is_some())
        {
            let more = theme::icon_button(
                ui,
                Icon::Ellipsis,
                26.0,
                palette.secondary,
                palette.text,
                &gettext(locale, "More"),
            );
            fastframe_ui::Menu::new().show(&more, |ui| {
                if let Some(seed) = &actions.save_radio {
                    // As narrow as every other item menu.
                    ui.ui().set_min_width(200.0);
                    ui.ui().set_max_width(300.0);
                    if widgets::menu_item(
                        ui,
                        &palette,
                        Some(Icon::CirclePlus),
                        &gettext(locale, "Save as playlist"),
                    ) {
                        app.actions.push(Action::SaveRadio(seed.clone()));
                    }
                } else {
                    widgets::context_menu_items(
                        ui,
                        app,
                        uri,
                        actions.name,
                        actions.owned_playlist.as_ref(),
                    );
                }
                if let Some((page, loading)) = &actions.reload {
                    widgets::menu_separator(ui, &palette);
                    refresh_menu_item(app, ui, page, *loading);
                }
            });
        }
        if let Some(filter) = filter {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                widgets::search_field(
                    ui,
                    &palette,
                    locale,
                    egui::Id::unique(("collection-filter", actions.name)),
                    filter,
                    &gettext(locale, "Filter"),
                    220.0,
                );
            });
        }
    });
    ui.add_space(14.0);
}

/// A page's **Refresh** menu item, which reloads it from Spotify. It reads
/// **Refreshing…** and is disabled while the page is loading.
pub fn refresh_menu_item(
    app: &mut App,
    ui: &mut fastframe_ui::MenuUi<'_>,
    page: &Page,
    loading: bool,
) {
    let palette = app.palette;
    let locale = app.locale;
    let label = if loading {
        gettext(locale, "Refreshing…")
    } else {
        gettext(locale, "Refresh")
    };
    if widgets::menu_item_enabled(ui, &palette, Some(Icon::Refresh), &label, !loading) {
        app.actions.push(Action::Reload(page.clone()));
    }
}

/// A track table with virtualised rows and paging.
pub struct Table<'a> {
    pub items: &'a [TableItem],
    /// Spotify index represented by the first item.
    pub row_offset: u32,
    pub pagination: Option<TablePagination<'a>>,
    pub context: RowContext,
    /// Name for a validated editable playlist destination.
    pub editable_playlist_name: Option<&'a str>,
    pub show_album: bool,
    pub show_cover: bool,
    pub show_added: bool,
    pub show_added_by: bool,
    /// Spotify's play counts, which only album pages show.
    pub show_plays: bool,
    pub page: Page,
    pub loading: bool,
    pub error: Option<&'a str>,
    pub can_load_more: bool,
    pub filter: &'a str,
    pub items_revision: u64,
    /// Play the rows on screen rather than the Spotify context, even
    /// unsorted: some of the context's songs are hidden here (#779).
    pub plays_shown_rows: bool,
    /// Whether rows can offer "Hide in this playlist", decided by the
    /// page's own header rather than a library lookup: a playlist opened
    /// directly is in no known source while its rows draw.
    pub can_hide: bool,
}

/// The server's row space, including unloaded and unavailable entries.
#[derive(Clone, Copy)]
pub struct TablePagination<'a> {
    pub total: u32,
    pub loaded_count: usize,
    /// Local server positions of playable items. Null playlist entries still
    /// occupy a slot even though they cannot be played or selected.
    pub positions: Option<&'a [usize]>,
}

#[derive(Clone)]
pub struct TableCache {
    pub sort: Option<TableSort>,
    pub needle: String,
    pub items_revision: u64,
    pub user_names_revision: u64,
    /// Which scan of the local files folder decided the playable rows.
    pub local_files: usize,
    /// The play counts a plays sort ordered by, from `plays_order`, so it
    /// redoes itself as counts arrive or change.
    pub plays_order: u64,
    pub visible: Arc<[usize]>,
    pub view_uris: Option<Arc<[String]>>,
    pub plays_shown_rows: bool,
    /// Playback positions in `view_uris`, by item index: a finite table's
    /// rows are server slots, not view rows. Unplayable and filtered-out
    /// items have no position.
    pub view_positions: Arc<[Option<usize>]>,
}

pub fn table_items_hit(
    app: &App,
    page: &Page,
    generation: u64,
    items_revision: u64,
    user_names_revision: u64,
) -> Option<Arc<Vec<TableItem>>> {
    app.table_rows.get(page).and_then(|cached| {
        (cached.generation == generation
            && cached.items_revision == items_revision
            && cached.user_names_revision == user_names_revision)
            .then(|| Arc::clone(&cached.items))
    })
}

pub fn remember_table_items(
    app: &mut App,
    page: Page,
    generation: u64,
    items_revision: u64,
    user_names_revision: u64,
    items: Vec<TableItem>,
) -> Arc<Vec<TableItem>> {
    let items = Arc::new(items);
    app.table_rows.insert(
        page.clone(),
        TableRowsCache {
            generation,
            items_revision,
            user_names_revision,
            items: Arc::clone(&items),
            playlist_positions: None,
            playlist_raw_count: 0,
            playlist_duration_ms: 0,
            playlist_owner: None,
            playlist_append_revision: None,
        },
    );
    app.retain_table_rows(&page);
    items
}

/// Cached table rows for one page. Rebuilt only when the source list,
/// contributor names, or page generation change, not every frame.
///
/// The cache lives on `App`, not in egui temp data. It is dropped when the
/// page is evicted, when the account resets, and when more than two tables
/// would be retained. Recreated pages get a new generation, so an old
/// revision number cannot resurrect stale rows.
pub fn cached_table_items(
    app: &mut App,
    page: Page,
    generation: u64,
    items_revision: u64,
    user_names_revision: u64,
    build: impl FnOnce() -> Vec<TableItem>,
) -> Arc<Vec<TableItem>> {
    if let Some(items) =
        table_items_hit(app, &page, generation, items_revision, user_names_revision)
    {
        app.retain_table_rows(&page);
        return items;
    }
    remember_table_items(
        app,
        page,
        generation,
        items_revision,
        user_names_revision,
        build(),
    )
}

/// How a table shows its rows: filtered, sorted, and whether playback
/// follows the rows on screen even when neither applies.
pub struct ViewOptions<'a> {
    pub needle: &'a str,
    pub sort: Option<TableSort>,
    pub plays_shown_rows: bool,
}

/// Tells one scan of the local files folder from another.
fn local_files_scan(app: &App) -> usize {
    app.local_files
        .as_ref()
        .map_or(0, |(_, uris)| Arc::as_ptr(uris) as usize)
}

/// The page's rows as `view` shows them, cached per page and rebuilt only
/// when the sort, filter, items, user names, local files, or the play
/// counts a plays sort depends on change.
pub fn prepare_table_view(
    ui: &mut egui::Ui,
    app: &App,
    page: &Page,
    items: &[TableItem],
    view: ViewOptions<'_>,
    items_revision: u64,
) -> Arc<TableCache> {
    let ViewOptions {
        needle,
        sort,
        plays_shown_rows,
    } = view;
    let cache_id = egui::Id::unique("table-view-cache").with(page);
    let cached = ui.data(|d| d.get_temp::<Arc<TableCache>>(cache_id));
    let order = plays_order(app, items, sort);

    let is_valid = cached.as_ref().is_some_and(|c| {
        c.sort == sort
            && c.plays_shown_rows == plays_shown_rows
            && c.needle == needle
            && c.items_revision == items_revision
            && c.user_names_revision == app.user_names_revision
            && c.local_files == local_files_scan(app)
            && c.plays_order == order
    });

    if let Some(entry) = cached.filter(|_| is_valid) {
        entry
    } else {
        let visible = view_indices(items, &app.play_counts, needle, sort);
        let mut view_positions = Vec::new();
        let view_uris = (sort.is_some() || !needle.is_empty() || plays_shown_rows).then(|| {
            let mut uris = Vec::new();
            view_positions.resize(items.len(), None);
            for &index in &visible {
                let item = &items[index].0;
                view_positions[index] = app.row_playable(item).then(|| {
                    let position = uris.len();
                    uris.push(item.uri().to_string());
                    position
                });
            }
            Arc::<[String]>::from(uris)
        });
        let entry = Arc::new(TableCache {
            sort,
            needle: needle.to_string(),
            items_revision,
            user_names_revision: app.user_names_revision,
            local_files: local_files_scan(app),
            plays_order: order,
            visible: visible.into(),
            view_uris,
            plays_shown_rows,
            view_positions: view_positions.into(),
        });
        ui.data_mut(|d| d.insert_temp(cache_id, Arc::clone(&entry)));
        entry
    }
}

fn view_context(base: &RowContext, view_uris: Option<&Arc<[String]>>) -> RowContext {
    if let Some(uris) = view_uris {
        match base {
            RowContext::Context {
                uri,
                editable_playlist,
            }
            | RowContext::View {
                context_uri: uri,
                editable_playlist,
                ..
            } => RowContext::View {
                uris: Arc::clone(uris),
                context_uri: uri.clone(),
                editable_playlist: editable_playlist.clone(),
            },
            _ => RowContext::Uris(Arc::clone(uris)),
        }
    } else {
        base.clone()
    }
}

pub fn table(app: &mut App, ui: &mut egui::Ui, table: Table<'_>) {
    let palette = app.palette;
    let locale = app.locale;
    if table.items.is_empty() && !app.network_reachable {
        widgets::empty_state(
            ui,
            &palette,
            Icon::WifiOff,
            &gettext(locale, "You're offline"),
            &gettext(
                locale,
                "Spotifast will reconnect automatically when your connection returns.",
            ),
        );
        return;
    }
    if !app.network_reachable {
        ui.add_enabled_ui(false, |ui| {
            ui.multiply_opacity(0.55);
            table_contents(app, ui, table);
        });
    } else {
        table_contents(app, ui, table);
    }
}

/// The song table's column keys, which also name the columns in the order
/// and widths the person dragged them to.
mod column {
    pub const NUMBER: &str = "number";
    pub const COVER: &str = "cover";
    pub const TITLE: &str = "title";
    pub const ALBUM: &str = "album";
    pub const ADDED_BY: &str = "added_by";
    pub const ADDED: &str = "added";
    pub const PLAYS: &str = "plays";
    pub const HIDE: &str = "hide";
    pub const HEART: &str = "heart";
    pub const DURATION: &str = "duration";
    pub const MORE: &str = "more";
}

/// The header's height, as the song lists' header always was.
const HEADER_HEIGHT: f32 = 34.0;

/// The space between the line under the header and the first row: the
/// two item spacings the song lists always left there. The table's header
/// takes it, its headings and line in its top [`HEADER_HEIGHT`].
const HEADER_GAP: f32 = 12.0;

/// A heading's title, as `song_columns` names it; `None` for a column
/// without one, or whose heading is a glyph.
fn column_title(locale: Locale, key: &str, sort: Option<TableSort>) -> Option<Cow<'static, str>> {
    let heading = |text| pgettext(locale, "column heading", text);
    match key {
        // The Title heading also stands for the artist sort it leads to.
        column::TITLE if sort.is_some_and(|sort| sort.column == SortColumn::Artist) => {
            Some(pgettext(locale, "column heading", "ARTIST"))
        }
        column::TITLE => Some(heading("TITLE")),
        column::ALBUM => Some(heading("ALBUM")),
        column::ADDED_BY => Some(heading("ADDED BY")),
        column::ADDED => Some(heading("DATE ADDED")),
        column::PLAYS => Some(heading("PLAYS")),
        _ => None,
    }
}

/// The table widths the album, date added, added by and play count columns
/// need, as the other song lists drop them (`widgets::columns`): each shows
/// only in a table wider than this.
const ALBUM_FROM: f32 = 560.0;
const ADDED_FROM: f32 = 760.0;
const ADDED_BY_FROM: f32 = 920.0;
const PLAYS_FROM: f32 = 560.0;

/// The narrowest table that shows a column needing more than `width`:
/// fastframe-ui's Table shows a column from its width on, the song lists
/// only past it.
fn wider_than(width: f32) -> f32 {
    width.next_up()
}

/// The table column for a sort.
fn sort_key(column: SortColumn) -> &'static str {
    match column {
        SortColumn::Index => column::NUMBER,
        SortColumn::Title | SortColumn::Artist => column::TITLE,
        SortColumn::Album => column::ALBUM,
        SortColumn::AddedBy => column::ADDED_BY,
        SortColumn::Added => column::ADDED,
        SortColumn::Plays => column::PLAYS,
        SortColumn::Duration => column::DURATION,
    }
}

/// The sort a table column stands for.
fn sort_column(key: &str) -> Option<SortColumn> {
    Some(match key {
        column::NUMBER => SortColumn::Index,
        column::TITLE => SortColumn::Title,
        column::ALBUM => SortColumn::Album,
        column::ADDED_BY => SortColumn::AddedBy,
        column::ADDED => SortColumn::Added,
        column::PLAYS => SortColumn::Plays,
        column::DURATION => SortColumn::Duration,
        _ => return None,
    })
}

/// The song table's columns in a table `width` points wide: the same
/// columns and widths the song lists always had, the album, date and play
/// columns leaving a narrow table as they did.
///
/// Every column only paints or places its own pieces, so each draws
/// without a Ui per cell (`Column::painted`): a Ui per cell is most of
/// what the rows cost.
fn song_columns(
    locale: Locale,
    width: f32,
    table: &Table<'_>,
    show_cover: bool,
    sort: Option<TableSort>,
    hide: bool,
) -> Vec<fastframe_ui::Column<'static>> {
    use fastframe_ui::Column;
    // The number keeps the 8 points the rows always started in.
    let mut columns = vec![
        Column::new(column::NUMBER, "#")
            .width(52.0)
            .resizable(false)
            .sortable()
            .painted(),
    ];
    if show_cover {
        columns.push(
            Column::new(column::COVER, "")
                .width(52.0)
                .resizable(false)
                .painted(),
        );
    }
    columns.push(
        Column::new(
            column::TITLE,
            column_title(locale, column::TITLE, sort)
                .unwrap_or_default()
                .into_owned(),
        )
        .width(120.0)
        .min_width(80.0)
        .fill()
        .sortable()
        .painted(),
    );
    if table.show_album {
        columns.push(
            Column::new(
                column::ALBUM,
                column_title(locale, column::ALBUM, sort)
                    .unwrap_or_default()
                    .into_owned(),
            )
            .width((width * 0.28).clamp(140.0, 360.0))
            .min_width(80.0)
            .hide_below(wider_than(ALBUM_FROM))
            .sortable()
            .painted(),
        );
    }
    if table.show_added_by {
        columns.push(
            Column::new(
                column::ADDED_BY,
                column_title(locale, column::ADDED_BY, sort)
                    .unwrap_or_default()
                    .into_owned(),
            )
            .width(130.0)
            .min_width(60.0)
            .hide_below(wider_than(ADDED_BY_FROM))
            .sortable()
            .painted(),
        );
    }
    if table.show_added {
        columns.push(
            Column::new(
                column::ADDED,
                column_title(locale, column::ADDED, sort)
                    .unwrap_or_default()
                    .into_owned(),
            )
            .width(120.0)
            .min_width(60.0)
            .hide_below(wider_than(ADDED_FROM))
            .sortable()
            .painted(),
        );
    }
    if table.show_plays {
        columns.push(
            Column::new(
                column::PLAYS,
                column_title(locale, column::PLAYS, sort)
                    .unwrap_or_default()
                    .into_owned(),
            )
            .width(120.0)
            .min_width(60.0)
            .hide_below(wider_than(PLAYS_FROM))
            .sortable()
            .painted(),
        );
    }
    if hide {
        columns.push(
            Column::new(column::HIDE, "")
                .width(36.0)
                .resizable(false)
                .painted(),
        );
    }
    columns.push(
        Column::new(column::HEART, "")
            .width(36.0)
            .resizable(false)
            .painted(),
    );
    columns.push(
        Column::new(
            column::DURATION,
            gettext(locale, "Sort by duration").into_owned(),
        )
        .width(56.0)
        .resizable(false)
        .sortable()
        .painted(),
    );
    // The More button, and the 8 points the rows always ended in.
    columns.push(
        Column::new(column::MORE, "")
            .width(44.0)
            .resizable(false)
            .painted(),
    );
    columns
}

/// The song table's drag style: fastframe-ui's own, with no drop
/// highlight, the page drawing its own drop line.
struct NoDropHighlight;

impl fastframe_ui::DragStyle for NoDropHighlight {
    fn ghost_frame(&self, theme: &fastframe_ui::Tokens) -> egui::Frame {
        fastframe_ui::DragStyle::ghost_frame(&fastframe_ui::drag_styles::Standard, theme)
    }

    fn paint_drop(&self, _ui: &egui::Ui, _target: &fastframe_ui::DropConfiguration) {}
}

/// How the song table paints its rows and headings: the song lists' own
/// washes for picked and hovered rows, no lines between them, plain
/// headings that take the accent while they sort the list, and the line
/// under them inset from the page's edges. The picked rows are App's,
/// which the table shows as selected (`TableDelegate::is_selected`). The
/// playing row (`TableDelegate::is_current`) has no fill of its own: its
/// number and title already say it plays.
struct SongTableStyle {
    palette: Palette,
}

impl fastframe_ui::TableStyle for SongTableStyle {
    fn paint_row(&self, row: &fastframe_ui::TableRowConfiguration<'_>) {
        if row.fixed {
            return;
        }
        let palette = &self.palette;
        let fill = if row.state.selected {
            // Neutral, so picking a song does not mark it as playing.
            palette
                .secondary
                .gamma_multiply(if row.state.hovered { 0.30 } else { 0.20 })
        } else if row.state.hovered {
            widgets::row_hover_fill(palette)
        } else {
            return;
        };
        row.painter()
            .rect_filled(row.row_rect, egui::CornerRadius::same(6), fill);
    }

    fn paint_header(&self, header: &fastframe_ui::TableHeaderConfiguration<'_>) {
        let color = if header.sort == fastframe_ui::ColumnSort::None {
            self.palette.secondary
        } else {
            self.palette.accent
        };
        header.paint_title(Some(color));
    }

    fn paint_header_divider(
        &self,
        painter: &egui::Painter,
        _theme: &fastframe_ui::Tokens,
        rect: Rect,
    ) {
        // Under the headings, above the gap the rows start after.
        painter.hline(
            rect.x_range().shrink(8.0),
            (rect.bottom() - HEADER_GAP).max(rect.top()) - 0.5,
            egui::Stroke::new(1.0, self.palette.outline),
        );
    }

    /// No fades at the rows' edges: the song lists never had them, and
    /// the page scrolls the rows, which the table never cuts off.
    fn paint_viewport(&self, _viewport: &fastframe_ui::TableViewport<'_>) {}
}

/// The song lists' sort arrow, centred on `center`: up while the list
/// sorts ascending. Drawn, not typed: an arrow glyph relies on the loaded
/// fonts and rendered as a hollow box on some machines.
fn sort_arrow(painter: &egui::Painter, center: egui::Pos2, ascending: bool, color: egui::Color32) {
    let (wing, tip) = if ascending { (2.8, -3.2) } else { (-2.8, 3.2) };
    painter.add(egui::Shape::convex_polygon(
        vec![
            center + vec2(-4.0, wing),
            center + vec2(4.0, wing),
            center + vec2(0.0, tip),
        ],
        color,
        egui::Stroke::NONE,
    ));
}

/// The column order and widths the person dragged the song tables to,
/// shared by every song table while Spotifast runs.
fn song_table_state_id() -> egui::Id {
    egui::Id::unique("spotifast-song-table")
}

/// What every row of a song table reads, the same for every row.
#[derive(Clone, Copy)]
struct SongRowsView<'t, 'a> {
    table: &'t Table<'a>,
    finite: Option<TablePagination<'a>>,
    item_index: &'t dyn Fn(usize) -> Option<usize>,
    context: &'t RowContext,
    view_positions: Option<&'t [Option<usize>]>,
    picked: &'t std::collections::BTreeSet<usize>,
    picked_songs: &'t [PlayableItem],
    picked_positions: &'t [u32],
    /// The rows as the list holds them, before the hide state was put on
    /// for display: copy and drag payloads read these.
    payload_items: Option<&'t [TableItem]>,
    sort: Option<TableSort>,
    show_cover: bool,
    /// The date added's column, among the columns given to the table: a
    /// row whose table shows it keeps the date there, rather than after
    /// the artists.
    added_column: Option<usize>,
    thin: bool,
    /// The context a row's hide control writes to, when hiding is offered.
    hide_in: Option<&'t str>,
    /// Whether starting playback from a row is blocked while a hidden album
    /// finishes loading its full track list.
    play_blocked: bool,
    /// How many songs' rows there are, loaded or not.
    rows: usize,
    /// Whether the songs show in the album's own order, numbered as
    /// Spotify numbers them.
    album_order: bool,
    /// Where each disc starts, as `(row, disc)` (`disc_headers`).
    discs: &'t [(usize, u32)],
    /// The table rows the disc headings take, in order.
    header_slots: &'t [usize],
    /// Where the table's rows run across.
    x_range: egui::Rangef,
    clip: Rect,
    move_slot: Option<usize>,
    /// Ids of what the rows keep from frame to frame.
    rows_id: egui::Id,
    /// The look's padding inside the table's cells, which the cells
    /// reach past to fill the row's height.
    padding: Vec2,
}

impl<'t> SongRowsView<'t, '_> {
    /// What the table's row `slot` shows: a song's row, or the number of
    /// the disc it heads.
    fn slot(&self, slot: usize) -> Result<usize, u32> {
        match self.header_slots.binary_search(&slot) {
            Ok(heading) => Err(self.discs[heading].1),
            Err(before) => Ok(slot - before),
        }
    }

    /// The songs' rows among the table's rows `slots`.
    fn rows_in(&self, slots: std::ops::Range<usize>) -> std::ops::Range<usize> {
        let row = |slot: usize| slot - self.header_slots.partition_point(|heading| *heading < slot);
        row(slots.start)..row(slots.end)
    }

    /// Whether `row` is a loaded slot that holds nothing Spotify can play.
    fn unavailable(&self, row: usize) -> bool {
        self.finite.is_some_and(|page| {
            (self.table.row_offset as usize..self.table.row_offset as usize + page.loaded_count)
                .contains(&row)
        })
    }

    /// Where the song at `row`, item `index`, sits in what the table
    /// plays.
    fn track_index(&self, row: usize, index: usize) -> usize {
        let local_index = self
            .table
            .pagination
            .and_then(|page| page.positions)
            .map_or(index, |positions| positions[index]);
        let actual_index = absolute_row_index(self.table.row_offset, local_index);
        match self.view_positions {
            Some(positions) => positions[index].unwrap_or(row),
            None => actual_index,
        }
    }

    fn key(&self, row: usize) -> u64 {
        use std::hash::{Hash, Hasher};
        let Some(index) = (self.item_index)(row) else {
            return row as u64;
        };
        let mut hasher = std::hash::DefaultHasher::new();
        self.table.items[index].0.uri().hash(&mut hasher);
        row.hash(&mut hasher);
        hasher.finish()
    }

    /// The song at `drawn`, as the song lists' cells read it.
    fn track_row(&self, drawn: &DrawnRow) -> TrackRow<'t> {
        let (item, added_at, adder) = &self.table.items[drawn.index];
        let original_item = self
            .payload_items
            .and_then(|items| items.get(drawn.index))
            .map(|(original, _, _)| original)
            .filter(|original| original.uri() == item.uri());
        TrackRow {
            index: drawn.track_index,
            number: Some(drawn.number),
            item,
            original_item,
            context: self.context,
            show_cover: self.show_cover,
            show_album: self.table.show_album,
            added_at: added_at.as_deref().filter(|_| self.table.show_added),
            added_by: adder.as_ref().map(|adder| adder.name.as_str()),
            added_by_id: adder.as_ref().and_then(|adder| adder.id.as_deref()),
            show_added_by: self.table.show_added_by,
            show_plays: self.table.show_plays,
            compact: false,
            thin: self.thin,
            shift: drawn.shift,
            picked: self.picked.contains(&drawn.row),
            picked_songs: self.picked_songs,
            picked_positions: self.picked_positions,
            position: playlist_position(self.table, drawn.index),
            hide_in: self
                .hide_in
                .filter(|_| item.is_track() && !item.uri().starts_with("spotify:local:")),
        }
    }
}

/// A song row the table drew this frame, with the table's response to it.
struct DrawnRow {
    row: usize,
    /// Its index in the table's items.
    index: usize,
    /// Its index in what it plays.
    track_index: usize,
    number: usize,
    shift: f32,
    look: widgets::RowLook,
    response: egui::Response,
    /// Its play control, the number cell, once drawn.
    control: Option<Rect>,
}

/// The song table's rows for fastframe-ui's Table: the table senses each
/// row (`row_response`), and the cells are the song lists'.
struct SongRows<'t, 'a> {
    app: &'t mut App,
    view: SongRowsView<'t, 'a>,
    /// The row that waits for the table to build it to take the focus,
    /// the arrow keys having moved past the rows on screen.
    pending_focus: Option<usize>,
    /// The table's response to the row it is drawing, until its first
    /// cell takes it.
    response: Option<(usize, egui::Response)>,
    /// The rows on screen and a screenful past each edge.
    near: std::ops::Range<usize>,
    last_row: Option<usize>,
    drawn: Vec<DrawnRow>,
    missing: Option<u32>,
    retry_shown: bool,
    retry: bool,
}

impl SongRows<'_, '_> {
    /// A cell of the heading of disc `disc`: the disc icon where the
    /// songs' numbers are, `Disc 2` where their titles start.
    fn disc_cell(&self, ui: &mut egui::Ui, cell: &fastframe_ui::TableCell<'_>, disc: u32) {
        let palette = self.app.palette;
        let full = Rect::from_x_y_ranges(
            cell.rect.shrink2(vec2(self.view.padding.x, 0.0)).x_range(),
            cell.rect.y_range(),
        );
        match cell.key {
            column::NUMBER => {
                let control = full.with_min_x(full.left() + 8.0);
                theme::paint_icon(ui, Icon::Disc, control, 16.0, palette.secondary);
            }
            column::TITLE => {
                let label = disc_label(self.app.locale, disc);
                let galley = crate::bidi::layout(
                    ui.painter(),
                    &label,
                    theme::semibold(14.0),
                    palette.text,
                    (full.width() - 12.0).max(1.0),
                    1,
                    Some(crate::bidi::ELLIPSIS),
                );
                let text =
                    Rect::from_center_size(full.center(), vec2(full.width(), galley.size().y));
                let pos = crate::bidi::galley_pos(text, &galley);
                ui.painter().galley(pos, galley, palette.text);
            }
            _ => {}
        }
    }

    /// Starts row `row`, its first cell drawn in `ui`: the placeholder of a
    /// row without a song, or the row's widget and fill.
    fn begin_row(&mut self, ui: &mut egui::Ui, row: usize, y_range: egui::Rangef) {
        let view = self.view;
        let palette = self.app.palette;
        let locale = self.app.locale;
        self.last_row = Some(row);
        let rect = Rect::from_x_y_ranges(view.x_range, y_range);
        let clip = rect.intersect(view.clip);
        // A placeholder lays itself out across the row; a song row only
        // reads the pointer and paints, which the cell's Ui can do.
        let row_child = |ui: &mut egui::Ui| {
            let mut row_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(rect)
                    .id_salt(("song-row", row))
                    .layout(Layout::left_to_right(Align::Center)),
            );
            row_ui.set_clip_rect(clip);
            row_ui
        };
        let table = view.table;
        let Some(index) = (view.item_index)(row) else {
            let unavailable = view.unavailable(row);
            let retry = !unavailable
                && !self.retry_shown
                && table.error.is_some()
                && !table.loading
                && rect.top() >= view.clip.top();
            self.retry_shown |= retry;
            let label = if unavailable {
                gettext(locale, "Unavailable")
            } else if retry {
                widgets::sanitize_error_message(table.error.unwrap_or_default(), locale)
            } else if table.error.is_some() && !table.loading {
                Cow::Borrowed("")
            } else if !self.app.network_reachable {
                gettext(locale, "You're offline. Reconnect to load more songs.")
            } else {
                gettext(locale, "Loading…")
            };
            self.retry |= placeholder_row(
                &mut row_child(ui),
                &palette,
                locale,
                rect.height(),
                &label,
                retry,
            );
            return;
        };
        let local_index = table
            .pagination
            .and_then(|page| page.positions)
            .map_or(index, |positions| positions[index]);
        let actual_index = absolute_row_index(table.row_offset, local_index);
        let item = &table.items[index].0;
        if item.uri().is_empty() {
            placeholder_row(
                &mut row_child(ui),
                &palette,
                locale,
                rect.height(),
                &gettext(locale, "Unavailable"),
                false,
            );
            return;
        }
        // Shift neighboring rows around the current drop slot.
        let shift = ui.ctx().animate_value_with_time(
            view.rows_id.with(("table-move-shift", row)),
            match view.move_slot {
                Some(slot) if row < slot => -4.0,
                Some(_) => 4.0,
                None => 0.0,
            },
            crate::motion::seconds(ui.ctx(), 0.12),
        );
        let number = if view.sort.is_some() {
            row + 1
        } else if view.album_order
            && let PlayableItem::Track(track) = item
            && let Some(number) = track.track_number.filter(|number| *number > 0)
        {
            number as usize
        } else {
            actual_index + 1
        };
        let track_index = view.track_index(row, index);
        let Some((_, response)) = self.response.take().filter(|(of, _)| *of == row) else {
            return;
        };
        let mut drawn = DrawnRow {
            row,
            index,
            track_index,
            number,
            shift,
            look: widgets::RowLook {
                unavailable: false,
                is_current: false,
                pending: false,
                playing: false,
                hovered: false,
            },
            response,
            control: None,
        };
        let track_row = view.track_row(&drawn);
        // Read across the whole row, clipped as the rows are, with the
        // cell's Ui: a child Ui per row costs more than the row's look.
        let cell_clip = ui.clip_rect();
        ui.set_clip_rect(clip);
        let shifted = rect.translate(vec2(0.0, shift));
        drawn.look = widgets::row_look(ui, self.app, &track_row, shifted, &drawn.response);
        // The table's style paints the picked and hovered rows
        // (SongTableStyle); a row reached with the keyboard keeps the hover
        // wash the song lists give it, which the table does not know of.
        if drawn.response.has_focus() && !track_row.picked && !ui.rect_contains_pointer(shifted) {
            widgets::paint_row_fill(ui, &palette, shifted, false, true, true);
        }
        ui.set_clip_rect(cell_clip);
        self.drawn.push(drawn);
    }
}

// The table's rows are the songs' rows and the disc headings between
// them (`SongRowsView::slot`); what the table asks of a row is about the
// song in it, and a heading answers as a row that holds no song.
impl fastframe_ui::TableDelegate for SongRows<'_, '_> {
    fn row_count(&self) -> usize {
        self.view.rows + self.view.discs.len()
    }

    fn row_key(&self, slot: usize) -> u64 {
        use std::hash::{Hash, Hasher};
        match self.view.slot(slot) {
            Ok(row) => self.view.key(row),
            Err(disc) => {
                let mut hasher = std::hash::DefaultHasher::new();
                ("disc-heading", disc).hash(&mut hasher);
                hasher.finish()
            }
        }
    }

    fn row_label(&self, slot: usize) -> Option<String> {
        let row = match self.view.slot(slot) {
            Ok(row) => row,
            Err(disc) => return Some(disc_label(self.app.locale, disc)),
        };
        let index = (self.view.item_index)(row)?;
        let item = &self.view.table.items[index].0;
        (!item.uri().is_empty()).then(|| widgets::row_label(self.app.locale, item))
    }

    /// A song row is a button that plays its song; a disc's is its heading.
    fn row_role(&self, slot: usize) -> egui::Role {
        match self.view.slot(slot) {
            Ok(_) => egui::Role::Button,
            Err(_) => egui::Role::Heading,
        }
    }

    /// A disc's heading takes no clicks or picks, and the arrow keys and
    /// Select All pass it by.
    fn row_enabled(&self, slot: usize) -> bool {
        self.view.slot(slot).is_ok()
    }

    /// A song that cannot play reads disabled to screen readers, and its
    /// row stays as usable as any other: picked, dragged, its menu opened.
    fn row_reads_disabled(&self, slot: usize) -> bool {
        self.view.slot(slot).is_ok_and(|row| {
            self.view.play_blocked
                || (self.view.item_index)(row)
                    .is_some_and(|index| !self.app.row_playable(&self.view.table.items[index].0))
        })
    }

    /// The table senses the row; its first cell reads the response.
    fn row_response(&mut self, slot: usize, response: &egui::Response) {
        let Ok(row) = self.view.slot(slot) else {
            return;
        };
        if self.pending_focus == Some(row) {
            response.request_focus();
            self.pending_focus = None;
        }
        self.response = Some((row, response.clone()));
    }

    /// The song, or the picked songs, as every song row drags them.
    fn row_drag_payload(&mut self, ctx: &egui::Context, _rows: &fastframe_ui::TableRows) -> bool {
        if let Some(drawn) = self
            .drawn
            .iter()
            .find(|drawn| drawn.response.drag_started())
        {
            let mut row = self.view.track_row(drawn);
            // The row shows the hide state; what is dragged is the song.
            let hide_context = match self.view.context {
                RowContext::Context { uri, .. } => Some(uri.as_str()),
                RowContext::View { context_uri, .. } => Some(context_uri.as_str()),
                _ => None,
            };
            let original = self
                .view
                .payload_items
                .and_then(|items| items.get(drawn.index))
                .map(|(item, _, _)| item);
            let restored = payload_original(self.app, hide_context, row.item, original);
            row.item = restored;
            row.original_item = Some(restored);
            widgets::set_row_drag(ctx, self.app, &row, &drawn.response);
        }
        true
    }

    /// Spotifast's chip rides the pointer (`widgets::drag_ghost`).
    fn row_drag_ghost(&mut self, _ui: &mut egui::Ui, _rows: &fastframe_ui::TableRows) -> bool {
        true
    }

    /// App keeps the pick; the table shows it (`Table::app_selection`).
    fn is_selected(&self, slot: usize) -> bool {
        self.view
            .slot(slot)
            .is_ok_and(|row| self.view.picked.contains(&row))
    }

    fn is_current(&self, slot: usize) -> bool {
        let view = self.view;
        let Ok(row) = view.slot(slot) else {
            return false;
        };
        let Some(index) = (view.item_index)(row) else {
            return false;
        };
        let uri = view.table.items[index].0.uri();
        self.app
            .current_track_uri()
            .is_some_and(|current| current == uri)
            && self
                .app
                .row_is_played_copy(view.context, view.track_index(row, index), uri)
    }

    fn prefetch(&mut self, rows: &fastframe_ui::TablePrefetch) {
        let view = self.view;
        if view.finite.is_some() && view.table.page == Page::LikedSongs {
            // The rows on screen first, then the ones about to be, so a
            // scroll through the list seldom meets a row still loading.
            let wants = |row: &usize| self.app.wants_liked_row(*row as u32);
            self.missing = rows
                .visible
                .clone()
                .find(wants)
                .or_else(|| rows.rows.clone().find(wants))
                .map(|row| row as u32);
        } else if let Some(row) = view
            // The first row on screen the loaded windows do not cover.
            .rows_in(rows.visible.clone())
            .find(|&row| (view.item_index)(row).is_none() && !view.unavailable(row))
        {
            self.missing = Some(row as u32);
        }
        // The covers of the rows a screenful past each edge load before a
        // scroll brings them in (`prefetch_covers`).
        self.near = view.rows_in(rows.rows.clone());
    }

    fn header(&mut self, ui: &mut egui::Ui, _column: usize, key: &str) -> bool {
        let palette = self.app.palette;
        let sort = self.view.sort;
        // The headings keep the top of the header, the gap under it empty.
        let rect = ui
            .max_rect()
            .with_max_y(ui.max_rect().top() + HEADER_HEIGHT);
        if let Some(title) = column_title(self.app.locale, key, sort) {
            let lit = sort.is_some_and(|sort| sort_key(sort.column) == key);
            let color = if lit {
                palette.accent
            } else {
                palette.secondary
            };
            let galley = crate::bidi::layout(
                ui.painter(),
                &title,
                theme::regular(12.0),
                color,
                rect.width(),
                1,
                Some(crate::bidi::ELLIPSIS),
            );
            let text = Rect::from_center_size(rect.center(), vec2(rect.width(), galley.size().y));
            let pos = crate::bidi::galley_pos(text, &galley);
            let end = pos.x + galley.size().x;
            ui.painter().galley(pos, galley, color);
            if let Some(sort) = sort.filter(|_| lit) {
                sort_arrow(
                    ui.painter(),
                    pos2(end + 8.0, rect.center().y),
                    sort.ascending,
                    color,
                );
            }
            return true;
        }
        match key {
            column::NUMBER => {
                // With no sort chosen the list already plays its own order,
                // and the # says so: lit, its arrow pointing down the list.
                let ascending = match sort {
                    None => Some(true),
                    Some(sort) if sort.column == SortColumn::Index => Some(sort.ascending),
                    Some(_) => None,
                };
                let color = if ascending.is_some() {
                    palette.accent
                } else {
                    palette.secondary
                };
                ui.painter().text(
                    pos2(rect.left() + 30.0, rect.center().y),
                    egui::Align2::CENTER_CENTER,
                    "#",
                    theme::regular(12.0),
                    color,
                );
                if let Some(ascending) = ascending {
                    sort_arrow(
                        ui.painter(),
                        pos2(rect.left() + 42.0, rect.center().y),
                        ascending,
                        color,
                    );
                }
                true
            }
            column::DURATION => {
                let active = sort.filter(|sort| sort.column == SortColumn::Duration);
                // From the column's left: the table keeps room for its
                // own sort arrow at the right of a sortable heading, which
                // the clock never had to leave.
                let clock = Rect::from_center_size(
                    pos2(rect.left() + 30.0, rect.center().y),
                    Vec2::splat(15.0),
                );
                let color = if active.is_some() {
                    palette.accent
                } else {
                    palette.secondary
                };
                Icon::Clock.image(color, 15.0).paint_at(ui, clock);
                if let Some(sort) = active {
                    sort_arrow(
                        ui.painter(),
                        pos2(clock.right() + 9.0, rect.center().y),
                        sort.ascending,
                        color,
                    );
                }
                true
            }
            _ => false,
        }
    }

    fn cell(&mut self, ui: &mut egui::Ui, cell: &fastframe_ui::TableCell<'_>) {
        let view = self.view;
        let row = match view.slot(cell.row) {
            Ok(row) => row,
            Err(disc) => {
                self.disc_cell(ui, cell, disc);
                return;
            }
        };
        if self.last_row != Some(row) {
            self.begin_row(ui, row, cell.rect.y_range());
        }
        let Some(drawn) = self.drawn.last().filter(|drawn| drawn.row == row) else {
            // A placeholder row, drawn across the row by its first cell.
            return;
        };
        let palette = self.app.palette;
        let track_row = view.track_row(drawn);
        let look = drawn.look;
        let menu_id = view.rows_id.with(("row-menu", drawn.index));
        // Each cell keeps the insets the song lists always had, from where
        // the look's padding starts its text (as the headings' do), across
        // the row's whole height. A painted cell has no Ui of its own:
        // `cell.rect` says where it is, padding and all.
        let full = Rect::from_x_y_ranges(
            cell.rect.shrink2(vec2(view.padding.x, 0.0)).x_range(),
            cell.rect.y_range(),
        )
        .translate(vec2(0.0, drawn.shift));
        let trimmed = full.with_max_x((full.right() - 12.0).max(full.left()));
        let app = &mut *self.app;
        // A song that cannot play fades in every cell, as in the song lists.
        let opacity = ui.opacity();
        if widgets::row_faded(&track_row, &look) {
            ui.multiply_opacity(widgets::UNAVAILABLE_ROW_OPACITY);
        }
        match cell.key {
            column::NUMBER => {
                let control = full.with_min_x(full.left() + 8.0);
                let mut number_look = look;
                if view.play_blocked {
                    number_look.unavailable = true;
                }
                widgets::number_cell(ui, app, &track_row, &number_look, control, None);
                if let Some(drawn) = self.drawn.last_mut() {
                    drawn.control = Some(control);
                }
            }
            column::COVER => widgets::cover_cell(ui, app, &track_row, &look, full, false, None),
            column::TITLE => {
                let added_shown = view
                    .added_column
                    .is_some_and(|column| cell.is_shown(column));
                widgets::title_cell(ui, cell.id, app, &track_row, &look, trimmed, !added_shown);
            }
            column::ALBUM => widgets::album_cell(ui, cell.id, app, &track_row, &look, trimmed),
            column::ADDED_BY => widgets::added_by_cell(ui, app, &palette, &track_row, trimmed),
            column::ADDED => widgets::added_cell(ui, app, &track_row, full),
            column::PLAYS => widgets::plays_cell(ui, app, &track_row, full),
            column::HIDE => {
                let id = cell.id.with("hide");
                widgets::hide_button_at(ui, id, full, app, &track_row, &look);
            }
            // Centred in the cell, drawn without a Ui (`Button::show_at`):
            // a row moving aside for a drop only moves the rect.
            column::HEART => {
                let id = cell.id.with("heart");
                widgets::heart_button_at(ui, id, full, app, &track_row, &look);
            }
            column::DURATION => widgets::duration_cell(ui, &palette, &track_row, full),
            // Centred in the 36 points the song lists gave it.
            column::MORE => {
                let more = full.with_max_x(full.left() + 36.0);
                let id = cell.id.with("more");
                widgets::more_button_at(ui, id, more, app, &track_row, &look, menu_id);
            }
            _ => {}
        }
        ui.set_opacity(opacity);
    }
}

/// Draws the song table: its header, whose headings change the page's
/// sort, and the rows in the order the view presents them, on
/// fastframe-ui's Table across the page's own scrolling.
fn table_contents(app: &mut App, ui: &mut egui::Ui, table: Table<'_>) {
    let palette = app.palette;
    let locale = app.locale;
    let needle = table.filter.trim().to_lowercase();
    let sort = app.table_sorts.get(&table.page).copied();
    let entry = prepare_table_view(
        ui,
        app,
        &table.page,
        table.items,
        ViewOptions {
            needle: &needle,
            sort,
            plays_shown_rows: table.plays_shown_rows,
        },
        table.items_revision,
    );
    let thin = app.settings.tracklist_compact;
    let show_cover = !thin && table.show_cover;
    let size = if thin {
        fastframe_ui::Size::XSmall
    } else {
        fastframe_ui::Size::Large
    };
    // The song lists' row heights, and no padding in the cells: each cell
    // keeps the insets the song lists always had.
    let row_height = if thin {
        theme::THIN_ROW_HEIGHT
    } else {
        theme::ROW_HEIGHT
    };
    let padding = Vec2::ZERO;

    let finite = table
        .pagination
        .filter(|page| page.total > 0 && sort.is_none() && needle.is_empty());
    let rows = finite.map_or(entry.visible.len(), |page| page.total as usize);
    // What is displayed is what plays: a sorted view plays in its own
    // order, as a plain list of tracks, and its rows cannot edit server
    // positions that no longer match the screen.
    let context = view_context(&table.context, entry.view_uris.as_ref());
    // Hiding comes from the page's own header, not from a lookup: the
    // playlist page is out of `playlist_pages` while its rows draw.
    let hide_in = match &table.context {
        RowContext::Context { uri, .. } => Some(uri.as_str()),
        RowContext::View { context_uri, .. } => Some(context_uri.as_str()),
        _ => None,
    }
    .filter(|_| table.can_hide);
    // Positional playlist edits require the displayed rows to match server order.
    let move_playlist = (sort.is_none() && needle.is_empty())
        .then(|| match &table.context {
            RowContext::Context {
                editable_playlist: Some((id, _)),
                ..
            } => Some(id.clone()),
            _ => None,
        })
        .flatten();
    // Calculate the nearest drop slot from fixed row height because virtualized
    // rows are not all available during drawing. The rows start under the
    // table's header.
    let list_top = ui.cursor().top()
        + if rows > 0 {
            HEADER_HEIGHT + HEADER_GAP
        } else {
            0.0
        };
    let move_slot = move_playlist.as_ref().and_then(|playlist_id| {
        let held = egui::DragAndDrop::payload::<DragTrack>(ui.ctx());
        if held.is_none()
            && !egui::DragAndDrop::has_payload_of_type::<crate::model::DragAlbum>(ui.ctx())
        {
            return None;
        }
        // Rows from this playlist that came without their positions cannot
        // move, and inserting them would add copies, so refuse the drop.
        if held.is_some_and(|held| own_rows(&held, playlist_id).is_some_and(|rows| rows.is_empty()))
        {
            return None;
        }
        if !ui.rect_contains_pointer(ui.clip_rect()) {
            return None;
        }
        let pos = ui
            .ctx()
            .pointer_latest_pos()
            .filter(|pos| ui.clip_rect().contains(*pos))?;
        let row = (pos.y - list_top) / row_height;
        // The blank space after the final row accepts an append, including
        // the empty-playlist state, where there is no existing row to hit.
        (row >= 0.0)
            .then(|| (row.round() as usize).min(rows))
            .filter(|slot| {
                finite.is_none_or(|page| {
                    (table.row_offset as usize..=table.row_offset as usize + page.loaded_count)
                        .contains(slot)
                })
            })
    });
    // Selection uses display indices. Clear it when the view or items change,
    // including a refresh that replaces songs without changing the row count.
    // Arriving play counts reorder a plays sort, so they count too.
    let view = format!(
        "{sort:?}|{needle}|{}|{}|{}|{}",
        entry.visible.len(),
        table.row_offset,
        table.items_revision,
        entry.plays_order
    );
    let item_index = |row: usize| -> Option<usize> {
        if let Some(page) = finite {
            let local = row.checked_sub(table.row_offset as usize)?;
            match page.positions {
                Some(positions) => positions.binary_search(&local).ok(),
                None => (local < page.loaded_count.min(table.items.len())).then_some(local),
            }
        } else {
            entry.visible.get(row).copied()
        }
    };
    // An album in its own order numbers songs as Spotify does, within their
    // disc, and an album on more than one disc heads each disc's songs. A
    // heading is a row of the table of its own, between the songs; the
    // songs keep their rows, which the pick and the keys go by.
    let album_order = matches!(table.page, Page::Album(_)) && sort.is_none() && needle.is_empty();
    let discs = if album_order {
        disc_headers(table.items, rows, &item_index)
    } else {
        Vec::new()
    };
    let header_slots: Vec<usize> = discs
        .iter()
        .enumerate()
        .map(|(before, (row, _))| row + before)
        .collect();
    let headers_through = |row: usize| discs.partition_point(|(start, _)| *start <= row);
    let slot_of = |row: usize| row + headers_through(row);
    // A long album learns its discs as its windows load, so a heading can
    // arrive above the songs on screen. The page scrolls by its height, after
    // the table, so they stay put.
    let anchor = ui.make_persistent_id(("disc-headings", &table.page));
    let arrived = album_order
        .then(|| ui.data(|data| data.get_temp::<(usize, usize)>(anchor)))
        .flatten()
        .map(|(row, before)| headers_through(row) as f32 - before as f32)
        .filter(|arrived| *arrived != 0.0);
    let scrolled = ui.clip_rect().top() - list_top;
    ui.data_mut(|data| {
        if album_order && scrolled > 0.0 {
            let slot = (scrolled / row_height) as usize;
            let row = slot.saturating_sub(header_slots.partition_point(|header| *header <= slot));
            data.insert_temp(anchor, (row, headers_through(row)));
        } else {
            data.remove::<(usize, usize)>(anchor);
        }
    });
    app.keep_picked_rows_for(&table.page, &view);
    // The row the table scrolls the page to this frame.
    let mut scroll_to = None;
    // A song's link opened this page. Waiting out a load keeps the arriving
    // rows from clearing the pick, and a long album loads until the song
    // turns up.
    if !table.loading
        && let Some(uris) = app.linked_song(&table.page).cloned()
    {
        let row = (0..rows).find(|row| {
            item_index(*row)
                .and_then(|index| table.items.get(index))
                .is_some_and(|(item, _, _)| uris.iter().any(|uri| uri == item.uri()))
        });
        if let Some(row) = row {
            app.pick_rows(&table.page, &view, [row].into_iter().collect());
            app.finish_linked_song();
            scroll_to = Some((row, Some(egui::Align::Center)));
        } else if table.can_load_more && table.error.is_none() {
            app.actions.push(Action::LoadMore(table.page.clone()));
        } else {
            app.finish_linked_song();
        }
    }
    let picked: std::collections::BTreeSet<usize> =
        app.picked_rows(&table.page).cloned().unwrap_or_default();
    let payload_items: Option<Arc<Vec<TableItem>>> = hidden_payload_id(&table.page)
        .and_then(|id| ui.data(|data| data.get_temp(hidden_payload_key(&id))));
    let hide_context = match &table.context {
        RowContext::Context { uri, .. } => Some(uri.as_str()),
        RowContext::View { context_uri, .. } => Some(context_uri.as_str()),
        _ => None,
    };
    // Keep complete rows for immediate optimistic playlist additions. A
    // row drawn with a hide state is kept as the song itself: the hide is
    // this table's display, not the destination playlist's.
    let picked_songs: Vec<PlayableItem> = picked
        .iter()
        .filter_map(|row| item_index(*row))
        .filter_map(|index| table.items.get(index).map(|item| (index, item)))
        .filter(|(_, (item, _, _))| !item.uri().is_empty())
        .map(|(index, (item, _, _))| {
            let original = payload_items
                .as_ref()
                .and_then(|items| items.get(index))
                .map(|(item, _, _)| item);
            payload_item(app, hide_context, item, original)
        })
        .collect();
    let picked_positions = picked_positions(&table, &picked, &item_index);
    let mut pick = None;
    let mut row_responses = Vec::new();
    // The table's answer, which scrolls the page to a row the keys reach.
    let mut table_shown = None;
    let mut missing = None;
    let rows_id = ui.make_persistent_id(("song-rows", &table.page));
    let pending_focus_id = rows_id.with("pending-focus");
    let focused_row_id = rows_id.with("focused-row");
    if rows > 0 {
        let width = ui.available_width();
        let columns = song_columns(
            locale,
            width,
            &table,
            show_cover,
            sort,
            table.can_hide && !thin,
        );
        let play_blocked = matches!(table.page, Page::Album(_))
            && table.plays_shown_rows
            && (table.row_offset > 0
                || table
                    .pagination
                    .is_some_and(|page| page.loaded_count < page.total as usize));
        let row_view = SongRowsView {
            table: &table,
            finite,
            item_index: &item_index,
            context: &context,
            view_positions: entry.view_uris.as_ref().map(|_| &entry.view_positions[..]),
            picked: &picked,
            picked_songs: &picked_songs,
            picked_positions: &picked_positions,
            payload_items: payload_items.as_ref().map(|items| items.as_slice()),
            sort,
            show_cover,
            added_column: columns
                .iter()
                .position(|column| column.key() == column::ADDED),
            thin,
            hide_in,
            play_blocked,
            rows,
            album_order,
            discs: &discs,
            header_slots: &header_slots,
            x_range: ui.available_rect_before_wrap().x_range(),
            clip: ui.clip_rect(),
            move_slot,
            rows_id,
            padding,
        };
        let mut state = ui
            .data(|data| data.get_temp::<fastframe_ui::TableState>(song_table_state_id()))
            .unwrap_or_default();
        // The page's sort, which the header shows and changes.
        state.sort = sort.map(|sort| fastframe_ui::TableSort {
            column: sort_key(sort.column).to_string(),
            sort: if sort.ascending {
                fastframe_ui::ColumnSort::Ascending
            } else {
                fastframe_ui::ColumnSort::Descending
            },
        });
        let pending_focus = ui.data(|data| data.get_temp::<usize>(pending_focus_id));
        let style = SongTableStyle { palette };
        // The row the arrow keys reach scrolls into view before the table
        // lays its rows out, so it shows whole on the key's own frame.
        let arrowed = app
            .dialog
            .is_none()
            .then(|| arrowed_row(ui, focused_row_id, rows))
            .flatten();
        let mut song_rows = SongRows {
            app: &mut *app,
            view: row_view,
            pending_focus,
            response: None,
            near: 0..0,
            last_row: None,
            drawn: Vec::new(),
            missing: None,
            retry_shown: false,
            retry: false,
        };
        let mut song_table = fastframe_ui::Table::new(&mut state, &columns)
            .id_salt("song-table")
            .size(size)
            .header_height(HEADER_HEIGHT + HEADER_GAP)
            .row_height(row_height)
            .cell_padding(padding)
            .bordered(false)
            .fixed_cols_border(false)
            // The page scrolls, hero and all: the table is as tall as its
            // rows and builds those the page shows.
            .max_height(f32::INFINITY)
            // The rows' clicks and keys are Spotifast's (`row_response`),
            // and App keeps what they pick (`app_selection` and
            // `is_selected`).
            .app_selection(true)
            // A row drags its song, or the picked songs, as `DragTrack`
            // (`row_drag_payload`); the drops are the page's own.
            .drag_rows(true)
            .reorder_columns(true)
            .style(&style);
        if let Some(row) = arrowed {
            song_table = song_table.scroll_to_row(slot_of(row), None);
        } else if let Some((row, align)) = scroll_to {
            song_table = song_table.scroll_to_row(slot_of(row), align);
        }
        // Spotifast's chip rides the pointer (`widgets::drag_ghost`); the
        // table draws no ghost frame around the nothing its rows paint.
        let shown = ui.drag_style(NoDropHighlight, |ui| song_table.show(ui, &mut song_rows));
        let SongRows {
            drawn,
            near,
            missing: first_missing,
            retry,
            pending_focus,
            ..
        } = song_rows;
        missing = first_missing;
        if show_cover {
            prefetch_covers(ui, app, rows_id, near, &item_index, table.items);
        }
        if retry {
            app.actions.push(Action::RetryWindow(table.page.clone()));
        }
        ui.data_mut(|data| {
            if let Some(row) = pending_focus {
                data.insert_temp(pending_focus_id, row);
            } else {
                data.remove::<usize>(pending_focus_id);
            }
        });
        if shown.sort_changed {
            // Spotifast's own cycle decides the sort of the column clicked:
            // plays start with the most played, and the # returns to the
            // list's own order (`next_sort`).
            let clicked = shown
                .header_clicked
                .and_then(|column| columns.get(column))
                .and_then(|column| sort_column(column.key()));
            if let Some(column) = clicked {
                match next_sort(sort, column) {
                    Some(sort) => {
                        app.table_sorts.insert(table.page.clone(), sort);
                        app.note_session_change();
                        // A sort covers the whole list, so the rest must load.
                        app.actions.push(Action::LoadMore(table.page.clone()));
                    }
                    None => {
                        app.table_sorts.remove(&table.page);
                        app.note_session_change();
                    }
                }
            }
        }
        table_shown = Some(shown);
        ui.data_mut(|data| data.insert_temp(song_table_state_id(), state));
        for drawn in drawn {
            let track_row = row_view.track_row(&drawn);
            if drawn.response.gained_focus() {
                // A row Tab reaches shows whole, the page scrolling to it at
                // once, as the table scrolls to the row an arrow key
                // reaches. An eased scroll here would hold the page's
                // later scrolls to its time span (egui moves the target of
                // a running scroll, not its end), so the next arrow key's
                // row would ease in too instead of showing on its frame.
                ui.scroll_to_rect_animation(
                    drawn.response.rect,
                    None,
                    egui::style::ScrollAnimation::none(),
                );
            }
            if let Some(asked) = widgets::row_clicks(
                ui,
                app,
                &track_row,
                &drawn.look,
                &drawn.response,
                drawn.control,
                row_view.play_blocked,
            ) {
                pick = Some((drawn.row, asked));
            }
            crate::autoscroll::row(ui, &drawn.response);
            row_responses.push((drawn.row, drawn.response));
        }
    }
    // After the table, whose own scroll area would take the scrolling.
    if move_playlist.is_some()
        && (egui::DragAndDrop::has_payload_of_type::<DragTrack>(ui.ctx())
            || egui::DragAndDrop::has_payload_of_type::<crate::model::DragAlbum>(ui.ctx()))
    {
        widgets::scroll_during_drag(ui);
    }
    if let Some(arrived) = arrived {
        ui.scroll_with_delta_animation(
            vec2(0.0, -arrived * row_height),
            egui::style::ScrollAnimation::none(),
        );
        ui.ctx().request_repaint();
    }
    if app.dialog.is_none()
        && let Some((current, next, extend, built)) = navigate_song_rows(ui, &row_responses, rows)
    {
        if !built {
            // The row past the edge of the screen: the table scrolls the
            // page to it this frame, the keys coming after it drew, so the
            // next frame builds it and it takes the focus (`row_response`).
            ui.data_mut(|data| data.insert_temp(pending_focus_id, next));
            if let Some(shown) = &table_shown {
                shown.scroll_to_row(ui, slot_of(next), None);
            }
        }
        if extend {
            if app.picked_rows(&table.page).is_none() {
                app.pick_rows(&table.page, &view, [current].into_iter().collect());
            }
            app.pick_row(&table.page, &view, next, RowPick::Range, rows);
        } else {
            app.pick_rows(&table.page, &view, [next].into_iter().collect());
        }
    }
    // The row with the focus once the keys are done, for the next frame's
    // keys to start from (`arrowed_row`).
    let focused = ui.memory(|memory| memory.focused());
    let focused_row = row_responses
        .iter()
        .find(|(_, response)| Some(response.id) == focused)
        .map(|(row, response)| (*row, response.id));
    ui.data_mut(|data| {
        if let Some(row) = focused_row {
            data.insert_temp(focused_row_id, row);
        } else {
            data.remove::<(usize, egui::Id)>(focused_row_id);
        }
    });
    if let Some(position) = missing
        && !table.loading
        && table.error.is_none()
    {
        app.actions.push(Action::LoadWindow {
            page: table.page.clone(),
            position,
        });
    }
    if let Some((row, asked)) = pick {
        app.pick_row(&table.page, &view, row, asked, rows);
    }
    list_shortcuts(ui, app, &table, &view, rows, &item_index, picked_songs);
    // Escape clears the current selection.
    if !picked.is_empty() && ui.input(|input| input.key_pressed(egui::Key::Escape)) {
        app.clear_picked_rows();
    }
    if let Some(slot) = move_slot {
        // Draw the destination line between shifted rows.
        let y = list_top + slot as f32 * row_height;
        ui.painter().hline(
            ui.max_rect().x_range().shrink(8.0),
            y,
            egui::Stroke::new(2.0, palette.accent),
        );
        if ui.input(|input| input.pointer.button_released(egui::PointerButton::Primary))
            && let Some(playlist_id) = move_playlist
        {
            let to = if finite.is_some() {
                slot as u32
            } else {
                table.row_offset.saturating_add(slot as u32)
            };
            if egui::DragAndDrop::has_payload_of_type::<DragTrack>(ui.ctx())
                && let Some(track) = egui::DragAndDrop::take_payload::<DragTrack>(ui.ctx())
            {
                // The slot is Spotify's insert_before, exactly what the
                // action's handler sends; rows dropped back on their own
                // edges move nothing.
                if let Some(rows) = own_rows(&track, &playlist_id) {
                    if !crate::model::range_moves(&rows, to).is_empty() {
                        app.actions.push(Action::MoveInPlaylist {
                            playlist_id,
                            rows,
                            to,
                        });
                    }
                } else {
                    app.actions.push(Action::InsertInPlaylist {
                        playlist_id,
                        position: to,
                        items: track.items.clone(),
                    });
                }
            } else if egui::DragAndDrop::has_payload_of_type::<crate::model::DragAlbum>(ui.ctx())
                && let Some(album) =
                    egui::DragAndDrop::take_payload::<crate::model::DragAlbum>(ui.ctx())
                && let Some(playlist_name) = table.editable_playlist_name
            {
                app.actions.push(Action::AddAlbumToTarget {
                    album: album.as_ref().clone(),
                    target: crate::model::AlbumAddTarget::Playlist {
                        id: playlist_id,
                        name: playlist_name.to_string(),
                        position: Some(to),
                    },
                });
            }
        }
    }
    if finite.is_none() && table.loading {
        if table.items.is_empty() {
            widgets::skeleton_rows(ui, &palette, app.locale, 8);
        } else {
            ui.add_space(8.0);
            widgets::loading_row(ui, &palette, app.locale);
        }
    }
    if finite.is_none()
        && let Some(error) = table.error
    {
        ui.add_space(8.0);
        widgets::error_row(ui, app, error, Some(table.page.clone()));
    }
    if rows == 0 && needle.is_empty() && !table.loading && table.error.is_none() {
        widgets::empty_state(
            ui,
            &palette,
            Icon::Music,
            &gettext(locale, "Nothing here yet"),
            &gettext(locale, "Added songs appear here."),
        );
    } else if entry.visible.is_empty()
        && !needle.is_empty()
        && table.can_load_more
        && !table.loading
        && table.error.is_none()
    {
        // Filtering a partially loaded list: keep fetching so matches appear.
        app.actions.push(Action::LoadMore(table.page));
    } else if finite.is_none() {
        widgets::load_more_when_near_end(
            ui,
            app,
            table.page,
            table.can_load_more && !table.loading && table.error.is_none(),
        );
    }
}

/// Select all, Cut, Copy, Paste, Delete, and the queue keys on a song list. Cut
/// copies the picked songs and removes them from a playlist the account can
/// edit. A focused
/// text field keeps these keys for its own text, and an open dialog keeps
/// them from the list behind it.
fn list_shortcuts(
    ui: &egui::Ui,
    app: &mut App,
    table: &Table<'_>,
    view: &str,
    rows: usize,
    item_index: &dyn Fn(usize) -> Option<usize>,
    picked_songs: Vec<PlayableItem>,
) {
    let picked_positions = app
        .picked_rows(&table.page)
        .map(|picked| picked_positions(table, picked, item_index))
        .unwrap_or_default();
    if ui.ctx().text_edit_focused() || app.dialog.is_some() {
        return;
    }
    let editable = match &table.context {
        RowContext::Context {
            editable_playlist: Some((id, _)),
            ..
        }
        | RowContext::View {
            editable_playlist: Some((id, _)),
            ..
        } => Some(id.clone()),
        _ => None,
    };
    let can_delete = editable.is_some()
        && app.picked_rows(&table.page).is_some()
        && !egui::Popup::is_any_open(ui.ctx());
    let queue_keys = !picked_songs.is_empty() && !egui::Popup::is_any_open(ui.ctx());
    let (select_all, cut, copy, pasted, delete, queue, play_next) = ui.input_mut(|input| {
        // The platform's Cut, Copy and Paste keys arrive as these events,
        // not as key presses.
        let cut = editable.is_some()
            && !picked_songs.is_empty()
            && input.events.contains(&egui::Event::Cut);
        let copy = !picked_songs.is_empty() && input.events.contains(&egui::Event::Copy);
        let pasted = editable.as_ref().and_then(|_| {
            input.events.iter().find_map(|event| match event {
                egui::Event::Paste(text) => Some(text.clone()),
                _ => None,
            })
        });
        input.events.retain(|event| match event {
            egui::Event::Cut => !cut,
            egui::Event::Copy => !copy,
            egui::Event::Paste(_) => pasted.is_none(),
            _ => true,
        });
        (
            input.consume_key(egui::Modifiers::COMMAND, egui::Key::A),
            cut,
            copy,
            pasted,
            can_delete
                && (input.consume_key(egui::Modifiers::NONE, egui::Key::Delete)
                    || (cfg!(target_os = "macos")
                        && input.consume_key(egui::Modifiers::NONE, egui::Key::Backspace))),
            queue_keys && first_shift_press(input, egui::Key::Q),
            queue_keys && first_shift_press(input, egui::Key::N),
        )
    });
    // As the selection's menu: local files queue only on this computer's
    // player, and the others in the selection still go.
    let queueable = picked_songs.iter().any(|song| app.can_queue(song.uri()));
    if queue && queueable {
        app.actions.push(Action::QueueMany {
            songs: picked_songs
                .iter()
                .map(|song| (song.uri().to_string(), song.name().to_string()))
                .collect(),
        });
    }
    if play_next && queueable && app.queue_locally_reorderable() {
        app.actions.push(Action::PlayNext {
            items: picked_songs.clone(),
        });
    }
    if select_all {
        let all = (0..rows)
            .filter(|row| {
                item_index(*row)
                    .and_then(|index| table.items.get(index))
                    .is_some_and(|(item, _, _)| !item.uri().is_empty())
            })
            .collect();
        app.pick_rows(&table.page, view, all);
    }
    if delete && let Some(playlist_id) = &editable {
        let uris = app
            .picked_rows(&table.page)
            .into_iter()
            .flatten()
            .filter_map(|row| item_index(*row))
            .filter_map(|index| table.items.get(index))
            .filter(|(item, _, _)| !item.uri().is_empty())
            .map(|(item, _, _)| item.uri().to_string())
            .collect();
        app.actions.push(Action::RemoveFromPlaylist {
            playlist_id: playlist_id.clone(),
            uris,
            positions: picked_positions.clone(),
        });
    }
    if let (true, Some(playlist_id)) = (cut, &editable) {
        let uris = picked_songs
            .iter()
            .map(|song| song.uri().to_string())
            .collect();
        app.actions.push(Action::CopySongs(picked_songs));
        app.actions.push(Action::RemoveFromPlaylist {
            playlist_id: playlist_id.clone(),
            uris,
            positions: picked_positions,
        });
    } else if copy {
        app.actions.push(Action::CopySongs(picked_songs));
    }
    if let (Some(playlist_id), Some(text)) = (editable, pasted) {
        app.actions.push(Action::PasteSongs { playlist_id, text });
    }
}

/// Whether Shift+`key` was pressed, taking its presses. The repeats of a held
/// key count for nothing, so holding it does not queue the songs over and over.
fn first_shift_press(input: &mut egui::InputState, key: egui::Key) -> bool {
    let first = input.events.iter().any(|event| {
        matches!(event, egui::Event::Key { key: pressed, pressed: true, repeat: false, modifiers, .. }
            if *pressed == key && modifiers.shift_only())
    });
    input.consume_key(egui::Modifiers::SHIFT, key) && first
}

/// Starts loading the covers of the rows in `near`, the rows on screen and
/// a screenful past each edge, so a scroll finds them ready: through the
/// same artwork loader as the covers drawn, with its limits on fetches and
/// memory. Once for each range the table reports, not every frame, and
/// not at all on a metered connection, as the queue and the Library grids.
fn prefetch_covers(
    ui: &egui::Ui,
    app: &App,
    rows_id: egui::Id,
    near: std::ops::Range<usize>,
    item_index: &dyn Fn(usize) -> Option<usize>,
    items: &[TableItem],
) {
    if app.metered() {
        return;
    }
    let asked_id = rows_id.with("covers-asked");
    let asked = ui.data(|data| data.get_temp::<std::ops::Range<usize>>(asked_id));
    if asked.as_ref() == Some(&near) {
        return;
    }
    ui.data_mut(|data| data.insert_temp(asked_id, near.clone()));
    let pixels = app.art_px(widgets::COVER_SIZE);
    let art = app.backend.art();
    for row in near {
        let Some((item, _, _)) = item_index(row).and_then(|index| items.get(index)) else {
            continue;
        };
        if let Some(url) = app.item_image(item, pixels) {
            art.prefetch(ui.ctx(), &url);
        }
    }
}

/// The row this frame's arrow keys move the focus to, of all `count`,
/// from the row that had it last frame (`focused_row_id`), read before
/// the table is shown so it can scroll there first. The keys stay for
/// `navigate_song_rows`, which moves the focus and the pick.
fn arrowed_row(ui: &egui::Ui, focused_row_id: egui::Id, count: usize) -> Option<usize> {
    if count == 0 || egui::Popup::is_any_open(ui.ctx()) {
        return None;
    }
    let (row, id) = ui.data(|data| data.get_temp::<(usize, egui::Id)>(focused_row_id))?;
    if !ui.memory(|memory| memory.has_focus(id)) {
        return None;
    }
    // As `navigate_song_rows` counts them: with Shift or without.
    let presses = |key: egui::Key| {
        ui.input(|input| {
            input
                .events
                .iter()
                .filter(|event| {
                    matches!(event, egui::Event::Key { key: pressed, modifiers, pressed: true, .. }
                        if *pressed == key
                            && (modifiers.matches_logically(egui::Modifiers::SHIFT)
                                || modifiers.matches_logically(egui::Modifiers::NONE)))
                })
                .count() as isize
        })
    };
    let movement = presses(egui::Key::ArrowDown) - presses(egui::Key::ArrowUp);
    if movement == 0 {
        return None;
    }
    Some((row as isize + movement).clamp(0, count as isize - 1) as usize)
}

/// Arrow keys follow display order, independent of the positions of the
/// artist links, Like buttons and other controls inside each song row.
/// Answers the row the focus was on, the row it moves to, whether Shift
/// extends the pick, and whether that row's widget is built: a key past
/// the rows on screen moves to the next of all `count` rows, which the
/// caller scrolls to and focuses once it is built.
fn navigate_song_rows(
    ui: &egui::Ui,
    rows: &[(usize, egui::Response)],
    count: usize,
) -> Option<(usize, usize, bool, bool)> {
    if egui::Popup::is_any_open(ui.ctx()) {
        return None;
    }
    let current = rows.iter().position(|(_, response)| response.has_focus())?;
    let (down, up, extend) = ui.input_mut(|input| {
        // Consume Shift first: egui's plain-key matcher also accepts Shift.
        let down = input.count_and_consume_key(egui::Modifiers::SHIFT, egui::Key::ArrowDown);
        let up = input.count_and_consume_key(egui::Modifiers::SHIFT, egui::Key::ArrowUp);
        let extend = down + up > 0;
        (
            down + input.count_and_consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown),
            up + input.count_and_consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp),
            extend,
        )
    });
    if down + up > 0 {
        let movement = down as isize - up as isize;
        let target = current as isize + movement;
        // Cancel egui's spatial search at the end of this pass, including on
        // the first key after gaining focus. Tab still reaches child controls.
        ui.memory_mut(|memory| memory.move_focus(egui::FocusDirection::None));
        ui.ctx().request_repaint();
        let built = target.clamp(0, rows.len() as isize - 1);
        // Past the rows built, the table builds only those on screen: the
        // row beyond the edge, if the list has one.
        let beyond = (rows[built as usize].0 as isize + (target - built))
            .clamp(0, count.saturating_sub(1) as isize) as usize;
        if beyond != rows[built as usize].0 {
            return Some((rows[current].0, beyond, extend, false));
        }
        let next = built as usize;
        rows[next].1.request_focus();
        ui.scroll_to_rect_animation(
            rows[next].1.rect,
            None,
            egui::style::ScrollAnimation::none(),
        );
        return Some((rows[current].0, rows[next].0, extend, true));
    }
    None
}

/// Where each disc of a multi-disc album starts, as `(row, disc)` in row
/// order; empty until a loaded song shows there is more than one disc. Only
/// loaded songs place a heading: the first disc's once row 0 has loaded, and a
/// later disc's once the song before its first has too. None is guessed.
fn disc_headers(
    items: &[TableItem],
    rows: usize,
    item_index: &dyn Fn(usize) -> Option<usize>,
) -> Vec<(usize, u32)> {
    let mut headers = Vec::new();
    let mut several = false;
    let mut first = None;
    // The disc of the song just above; a row still loading, or one with no
    // disc number, forgets it.
    let mut above = None;
    for row in 0..rows {
        let Some(index) = item_index(row) else {
            above = None;
            continue;
        };
        let Some((PlayableItem::Track(track), _, _)) = items.get(index) else {
            continue;
        };
        let Some(disc) = track.disc_number.filter(|disc| *disc > 0) else {
            // Its disc is unknown, so it may be the first of the next one.
            above = None;
            continue;
        };
        if row == 0 {
            first = Some(disc);
        }
        if above.is_some_and(|above| above != disc) {
            headers.push((row, disc));
        }
        several |= disc > 1;
        above = Some(disc);
    }
    if !several && headers.is_empty() {
        return Vec::new();
    }
    if let Some(first) = first {
        headers.insert(0, (0, first));
    }
    headers
}

/// What a disc's heading says: `Disc 2`.
fn disc_label(locale: Locale, disc: u32) -> String {
    // Translators: {number} is the disc's number on an album of several discs.
    gettext(locale, "Disc {number}").replace("{number}", &disc.to_string())
}

fn placeholder_row(
    ui: &mut egui::Ui,
    palette: &Palette,
    locale: Locale,
    height: f32,
    label: &str,
    retry: bool,
) -> bool {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let width = (rect.width() - if retry { 96.0 } else { 24.0 }).max(1.0);
    let text = crate::bidi::layout(
        ui.painter(),
        label,
        theme::regular(13.0),
        palette.secondary,
        width,
        1,
        None,
    );
    ui.painter().galley(
        pos2(rect.left() + 12.0, rect.center().y - text.size().y / 2.0),
        text,
        palette.secondary,
    );
    retry
        && ui
            .put(
                Rect::from_center_size(
                    pos2(rect.right() - 40.0, rect.center().y),
                    vec2(64.0, 28.0),
                ),
                egui::Button::new(gettext(locale, "Retry").as_ref()),
            )
            .clicked()
}

/// The positions of rows dragged out of `playlist_id` itself, which a drop
/// between its rows moves; empty when they came without them, and `None`
/// for songs from anywhere else.
fn own_rows(track: &DragTrack, playlist_id: &str) -> Option<Vec<u32>> {
    match &track.from {
        Some((origin, from)) if origin == playlist_id => Some(vec![*from]),
        _ => track
            .source_playlist
            .as_ref()
            .filter(|(source, _)| source == playlist_id)
            .map(|(_, rows)| {
                if rows.len() == track.items.len() {
                    rows.clone()
                } else {
                    Vec::new()
                }
            }),
    }
}

/// The playlist positions of the picked songs, so removing one copy of a
/// repeated song leaves the others; none when some picked row has none.
fn picked_positions(
    table: &Table<'_>,
    picked: &std::collections::BTreeSet<usize>,
    item_index: &dyn Fn(usize) -> Option<usize>,
) -> Vec<u32> {
    picked
        .iter()
        .filter_map(|row| item_index(*row))
        .filter(|index| {
            table
                .items
                .get(*index)
                .is_some_and(|(item, _, _)| !item.uri().is_empty())
        })
        .map(|index| playlist_position(table, index))
        .collect::<Option<_>>()
        .unwrap_or_default()
}

/// The playlist position of the table's item at `index`, which the view's
/// sort or filter does not change; `None` outside a playlist.
fn playlist_position(table: &Table<'_>, index: usize) -> Option<u32> {
    let (RowContext::Context { uri, .. }
    | RowContext::View {
        context_uri: uri, ..
    }) = &table.context
    else {
        return None;
    };
    if !uri.starts_with("spotify:playlist:") {
        return None;
    }
    let local = match table.pagination.and_then(|page| page.positions) {
        Some(positions) => *positions.get(index)?,
        None => index,
    };
    u32::try_from(absolute_row_index(table.row_offset, local)).ok()
}

fn absolute_row_index(row_offset: u32, local_index: usize) -> usize {
    (row_offset as usize).saturating_add(local_index)
}

fn sort_by_text_key<K: Ord>(visible: &mut [usize], ascending: bool, key: impl Fn(usize) -> K) {
    if ascending {
        visible.sort_by_cached_key(|&index| key(index));
    } else {
        visible.sort_by_cached_key(|&index| std::cmp::Reverse(key(index)));
    }
}

/// Orders rows by album name and keeps each album's songs together in disc
/// and track order (#699). Albums that share a name stay in the order they
/// first appear, and a descending sort reverses the albums, not the songs
/// inside each one.
fn sort_by_album(visible: &mut [usize], ascending: bool, items: &[TableItem]) {
    let mut first_seen = std::collections::HashMap::new();
    let mut keyed: Vec<_> = visible
        .iter()
        .enumerate()
        .map(|(position, &index)| {
            let (name, id, disc, number) = match &items[index].0 {
                PlayableItem::Track(track) => {
                    let (name, id) = track
                        .album
                        .as_ref()
                        .map(|album| {
                            let id = if album.id.is_empty() {
                                album.uri.as_str()
                            } else {
                                album.id.as_str()
                            };
                            (album.name.to_lowercase(), id)
                        })
                        .unwrap_or_default();
                    (
                        name,
                        id,
                        track.disc_number.unwrap_or(0),
                        track.track_number.unwrap_or(0),
                    )
                }
                PlayableItem::Episode(_) => (String::new(), "", 0, 0),
            };
            let album = *first_seen.entry((name.clone(), id)).or_insert(position);
            (name, album, disc, number, index)
        })
        .collect();
    keyed.sort_by(|a, b| {
        let names = if ascending {
            a.0.cmp(&b.0)
        } else {
            b.0.cmp(&a.0)
        };
        names
            .then(a.1.cmp(&b.1))
            .then(a.2.cmp(&b.2))
            .then(a.3.cmp(&b.3))
    });
    for (slot, key) in visible.iter_mut().zip(keyed) {
        *slot = key.4;
    }
}

/// A fingerprint of the play counts a view's order depends on: those of
/// its own songs when it sorts by plays, else nothing. Counts that arrive
/// or change for these songs reorder the view; counts for other songs leave
/// it and its selection alone.
fn plays_order(app: &App, items: &[TableItem], sort: Option<TableSort>) -> u64 {
    use std::hash::{Hash, Hasher};
    if !sort.is_some_and(|sort| sort.column == SortColumn::Plays) {
        return 0;
    }
    let mut hasher = std::hash::DefaultHasher::new();
    for (item, _, _) in items {
        app.play_counts.get(item.uri()).hash(&mut hasher);
    }
    hasher.finish()
}

/// The sort after a click on `column`'s heading: ascending, descending,
/// then back to the list's own order. Plays start with the most played,
/// and Title passes through Artist A–Z and Z–A before the list's order.
fn next_sort(sort: Option<TableSort>, column: SortColumn) -> Option<TableSort> {
    let first_ascending = column != SortColumn::Plays;
    match sort {
        // Title's heading goes on through artist: Title A–Z, Z–A, then
        // Artist A–Z, Z–A, then the list's own order.
        Some(sort) if column == SortColumn::Title && sort.column == SortColumn::Artist => {
            sort.ascending.then_some(TableSort {
                column: SortColumn::Artist,
                ascending: false,
            })
        }
        Some(sort) if column == SortColumn::Title && sort.column == column && !sort.ascending => {
            Some(TableSort {
                column: SortColumn::Artist,
                ascending: true,
            })
        }
        Some(sort) if sort.column == column && sort.ascending != first_ascending => None,
        Some(sort) if sort.column == column => Some(TableSort {
            column,
            ascending: !sort.ascending,
        }),
        // The # stands for the list's own order: from any other sort
        // it returns there rather than layering a sort of its own.
        Some(_) if column == SortColumn::Index => None,
        // Ascending by # is the list's own order, a click that would
        // change nothing; the first click on # reverses instead.
        _ => Some(TableSort {
            column,
            ascending: first_ascending && column != SortColumn::Index,
        }),
    }
}

/// The indices of `items` as a view presents them: filtered by `needle`
/// (already lowercased), then ordered by `sort`. Sorting by plays reads
/// `play_counts`; a song without a count sorts after every counted one.
fn view_indices(
    items: &[TableItem],
    play_counts: &HashMap<String, u64>,
    needle: &str,
    sort: Option<TableSort>,
) -> Vec<usize> {
    let mut visible: Vec<usize> = items
        .iter()
        .enumerate()
        .filter(|(_, (item, _, _))| {
            if item.uri().is_empty() {
                return false;
            }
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
        })
        .map(|(index, _)| index)
        .collect();
    if let Some(sort) = sort {
        match sort.column {
            SortColumn::Title => sort_by_text_key(&mut visible, sort.ascending, |index| {
                items[index].0.name().to_lowercase()
            }),
            SortColumn::Artist => {
                // The artist pass is stable, so songs stay A–Z by album
                // and title even when artists go Z–A.
                sort_by_text_key(&mut visible, true, |index| {
                    let item = &items[index].0;
                    let album = match item {
                        PlayableItem::Track(track) => {
                            track.album.as_ref().map_or("", |album| &album.name)
                        }
                        PlayableItem::Episode(_) => "",
                    };
                    [album, item.name()].map(str::to_lowercase)
                });
                sort_by_text_key(&mut visible, sort.ascending, |index| {
                    items[index].0.subtitle().to_lowercase()
                });
            }
            SortColumn::Album => sort_by_album(&mut visible, sort.ascending, items),
            SortColumn::AddedBy => sort_by_text_key(&mut visible, sort.ascending, |index| {
                items[index]
                    .2
                    .as_ref()
                    .map(|adder| adder.name.as_str())
                    .unwrap_or_default()
                    .to_lowercase()
            }),
            SortColumn::Plays => visible.sort_by_key(|&index| {
                let count = play_counts.get(items[index].0.uri()).copied();
                let count_key = count.unwrap_or_default();
                (
                    count.is_none(),
                    if sort.ascending {
                        count_key
                    } else {
                        u64::MAX - count_key
                    },
                )
            }),
            SortColumn::Added | SortColumn::Index | SortColumn::Duration => {
                visible.sort_by(|a, b| {
                    let ordering = match sort.column {
                        SortColumn::Added => items[*a].1.cmp(&items[*b].1),
                        SortColumn::Index => a.cmp(b),
                        SortColumn::Duration => {
                            items[*a].0.duration_ms().cmp(&items[*b].0.duration_ms())
                        }
                        _ => unreachable!("text and plays columns are handled above"),
                    };
                    if sort.ascending {
                        ordering
                    } else {
                        ordering.reverse()
                    }
                });
            }
        }
    }
    visible
}

pub(super) fn total_duration(items: &[TableItem]) -> u64 {
    items
        .iter()
        .map(|(item, _, _)| item.duration_ms() as u64)
        .sum()
}

fn playlist_rows(
    list: &[crate::api::models::PlaylistItem],
    start: usize,
    owner_id: Option<&str>,
    owner_name: &str,
    names: &std::collections::HashMap<String, Option<String>>,
) -> (Vec<TableItem>, Vec<usize>, u64) {
    let mut rows = Vec::new();
    let mut positions = Vec::new();
    let mut duration_ms = 0;
    for (index, item) in list.iter().enumerate() {
        if let Some(mut playable) = item.playable().cloned() {
            if let PlayableItem::Track(track) = &mut playable {
                track.is_local |= item.is_local;
            }
            duration_ms += playable.duration_ms() as u64;
            let adder = item
                .added_by
                .as_ref()
                .and_then(|user| user.id.as_deref())
                .map(|id| Adder {
                    id: Some(id.to_string()),
                    name: if Some(id) == owner_id {
                        owner_name.to_string()
                    } else {
                        names
                            .get(id)
                            .and_then(|name| name.clone())
                            .unwrap_or_else(|| id.to_string())
                    },
                });
            positions.push(start + index);
            rows.push((playable, item.added_at.clone(), adder));
        }
    }
    (rows, positions, duration_ms)
}

/// Where the rows of the table at `page` keep their pre-hide copies.
fn hidden_payload_id(page: &Page) -> Option<String> {
    match page {
        Page::Playlist(id) => Some(id.clone()),
        Page::Album(id) => Some(format!("album-{id}")),
        _ => None,
    }
}

fn hidden_payload_key(id: &str) -> egui::Id {
    egui::Id::unique("hidden-rows-payload").with(id)
}

/// `displayed` without a hide state that belongs only to the table it is
/// drawn in: copy and drag payloads carry the song's own availability,
/// while a genuinely unplayable song keeps its state.
fn payload_item(
    app: &App,
    context: Option<&str>,
    displayed: &PlayableItem,
    original: Option<&PlayableItem>,
) -> PlayableItem {
    payload_original(app, context, displayed, original).clone()
}

/// The song `displayed` stands for: the cached `original` only when it is
/// the same song and the row only wears this table's hide state.
fn payload_original<'a>(
    app: &App,
    context: Option<&str>,
    displayed: &'a PlayableItem,
    original: Option<&'a PlayableItem>,
) -> &'a PlayableItem {
    let Some(original) = original.filter(|original| original.uri() == displayed.uri()) else {
        return displayed;
    };
    let marked_for_display = matches!(
        displayed,
        PlayableItem::Track(track) if track.is_playable == Some(false)
    ) && context
        .is_some_and(|context| app.hidden_in(context, displayed.uri()));
    if marked_for_display {
        original
    } else {
        displayed
    }
}

/// A playlist's rows with the songs hidden in it marked unplayable, kept
/// until the rows, the list or the hidden songs change.
fn hidden_rows(
    ui: &egui::Ui,
    app: &App,
    id: &str,
    playlist_uri: &str,
    items: &Arc<Vec<TableItem>>,
    items_revision: u64,
) -> Arc<Vec<TableItem>> {
    type Marked = (usize, u64, u64, Arc<Vec<TableItem>>);
    let key = egui::Id::unique("hidden-rows").with(id);
    // Nothing hidden here: the rows are their own payload, and a cache left
    // from when something was hidden would only keep memory.
    if app
        .hidden_songs
        .get(playlist_uri)
        .is_none_or(|songs| songs.is_empty())
    {
        ui.data_mut(|d| {
            d.remove::<Marked>(key);
            d.remove::<Arc<Vec<TableItem>>>(hidden_payload_key(id));
        });
        return Arc::clone(items);
    }
    let source = Arc::as_ptr(items) as usize;
    let revision = app.hidden_songs_revision;
    if let Some((cached_source, cached_items_revision, cached_revision, rows)) =
        ui.data(|d| d.get_temp::<Marked>(key))
        && cached_source == source
        && cached_items_revision == items_revision
        && cached_revision == revision
    {
        return rows;
    }
    let rows: Arc<Vec<TableItem>> = Arc::new(
        items
            .iter()
            .map(|(item, added_at, added_by)| {
                (
                    app.hidden_item(playlist_uri, item),
                    added_at.clone(),
                    added_by.clone(),
                )
            })
            .collect(),
    );
    ui.data_mut(|d| {
        d.insert_temp::<Marked>(key, (source, items_revision, revision, Arc::clone(&rows)));
        // The rows show the hide state; copy and drag payloads keep the
        // song's own availability.
        d.insert_temp::<Arc<Vec<TableItem>>>(hidden_payload_key(id), Arc::clone(items));
    });
    rows
}

pub(crate) fn playlist_cached_table_items(
    app: &mut App,
    id: &str,
    generation: u64,
    list: &PagedList<crate::api::models::PlaylistItem>,
    owner_id: Option<&str>,
    owner_name: &str,
) -> (Arc<Vec<TableItem>>, Arc<Vec<usize>>, u64) {
    let key = Page::Playlist(id.to_string());
    let revision = list.revision;
    let names_revision = app.user_names_revision;
    let same_owner = |cache: &TableRowsCache| {
        cache
            .playlist_owner
            .as_ref()
            .is_some_and(|(id, name)| id.as_deref() == owner_id && name == owner_name)
    };
    if let Some(cache) = app.table_rows.get(&key)
        && cache.generation == generation
        && cache.items_revision == revision
        && cache.user_names_revision == names_revision
        && same_owner(cache)
        && let Some(positions) = &cache.playlist_positions
    {
        let result = (
            Arc::clone(&cache.items),
            Arc::clone(positions),
            cache.playlist_duration_ms,
        );
        app.retain_table_rows(&key);
        return result;
    }

    let append_from = app.table_rows.get(&key).and_then(|cache| {
        (cache.generation == generation
            && cache.user_names_revision == names_revision
            && same_owner(cache)
            && cache.playlist_append_revision == Some(revision)
            && cache.playlist_raw_count <= list.items.len())
        .then_some(cache.playlist_raw_count)
    });
    if let Some(start) = append_from {
        let (new_rows, new_positions, new_duration) = playlist_rows(
            &list.items[start..],
            start,
            owner_id,
            owner_name,
            &app.user_names,
        );
        if let Some(cache) = app.table_rows.get_mut(&key)
            && let Some(positions) = cache.playlist_positions.as_mut()
            && let Some(rows) = Arc::get_mut(&mut cache.items)
            && let Some(old_positions) = Arc::get_mut(positions)
        {
            rows.extend(new_rows);
            old_positions.extend(new_positions);
            cache.items_revision = revision;
            cache.playlist_raw_count = list.items.len();
            cache.playlist_duration_ms += new_duration;
            cache.playlist_append_revision = None;
            let result = (
                Arc::clone(&cache.items),
                Arc::clone(positions),
                cache.playlist_duration_ms,
            );
            app.retain_table_rows(&key);
            return result;
        }
    }

    let (rows, positions, duration_ms) =
        playlist_rows(&list.items, 0, owner_id, owner_name, &app.user_names);
    let items = remember_table_items(app, key.clone(), generation, revision, names_revision, rows);
    let positions = Arc::new(positions);
    if let Some(cache) = app.table_rows.get_mut(&key) {
        cache.playlist_positions = Some(Arc::clone(&positions));
        cache.playlist_raw_count = list.items.len();
        cache.playlist_duration_ms = duration_ms;
        cache.playlist_owner = Some((owner_id.map(str::to_string), owner_name.to_string()));
    }
    (items, positions, duration_ms)
}

/// A complete, ranked view of the listener's current top tracks.
pub fn top_songs(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    ui.add_space(12.0);
    theme::text(
        ui,
        gettext(app.locale, "Your top songs"),
        theme::bold(30.0),
        palette.text,
    );
    ui.add_space(4.0);
    theme::text(
        ui,
        app.home.top_period.subtitle(app.locale),
        theme::regular(13.5),
        palette.secondary,
    );
    ui.add_space(12.0);

    let labels: Vec<_> = TopPeriod::ALL
        .iter()
        .map(|p| (*p, p.label(app.locale)))
        .collect();
    let options: Vec<(TopPeriod, &str)> = labels
        .iter()
        .map(|(period, label)| (*period, label.as_ref()))
        .collect();
    if let Some(period) = widgets::chips(ui, &palette, &options, app.home.top_period) {
        app.actions.push(Action::SetTopPeriod(period));
    }
    ui.add_space(18.0);

    let tracks = match &app.home.top_songs {
        Loadable::Loaded(tracks) => tracks,
        Loadable::Loading | Loadable::NotLoaded => {
            widgets::skeleton_rows(ui, &palette, app.locale, 10);
            return;
        }
        Loadable::Failed(error) => {
            let error = error.clone();
            widgets::error_row(ui, app, &error, Some(Page::TopSongs));
            return;
        }
    };
    let generation = app.home.top_songs_generation;
    let names = app.user_names_revision;
    let items =
        if let Some(items) = table_items_hit(app, &Page::TopSongs, generation, generation, names) {
            items
        } else {
            let rows = tracks
                .iter()
                .cloned()
                .map(|track| (PlayableItem::Track(track), None, None))
                .collect();
            remember_table_items(app, Page::TopSongs, generation, generation, names, rows)
        };
    let uris: Arc<[String]> = items
        .iter()
        .map(|(item, _, _)| item.uri().to_string())
        .collect::<Vec<_>>()
        .into();
    table(
        app,
        ui,
        Table {
            items: &items,
            row_offset: 0,
            pagination: None,
            context: RowContext::Uris(Arc::clone(&uris)),
            editable_playlist_name: None,
            show_album: true,
            show_cover: true,
            show_added: false,
            show_added_by: false,
            show_plays: false,
            page: Page::TopSongs,
            loading: app.home.top_songs_loading,
            error: None,
            can_load_more: false,
            filter: "",
            items_revision: app.home.top_songs_generation,
            plays_shown_rows: false,
            can_hide: false,
        },
    );
}

pub fn playlist(app: &mut App, ui: &mut egui::Ui, id: &str) {
    if !app.playlist_pages.contains_key(id) {
        app.ensure_loaded(Page::Playlist(id.to_string()));
    }
    let Some(mut page) = app.playlist_pages.remove(id) else {
        return;
    };
    let preview = super::loading_preview(ui.ctx(), id, &page.playlist, || {
        app.known_playlist(id).cloned()
    });
    let user_id = app.user_id().unwrap_or("").to_string();
    match &page.playlist {
        Loadable::Loaded(playlist) => {
            let (items, positions, duration_ms) = playlist_cached_table_items(
                app,
                id,
                page.generation,
                &page.items,
                playlist.owner.id.as_deref(),
                playlist.owner_name(),
            );
            // Songs hidden here are greyed out and left out of playback,
            // which then plays the rows on screen (#779).
            let hides = app
                .hidden_songs
                .get(&playlist.uri)
                .is_some_and(|songs| !songs.is_empty());
            // Called even with nothing hidden: it clears a cache left from
            // when something was, and hands the rows back untouched.
            let items = hidden_rows(ui, app, id, &playlist.uri, &items, page.items.revision);
            let items_revision = page.items.revision.wrapping_add(app.hidden_songs_revision);
            if items.is_empty() && !app.network_reachable {
                widgets::empty_state(
                    ui,
                    &app.palette,
                    Icon::WifiOff,
                    &gettext(app.locale, "You're offline"),
                    &gettext(
                        app.locale,
                        "Spotifast will reconnect automatically when your connection returns.",
                    ),
                );
                return;
            }
            let count = page
                .items
                .total
                .unwrap_or_else(|| playlist.track_total())
                .max(items.len() as u32);
            // Spotify's collaborative flag covers secret collaborations; a
            // playlist made together today is recognised by who added songs.
            let owner_id = playlist.owner.id.as_deref();
            let others = other_adders(owner_id, &page.contributors, &user_id);
            let made_together = playlist.collaborative || !others.is_empty();
            let mut byline = vec![(owner_name(app, playlist).to_string(), None)];
            if let Some(saves) = playlist.shown_saves() {
                byline.push((saves_text(app.locale, saves), None));
            }
            if !others.is_empty() {
                let named: Vec<String> = others
                    .iter()
                    .filter_map(|id| app.user_names.get(*id)?.clone())
                    .collect();
                byline.push((contributors_text(app.locale, &named, others.len()), None));
            }
            let count_text = if page.items.is_complete() {
                songs_and_duration(app.locale, count, duration_ms)
            } else {
                song_count(app.locale, count)
            };
            byline.push((count_text, None));
            let images = hero_images(
                &playlist.images,
                preview
                    .as_deref()
                    .map(|playlist| playlist.images.as_slice()),
                false,
                HeroArt::of(app),
            );
            // A Blend is made together, but only Spotify writes to it, so it
            // is no collaborative playlist anyone could add to.
            let collaborative =
                playlist.collaborative || (made_together && !spotify_owned(owner_id));
            playlist_hero(app, ui, playlist, images, byline, collaborative);
            let owned = playlist.owned_by(&user_id);
            let saved = app.is_saved(&playlist.uri).unwrap_or(false);
            let needle = page.filter.trim().to_lowercase();
            let sort = app
                .table_sorts
                .get(&Page::Playlist(id.to_string()))
                .copied();
            let table_view = prepare_table_view(
                ui,
                app,
                &Page::Playlist(id.to_string()),
                &items,
                ViewOptions {
                    needle: &needle,
                    sort,
                    plays_shown_rows: hides,
                },
                items_revision,
            );
            let view_play = table_view.view_uris.as_ref().map(Arc::clone);
            let reload_action = if app.network_reachable {
                Some((Page::Playlist(id.to_string()), page.items.loading))
            } else {
                None
            };
            let mut actions =
                playlist_actions(app.locale, playlist, owned, saved, view_play, reload_action);
            actions.plays_shown_rows = hides;
            if !app.network_reachable {
                disabled_actions_row(app, ui, actions, Some(&mut page.filter));
            } else {
                actions_row(app, ui, actions, Some(&mut page.filter));
            }
            if page.items.base_offset > 0 && !page.filter.trim().is_empty() {
                app.actions
                    .push(Action::LoadMore(Page::Playlist(id.to_string())));
            }
            let editable = app
                .can_edit_playlist(playlist)
                .then(|| (playlist.id.clone(), playlist.snapshot_id.clone()));
            let editable_playlist_name = editable.as_ref().map(|_| playlist.name.as_str());
            // The page's own header decides hiding, so Release Radar works
            // even though no library, search or Home shelf holds it.
            let can_hide = app.can_hide_playlist(playlist);
            table(
                app,
                ui,
                Table {
                    items: &items,
                    row_offset: page.items.base_offset,
                    pagination: Some(TablePagination {
                        total: page.items.total.unwrap_or(count),
                        loaded_count: page.items.items.len(),
                        positions: Some(&positions),
                    }),
                    context: RowContext::Context {
                        uri: playlist.uri.clone(),
                        editable_playlist: editable,
                    },
                    editable_playlist_name,
                    show_album: true,
                    show_cover: true,
                    // Spotify's own mixes carry no dates, or only the epoch
                    // it stamps on dates it never recorded: no column for them.
                    show_added: items.iter().any(|(_, added_at, _)| {
                        added_at
                            .as_deref()
                            .is_some_and(|a| !a.starts_with("1970-01-01"))
                    }),
                    show_added_by: made_together,
                    show_plays: false,
                    page: Page::Playlist(id.to_string()),
                    loading: page.items.loading,
                    error: page.items.error.as_deref(),
                    can_load_more: page.items.can_load_more(),
                    filter: &page.filter,
                    items_revision,
                    plays_shown_rows: hides,
                    can_hide,
                },
            );
        }
        Loadable::Loading | Loadable::NotLoaded => {
            if let Some(playlist) = &preview {
                playlist_loading_hero(app, ui, playlist);
                playlist_loading_actions(app, ui, playlist, &mut page.filter);
            } else {
                ui.add_space(40.0);
            }
            if !app.network_reachable {
                widgets::empty_state(
                    ui,
                    &app.palette,
                    Icon::WifiOff,
                    &gettext(app.locale, "You're offline"),
                    &gettext(
                        app.locale,
                        "Spotifast will reconnect automatically when your connection returns.",
                    ),
                );
            } else if !saved_playlist_rows(app, ui, id, &page, preview.as_deref()) {
                widgets::skeleton_rows(ui, &app.palette, app.locale, 8);
            }
        }
        Loadable::Failed(error) => {
            let error = error.clone();
            if let Some(playlist) = &preview {
                playlist_loading_hero(app, ui, playlist);
                playlist_loading_actions(app, ui, playlist, &mut page.filter);
            } else {
                ui.add_space(40.0);
            }
            if !app.network_reachable
                || error.contains("network error")
                || error.contains("Network connection error")
            {
                widgets::empty_state(
                    ui,
                    &app.palette,
                    Icon::WifiOff,
                    &gettext(app.locale, "You're offline"),
                    &gettext(
                        app.locale,
                        "Spotifast will reconnect automatically when your connection returns.",
                    ),
                );
            } else {
                widgets::error_row(ui, app, &error, Some(Page::Playlist(id.to_string())));
                saved_playlist_rows(app, ui, id, &page, preview.as_deref());
            }
        }
    }
    app.playlist_pages.insert(id.to_string(), page);
}

/// Shows the rows saved on disk while Spotify has not yet said whether they
/// are still the playlist's, as when it limits requests (#1075). They can be
/// read and played, as the list of songs shown: nothing here names a place in
/// Spotify's list, so no row can be moved or removed and no page is asked
/// for. Returns whether there were any to show.
fn saved_playlist_rows(
    app: &mut App,
    ui: &mut egui::Ui,
    id: &str,
    page: &crate::model::PlaylistPage,
    playlist: Option<&Playlist>,
) -> bool {
    let Some(cache) = page
        .pending_cache
        .as_ref()
        .filter(|cache| !cache.items.is_empty())
    else {
        return false;
    };
    type Saved = (String, u64, u64, Arc<Vec<TableItem>>);
    // One entry for whichever playlist is waiting: the rows are Spotify's
    // confirmed ones a moment later.
    let key = egui::Id::unique("saved-playlist-rows");
    let names = app.user_names_revision;
    let held = ui
        .data(|data| data.get_temp::<Saved>(key))
        .filter(|(of, generation, revision, _)| {
            of == id && *generation == page.generation && *revision == names
        })
        .map(|(_, _, _, rows)| rows);
    let items = held.unwrap_or_else(|| {
        let (rows, _, _) = playlist_rows(
            &cache.items,
            0,
            playlist.and_then(|playlist| playlist.owner.id.as_deref()),
            playlist.map_or("", |playlist| playlist.owner_name()),
            &app.user_names,
        );
        let rows = Arc::new(rows);
        ui.data_mut(|data| {
            data.insert_temp::<Saved>(
                key,
                (id.to_string(), page.generation, names, Arc::clone(&rows)),
            );
        });
        rows
    });
    let uri = format!("spotify:playlist:{id}");
    // Never a revision the confirmed rows use.
    let revision = u64::MAX - page.generation;
    // Called even with nothing hidden: it clears a cache left from
    // when something was, and hands the rows back untouched.
    let items = hidden_rows(ui, app, id, &uri, &items, revision);
    table(
        app,
        ui,
        Table {
            items: &items,
            row_offset: 0,
            pagination: None,
            context: RowContext::Context {
                uri,
                editable_playlist: None,
            },
            editable_playlist_name: None,
            show_album: true,
            show_cover: true,
            show_added: items.iter().any(|(_, added_at, _)| {
                added_at
                    .as_deref()
                    .is_some_and(|added| !added.starts_with("1970-01-01"))
            }),
            show_added_by: false,
            show_plays: false,
            page: Page::Playlist(id.to_string()),
            loading: false,
            error: None,
            can_load_more: false,
            filter: &page.filter,
            items_revision: revision.wrapping_sub(app.hidden_songs_revision),
            plays_shown_rows: true,
            can_hide: playlist.is_some_and(|playlist| app.can_hide_playlist(playlist)),
        },
    );
    true
}

pub fn album(app: &mut App, ui: &mut egui::Ui, id: &str) {
    // A countdown that ends while shown gives way to the released album.
    let now = jiff::Timestamp::now().as_second();
    let released = app.album_pages.get(id).is_some_and(|page| {
        page.prerelease
            .as_ref()
            .is_some_and(|data| data.released_since_read(now))
    });
    if released || !app.album_pages.contains_key(id) {
        app.ensure_loaded(Page::Album(id.to_string()));
    }
    let Some(page) = app.album_pages.remove(id) else {
        return;
    };
    if let Some(data) = &page.prerelease {
        super::prerelease::show(app, ui, data);
        app.album_pages.insert(id.to_string(), page);
        return;
    }
    let preview =
        super::loading_preview(ui.ctx(), id, &page.album, || app.known_album(id).cloned());
    let palette = app.palette;
    match &page.album {
        Loadable::Loaded(album) => {
            let generation = page.generation;
            let revision = page.tracks.revision;
            let names = app.user_names_revision;
            let key = Page::Album(id.to_string());
            let items = if let Some(items) = table_items_hit(app, &key, generation, revision, names)
            {
                items
            } else {
                let rows = page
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
                remember_table_items(app, key, generation, revision, names, rows)
            };
            // A hidden song is greyed here too: the album is its own hide
            // context, and the ban is stored under the album's URI.
            let hides = app
                .hidden_songs
                .get(&album.uri)
                .is_some_and(|songs| !songs.is_empty());
            let items = hidden_rows(
                ui,
                app,
                &format!("album-{id}"),
                &album.uri,
                &items,
                page.tracks.revision,
            );
            let items_revision = page.tracks.revision.wrapping_add(app.hidden_songs_revision);
            if items.is_empty() && !app.network_reachable {
                widgets::empty_state(
                    ui,
                    &palette,
                    Icon::WifiOff,
                    &gettext(app.locale, "You're offline"),
                    &gettext(
                        app.locale,
                        "Spotifast will reconnect automatically when your connection returns.",
                    ),
                );
                return;
            }
            app.actions
                .push(Action::RequestPlayCounts(album.uri.clone()));
            let show_plays = app.has_play_counts(&album.uri);
            album_hero(app, ui, album, &page.tracks, preview.as_deref());
            let saved = app.is_saved(&album.uri).unwrap_or(false);
            let sort = app.table_sorts.get(&Page::Album(id.to_string())).copied();
            let table_view = prepare_table_view(
                ui,
                app,
                &Page::Album(id.to_string()),
                &items,
                ViewOptions {
                    needle: "",
                    sort,
                    plays_shown_rows: hides,
                },
                items_revision,
            );
            let album_view = table_view.view_uris.as_ref().map(Arc::clone);
            // A hidden album plays an explicit track list rather than the
            // album context, so finish loading the entire list from offset 0
            // before offering Play to avoid starting a truncated list.
            let incomplete_hidden = hides && !page.tracks.is_complete();
            let waiting_on_more = incomplete_hidden
                && app.network_reachable
                && (page.tracks.loading || page.tracks.error.is_none());
            if incomplete_hidden
                && app.network_reachable
                && !page.tracks.loading
                && page.tracks.error.is_none()
                && (page.tracks.base_offset > 0 || page.tracks.can_load_more())
            {
                app.actions
                    .push(Action::LoadMore(Page::Album(id.to_string())));
            }
            let header_view = if incomplete_hidden {
                Some(Arc::from([]))
            } else {
                album_view
            };
            let mut actions = album_actions(app.locale, album, saved, header_view);
            actions.plays_shown_rows = hides;
            actions.view_loading = waiting_on_more;
            if !app.network_reachable {
                disabled_actions_row(app, ui, actions, None);
            } else {
                actions_row(app, ui, actions, None);
            }
            if incomplete_hidden && let Some(error) = page.tracks.error.as_deref() {
                widgets::error_row(ui, app, error, Some(Page::Album(id.to_string())));
            }
            table(
                app,
                ui,
                Table {
                    items: &items,
                    row_offset: page.tracks.base_offset,
                    pagination: Some(TablePagination {
                        total: page
                            .tracks
                            .total
                            .or(album.total_tracks)
                            .unwrap_or(items.len() as u32),
                        loaded_count: items.len(),
                        positions: None,
                    }),
                    context: RowContext::Context {
                        uri: album.uri.clone(),
                        editable_playlist: None,
                    },
                    editable_playlist_name: None,
                    show_album: false,
                    show_cover: false,
                    show_added: false,
                    show_added_by: false,
                    show_plays,
                    page: Page::Album(id.to_string()),
                    loading: page.tracks.loading,
                    error: page.tracks.error.as_deref(),
                    can_load_more: page.tracks.can_load_more(),
                    filter: "",
                    items_revision,
                    plays_shown_rows: hides,
                    // An album is a context of its own: one hidden song in
                    // it is skipped there and nowhere else.
                    can_hide: app.local_ready,
                },
            );
            ui.add_space(24.0);
            if let Some(date) = &album.release_date {
                theme::text(
                    ui,
                    util::format_date(app.locale, date),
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
        Loadable::Loading | Loadable::NotLoaded => {
            if let Some(album) = &preview {
                album_hero(app, ui, album, &page.tracks, None);
                album_loading_actions(app, ui, album);
            } else {
                ui.add_space(40.0);
            }
            if !app.network_reachable {
                widgets::empty_state(
                    ui,
                    &app.palette,
                    Icon::WifiOff,
                    &gettext(app.locale, "You're offline"),
                    &gettext(
                        app.locale,
                        "Spotifast will reconnect automatically when your connection returns.",
                    ),
                );
            } else {
                widgets::skeleton_rows(ui, &app.palette, app.locale, 8);
            }
        }
        Loadable::Failed(error) => {
            let error = error.clone();
            if let Some(album) = &preview {
                album_hero(app, ui, album, &page.tracks, None);
                album_loading_actions(app, ui, album);
            } else {
                ui.add_space(40.0);
            }
            if !app.network_reachable
                || error.contains("network error")
                || error.contains("Network connection error")
            {
                widgets::empty_state(
                    ui,
                    &app.palette,
                    Icon::WifiOff,
                    &gettext(app.locale, "You're offline"),
                    &gettext(
                        app.locale,
                        "Spotifast will reconnect automatically when your connection returns.",
                    ),
                );
            } else {
                widgets::error_row(ui, app, &error, Some(Page::Album(id.to_string())));
            }
        }
    }
    app.album_pages.insert(id.to_string(), page);
}

fn playlist_loading_hero(app: &mut App, ui: &mut egui::Ui, playlist: &Playlist) {
    let images = hero_images(&playlist.images, None, false, HeroArt::of(app));
    let mut byline = vec![(owner_name(app, playlist).to_string(), None)];
    let count = playlist.track_total();
    if count > 0 {
        byline.push((song_count(app.locale, count), None));
    }
    playlist_hero(app, ui, playlist, images, byline, playlist.collaborative);
}

/// What a playlist's header calls it, as Spotify's own app does.
fn playlist_kind(locale: Locale, playlist: &Playlist, collaborative: bool) -> Cow<'static, str> {
    if collaborative {
        gettext(locale, "Collaborative Playlist")
    } else if playlist.public == Some(true) || playlist.owned_by_spotify() {
        // Spotify's own lists say "private" only of where they show on the
        // listener's profile, and saving one can flip that; the official
        // app calls them public either way.
        gettext(locale, "Public Playlist")
    } else if playlist.public == Some(false) {
        gettext(locale, "Private Playlist")
    } else {
        gettext(locale, "Playlist")
    }
}

fn playlist_hero<'a>(
    app: &mut App,
    ui: &mut egui::Ui,
    playlist: &'a Playlist,
    images: HeroImages<'a>,
    byline: Vec<(String, Option<Page>)>,
    collaborative: bool,
) {
    // The slot always shows: the official app draws the placeholder circle
    // as soon as the page opens, before (and instead of) a picture.
    let avatar = Some(
        match playlist
            .owner
            .id
            .as_deref()
            .and_then(|id| app.user_images.get(id))
            .and_then(|image| image.as_deref())
        {
            Some(url) => Avatar::Url(url.to_string()),
            None => Avatar::Placeholder,
        },
    );
    hero(
        app,
        ui,
        Hero {
            images,
            album_uri: None,
            liked: false,
            kind: playlist_kind(app.locale, playlist, collaborative),
            title: &playlist.name,
            description: playlist.description.clone(),
            byline,
            byline_tooltip: None,
            avatar,
            round: false,
        },
    );
}

fn playlist_loading_actions(
    app: &mut App,
    ui: &mut egui::Ui,
    playlist: &Playlist,
    filter: &mut String,
) {
    let owned = app
        .user_id()
        .is_some_and(|user_id| playlist.owned_by(user_id));
    let saved = app.is_saved(&playlist.uri).unwrap_or(false);
    disabled_actions_row(
        app,
        ui,
        playlist_actions(app.locale, playlist, owned, saved, None, None),
        Some(filter),
    );
}

fn album_loading_actions(app: &mut App, ui: &mut egui::Ui, album: &Album) {
    let saved = app.is_saved(&album.uri).unwrap_or(false);
    disabled_actions_row(app, ui, album_actions(app.locale, album, saved, None), None);
}

fn playlist_actions<'a>(
    locale: Locale,
    playlist: &'a Playlist,
    owned: bool,
    saved: bool,
    view: Option<Arc<[String]>>,
    reload: Option<(Page, bool)>,
) -> Actions<'a> {
    Actions {
        play_uri: Some(playlist.uri.clone()),
        view,
        saved: (!owned).then(|| (playlist.uri.clone(), saved)),
        saved_icons: (Icon::CirclePlus, Icon::CircleCheck),
        saved_tooltips: (
            gettext(locale, "Add to Your Library"),
            gettext(locale, "Remove from Your Library"),
        ),
        owned_playlist: owned.then(|| playlist.clone()),
        reload,
        name: &playlist.name,
        save_radio: None,
        plays_shown_rows: false,
        view_loading: false,
    }
}

fn album_actions<'a>(
    locale: Locale,
    album: &'a Album,
    saved: bool,
    view: Option<Arc<[String]>>,
) -> Actions<'a> {
    Actions {
        play_uri: Some(album.uri.clone()),
        view,
        saved: Some((album.uri.clone(), saved)),
        saved_icons: (Icon::CirclePlus, Icon::CircleCheck),
        saved_tooltips: (
            gettext(locale, "Save to Your Library"),
            gettext(locale, "Remove from Your Library"),
        ),
        owned_playlist: None,
        reload: None,
        name: &album.name,
        save_radio: None,
        plays_shown_rows: false,
        view_loading: false,
    }
}

pub(super) fn disabled_actions_row(
    app: &mut App,
    ui: &mut egui::Ui,
    actions: Actions<'_>,
    filter: Option<&mut String>,
) {
    ui.add_enabled_ui(false, |ui| actions_row(app, ui, actions, filter));
}

fn album_hero(
    app: &mut App,
    ui: &mut egui::Ui,
    album: &Album,
    tracks: &PagedList<crate::api::models::Track>,
    preview: Option<&Album>,
) {
    let mut byline: Vec<(String, Option<Page>)> = album
        .artists
        .iter()
        .map(|artist| (artist.name.clone(), artist.id.clone().map(Page::Artist)))
        .collect();
    let mut byline_tooltip = None;
    if let Some(year) = album.year() {
        // Populate tooltip: If we know the full release
        // date, YYYY-MM-DD (10 chars/bytes), show formatted date,
        // otherwise just show year.
        let date = album
            .release_date
            .as_deref()
            .filter(|date| date.len() >= 10)
            .unwrap_or(year);
        byline_tooltip = Some((byline.len(), util::format_date(app.locale, date)));
        byline.push((year.to_string(), None));
    }
    let count = album.total_tracks.unwrap_or(tracks.items.len() as u32);
    let duration: u64 = tracks
        .items
        .iter()
        .map(|track| track.duration_ms as u64)
        .sum();
    let count_text = if tracks.is_complete() {
        songs_and_duration(app.locale, count, duration)
    } else {
        song_count(app.locale, count)
    };
    byline.push((count_text, None));
    let images = hero_images(
        &album.images,
        preview.map(|album| album.images.as_slice()),
        true,
        HeroArt::of(app),
    );
    hero(
        app,
        ui,
        Hero {
            images,
            album_uri: Some(&album.uri),
            liked: false,
            kind: app.album_kind_label(album),
            title: &album.name,
            description: None,
            byline,
            byline_tooltip,
            avatar: None,
            round: false,
        },
    );
}

pub(super) fn liked_row(saved: &crate::api::models::SavedTrack) -> TableItem {
    (
        PlayableItem::Track(saved.track.clone()),
        saved.added_at.clone(),
        None,
    )
}

/// Liked Songs' rows and where each one shows in the list: the songs from the
/// top, then the pages further down that were scrolled to.
fn liked_rows(app: &mut App) -> (Arc<Vec<TableItem>>, Arc<Vec<usize>>) {
    let page = Page::LikedSongs;
    let revision = app.library.liked.revision;
    let names = app.user_names_revision;
    if let Some(items) = table_items_hit(app, &page, revision, revision, names)
        && let Some(positions) = app.table_rows[&page].playlist_positions.clone()
    {
        return (items, positions);
    }
    if let Some(rows) = extend_liked_rows(app, revision, names) {
        return rows;
    }
    let liked = &app.library.liked;
    let from_top = liked.items.len();
    let rows = liked.loaded().map(liked_row).collect();
    let positions: Arc<Vec<usize>> = Arc::new(
        (0..from_top)
            .chain(liked.windows.iter().flat_map(|(start, items)| {
                let start = *start as usize;
                start..start + items.len()
            }))
            .collect(),
    );
    let items = remember_table_items(app, page.clone(), revision, revision, names, rows);
    if let Some(cached) = app.table_rows.get_mut(&page) {
        cached.playlist_positions = Some(Arc::clone(&positions));
        cached.playlist_raw_count = from_top;
    }
    (items, positions)
}

/// The rows of Liked Songs that are loaded, and the place each has in it.
type LikedRows = (Arc<Vec<TableItem>>, Arc<Vec<usize>>);

/// A page that only adds songs after the ones from the top adds their rows to
/// the cached rows, rather than every row being made again for each page.
fn extend_liked_rows(app: &mut App, revision: u64, names: u64) -> Option<LikedRows> {
    let cached = app.table_rows.get(&Page::LikedSongs)?;
    if cached.user_names_revision != names || !app.liked_view_extends(cached.items_revision) {
        return None;
    }
    let held = cached.playlist_raw_count;
    let from_top = app.library.liked.items.len();
    let rows: Vec<TableItem> = app
        .library
        .liked
        .items
        .get(held..)?
        .iter()
        .map(liked_row)
        .collect();
    let cached = app.table_rows.get_mut(&Page::LikedSongs)?;
    let positions = cached.playlist_positions.as_mut()?;
    Arc::make_mut(positions).splice(held..held, held..from_top);
    let positions = Arc::clone(positions);
    Arc::make_mut(&mut cached.items).splice(held..held, rows);
    cached.playlist_raw_count = from_top;
    cached.generation = revision;
    cached.items_revision = revision;
    let items = Arc::clone(&cached.items);
    app.retain_table_rows(&Page::LikedSongs);
    Some((items, positions))
}

pub fn liked(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let (items, positions) = liked_rows(app);
    if items.is_empty() && !app.network_reachable {
        widgets::empty_state(
            ui,
            &palette,
            Icon::WifiOff,
            &gettext(app.locale, "You're offline"),
            &gettext(
                app.locale,
                "Spotifast will reconnect automatically when your connection returns.",
            ),
        );
        return;
    }
    let total = app.library.liked.total.unwrap_or(items.len() as u32);
    let user = app
        .user
        .as_ref()
        .map(|user| user.name().to_string())
        .unwrap_or_default();
    let locale = app.locale;
    let count_text = if app.library.liked.is_complete() {
        songs_and_duration(locale, total, total_duration(&items))
    } else {
        song_count(locale, total)
    };
    let liked_title = gettext(locale, "Liked Songs");
    hero(
        app,
        ui,
        Hero {
            images: HeroImages::default(),
            album_uri: None,
            liked: true,
            kind: gettext(locale, "Playlist"),
            title: &liked_title,
            description: None,
            byline: vec![(user, None), (count_text, None)],
            byline_tooltip: None,
            avatar: None,
            round: false,
        },
    );
    let collection_uri = app
        .user
        .as_ref()
        .map(|user| crate::link::liked_songs_uri(&user.id));
    let filter_id = egui::Id::unique("liked-filter");
    let mut filter = ui
        .data(|data| data.get_temp::<String>(filter_id))
        .unwrap_or_default();
    let needle = filter.trim().to_lowercase();
    let sort = app.table_sorts.get(&Page::LikedSongs).copied();
    let table_view = prepare_table_view(
        ui,
        app,
        &Page::LikedSongs,
        &items,
        ViewOptions {
            needle: &needle,
            sort,
            plays_shown_rows: false,
        },
        app.library.liked.revision,
    );
    let liked_view = table_view.view_uris.as_ref().map(Arc::clone);
    let actions = Actions {
        play_uri: collection_uri.clone(),
        view: liked_view,
        saved: None,
        saved_icons: (Icon::Heart, Icon::HeartFilled),
        saved_tooltips: Default::default(),
        owned_playlist: None,
        reload: None,
        name: &liked_title,
        save_radio: None,
        plays_shown_rows: false,
        view_loading: false,
    };
    if !app.network_reachable {
        disabled_actions_row(app, ui, actions, Some(&mut filter));
    } else {
        actions_row(app, ui, actions, Some(&mut filter));
    }
    ui.data_mut(|data| data.insert_temp(filter_id, filter.clone()));
    let uris: Arc<[String]> = items
        .iter()
        .map(|(item, _, _)| item.uri().to_string())
        .collect::<Vec<_>>()
        .into();
    let context = match collection_uri {
        Some(uri) => RowContext::Context {
            uri,
            editable_playlist: None,
        },
        None => RowContext::Uris(uris),
    };
    let loading = app.library.liked.loading;
    let error = app.library.liked.error.clone();
    let from_top = app.library.liked.items.len();
    // The rows a whole list ends at, should Spotify have left some out of
    // its count.
    let slots = if app.library.liked.is_complete() {
        from_top as u32
    } else {
        total
    };
    let can_load_more = app.library.liked.can_load_more();
    let _ = &palette;
    table(
        app,
        ui,
        Table {
            items: &items,
            row_offset: 0,
            pagination: app.library.liked.total.map(|_| TablePagination {
                total: slots,
                loaded_count: from_top,
                positions: Some(&positions),
            }),
            context,
            editable_playlist_name: None,
            show_album: true,
            show_cover: true,
            show_added: true,
            show_added_by: false,
            show_plays: false,
            page: Page::LikedSongs,
            loading,
            error: error.as_deref(),
            can_load_more,
            filter: &filter,
            items_revision: app.library.liked.revision,
            plays_shown_rows: false,
            can_hide: false,
        },
    );
}

/// `1,234 songs` in a playlist, album or Liked Songs byline.
fn song_count(locale: Locale, count: u32) -> String {
    ngettext(
        locale,
        // Translators: {count} is a number of songs.
        "{count} song",
        "{count} songs",
        count,
    )
    .replace("{count}", &util::format_count(count as u64))
}

/// `1,845,680 saves`, from the follower count Spotify's playlist view gives.
fn saves_text(locale: Locale, total: u64) -> String {
    ngettext(
        locale,
        // Translators: {count} is the number of people who saved a playlist.
        "{count} save",
        "{count} saves",
        u32::try_from(total).unwrap_or(u32::MAX),
    )
    .replace("{count}", &util::format_count(total))
}

/// `1,234 songs, 2 hr 13 min` once the whole list is known.
pub(crate) fn songs_and_duration(locale: Locale, count: u32, duration_ms: u64) -> String {
    ngettext(
        locale,
        // Translators: {count} is a number of songs and {duration} their total
        // length, such as "2 hr 13 min".
        "{count} song, {duration}",
        "{count} songs, {duration}",
        count,
    )
    .replace("{count}", &util::format_count(count as u64))
    .replace("{duration}", &util::format_total_ms(locale, duration_ms))
}

/// The account Spotify's own playlists belong to, and the adder id it
/// stamps on the songs it chose itself.
const SPOTIFY_USER: &str = "spotify";

fn spotify_owned(owner_id: Option<&str>) -> bool {
    owner_id == Some(SPOTIFY_USER)
}

/// The owner's name for a playlist's byline. A header read over the
/// streaming session carries only the owner's id, so the name the profile
/// lookup found stands in before the id does.
fn owner_name<'a>(app: &'a App, playlist: &'a Playlist) -> &'a str {
    playlist
        .owner
        .display_name
        .as_deref()
        .or_else(|| {
            let id = playlist.owner.id.as_deref()?;
            app.user_names.get(id)?.as_deref()
        })
        .unwrap_or_else(|| playlist.owner_name())
}

/// Who besides the owner added songs to a playlist, from the adders seen
/// so far.
///
/// Spotify's own playlists carry adder ids of their machinery, so for a
/// playlist Spotify owns nobody counts, except in a Blend. Spotify owns a
/// Blend too, but its songs are added by the people it blends. A Blend is
/// recognised by the listener being among those adders alongside someone
/// else: Spotify's mixes are made for the listener, never by them. Spotify
/// itself stays out of a Blend's list, as the owner it already is.
fn other_adders<'a>(
    owner_id: Option<&str>,
    contributors: &'a std::collections::BTreeSet<String>,
    listener: &str,
) -> Vec<&'a str> {
    let others = contributors
        .iter()
        .map(String::as_str)
        .filter(|id| !id.is_empty() && Some(*id) != owner_id);
    if !spotify_owned(owner_id) {
        return others.collect();
    }
    let blended = !listener.is_empty()
        && contributors.contains(listener)
        && contributors
            .iter()
            .any(|id| !id.is_empty() && id != listener && id != SPOTIFY_USER);
    if blended {
        others.collect()
    } else {
        Vec::new()
    }
}

/// Who else made a playlist together with its owner: by name when there
/// are one or two known names, by count otherwise.
fn contributors_text(locale: Locale, named: &[String], others: usize) -> String {
    match named {
        [name] if others == 1 => {
            // Translators: {name} is the name of someone who added songs to the playlist.
            gettext(locale, "with {name}").replace("{name}", name)
        }
        [first, second] if others == 2 => {
            // Translators: {first} and {second} are names of people who added songs.
            gettext(locale, "with {first} and {second}")
                .replace("{first}", first)
                .replace("{second}", second)
        }
        _ => ngettext(
            locale,
            // Translators: {count} is how many other people added songs to the playlist.
            "and {count} other",
            "and {count} others",
            u32::try_from(others).unwrap_or(u32::MAX),
        )
        .replace("{count}", &others.to_string()),
    }
}

#[allow(dead_code)]
fn playlist_dialog(app: &mut App, playlist: &Playlist) {
    app.actions.push(Action::ShowDialog(Dialog::EditPlaylist {
        cover: Default::default(),
        id: playlist.id.clone(),
        name: playlist.name.clone(),
        description: playlist.description.clone().unwrap_or_default(),
        public: playlist.public,
    }));
}

#[allow(dead_code)]
fn rect_after(ui: &egui::Ui, height: f32) -> Rect {
    let cursor = ui.cursor();
    Rect::from_min_size(
        pos2(cursor.left(), cursor.top()),
        vec2(ui.available_width(), height),
    )
}

#[allow(dead_code)]
fn palette_of(app: &App) -> Palette {
    app.palette
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::models::{Album, ArtistRef, Image, Track};
    use crate::model::PlaylistPage;

    /// A playlist's header calls it what Spotify's own app does: Spotify's
    /// own lists are public whether saved or not.
    #[test]
    fn a_playlist_is_called_what_spotify_calls_it() {
        let cases = [
            ("alice", Some(false), false, "Private Playlist"),
            ("alice", Some(true), false, "Public Playlist"),
            ("alice", None, false, "Playlist"),
            ("spotify", Some(false), false, "Public Playlist"),
            ("spotify", Some(true), false, "Public Playlist"),
            ("alice", Some(false), true, "Collaborative Playlist"),
        ];
        for (owner, public, collaborative, expected) in cases {
            let playlist = Playlist {
                owner: crate::api::models::Owner {
                    id: Some(owner.into()),
                    ..Default::default()
                },
                public,
                ..Default::default()
            };
            assert_eq!(
                playlist_kind(Locale::English, &playlist, collaborative),
                expected,
                "{owner}, {public:?}"
            );
        }
    }

    /// A 2x display: the hero asks for 640, a card for 300.
    const TEST_HERO_ART: HeroArt = HeroArt {
        hero: 640,
        card: 300,
    };

    fn adders(ids: &[&str]) -> std::collections::BTreeSet<String> {
        ids.iter().map(|id| (*id).to_string()).collect()
    }

    #[test]
    fn a_shared_playlist_counts_everyone_but_its_owner() {
        let seen = adders(&["ana", "bea", ""]);
        assert_eq!(other_adders(Some("ana"), &seen, "ana"), vec!["bea"]);
        assert_eq!(other_adders(Some("ana"), &seen, "carl"), vec!["bea"]);
        assert!(other_adders(Some("ana"), &adders(&["ana"]), "ana").is_empty());
    }

    /// A header read over the session names its owner only by id; once
    /// the profile lookup answers, the byline says who it is.
    #[test]
    fn the_byline_names_an_owner_the_lookup_found() {
        use crate::api::models::Owner;
        let mut app = test_app();
        let mut playlist = Playlist {
            owner: Owner {
                id: Some("alice-id".into()),
                ..Default::default()
            },
            ..Playlist::default()
        };
        assert_eq!(owner_name(&app, &playlist), "alice-id");
        app.set_user_name("alice-id".into(), Some("Alice".into()));
        assert_eq!(owner_name(&app, &playlist), "Alice");
        playlist.owner.display_name = Some("Alice Smith".into());
        assert_eq!(owner_name(&app, &playlist), "Alice Smith");
    }

    /// Hovering an album's year, shows the whole date it
    /// was released, or the year when Spotify knows no day.
    #[test]
    fn an_albums_year_shows_its_release_date_on_hover() {
        fn texts(shape: &egui::epaint::Shape, found: &mut Vec<(String, egui::Pos2)>) {
            match shape {
                egui::epaint::Shape::Text(text) => found.push((
                    text.galley.text().to_string(),
                    text.pos + text.galley.rect.center().to_vec2(),
                )),
                egui::epaint::Shape::Vec(shapes) => {
                    shapes.iter().for_each(|shape| texts(shape, found));
                }
                _ => {}
            }
        }

        /// The text on screen while the pointer rests on the year.
        fn hovering_the_year(release_date: &str) -> Vec<String> {
            let mut app = test_app();
            let single = Album {
                name: "Lead Single".into(),
                uri: "spotify:album:single".into(),
                album_type: Some("single".into()),
                release_date: Some(release_date.into()),
                artists: vec![ArtistRef {
                    name: "Artist".into(),
                    ..Default::default()
                }],
                ..Album::default()
            };
            let tracks = PagedList::default();
            let ctx = egui::Context::default();
            theme::install(&ctx);
            ctx.global_style_mut(|style| style.interaction.tooltip_delay = 0.0);
            let mut time = 0.0;
            let mut draw = |app: &mut App, events: Vec<egui::Event>| {
                time += 1.0;
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(
                            egui::Pos2::ZERO,
                            vec2(1000.0, 600.0),
                        )),
                        time: Some(time),
                        events,
                        ..Default::default()
                    },
                    |ui| album_hero(app, ui, &single, &tracks, None),
                );
                output.textures_delta.clear();
                let mut found = Vec::new();
                output
                    .shapes
                    .iter()
                    .for_each(|clipped| texts(&clipped.shape, &mut found));
                found
            };
            let year = draw(&mut app, Vec::new())
                .into_iter()
                .find_map(|(text, pos)| (text == "2026").then_some(pos))
                .expect("the byline shows the year");
            for _ in 0..3 {
                draw(&mut app, vec![egui::Event::PointerMoved(year)]);
            }
            let shown = draw(&mut app, vec![egui::Event::PointerMoved(year)]);
            app.backend.shutdown();
            shown.into_iter().map(|(text, _)| text).collect()
        }

        let shown = hovering_the_year("2026-10-05");
        assert!(shown.iter().any(|text| text == "Oct 5, 2026"), "{shown:?}");
        // Known only to the month or the year: the tooltip gives the year.
        for date in ["2026-10", "2026"] {
            let shown = hovering_the_year(date);
            assert_eq!(
                shown.iter().filter(|text| *text == "2026").count(),
                2,
                "{date}: {shown:?}"
            );
        }
    }

    #[test]
    fn dragging_an_album_title_starts_an_album_drag() {
        fn title_center(shape: &egui::epaint::Shape, title: &str) -> Option<egui::Pos2> {
            match shape {
                egui::epaint::Shape::Text(text) if text.galley.text() == title => {
                    Some(text.pos + text.galley.rect.center().to_vec2())
                }
                egui::epaint::Shape::Vec(shapes) => {
                    shapes.iter().find_map(|shape| title_center(shape, title))
                }
                _ => None,
            }
        }

        let mut app = test_app();
        let album = Album {
            name: "Album title".into(),
            uri: "spotify:album:album".into(),
            ..Default::default()
        };
        let tracks = PagedList::default();
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut time = 0.0;
        let mut draw = |events| {
            time += 1.0;
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1000.0, 600.0))),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| album_hero(&mut app, ui, &album, &tracks, None),
            );
            let title = output
                .shapes
                .iter()
                .find_map(|shape| title_center(&shape.shape, "Album title"));
            output.textures_delta.clear();
            title
        };
        let title = draw(Vec::new()).expect("the album title is visible");
        draw(vec![egui::Event::PointerMoved(title)]);
        draw(vec![egui::Event::PointerButton {
            pos: title,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        }]);
        draw(vec![egui::Event::PointerMoved(title + vec2(20.0, 0.0))]);
        assert!(
            egui::DragAndDrop::payload::<crate::model::DragAlbum>(&ctx)
                .is_some_and(|drag| drag.uri == album.uri),
            "dragging the title carries its album"
        );
        app.backend.shutdown();
    }

    /// A link in a playlist's description opens what it points to, and
    /// the text around it does nothing.
    #[test]
    fn a_link_in_the_description_opens_where_it_points() {
        fn find(shape: &egui::epaint::Shape, text: &str) -> Option<egui::epaint::TextShape> {
            match shape {
                egui::epaint::Shape::Text(shape) if shape.galley.text() == text => {
                    Some(shape.clone())
                }
                egui::epaint::Shape::Vec(shapes) => {
                    shapes.iter().find_map(|shape| find(shape, text))
                }
                _ => None,
            }
        }
        /// The links opened by clicking the description's character at
        /// `index`.
        fn clicking(index: usize) -> Vec<String> {
            let mut app = test_app();
            let ctx = egui::Context::default();
            theme::install(&ctx);
            let mut time = 0.0;
            let mut draw = |app: &mut App, events: Vec<egui::Event>| {
                time += 1.0 / 60.0;
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(
                            egui::Pos2::ZERO,
                            vec2(1000.0, 600.0),
                        )),
                        time: Some(time),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        let description = "Mood: <a href=spotify:playlist:pl1>Chill</a> vibes";
                        hero(
                            app,
                            ui,
                            Hero {
                                images: HeroImages::default(),
                                album_uri: None,
                                liked: false,
                                kind: Cow::Borrowed("Playlist"),
                                title: "Mix",
                                description: Some(description.into()),
                                byline: Vec::new(),
                                byline_tooltip: None,
                                avatar: None,
                                round: false,
                            },
                        );
                    },
                );
                output.textures_delta.clear();
                output.shapes
            };
            let shape = draw(&mut app, Vec::new())
                .iter()
                .find_map(|clipped| find(&clipped.shape, "Mood: Chill vibes"))
                .expect("the hero shows the description");
            let edge = |index: usize| {
                let cursor = egui::text::CCursor::new(index);
                shape.pos.x + shape.galley.pos_from_cursor(cursor).min.x
            };
            let pos = pos2(
                (edge(index) + edge(index + 1)) / 2.0,
                shape.pos.y + shape.galley.rect.center().y,
            );
            let press = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::default(),
            };
            draw(&mut app, vec![egui::Event::PointerMoved(pos)]);
            draw(&mut app, vec![press(true)]);
            draw(&mut app, vec![press(false)]);
            app.backend.shutdown();
            app.actions
                .iter()
                .filter_map(|action| match action {
                    Action::OpenLink(uri) => Some(uri.clone()),
                    _ => None,
                })
                .collect()
        }

        // "Mood: Chill vibes": the "i" of Chill, the "o" of Mood and the
        // "i" of vibes.
        assert_eq!(clicking(8), ["spotify:playlist:pl1"]);
        assert!(clicking(1).is_empty());
        assert!(clicking(13).is_empty());
    }

    #[test]
    fn saves_read_as_the_playlist_view_counts_them() {
        assert_eq!(saves_text(Locale::English, 1_845_680), "1,845,680 saves");
        assert_eq!(saves_text(Locale::English, 1), "1 save");
    }

    #[test]
    fn spotify_mixes_made_for_the_listener_have_no_other_adders() {
        // Discover Weekly and its siblings: adder ids of Spotify's machinery.
        let seen = adders(&["spotify", "machinery-a", "machinery-b"]);
        assert!(other_adders(Some("spotify"), &seen, "sam").is_empty());
        // Even a mix that named the listener as its adder is still theirs alone.
        let solo = adders(&["spotify", "sam"]);
        assert!(other_adders(Some("spotify"), &solo, "sam").is_empty());
        // Without a known listener nothing can be told apart.
        assert!(other_adders(Some("spotify"), &adders(&["ana", "bea"]), "").is_empty());
    }

    #[test]
    fn a_blend_counts_the_people_it_blends() {
        let seen = adders(&["spotify", "sam", "kasia", ""]);
        assert_eq!(
            other_adders(Some("spotify"), &seen, "sam"),
            vec!["kasia", "sam"]
        );
        // Spotify's own picks need not have loaded yet.
        let people = adders(&["sam", "kasia"]);
        assert_eq!(
            other_adders(Some("spotify"), &people, "kasia"),
            vec!["kasia", "sam"]
        );
    }

    #[test]
    fn hero_images_keep_the_previous_art_until_the_new_cover_is_ready() {
        let image = |url: &str, width| Image {
            url: url.into(),
            width: Some(width),
            height: Some(width),
        };
        let current = vec![image("current-large", 640), image("current-small", 64)];
        let preview = vec![image("preview-large", 640), image("preview-small", 64)];
        let ctx = egui::Context::default();
        let loading = Loadable::Loading;
        let loading_preview =
            super::super::loading_preview(&ctx, "collection", &loading, || Some(preview.clone()));
        assert_eq!(
            loading_preview.as_deref().map(Vec::as_slice),
            Some(preview.as_slice())
        );

        let loaded = Loadable::Loaded(current.clone());
        let retained = super::super::loading_preview(&ctx, "collection", &loaded, || {
            panic!("loaded pages must not scan known metadata")
        });
        assert!(Arc::ptr_eq(
            loading_preview.as_ref().unwrap(),
            retained.as_ref().unwrap()
        ));
        let images = hero_images(
            loaded.get().unwrap(),
            retained.as_deref().map(Vec::as_slice),
            false,
            TEST_HERO_ART,
        );
        assert_eq!(images.image, Some("current-large"));
        assert_eq!(images.previous, Some("preview-large"));
        assert_eq!(images.thumbnail, Some("preview-small"));
        assert!(
            super::super::loading_preview(&ctx, "other", &loaded, || None).is_none(),
            "another page must not inherit the retained cover"
        );

        let images = hero_images(&current, Some(&current), false, TEST_HERO_ART);
        assert_eq!(images.previous, None, "the same cover is not loaded twice");

        let with_grid_art = vec![
            image("current-large", 640),
            image("current-grid", 300),
            image("current-small", 64),
        ];
        let images = hero_images(&with_grid_art, None, false, TEST_HERO_ART);
        assert_eq!(images.image, Some("current-large"));
        assert_eq!(images.previous, Some("current-grid"));
        assert_eq!(images.thumbnail, Some("current-small"));

        // At 100% the hero's 212 points and a card's 148 both fit the 300
        // pixel rendition, so the page shows the card's own cover at once.
        let one_x = HeroArt {
            hero: 212,
            card: 148,
        };
        let images = hero_images(&with_grid_art, Some(&with_grid_art), false, one_x);
        assert_eq!(images.image, Some("current-grid"));
        assert_eq!(images.previous, None);

        let images = hero_images(&[], Some(&preview), false, TEST_HERO_ART);
        assert_eq!(images.image, None);
        assert_eq!(
            images.previous, None,
            "missing artwork keeps its placeholder"
        );
        assert_eq!(images.thumbnail, None);
    }

    #[test]
    fn finite_playlist_reserves_its_height_and_requests_the_visible_window() {
        let mut app = test_app();
        app.backend.set_offline(true);
        app.playlist_pages.insert(
            "finite".into(),
            PlaylistPage {
                playlist: Loadable::Loaded(Playlist {
                    id: "finite".into(),
                    name: "Finite".into(),
                    uri: "spotify:playlist:finite".into(),
                    tracks: Some(crate::api::models::TrackCount { total: 1000 }),
                    ..Default::default()
                }),
                items: PagedList {
                    items: make_large_tracks(50)
                        .into_iter()
                        .map(|(item, _, _)| crate::api::models::PlaylistItem {
                            item: Some(item),
                            ..Default::default()
                        })
                        .collect(),
                    total: Some(1000),
                    next_offset: Some(50),
                    loaded_once: true,
                    ..Default::default()
                },
                ..Default::default()
            },
        );
        let ctx = egui::Context::default();
        theme::install(&ctx);
        // The table's rows take their height from the look, which the app
        // applies before it draws a page.
        theme::apply(&ctx, &app.palette);
        let mut height = 0.0;
        for _ in 0..2 {
            let mut frame = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(900.0, 600.0))),
                    ..Default::default()
                },
                |ui| {
                    let output = egui::ScrollArea::vertical()
                        .vertical_scroll_offset(theme::ROW_HEIGHT * 720.0)
                        .show(ui, |ui| playlist(&mut app, ui, "finite"));
                    height = output.content_size.y;
                },
            );
            frame.textures_delta.clear();
        }
        assert!(
            height >= theme::ROW_HEIGHT * 1000.0,
            "full height: {height}"
        );
        assert!(app.actions.iter().any(|action| matches!(action,
            Action::LoadWindow { page: Page::Playlist(id), position } if id == "finite" && *position > 650 && *position < 750
        )), "a jump must request the distant rows, not the next sequential page");
    }

    /// A playlist or album page draws its songs in a table, where a song
    /// that cannot play fades in every cell, as it does in the song lists.
    #[test]
    fn a_table_fades_every_cell_of_a_song_that_cannot_play() {
        let mut app = test_app();
        app.backend.set_offline(true);
        let song = |name: &str, album: &str, is_playable| crate::api::models::PlaylistItem {
            item: Some(PlayableItem::Track(Track {
                uri: format!("spotify:track:{name}"),
                name: name.into(),
                duration_ms: 200_000,
                artists: vec![ArtistRef {
                    name: format!("{name} artist"),
                    ..Default::default()
                }],
                album: Some(Album {
                    id: album.into(),
                    name: album.into(),
                    ..Default::default()
                }),
                is_playable,
                ..Default::default()
            })),
            ..Default::default()
        };
        app.playlist_pages.insert(
            "fading".into(),
            PlaylistPage {
                playlist: Loadable::Loaded(Playlist {
                    id: "fading".into(),
                    name: "Fading".into(),
                    uri: "spotify:playlist:fading".into(),
                    tracks: Some(crate::api::models::TrackCount { total: 2 }),
                    ..Default::default()
                }),
                items: PagedList {
                    items: vec![
                        song("Kept", "Shown", None),
                        song("Gone", "Faded", Some(false)),
                    ],
                    total: Some(2),
                    loaded_once: true,
                    ..Default::default()
                },
                ..Default::default()
            },
        );
        let ctx = egui::Context::default();
        theme::install(&ctx);
        theme::apply(&ctx, &app.palette);
        let mut shapes = Vec::new();
        for _ in 0..2 {
            let mut frame = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(900.0, 800.0))),
                    events: vec![egui::Event::PointerGone],
                    ..Default::default()
                },
                |ui| {
                    egui::ScrollArea::vertical()
                        .animated(false)
                        .show(ui, |ui| playlist(&mut app, ui, "fading"));
                },
            );
            frame.textures_delta.clear();
            shapes = frame.shapes;
        }
        // The strongest alpha each piece of text is drawn with.
        let strengths = shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::epaint::Shape::Text(text) => {
                    let alpha = text
                        .galley
                        .rows
                        .iter()
                        .flat_map(|placed| placed.row.visuals.mesh.vertices.iter())
                        .map(|vertex| match vertex.color {
                            egui::Color32::PLACEHOLDER => {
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
            .collect::<std::collections::BTreeMap<_, _>>();
        for (shown, faded) in [
            ("Kept", "Gone"),
            ("Kept artist", "Gone artist"),
            ("Shown", "Faded"),
        ] {
            let (Some(&before), Some(&after)) = (strengths.get(shown), strengths.get(faded)) else {
                panic!("{shown} and {faded} are drawn: {strengths:?}");
            };
            assert!(
                f32::from(after) <= f32::from(before) * widgets::UNAVAILABLE_ROW_OPACITY + 1.0,
                "{faded} fades with its row: {before} -> {after}"
            );
        }
    }

    /// A playlist with hidden songs plays the rows on screen, so each row
    /// looks up its place in that list. An empty slot and a song without a
    /// URI both show as Unavailable and play nothing; the rows below them
    /// must still play their own song, the last one without running off
    /// the list (#1041).
    #[test]
    fn rows_below_unavailable_entries_play_their_own_song() {
        let mut app = test_app();
        let songs = make_large_tracks(3);
        app.hidden_songs.insert(
            "spotify:playlist:hiding".into(),
            std::iter::once(songs[0].0.uri().to_string()).collect(),
        );
        let entries = [None, Some(PlayableItem::Track(Track::default()))]
            .into_iter()
            .chain(songs.into_iter().map(|(item, _, _)| Some(item)))
            .map(|item| crate::api::models::PlaylistItem {
                item,
                ..Default::default()
            })
            .collect();
        app.playlist_pages.insert(
            "hiding".into(),
            PlaylistPage {
                playlist: Loadable::Loaded(Playlist {
                    id: "hiding".into(),
                    name: "Hiding".into(),
                    uri: "spotify:playlist:hiding".into(),
                    tracks: Some(crate::api::models::TrackCount { total: 5 }),
                    ..Default::default()
                }),
                items: PagedList {
                    items: entries,
                    total: Some(5),
                    loaded_once: true,
                    ..Default::default()
                },
                ..Default::default()
            },
        );
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        theme::install(&ctx);
        let frame = |app: &mut App, events| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(900.0, 1000.0))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::ScrollArea::vertical()
                        .animated(false)
                        .show(ui, |ui| playlist(app, ui, "hiding"));
                },
            );
            output.textures_delta.clear();
            output.platform_output.accesskit_update.unwrap()
        };
        frame(&mut app, vec![]);
        let tree = frame(&mut app, vec![]);
        let last = tree
            .nodes
            .iter()
            .find(|(_, node)| {
                node.label().is_some_and(|label| {
                    label.starts_with("Play Nested metadata song 2 with a longer title,")
                })
            })
            .expect("the last song's row")
            .0;
        app.actions.clear();
        frame(
            &mut app,
            vec![egui::Event::AccessKitActionRequest(
                egui::accesskit::ActionRequest {
                    action: egui::accesskit::Action::Click,
                    target_tree: egui::accesskit::TreeId::ROOT,
                    target_node: last,
                    data: None,
                },
            )],
        );
        let (uris, index) = app
            .actions
            .iter()
            .find_map(|action| match action {
                Action::PlayFromRow {
                    context: RowContext::View { uris, .. },
                    index,
                    ..
                } => Some((Arc::clone(uris), *index)),
                _ => None,
            })
            .expect("the click plays the shown rows");
        assert_eq!(
            uris.get(index as usize).map(String::as_str),
            Some("spotify:track:large-2"),
            "the played index must point at the clicked song"
        );
    }

    /// While Spotify limits requests the header does not come, but the songs
    /// saved on disk are known: they show, and play as the list shown, and
    /// nothing about them can be edited (#1075).
    #[test]
    fn saved_rows_show_while_spotify_has_not_confirmed_the_playlist() {
        for playlist_state in [
            Loadable::Loading,
            Loadable::Failed("Spotify is limiting requests".into()),
        ] {
            let mut app = test_app();
            app.backend.set_offline(true);
            app.network_reachable = true;
            let items = make_large_tracks(3)
                .into_iter()
                .map(|(item, _, _)| crate::api::models::PlaylistItem {
                    item: Some(item),
                    ..Default::default()
                })
                .collect();
            app.playlist_pages.insert(
                "waiting".into(),
                PlaylistPage {
                    generation: 3,
                    playlist: playlist_state,
                    pending_cache: Some(crate::model::PlaylistCache {
                        snapshot: "saved".into(),
                        items,
                        total: 60,
                        next_offset: Some(3),
                        appendable: true,
                    }),
                    ..Default::default()
                },
            );
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            theme::install(&ctx);
            let frame = |app: &mut App, events| {
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(
                            egui::Pos2::ZERO,
                            vec2(900.0, 1000.0),
                        )),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        egui::ScrollArea::vertical()
                            .animated(false)
                            .show(ui, |ui| playlist(app, ui, "waiting"));
                    },
                );
                output.textures_delta.clear();
                output.platform_output.accesskit_update.unwrap()
            };
            frame(&mut app, vec![]);
            let tree = frame(&mut app, vec![]);
            let last = tree
                .nodes
                .iter()
                .find(|(_, node)| {
                    node.label().is_some_and(|label| {
                        label.starts_with("Play Nested metadata song 2 with a longer title,")
                    })
                })
                .expect("the saved song's row")
                .0;
            assert!(
                !app.actions.iter().any(|action| matches!(
                    action,
                    Action::LoadMore(_) | Action::LoadWindow { .. }
                )),
                "saved rows ask for no page"
            );
            app.actions.clear();
            frame(
                &mut app,
                vec![egui::Event::AccessKitActionRequest(
                    egui::accesskit::ActionRequest {
                        action: egui::accesskit::Action::Click,
                        target_tree: egui::accesskit::TreeId::ROOT,
                        target_node: last,
                        data: None,
                    },
                )],
            );
            assert!(
                app.actions.iter().any(|action| matches!(
                    action,
                    Action::PlayFromRow {
                        context: RowContext::View {
                            uris,
                            context_uri,
                            editable_playlist: None,
                        },
                        index: 2,
                        ..
                    } if uris.len() == 3 && context_uri == "spotify:playlist:waiting"
                )),
                "a row plays the songs shown"
            );
            let page = &app.playlist_pages["waiting"];
            assert!(page.pending_cache.is_some(), "still unconfirmed");
            assert!(page.items.items.is_empty());
        }
    }

    /// A playlist that grows while songs are hidden must remark the rows:
    /// the append extends the cached vec in place, so the marked copy can
    /// no longer be told apart by its Arc pointer alone (#1049).
    #[test]
    fn hidden_rows_follow_pages_that_extend_the_cached_rows() {
        let mut app = test_app();
        app.backend.set_offline(true);
        let songs = make_large_tracks(100);
        app.hidden_songs.insert(
            "spotify:playlist:hiding".into(),
            std::iter::once(songs[0].0.uri().to_string()).collect(),
        );
        let playlist_item = |item: &TableItem| crate::api::models::PlaylistItem {
            item: Some(item.0.clone()),
            ..Default::default()
        };
        app.playlist_pages.insert(
            "hiding".into(),
            PlaylistPage {
                playlist: Loadable::Loaded(Playlist {
                    id: "hiding".into(),
                    name: "Hiding".into(),
                    uri: "spotify:playlist:hiding".into(),
                    tracks: Some(crate::api::models::TrackCount { total: 100 }),
                    ..Default::default()
                }),
                items: PagedList {
                    items: songs[..50].iter().map(playlist_item).collect(),
                    total: Some(100),
                    next_offset: Some(50),
                    loaded_once: true,
                    ..Default::default()
                },
                ..Default::default()
            },
        );
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        theme::install(&ctx);
        let frame = |app: &mut App, scroll: f32| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(900.0, 1000.0))),
                    ..Default::default()
                },
                |ui| {
                    egui::ScrollArea::vertical()
                        .animated(false)
                        .vertical_scroll_offset(scroll)
                        .show(ui, |ui| playlist(app, ui, "hiding"));
                },
            );
            output.textures_delta.clear();
            output.platform_output.accesskit_update.unwrap()
        };
        frame(&mut app, 0.0);
        frame(&mut app, 0.0);
        // The second page lands the way the backend delivers it: the
        // handler absorbs it into the page and flags the table cache for
        // an in-place append, which keeps the rows' Arc pointer.
        {
            let page = app.playlist_pages.get_mut("hiding").unwrap();
            page.items.absorb(
                50,
                crate::api::models::Page {
                    items: songs[50..].iter().map(playlist_item).collect(),
                    total: 100,
                    limit: 50,
                    offset: 50,
                    next: None,
                },
            );
            let revision = page.items.revision;
            app.table_rows
                .get_mut(&Page::Playlist("hiding".into()))
                .expect("the rendered table cache")
                .playlist_append_revision = Some(revision);
        }
        fn find_row<'t>(
            tree: &'t egui::accesskit::TreeUpdate,
            name: &str,
        ) -> Option<&'t egui::accesskit::Node> {
            tree.nodes
                .iter()
                .find(|(_, node)| {
                    node.label()
                        .is_some_and(|label| label.starts_with(&format!("Play {name},")))
                })
                .map(|(_, node)| node)
        }
        let tree = frame(&mut app, 0.0);
        let hidden = find_row(&tree, "Nested metadata song 0 with a longer title")
            .expect("the hidden song's row");
        assert!(hidden.is_disabled(), "a hidden song is an unplayable row");
        let tree = frame(&mut app, 100_000.0);
        assert!(
            find_row(&tree, "Nested metadata song 99 with a longer title").is_some(),
            "the last row is laid out after the second page loads"
        );

        // A sorted table draws every loaded row; it must see the appended
        // ones too.
        app.table_sorts.insert(
            Page::Playlist("hiding".into()),
            TableSort {
                column: SortColumn::Title,
                ascending: true,
            },
        );
        let tree = frame(&mut app, 100_000.0);
        assert!(
            find_row(&tree, "Nested metadata song 99 with a longer title").is_some(),
            "the last row is laid out in the sorted table"
        );
    }

    #[test]
    fn null_album_slots_are_not_sorted_playback_entries() {
        let items = vec![
            (PlayableItem::Track(Track::default()), None, None),
            (
                PlayableItem::Track(Track {
                    uri: "spotify:track:a".into(),
                    ..Default::default()
                }),
                None,
                None,
            ),
        ];
        assert_eq!(
            view_indices(
                &items,
                &HashMap::new(),
                "",
                Some(TableSort {
                    column: SortColumn::Title,
                    ascending: true
                })
            ),
            vec![1]
        );
    }

    #[test]
    fn finite_window_errors_offer_retry_without_changing_extent() {
        fn retry_position(shape: &egui::Shape) -> Option<egui::Pos2> {
            match shape {
                egui::Shape::Text(text) if text.galley.text() == "Retry" => {
                    Some(text.pos + text.galley.rect.center().to_vec2())
                }
                egui::Shape::Vec(shapes) => shapes.iter().find_map(retry_position),
                _ => None,
            }
        }
        let mut app = test_app();
        app.backend.set_offline(true);
        let page = Page::Playlist("retry".into());
        app.playlist_pages.insert(
            "retry".into(),
            PlaylistPage {
                generation: 7,
                items: PagedList {
                    items: vec![crate::api::models::PlaylistItem::default(); 50],
                    base_offset: 950,
                    total: Some(1000),
                    next_offset: None,
                    window_request: Some(900),
                    loaded_once: true,
                    error: Some("Offline".into()),
                    ..Default::default()
                },
                ..Default::default()
            },
        );
        // A failed read must wait for the user's Retry, not loop automatically.
        app.apply(Action::LoadMore(page), &egui::Context::default());
        assert!(app.backend.take_playlist_item_requests().is_empty());
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut draw = |ui: &mut egui::Ui| {
            egui::ScrollArea::vertical()
                .vertical_scroll_offset(1200.0)
                .show(ui, |ui| {
                    table(
                        &mut app,
                        ui,
                        Table {
                            items: &[],
                            row_offset: 0,
                            pagination: Some(TablePagination {
                                total: 1000,
                                loaded_count: 0,
                                positions: None,
                            }),
                            context: RowContext::Context {
                                uri: "spotify:playlist:retry".into(),
                                editable_playlist: None,
                            },
                            editable_playlist_name: None,
                            show_album: false,
                            show_cover: false,
                            show_added: false,
                            show_added_by: false,
                            show_plays: false,
                            page: Page::Playlist("retry".into()),
                            loading: false,
                            error: Some("Offline"),
                            can_load_more: true,
                            filter: "",
                            items_revision: 0,
                            plays_shown_rows: false,
                            can_hide: false,
                        },
                    )
                })
                .content_size
                .y
        };
        let mut height = 0.0;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            height = draw(ui);
        });
        let retry = output
            .shapes
            .iter()
            .find_map(|shape| retry_position(&shape.shape));
        output.textures_delta.clear();
        let pos = retry.expect("failed finite windows must expose Retry");
        let mut next_height = 0.0;
        let mut output = ctx.run_ui(
            egui::RawInput {
                events: vec![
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
                ],
                ..Default::default()
            },
            |ui| {
                next_height = draw(ui);
            },
        );
        output.textures_delta.clear();
        assert_eq!(height, next_height);
        let actions = std::mem::take(&mut app.actions);
        for action in actions {
            app.apply(action, &ctx);
        }
        assert_eq!(
            app.backend.take_playlist_item_requests(),
            [("retry".into(), 900, 7)],
            "Retry must request the failed backward window, even at the end of the playlist"
        );
        let list = &app.playlist_pages["retry"].items;
        assert_eq!(list.base_offset, 950);
        assert_eq!(list.items.len(), 50);
        assert_eq!(list.total, Some(1000));
        assert!(list.loading);
        app.backend.shutdown();
    }

    #[test]
    fn a_filter_with_no_loaded_matches_keeps_fetching() {
        let mut app = test_app();
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let items = make_large_tracks(1);
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            table(
                &mut app,
                ui,
                Table {
                    items: &items,
                    row_offset: 0,
                    pagination: None,
                    context: RowContext::Context {
                        uri: "spotify:playlist:filtered".into(),
                        editable_playlist: None,
                    },
                    editable_playlist_name: None,
                    show_album: false,
                    show_cover: false,
                    show_added: false,
                    show_added_by: false,
                    show_plays: false,
                    page: Page::Playlist("filtered".into()),
                    loading: false,
                    error: None,
                    can_load_more: true,
                    filter: "unmatched",
                    items_revision: 0,
                    plays_shown_rows: false,
                    can_hide: false,
                },
            )
        });
        output.textures_delta.clear();
        assert!(app.actions.iter().any(
            |action| matches!(action, Action::LoadMore(Page::Playlist(id)) if id == "filtered")
        ));
    }

    /// Songs as `(disc, track number)`, one row each, in that order.
    fn disc_tracks(songs: &[(u32, u32)]) -> Vec<TableItem> {
        songs
            .iter()
            .map(|&(disc, number)| {
                (
                    PlayableItem::Track(Track {
                        id: Some(format!("d{disc}t{number}")),
                        name: format!("Song {disc}.{number}"),
                        uri: format!("spotify:track:d{disc}t{number}"),
                        disc_number: Some(disc),
                        track_number: Some(number),
                        ..Default::default()
                    }),
                    None,
                    None,
                )
            })
            .collect()
    }

    #[test]
    fn each_disc_of_an_album_starts_where_its_first_song_is() {
        let items = disc_tracks(&[(1, 1), (1, 2), (1, 3), (2, 1), (2, 2), (3, 1)]);
        let all = |row: usize| (row < items.len()).then_some(row);
        assert_eq!(
            disc_headers(&items, items.len(), &all),
            vec![(0, 1), (3, 2), (5, 3)]
        );
        // One disc needs no heading.
        let single = disc_tracks(&[(1, 1), (1, 2)]);
        let all = |row: usize| (row < single.len()).then_some(row);
        assert!(disc_headers(&single, single.len(), &all).is_empty());
    }

    /// Two discs of 60 songs, as the album's 50-song windows deliver them.
    fn two_long_discs() -> Vec<TableItem> {
        let songs: Vec<(u32, u32)> = (1..=2)
            .flat_map(|disc| (1..=60).map(move |number| (disc, number)))
            .collect();
        disc_tracks(&songs)
    }

    /// Headings for the album's rows `start..end`, the only ones loaded.
    fn window_headers(album: &[TableItem], start: usize, end: usize) -> Vec<(usize, u32)> {
        let loaded = |row: usize| (start..end).contains(&row).then(|| row - start);
        disc_headers(&album[start..end], album.len(), &loaded)
    }

    #[test]
    fn a_disc_is_headed_only_where_its_first_song_has_loaded() {
        let album = two_long_discs();
        // The first window holds disc 1 alone: nothing says there is a second.
        assert!(window_headers(&album, 0, 50).is_empty());
        // Disc 2's songs show there are two discs, but neither where it starts
        // nor, with row 0 still loading, the first disc's number.
        assert!(window_headers(&album, 70, 120).is_empty());
        assert_eq!(window_headers(&album, 30, 80), vec![(60, 2)]);
    }

    #[test]
    fn numbering_that_runs_on_across_discs_still_heads_each_disc() {
        let items = disc_tracks(&[(1, 1), (1, 2), (1, 3), (2, 4), (2, 5)]);
        let all = |row: usize| (row < items.len()).then_some(row);
        assert_eq!(
            disc_headers(&items, items.len(), &all),
            vec![(0, 1), (3, 2)]
        );
    }

    /// A song with no disc number may be the first of the next disc, so the
    /// song after it is no evidence of where that disc starts.
    #[test]
    fn a_song_without_a_disc_number_does_not_place_a_heading() {
        let mut items = disc_tracks(&[(1, 1), (1, 2), (2, 2), (2, 3)]);
        if let (PlayableItem::Track(track), _, _) = &mut items[1] {
            track.disc_number = None;
        }
        let all = |row: usize| (row < items.len()).then_some(row);
        assert_eq!(disc_headers(&items, items.len(), &all), vec![(0, 1)]);
    }

    /// The window that reveals a second disc adds a heading above the songs
    /// on screen; the list scrolls by its height so they do not move.
    #[test]
    fn songs_on_screen_stay_put_when_a_window_reveals_a_second_disc() {
        fn texts(shape: &egui::epaint::Shape, found: &mut Vec<(String, f32)>) {
            match shape {
                egui::epaint::Shape::Text(text) => found.push((
                    text.galley.text().to_string(),
                    text.pos.y + text.galley.rect.center().y,
                )),
                egui::epaint::Shape::Vec(shapes) => {
                    shapes.iter().for_each(|shape| texts(shape, found));
                }
                _ => {}
            }
        }
        let album = two_long_discs();
        let mut app = test_app();
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let frame = |app: &mut App, loaded: usize, scroll: Option<f32>| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(900.0, 600.0))),
                    ..Default::default()
                },
                |ui| {
                    let mut area = egui::ScrollArea::vertical().animated(false);
                    if let Some(scroll) = scroll {
                        area = area.vertical_scroll_offset(scroll);
                    }
                    area.show(ui, |ui| {
                        table(
                            app,
                            ui,
                            Table {
                                items: &album[..loaded],
                                row_offset: 0,
                                pagination: Some(TablePagination {
                                    total: album.len() as u32,
                                    loaded_count: loaded,
                                    positions: None,
                                }),
                                context: RowContext::Context {
                                    uri: "spotify:album:long".into(),
                                    editable_playlist: None,
                                },
                                editable_playlist_name: None,
                                show_album: false,
                                show_cover: false,
                                show_added: false,
                                show_added_by: false,
                                show_plays: false,
                                page: Page::Album("long".into()),
                                loading: false,
                                error: None,
                                can_load_more: true,
                                filter: "",
                                items_revision: loaded as u64,
                                plays_shown_rows: false,
                                can_hide: false,
                            },
                        );
                    });
                },
            );
            output.textures_delta.clear();
            let mut found = Vec::new();
            output
                .shapes
                .iter()
                .for_each(|clipped| texts(&clipped.shape, &mut found));
            found
        };
        let at = |shown: &[(String, f32)], label: &str| {
            shown
                .iter()
                .find_map(|(text, y)| (text == label).then_some(*y))
                .unwrap_or_else(|| panic!("{label} is not drawn: {shown:?}"))
        };
        frame(&mut app, 50, Some(1200.0));
        let before = frame(&mut app, 50, None);
        assert!(!before.iter().any(|(text, _)| text == "Disc 1"));
        let anchor = before
            .iter()
            .find(|(text, y)| text.starts_with("Song 1.") && *y > 0.0)
            .map(|(text, _)| text.clone())
            .expect("a song is on screen");
        let mut after = Vec::new();
        for _ in 0..3 {
            after = frame(&mut app, 100, None);
        }
        assert_eq!(at(&after, &anchor), at(&before, &anchor), "{anchor} moved");
        app.backend.shutdown();
    }

    /// The window ends at the last song of disc 1, so the next slot is the
    /// heading of disc 2. Down from that song still reaches disc 2's first.
    #[test]
    fn arrow_down_crosses_a_disc_heading_at_the_edge_of_the_window() {
        fn texts(shape: &egui::epaint::Shape, found: &mut Vec<(String, f32)>) {
            match shape {
                egui::epaint::Shape::Text(text) => found.push((
                    text.galley.text().to_string(),
                    text.pos.y + text.galley.rect.center().y,
                )),
                egui::epaint::Shape::Vec(shapes) => {
                    shapes.iter().for_each(|shape| texts(shape, found));
                }
                _ => {}
            }
        }
        let items = disc_tracks(&[(1, 1), (1, 2), (1, 3), (2, 1), (2, 2), (2, 3)]);
        let page = Page::Album("edge".into());
        let mut app = test_app();
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let frame = |app: &mut App, height: f32, events: Vec<egui::Event>| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(900.0, height))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::ScrollArea::vertical().animated(false).show(ui, |ui| {
                        table(
                            app,
                            ui,
                            Table {
                                items: &items,
                                row_offset: 0,
                                pagination: Some(TablePagination {
                                    total: items.len() as u32,
                                    loaded_count: items.len(),
                                    positions: None,
                                }),
                                context: RowContext::Context {
                                    uri: "spotify:album:edge".into(),
                                    editable_playlist: None,
                                },
                                editable_playlist_name: None,
                                show_album: false,
                                show_cover: false,
                                show_added: false,
                                show_added_by: false,
                                show_plays: false,
                                page: Page::Album("edge".into()),
                                loading: false,
                                error: None,
                                can_load_more: false,
                                filter: "",
                                items_revision: 1,
                                plays_shown_rows: false,
                                can_hide: false,
                            },
                        );
                    });
                },
            );
            output.textures_delta.clear();
            let mut found = Vec::new();
            output
                .shapes
                .iter()
                .for_each(|clipped| texts(&clipped.shape, &mut found));
            found
        };
        let at = |shown: &[(String, f32)], label: &str| {
            shown
                .iter()
                .find_map(|(text, y)| (text == label).then_some(*y))
                .unwrap_or_else(|| panic!("{label} is not drawn: {shown:?}"))
        };
        frame(&mut app, 2000.0, Vec::new());
        let tall = frame(&mut app, 2000.0, Vec::new());
        // Headings sit centred in their slot, four slots apart.
        let row = (at(&tall, "Disc 2") - at(&tall, "Disc 1")) / 4.0;
        let height = at(&tall, "Disc 1") - row / 2.0 + 4.0 * row;
        frame(&mut app, height, Vec::new());
        let shown = frame(&mut app, height, Vec::new());
        assert!(
            !shown.iter().any(|(text, _)| text == "Song 2.1"),
            "{shown:?}"
        );
        let song = pos2(300.0, at(&shown, "Song 1.3"));
        let press = |pressed| egui::Event::PointerButton {
            pos: song,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        frame(&mut app, height, vec![egui::Event::PointerMoved(song)]);
        frame(&mut app, height, vec![press(true)]);
        frame(&mut app, height, vec![press(false)]);
        let picked = |app: &App| -> Vec<usize> {
            app.picked_rows(&page)
                .map(|rows| rows.iter().copied().collect())
                .unwrap_or_default()
        };
        assert_eq!(picked(&app), [2]);
        let down = egui::Event::Key {
            key: egui::Key::ArrowDown,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        };
        // Each press lands the focus on the next song, built or scrolled
        // to, so the next press goes on from there.
        for want in 3..=5 {
            frame(&mut app, height, vec![down.clone()]);
            for _ in 0..3 {
                frame(&mut app, height, Vec::new());
            }
            assert_eq!(picked(&app), [want], "Down from row {}", want - 1);
        }
        app.backend.shutdown();
    }

    /// Draws `items` as `page` and returns each text with its height on screen.
    fn drawn_table(page: Page, items: &[TableItem]) -> Vec<(String, f32)> {
        fn texts(shape: &egui::epaint::Shape, found: &mut Vec<(String, f32)>) {
            match shape {
                egui::epaint::Shape::Text(text) => found.push((
                    text.galley.text().to_string(),
                    text.pos.y + text.galley.rect.center().y,
                )),
                egui::epaint::Shape::Vec(shapes) => {
                    shapes.iter().for_each(|shape| texts(shape, found));
                }
                _ => {}
            }
        }
        let mut app = test_app();
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut found = Vec::new();
        for _ in 0..2 {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(900.0, 800.0))),
                    ..Default::default()
                },
                |ui| {
                    table(
                        &mut app,
                        ui,
                        Table {
                            items,
                            row_offset: 0,
                            pagination: Some(TablePagination {
                                total: items.len() as u32,
                                loaded_count: items.len(),
                                positions: None,
                            }),
                            context: RowContext::Context {
                                uri: "spotify:album:discs".into(),
                                editable_playlist: None,
                            },
                            editable_playlist_name: None,
                            show_album: false,
                            show_cover: false,
                            show_added: false,
                            show_added_by: false,
                            show_plays: false,
                            page: page.clone(),
                            loading: false,
                            error: None,
                            can_load_more: false,
                            filter: "",
                            items_revision: 1,
                            plays_shown_rows: false,
                            can_hide: false,
                        },
                    );
                },
            );
            output.textures_delta.clear();
            found.clear();
            output
                .shapes
                .iter()
                .for_each(|clipped| texts(&clipped.shape, &mut found));
        }
        app.backend.shutdown();
        found
    }

    #[test]
    fn an_album_on_two_discs_heads_each_and_numbers_songs_within_their_disc() {
        let items = disc_tracks(&[(1, 1), (1, 2), (2, 1), (2, 2)]);
        let shown = drawn_table(Page::Album("discs".into()), &items);
        let at = |label: &str| {
            shown
                .iter()
                .find_map(|(text, y)| (text == label).then_some(*y))
                .unwrap_or_else(|| panic!("{label} is not drawn: {shown:?}"))
        };
        assert!(at("Disc 1") < at("Song 1.1"));
        assert!(at("Song 1.2") < at("Disc 2"));
        assert!(at("Disc 2") < at("Song 2.1"));
        let numbers: Vec<&str> = shown
            .iter()
            .filter(|(text, _)| !text.is_empty() && text.chars().all(|c| c.is_ascii_digit()))
            .map(|(text, _)| text.as_str())
            .collect();
        assert_eq!(numbers, ["1", "2", "1", "2"], "{shown:?}");
    }

    #[test]
    fn a_playlist_of_songs_from_several_discs_has_no_disc_headings() {
        let items = disc_tracks(&[(1, 1), (2, 1)]);
        let shown = drawn_table(Page::Playlist("mixed".into()), &items);
        assert!(
            !shown.iter().any(|(text, _)| text.starts_with("Disc ")),
            "{shown:?}"
        );
        let numbers: Vec<&str> = shown
            .iter()
            .filter(|(text, _)| !text.is_empty() && text.chars().all(|c| c.is_ascii_digit()))
            .map(|(text, _)| text.as_str())
            .collect();
        assert_eq!(numbers, ["1", "2"], "{shown:?}");
    }

    fn make_large_tracks(count: usize) -> Vec<TableItem> {
        (0..count)
            .map(|i| {
                let track = Track {
                    id: Some(format!("t_{i}")),
                    name: format!("Nested metadata song {i} with a longer title"),
                    uri: format!("spotify:track:large-{i}"),
                    duration_ms: 180_000,
                    artists: vec![ArtistRef {
                        id: Some(format!("artist-{i}")),
                        name: format!("Nested Artist Name {i}"),
                        uri: Some(format!("spotify:artist:artist-{i}")),
                    }],
                    album: Some(Album {
                        id: format!("alb-{i}"),
                        name: format!("Nested Album Title {i}"),
                        uri: format!("spotify:album:alb-{i}"),
                        images: vec![
                            Image {
                                url: format!("https://i.scdn.co/image/large-{i}-640"),
                                width: Some(640),
                                height: Some(640),
                            },
                            Image {
                                url: format!("https://i.scdn.co/image/large-{i}-300"),
                                width: Some(300),
                                height: Some(300),
                            },
                        ],
                        ..Album::default()
                    }),
                    ..Track::default()
                };
                (PlayableItem::Track(track), None, None)
            })
            .collect()
    }

    fn names_only_bytes(items: &[TableItem]) -> usize {
        items
            .iter()
            .map(|(item, ..)| item.uri().len() + item.name().len())
            .sum()
    }

    fn make_test_tracks() -> Vec<TableItem> {
        let titles = [
            "Bohemian Rhapsody",
            "Cancion Animal",
            "Despacito",
            "Ubermensch",
        ];
        let artists = ["Queen", "Soda Stereo", "Luis Fonsi", "Rammstein"];
        let albums = [
            "A Night at the Opera",
            "Cancion Animal Remastered",
            "Vida",
            "Mutter",
        ];

        (0..4)
            .map(|i| {
                let track = Track {
                    id: Some(format!("t_{i}")),
                    name: titles[i].to_string(),
                    uri: format!("spotify:track:t_{i}"),
                    duration_ms: (i as u32 + 1) * 60_000,
                    track_number: Some(i as u32 + 1),
                    disc_number: Some(1),
                    explicit: false,
                    is_local: false,
                    is_playable: Some(true),
                    artists: vec![
                        ArtistRef {
                            id: Some(format!("a_{i}")),
                            name: artists[i].to_string(),
                            uri: Some(format!("spotify:artist:a_{i}")),
                        },
                        ArtistRef {
                            id: Some(format!("feat_{i}")),
                            name: format!("Feat Artist {i}"),
                            uri: Some(format!("spotify:artist:feat_{i}")),
                        },
                    ],
                    album: Some(Album {
                        id: format!("alb_{i}"),
                        name: albums[i].to_string(),
                        uri: format!("spotify:album:alb_{i}"),
                        images: vec![],
                        release_date: Some("2020-01-01".to_string()),
                        album_type: Some("album".to_string()),
                        artists: vec![],
                        album_group: None,
                        total_tracks: Some(10),
                        label: None,
                        genres: vec![],
                        popularity: None,
                        tracks: None,
                        copyrights: vec![],
                        external_urls: Default::default(),
                    }),
                    popularity: None,
                    external_ids: Default::default(),
                    linked_from: None,
                    external_urls: Default::default(),
                };
                (
                    PlayableItem::Track(track),
                    Some(format!("2024-01-0{i}")),
                    Some(Adder {
                        id: Some(format!("user_{i}")),
                        name: format!("User {i}"),
                    }),
                )
            })
            .collect()
    }

    #[test]
    fn test_view_indices_filtering_and_sorting() {
        let items = make_test_tracks();

        // 1. Unfiltered and unsorted: natural order
        let visible = view_indices(&items, &HashMap::new(), "", None);
        assert_eq!(visible, vec![0, 1, 2, 3]);

        // 2. Filter by track name
        let visible = view_indices(&items, &HashMap::new(), "bohemian", None);
        assert_eq!(visible, vec![0]);

        // 3. Filter by artist name
        let visible = view_indices(&items, &HashMap::new(), "soda", None);
        assert_eq!(visible, vec![1]);

        // 4. Filter by album name
        let visible = view_indices(&items, &HashMap::new(), "mutter", None);
        assert_eq!(visible, vec![3]);

        // 5. Sort descending by title
        let sort = Some(TableSort {
            column: SortColumn::Title,
            ascending: false,
        });
        let visible = view_indices(&items, &HashMap::new(), "", sort);
        assert_eq!(visible, vec![3, 2, 1, 0]);
    }

    #[test]
    fn heading_clicks_cycle_sorts_and_plays_start_with_the_most_played() {
        let cycle = |column| {
            let mut sort = None;
            let mut seen = Vec::new();
            for _ in 0..3 {
                sort = next_sort(sort, column);
                seen.push(sort.map(|sort| sort.ascending));
            }
            seen
        };
        let mut sort = None;
        let title_cycle: Vec<_> = (0..6)
            .map(|_| {
                sort = next_sort(sort, SortColumn::Title);
                sort.map(|sort| (sort.column, sort.ascending))
            })
            .collect();
        assert_eq!(
            title_cycle,
            [
                Some((SortColumn::Title, true)),
                Some((SortColumn::Title, false)),
                Some((SortColumn::Artist, true)),
                Some((SortColumn::Artist, false)),
                None,
                Some((SortColumn::Title, true)),
            ]
        );
        assert_eq!(cycle(SortColumn::Album), [Some(true), Some(false), None]);
        assert_eq!(cycle(SortColumn::Plays), [Some(false), Some(true), None]);
        assert_eq!(cycle(SortColumn::Index), [Some(false), None, Some(false)]);
        let by_title = Some(TableSort {
            column: SortColumn::Title,
            ascending: true,
        });
        assert_eq!(
            next_sort(by_title, SortColumn::Plays),
            Some(TableSort {
                column: SortColumn::Plays,
                ascending: false,
            })
        );
        assert_eq!(next_sort(by_title, SortColumn::Index), None);
    }

    #[test]
    fn plays_sort_orders_by_count_and_puts_uncounted_songs_last() {
        let items = make_test_tracks();
        let plays: HashMap<String, u64> = [("t_0", 5), ("t_1", 900), ("t_3", 40)]
            .into_iter()
            .map(|(id, count)| (format!("spotify:track:{id}"), count))
            .collect();
        let sorted = |ascending| {
            view_indices(
                &items,
                &plays,
                "",
                Some(TableSort {
                    column: SortColumn::Plays,
                    ascending,
                }),
            )
        };
        assert_eq!(sorted(false), vec![1, 3, 0, 2]);
        assert_eq!(sorted(true), vec![0, 3, 1, 2]);
    }

    #[test]
    fn text_sorts_preserve_case_insensitive_ties_in_both_directions() {
        let mut items = make_test_tracks();
        for (item, label) in items.iter_mut().zip(["Beta", "alpha", "ALPHA", "zeta"]) {
            let PlayableItem::Track(track) = &mut item.0 else {
                panic!("test rows are tracks");
            };
            track.name = label.into();
            track.album.as_mut().unwrap().name = label.into();
            item.2 = Some(Adder {
                id: None,
                name: label.into(),
            });
        }

        for column in [SortColumn::Title, SortColumn::Album, SortColumn::AddedBy] {
            assert_eq!(
                view_indices(
                    &items,
                    &HashMap::new(),
                    "",
                    Some(TableSort {
                        column,
                        ascending: true,
                    }),
                ),
                vec![1, 2, 0, 3],
                "{column:?} ascending"
            );
            assert_eq!(
                view_indices(
                    &items,
                    &HashMap::new(),
                    "",
                    Some(TableSort {
                        column,
                        ascending: false,
                    }),
                ),
                vec![3, 0, 1, 2],
                "{column:?} descending must keep tied rows in playlist order"
            );
        }
    }

    #[test]
    fn artist_sort_orders_by_artist_then_album_then_title() {
        let base = make_test_tracks();
        let mut items: Vec<TableItem> = (0..5).map(|i| base[i % 4].clone()).collect();
        for (item, (artist, album, title)) in items.iter_mut().zip([
            ("Queen", "Opera", "Love"),
            ("abba", "Gold", "Waterloo"),
            ("Queen", "Jazz", "Mustapha"),
            ("Queen", "Opera", "Bohemian"),
            ("ABBA", "Arrival", "Dancing Queen"),
        ]) {
            let PlayableItem::Track(track) = &mut item.0 else {
                panic!("test rows are tracks");
            };
            track.artists.truncate(1);
            track.artists[0].name = artist.into();
            track.album.as_mut().unwrap().name = album.into();
            track.name = title.into();
        }
        let sorted = |ascending| {
            view_indices(
                &items,
                &HashMap::new(),
                "",
                Some(TableSort {
                    column: SortColumn::Artist,
                    ascending,
                }),
            )
        };
        assert_eq!(sorted(true), vec![4, 1, 2, 3, 0]);
        // Descending reverses the artists only; each artist's songs stay A–Z.
        assert_eq!(sorted(false), vec![2, 3, 0, 4, 1]);
    }

    #[test]
    fn album_sort_keeps_each_album_in_track_order() {
        // Added in this order: Vida 3, Mutter 2, Vida 1, Mutter 1 (disc 2),
        // Mutter 1, Vida 2. Sorting by album must not leave the songs of an
        // album in the order they were added (#699).
        let base = make_test_tracks();
        let mut items: Vec<TableItem> = (0..6).map(|i| base[i % 4].clone()).collect();
        for (item, (album, disc, number)) in items.iter_mut().zip([
            ("Vida", 1, 3),
            ("Mutter", 1, 2),
            ("Vida", 1, 1),
            ("Mutter", 2, 1),
            ("Mutter", 1, 1),
            ("Vida", 1, 2),
        ]) {
            let PlayableItem::Track(track) = &mut item.0 else {
                panic!("test rows are tracks");
            };
            let entry = track.album.as_mut().unwrap();
            entry.id = format!("alb_{album}");
            entry.name = album.into();
            track.disc_number = Some(disc);
            track.track_number = Some(number);
        }
        let sorted = |ascending| {
            view_indices(
                &items,
                &HashMap::new(),
                "",
                Some(TableSort {
                    column: SortColumn::Album,
                    ascending,
                }),
            )
        };

        assert_eq!(sorted(true), vec![4, 1, 3, 2, 5, 0]);
        assert_eq!(
            sorted(false),
            vec![2, 5, 0, 4, 1, 3],
            "descending reverses the albums, not the songs inside them"
        );
    }

    #[test]
    fn album_sort_keeps_same_named_albums_apart() {
        // Two different albums called "Greatest Hits", interleaved. Rows
        // that carry no album ID are told apart by the album's URI.
        for without_ids in [false, true] {
            let mut items = make_test_tracks();
            for (item, (id, number)) in
                items
                    .iter_mut()
                    .zip([("alb_b", 2), ("alb_a", 2), ("alb_b", 1), ("alb_a", 1)])
            {
                let PlayableItem::Track(track) = &mut item.0 else {
                    panic!("test rows are tracks");
                };
                let entry = track.album.as_mut().unwrap();
                entry.id = if without_ids {
                    String::new()
                } else {
                    id.into()
                };
                entry.uri = format!("spotify:album:{id}");
                entry.name = "Greatest Hits".into();
                track.track_number = Some(number);
            }

            for ascending in [true, false] {
                assert_eq!(
                    view_indices(
                        &items,
                        &HashMap::new(),
                        "",
                        Some(TableSort {
                            column: SortColumn::Album,
                            ascending,
                        }),
                    ),
                    vec![2, 0, 3, 1],
                    "the album added first comes first, ascending {ascending}, \
                     without IDs {without_ids}"
                );
            }
        }
    }

    #[test]
    fn text_sort_normalizes_each_visible_row_once() {
        let labels = ["Beta", "alpha", "ALPHA", "zeta"];
        let mut visible = [0, 1, 2, 3];
        let calls = std::cell::Cell::new(0);

        sort_by_text_key(&mut visible, false, |index| {
            calls.set(calls.get() + 1);
            labels[index].to_lowercase()
        });

        assert_eq!(calls.get(), visible.len());
        assert_eq!(visible, [3, 0, 1, 2]);
    }

    #[test]
    fn test_table_cache_validation() {
        let sort = Some(TableSort {
            column: SortColumn::Title,
            ascending: true,
        });
        let cache = TableCache {
            sort,
            needle: "desp".to_string(),
            items_revision: 5,
            user_names_revision: 2,
            local_files: 0,
            plays_order: 0,
            visible: Arc::new([2]),
            view_uris: Some(Arc::new(["spotify:track:t_2".to_string()])),
            plays_shown_rows: false,
            view_positions: Arc::new([Some(0)]),
        };

        // Cache hit
        assert!(
            cache.sort == sort
                && cache.needle == "desp"
                && cache.items_revision == 5
                && cache.user_names_revision == 2
        );

        // Cache miss on sort change
        let diff_sort = Some(TableSort {
            column: SortColumn::Title,
            ascending: false,
        });
        assert_ne!(cache.sort, diff_sort);

        // Cache miss on filter change
        assert_ne!(cache.needle, "bohemian");

        // Cache miss on items_revision change
        assert_ne!(cache.items_revision, 6);

        // Cache miss on user_names_revision change
        assert_ne!(cache.user_names_revision, 3);
    }

    #[test]
    fn a_direct_playlist_page_keeps_spotify_row_numbers() {
        assert_eq!(absolute_row_index(6_900, 0) + 1, 6_901);
        assert_eq!(absolute_row_index(6_900, 6) + 1, 6_907);
    }

    #[test]
    fn sorted_view_context_keeps_playlist_remove_rights() {
        let uris: Arc<[String]> = Arc::from(["spotify:track:a".to_string()]);
        let editable = Some(("pl1".to_string(), None));

        let base = RowContext::Context {
            uri: "spotify:playlist:pl1".into(),
            editable_playlist: editable.clone(),
        };
        assert_eq!(
            view_context(&base, Some(&uris)),
            RowContext::View {
                uris: Arc::clone(&uris),
                context_uri: "spotify:playlist:pl1".into(),
                editable_playlist: editable.clone(),
            }
        );

        let readonly = RowContext::Context {
            uri: "spotify:playlist:pl1".into(),
            editable_playlist: None,
        };
        assert_eq!(
            view_context(&readonly, Some(&uris)),
            RowContext::View {
                uris: Arc::clone(&uris),
                context_uri: "spotify:playlist:pl1".into(),
                editable_playlist: None,
            }
        );

        let loose = RowContext::Uris(Arc::from(["spotify:track:b".to_string()]));
        assert_eq!(
            view_context(&loose, Some(&uris)),
            RowContext::Uris(Arc::clone(&uris))
        );

        assert_eq!(view_context(&base, None), base);
    }

    fn test_app() -> App {
        let root = std::env::temp_dir().join(format!(
            "spotifast-table-cache-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        App::new(
            &crate::backend::Waker::default(),
            crate::paths::AppDirs {
                config: root.join("config"),
                state: root.join("state"),
                cache: root.join("cache"),
            },
            crate::settings::Settings::default(),
            crate::app::AppOptions {
                media_controls: false,
                restore_sign_in: false,
                tray: false,
                autostart: false,
            },
        )
    }

    struct KeyboardTable {
        ctx: egui::Context,
        app: App,
        items: Vec<TableItem>,
        filter: String,
        width: f32,
        height: f32,
        editable: bool,
        items_revision: u64,
        /// Whether the page animates its scrolling, as the app's pages do.
        animated: bool,
    }

    impl KeyboardTable {
        fn new() -> Self {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            theme::install(&ctx);
            Self {
                ctx,
                app: test_app(),
                items: make_test_tracks(),
                filter: String::new(),
                width: 1000.0,
                height: 600.0,
                editable: false,
                items_revision: 0,
                animated: false,
            }
        }

        fn frame(&mut self, events: Vec<egui::Event>) -> egui::accesskit::TreeUpdate {
            self.frame_with_payload(None, events)
        }

        /// A frame whose hidden-rows payload is `stale` when given, so a
        /// test can pin what a drag reads at an index whose row changed
        /// since the cache was written.
        fn frame_with_payload(
            &mut self,
            stale: Option<Arc<Vec<TableItem>>>,
            events: Vec<egui::Event>,
        ) -> egui::accesskit::TreeUpdate {
            let stale_given = stale.is_some();
            if let Some(stale) = stale {
                self.ctx.data_mut(|data| {
                    data.insert_temp::<Arc<Vec<TableItem>>>(hidden_payload_key("test"), stale);
                });
            }
            let mut output = self.ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        pos2(0.0, 0.0),
                        vec2(self.width, self.height),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    widgets::search_field(
                        ui,
                        &self.app.palette,
                        self.app.locale,
                        egui::Id::unique("keyboard-filter"),
                        &mut self.filter,
                        "Filter",
                        220.0,
                    );
                    let page = egui::ScrollArea::vertical().animated(self.animated);
                    page.show(ui, |ui| {
                        let originals = Arc::new(self.items.clone());
                        // A stale cache under test stays: do not write this
                        // frame's rows over it.
                        let items = if stale_given {
                            Arc::clone(&originals)
                        } else {
                            hidden_rows(
                                ui,
                                &self.app,
                                "test",
                                "spotify:playlist:test",
                                &originals,
                                self.items_revision,
                            )
                        };
                        table(
                            &mut self.app,
                            ui,
                            Table {
                                items: &items,
                                row_offset: 0,
                                pagination: None,
                                context: RowContext::Context {
                                    uri: "spotify:playlist:test".into(),
                                    editable_playlist: self
                                        .editable
                                        .then(|| ("test".to_string(), None)),
                                },
                                editable_playlist_name: self.editable.then_some("Test playlist"),
                                show_album: true,
                                show_cover: true,
                                show_added: false,
                                show_added_by: false,
                                show_plays: false,
                                page: Page::Playlist("test".into()),
                                loading: false,
                                error: None,
                                can_load_more: false,
                                filter: &self.filter,
                                items_revision: self.items_revision,
                                plays_shown_rows: false,
                                can_hide: false,
                            },
                        );
                    });
                },
            );
            output.textures_delta.clear();
            output.platform_output.accesskit_update.unwrap()
        }

        fn focus_song(&mut self, name: &str) -> egui::accesskit::NodeId {
            let tree = self.frame(vec![]);
            let id = tree
                .nodes
                .iter()
                .filter(|(_, node)| {
                    node.label()
                        .is_some_and(|label| label.starts_with(&format!("Play {name},")))
                })
                // AccessKit node storage is not display order. Start at the
                // first visible occurrence when a song appears more than once.
                .min_by(|(_, a), (_, b)| a.bounds().unwrap().y0.total_cmp(&b.bounds().unwrap().y0))
                .expect("song row")
                .0;
            self.frame(vec![egui::Event::AccessKitActionRequest(
                egui::accesskit::ActionRequest {
                    action: egui::accesskit::Action::Focus,
                    target_tree: egui::accesskit::TreeId::ROOT,
                    target_node: id,
                    data: None,
                },
            )]);
            id
        }

        fn key(&mut self, key: egui::Key) -> egui::accesskit::TreeUpdate {
            self.modified_key(key, egui::Modifiers::NONE)
        }

        fn modified_key(
            &mut self,
            key: egui::Key,
            modifiers: egui::Modifiers,
        ) -> egui::accesskit::TreeUpdate {
            self.frame(vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            }])
        }

        fn focused_label(&mut self) -> String {
            let tree = self.frame(vec![]);
            tree.nodes
                .iter()
                .find(|(id, _)| *id == tree.focus)
                .unwrap()
                .1
                .label()
                .unwrap()
                .to_string()
        }
    }

    /// Selection is kept by display row, so a plays sort drops it when its
    /// own songs' counts arrive or change and move rows, and keeps it when
    /// counts arrive for songs elsewhere. Other sorts ignore counts.
    #[test]
    fn a_plays_sort_drops_its_selection_only_when_its_own_counts_change() {
        let command = if cfg!(target_os = "macos") {
            egui::Modifiers::MAC_CMD | egui::Modifiers::COMMAND
        } else {
            egui::Modifiers::CTRL | egui::Modifiers::COMMAND
        };
        let select_all = || {
            vec![egui::Event::Key {
                key: egui::Key::A,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: command,
            }]
        };
        let page = Page::Playlist("test".into());
        for (column, cleared) in [(SortColumn::Plays, true), (SortColumn::Title, false)] {
            // #given a sorted list with every row selected, before counts
            let mut table = KeyboardTable::new();
            table.app.table_sorts.insert(
                page.clone(),
                TableSort {
                    column,
                    ascending: false,
                },
            );
            table.frame(vec![]);
            table.frame(select_all());
            assert!(table.app.picked_rows(&page).is_some(), "{column:?}");

            // #when counts arrive for a song on another page
            table
                .app
                .play_counts
                .insert("spotify:track:other".into(), 3);
            table.frame(vec![]);

            // #then the selection stays
            assert!(table.app.picked_rows(&page).is_some(), "{column:?}");

            // #when counts arrive for a song in this list
            table.app.play_counts.insert("spotify:track:t_3".into(), 7);
            table.frame(vec![]);

            // #then only the plays sort, whose rows moved, drops the
            // selection made by position
            assert_eq!(
                table.app.picked_rows(&page).is_none(),
                cleared,
                "{column:?}"
            );

            // #when a later answer replaces a count without adding one
            table.frame(select_all());
            table.app.play_counts.insert("spotify:track:t_3".into(), 8);
            table.frame(vec![]);

            // #then a plays sort still notices
            assert_eq!(
                table.app.picked_rows(&page).is_none(),
                cleared,
                "{column:?} replaced"
            );
        }
    }

    /// Select all takes every song the list shows, Copy hands the picked
    /// songs on in the list's order, and Paste offers an editable playlist
    /// the clipboard's text. A focused text field keeps all three keys.
    /// A song's link picks its row and brings it into view, however far down
    /// the list it is, and leaves the pick alone afterwards (#1117).
    /// App keeps the pick, and the table shows it: the picked row, and only
    /// it, is a selected row to assistive technology and gets the picked
    /// wash from the row's state.
    #[test]
    fn the_table_shows_the_pick_app_keeps() {
        // A song row is one node, the table's row named as the song lists
        // name it: a button that plays the song.
        let is_song_row = |node: &egui::accesskit::Node| {
            node.role() == egui::accesskit::Role::Button
                && node.label().is_some_and(|label| label.starts_with("Play "))
        };
        let mut table = KeyboardTable::new();
        let page = Page::Playlist("test".into());
        let uri = table.items[1].0.uri().to_string();
        table
            .app
            .link_song_for_test(page.clone(), [uri.clone(), uri]);
        table.frame(Vec::new());
        let tree = table.frame(Vec::new());
        assert_eq!(
            table.app.picked_rows(&page).cloned(),
            Some(std::collections::BTreeSet::from([1]))
        );
        let selected = tree
            .nodes
            .iter()
            .filter(|(_, node)| {
                is_song_row(node) && node.toggled() == Some(egui::accesskit::Toggled::True)
            })
            .count();
        assert_eq!(selected, 1, "one selected row");
        table.app.clear_picked_rows();
        let tree = table.frame(Vec::new());
        assert!(
            !tree.nodes.iter().any(|(_, node)| is_song_row(node)
                && node.toggled() == Some(egui::accesskit::Toggled::True)),
            "nothing selected once the pick is cleared"
        );
    }

    /// The covers of the rows a screenful past the bottom edge start
    /// loading before a scroll reaches them; rows further on wait.
    #[test]
    fn covers_just_below_the_screen_load_before_a_scroll() {
        // #given a long list whose songs have covers
        let mut table = KeyboardTable::new();
        table.items = (0..200)
            .map(|i| {
                let mut row = make_test_tracks().remove(0);
                if let PlayableItem::Track(track) = &mut row.0 {
                    track.uri = format!("spotify:track:t_{i}");
                    if let Some(album) = &mut track.album {
                        album.images = vec![Image {
                            url: format!("https://i.scdn.co/image/cover{i}"),
                            width: Some(64),
                            height: Some(64),
                        }];
                    }
                }
                row
            })
            .collect();
        // #when the table is drawn at the top
        table.frame(vec![]);
        table.frame(vec![]);
        // #then a cover past the bottom edge is already asked for, and one
        // far down the list is not
        let art = table.app.backend.art();
        let cover = |i: usize| format!("https://i.scdn.co/image/cover{i}");
        assert!(
            !art.prefetch(&table.ctx, &cover(14)),
            "the cover a screenful down is on its way"
        );
        assert!(
            art.prefetch(&table.ctx, &cover(150)),
            "a cover far down the list waits for its rows"
        );
    }

    #[test]
    fn a_linked_song_is_picked_and_scrolled_to() {
        // #given a list taller than the window, opened for its last song
        let mut table = KeyboardTable::new();
        table.items = (0..200)
            .map(|i| {
                let mut row = make_test_tracks().remove(0);
                if let PlayableItem::Track(track) = &mut row.0 {
                    track.uri = format!("spotify:track:t_{i}");
                    track.name = format!("Track {i}");
                }
                row
            })
            .collect();
        let page = Page::Playlist("test".into());
        table.app.link_song_for_test(
            page.clone(),
            ["spotify:track:t_150".into(), "spotify:track:t_150".into()],
        );

        // #when the list is drawn
        table.frame(Vec::new());
        let tree = table.frame(Vec::new());

        // #then the row is picked, drawn, and the link is spent
        assert_eq!(
            table.app.picked_rows(&page).cloned(),
            Some(std::collections::BTreeSet::from([150]))
        );
        assert!(table.app.linked_song(&page).is_none());
        assert!(
            tree.nodes
                .iter()
                .any(|(_, node)| node.label().is_some_and(|name| name.contains("Track 150"))),
            "the linked row is on screen"
        );

        // #when the user clears the pick
        table.app.clear_picked_rows();
        table.frame(Vec::new());

        // #then the spent link does not pick it again
        assert_eq!(table.app.picked_rows(&page), None);
    }

    /// A song the finished list does not hold is let go of, not waited for.
    #[test]
    fn a_linked_song_the_list_does_not_hold_is_let_go() {
        // #given
        let mut table = KeyboardTable::new();
        let page = Page::Playlist("test".into());
        let missing = "spotify:track:missing".to_string();
        table
            .app
            .link_song_for_test(page.clone(), [missing.clone(), missing]);

        // #when the whole list is there without the song
        table.frame(Vec::new());

        // #then nothing is picked and nothing waits
        assert_eq!(table.app.picked_rows(&page), None);
        assert!(table.app.linked_song(&page).is_none());
    }

    /// Shift+Q queues the picked songs in list order, once however long the
    /// key is held, and does nothing without a pick (#1110).
    #[test]
    fn shift_q_queues_the_picked_songs() {
        // #given
        let mut table = KeyboardTable::new();
        let shift_q = |pressed| egui::Event::Key {
            key: egui::Key::Q,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::SHIFT,
        };

        // #when nothing is picked
        table.frame(vec![shift_q(true), shift_q(false)]);

        // #then
        assert!(table.app.actions.is_empty());

        // #when two songs are picked
        table.focus_song("Bohemian Rhapsody");
        table.key(egui::Key::ArrowDown);
        table.modified_key(egui::Key::ArrowDown, egui::Modifiers::SHIFT);
        table.frame(vec![shift_q(true)]);
        let [Action::QueueMany { songs }] = table.app.actions.as_slice() else {
            panic!("expected one queue action: {:?}", table.app.actions);
        };

        // #then
        assert_eq!(
            songs.iter().map(|song| song.0.as_str()).collect::<Vec<_>>(),
            ["spotify:track:t_1", "spotify:track:t_2"]
        );
        table.app.actions.clear();

        // #when the key is held
        table.frame(vec![shift_q(true), shift_q(true)]);

        // #then egui reports repeats, and they queue nothing
        assert!(table.app.actions.is_empty());
        table.frame(vec![shift_q(false)]);

        // #when a text field has focus
        table
            .ctx
            .memory_mut(|memory| memory.request_focus(egui::Id::unique("keyboard-filter")));
        table.frame(Vec::new());
        table.frame(vec![shift_q(true), shift_q(false)]);

        // #then the field keeps the key
        assert!(table.app.actions.is_empty());
    }

    /// Shift+N plays the picked songs next where the queue can be rewritten,
    /// and is off elsewhere, like the menu item (#1110).
    #[test]
    fn shift_n_plays_the_picked_songs_next_on_this_computer() {
        // #given a picked song with no local player
        let mut table = KeyboardTable::new();
        table.focus_song("Bohemian Rhapsody");
        table.key(egui::Key::ArrowDown);

        // #when
        table.modified_key(egui::Key::N, egui::Modifiers::SHIFT);

        // #then
        assert!(table.app.actions.is_empty());

        // #when this computer is playing
        table.frame(vec![egui::Event::Key {
            key: egui::Key::N,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers: egui::Modifiers::SHIFT,
        }]);
        table.app.local.track = Some(crate::player::LocalTrack {
            uri: "spotify:track:playing".into(),
            ..Default::default()
        });
        table.app.local.playback = crate::player::Playback::Playing;
        table.app.local_ready = true;
        table.modified_key(egui::Key::N, egui::Modifiers::SHIFT);

        // #then
        let [Action::PlayNext { items }] = table.app.actions.as_slice() else {
            panic!("expected play next: {:?}", table.app.actions);
        };
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].uri(), "spotify:track:t_1");
    }

    /// A song that cannot play reads as a disabled button to screen
    /// readers and stays as usable as any other row: the arrow keys stop on
    /// it, a click picks it, Select All takes it, a right click opens its
    /// menu and it drags.
    #[test]
    fn an_unplayable_row_reads_disabled_and_stays_usable() {
        let command = if cfg!(target_os = "macos") {
            egui::Modifiers::MAC_CMD | egui::Modifiers::COMMAND
        } else {
            egui::Modifiers::CTRL | egui::Modifiers::COMMAND
        };
        let page = Page::Playlist("test".into());
        let mut table = KeyboardTable::new();
        if let PlayableItem::Track(track) = &mut table.items[1].0 {
            track.is_playable = Some(false);
        }
        let row = |tree: &egui::accesskit::TreeUpdate, name: &str| {
            tree.nodes
                .iter()
                .find(|(_, node)| {
                    node.label()
                        .is_some_and(|label| label.starts_with(&format!("Play {name},")))
                })
                .map(|(id, node)| (*id, node.clone()))
                .expect("the song's row")
        };

        // #then screen readers hear a disabled button that plays the song
        let tree = table.frame(vec![]);
        let (_, unplayable) = row(&tree, "Cancion Animal");
        assert_eq!(unplayable.role(), egui::accesskit::Role::Button);
        assert_eq!(
            unplayable.label(),
            Some("Play Cancion Animal, Soda Stereo, Feat Artist 1")
        );
        assert!(unplayable.is_disabled());
        assert!(!row(&tree, "Bohemian Rhapsody").1.is_disabled());

        // #when it is clicked, it is picked
        let bounds = unplayable.bounds().unwrap();
        // On the duration, where the row has no control of its own.
        let at = pos2(
            (bounds.x1 - 70.0) as f32,
            ((bounds.y0 + bounds.y1) / 2.0) as f32,
        );
        let press = |button, pressed| egui::Event::PointerButton {
            pos: at,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        table.frame(vec![egui::Event::PointerMoved(at)]);
        table.frame(vec![press(egui::PointerButton::Primary, true)]);
        table.frame(vec![press(egui::PointerButton::Primary, false)]);
        assert_eq!(
            table.app.picked_rows(&page).cloned(),
            Some([1].into_iter().collect())
        );

        // #when Down leaves the row above it, the focus stops on it
        table.focus_song("Bohemian Rhapsody");
        let tree = table.key(egui::Key::ArrowDown);
        assert_eq!(tree.focus, row(&tree, "Cancion Animal").0);

        // #when every row is selected, it is among them
        table.frame(vec![egui::Event::Key {
            key: egui::Key::A,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: command,
        }]);
        assert!(
            table
                .app
                .picked_rows(&page)
                .is_some_and(|rows| rows.contains(&1))
        );

        // #when it is right-clicked, its menu opens
        table.frame(vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        table.frame(vec![press(egui::PointerButton::Secondary, true)]);
        table.frame(vec![press(egui::PointerButton::Secondary, false)]);
        table.frame(vec![]);
        assert!(egui::Popup::is_any_open(&table.ctx), "its menu opens");
        table.frame(vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        table.frame(vec![]);

        // #when it is pressed and moved, it drags its song
        table.frame(vec![press(egui::PointerButton::Primary, true)]);
        for step in 1..=4 {
            table.frame(vec![egui::Event::PointerMoved(
                at + vec2(0.0, 8.0 * step as f32),
            )]);
        }
        assert!(
            egui::DragAndDrop::payload::<DragTrack>(&table.ctx).is_some_and(|held| held
                .items
                .iter()
                .any(|item| item.uri() == "spotify:track:t_1")),
            "it drags its song"
        );
    }

    /// The middle of the row labelled `Play {name},`, on its duration, where
    /// the row has no control of its own.
    fn song_row_at(tree: &egui::accesskit::TreeUpdate, name: &str) -> egui::Pos2 {
        let bounds = tree
            .nodes
            .iter()
            .find(|(_, node)| {
                node.label()
                    .is_some_and(|label| label.starts_with(&format!("Play {name},")))
            })
            .and_then(|(_, node)| node.bounds())
            .expect("the song's row");
        pos2(
            (bounds.x1 - 70.0) as f32,
            ((bounds.y0 + bounds.y1) / 2.0) as f32,
        )
    }

    /// Presses the song's row and moves the pointer until it drags, reading
    /// `stale` as the hidden-rows payload when given.
    fn drag_song_row(table: &mut KeyboardTable, name: &str, stale: Option<Arc<Vec<TableItem>>>) {
        let at = song_row_at(&table.frame_with_payload(stale.clone(), vec![]), name);
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        table.frame_with_payload(stale.clone(), vec![egui::Event::PointerMoved(at)]);
        table.frame_with_payload(stale.clone(), vec![press(true)]);
        for step in 1..=4 {
            table.frame_with_payload(
                stale.clone(),
                vec![egui::Event::PointerMoved(at + vec2(0.0, 8.0 * step as f32))],
            );
        }
    }

    /// A dragged row carries its own song: a payload cache entry left at its
    /// index by an earlier list is not the song under the pointer.
    #[test]
    fn dragging_a_row_keeps_its_own_song_over_a_stale_payload() {
        let mut table = KeyboardTable::new();
        let stale: Arc<Vec<TableItem>> = Arc::new(vec![(
            PlayableItem::Track(Track {
                id: Some("other".into()),
                uri: "spotify:track:other".into(),
                name: "Other Song".into(),
                is_playable: Some(true),
                ..Default::default()
            }),
            None,
            None,
        )]);
        drag_song_row(&mut table, "Bohemian Rhapsody", Some(stale));
        let held = egui::DragAndDrop::payload::<DragTrack>(&table.ctx).expect("the row drags");
        assert!(
            held.items
                .iter()
                .any(|item| item.uri() == "spotify:track:t_0"),
            "the dragged row keeps its own song, not the cached one: {:?}",
            held.items.iter().map(PlayableItem::uri).collect::<Vec<_>>()
        );
    }

    /// A hidden row dragged carries the song's own availability: the hide is
    /// this table's display state, not the song's.
    #[test]
    fn dragging_a_hidden_row_keeps_the_songs_availability() {
        let mut table = KeyboardTable::new();
        table.app.apply(
            Action::SetHiddenInPlaylist {
                playlist_uri: "spotify:playlist:test".into(),
                track_uri: "spotify:track:t_0".into(),
                hidden: true,
            },
            &table.ctx,
        );
        drag_song_row(&mut table, "Bohemian Rhapsody", None);
        let held = egui::DragAndDrop::payload::<DragTrack>(&table.ctx).expect("the row drags");
        let dragged = held
            .items
            .iter()
            .find(|item| item.uri() == "spotify:track:t_0")
            .expect("the hidden song is dragged");
        let PlayableItem::Track(dragged) = dragged else {
            panic!("expected a track");
        };
        assert_ne!(
            dragged.is_playable,
            Some(false),
            "the hide stays a display state"
        );
    }

    /// With nothing hidden in the context, the rows are their own payload:
    /// no marked copy and no payload entry are kept.
    #[test]
    fn a_context_with_nothing_hidden_keeps_its_rows_as_they_are() {
        let ctx = egui::Context::default();
        let app = test_app();
        let id = "no-hide";
        let items: Arc<Vec<TableItem>> = Arc::new(make_test_tracks());
        // A payload left from when this context still had a hidden song.
        let stale: Arc<Vec<TableItem>> = Arc::new(make_test_tracks());
        ctx.data_mut(|data| {
            data.insert_temp::<Arc<Vec<TableItem>>>(hidden_payload_key(id), stale.clone());
            data.insert_temp::<(usize, u64, u64, Arc<Vec<TableItem>>)>(
                egui::Id::unique("hidden-rows").with(id),
                (Arc::as_ptr(&items) as usize, 0, 0, stale),
            );
        });
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let rows = hidden_rows(ui, &app, id, "spotify:playlist:p", &items, 0);
            assert!(
                Arc::ptr_eq(&rows, &items),
                "nothing is hidden: the rows stay as they are"
            );
            assert!(
                ui.data(|data| data
                    .get_temp::<Arc<Vec<TableItem>>>(hidden_payload_key(id))
                    .is_none()),
                "the payload cache is gone"
            );
            assert!(
                ui.data(|data| data
                    .get_temp::<(usize, u64, u64, Arc<Vec<TableItem>>)>(
                        egui::Id::unique("hidden-rows").with(id)
                    )
                    .is_none()),
                "the marked rows cache is gone"
            );
        });
        output.textures_delta.clear();
    }

    /// A context with a hidden song keeps caching the unmarked original for
    /// payloads, and marks the row for display.
    #[test]
    fn a_context_with_a_hidden_song_caches_the_unmarked_rows() {
        let ctx = egui::Context::default();
        let mut app = test_app();
        app.hidden_songs.insert(
            "spotify:playlist:p".into(),
            std::collections::HashSet::from(["spotify:track:t_0".into()]),
        );
        let id = "hidden";
        let items: Arc<Vec<TableItem>> = Arc::new(make_test_tracks());
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let rows = hidden_rows(ui, &app, id, "spotify:playlist:p", &items, 0);
            let marked = rows
                .iter()
                .find(|(item, _, _)| item.uri() == "spotify:track:t_0")
                .expect("the hidden song's row");
            let PlayableItem::Track(marked) = &marked.0 else {
                panic!("expected a track");
            };
            assert_eq!(
                marked.is_playable,
                Some(false),
                "the row is marked for display"
            );
            let payload = ui
                .data(|data| data.get_temp::<Arc<Vec<TableItem>>>(hidden_payload_key(id)))
                .expect("the unmarked rows are cached");
            assert!(
                Arc::ptr_eq(&payload, &items),
                "the cache keeps the original rows"
            );
            let PlayableItem::Track(original) = &payload[0].0 else {
                panic!("expected a track");
            };
            assert_eq!(
                original.is_playable,
                Some(true),
                "the payload keeps the song's availability"
            );
        });
        output.textures_delta.clear();
    }

    #[test]
    fn dropping_an_album_between_playlist_songs_keeps_its_position() {
        let mut table = KeyboardTable::new();
        table.editable = true;
        let tree = table.frame(vec![]);
        let bounds = tree
            .nodes
            .iter()
            .find(|(_, node)| {
                node.label()
                    .is_some_and(|label| label.starts_with("Play Bohemian Rhapsody,"))
            })
            .expect("first playlist song")
            .1
            .bounds()
            .expect("song row bounds");
        let at = pos2(
            ((bounds.x0 + bounds.x1) / 2.0) as f32,
            ((bounds.y0 + bounds.y1) / 2.0) as f32,
        );
        egui::DragAndDrop::set_payload(
            &table.ctx,
            crate::model::DragAlbum {
                uri: "spotify:album:album".into(),
                title: "Album".into(),
                image: None,
            },
        );
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        table.frame(vec![egui::Event::PointerMoved(at), button(true)]);
        table.app.actions.clear();
        table.frame(vec![button(false)]);

        assert!(matches!(
            table.app.actions.as_slice(),
            [Action::AddAlbumToTarget {
                album,
                target: crate::model::AlbumAddTarget::Playlist {
                    id,
                    name,
                    position: Some(1),
                },
            }] if album.uri == "spotify:album:album"
                && id == "test"
                && name == "Test playlist"
        ));
        table.app.backend.shutdown();
    }

    #[test]
    fn select_all_copy_and_paste_act_on_the_song_list() {
        // The modifiers as the platform reports its command key.
        let command = if cfg!(target_os = "macos") {
            egui::Modifiers::MAC_CMD | egui::Modifiers::COMMAND
        } else {
            egui::Modifiers::CTRL | egui::Modifiers::COMMAND
        };
        let select_all = || {
            vec![egui::Event::Key {
                key: egui::Key::A,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: command,
            }]
        };
        let page = Page::Playlist("test".into());
        let copied = |table: &KeyboardTable| match table.app.actions.as_slice() {
            [Action::CopySongs(items)] => items
                .iter()
                .map(|item| item.uri().to_string())
                .collect::<Vec<_>>(),
            other => panic!("expected one copy, got {other:?}"),
        };

        // #given a filtered list
        let mut table = KeyboardTable::new();
        table.editable = true;
        table.filter = "Queen".into();
        table.frame(vec![]);

        // #when every row is selected
        table.frame(select_all());

        // #then only the rows the filter shows are picked
        assert_eq!(
            table.app.picked_rows(&page).cloned(),
            Some([0].into_iter().collect())
        );
        table.app.actions.clear();
        table.frame(vec![egui::Event::Copy]);
        assert_eq!(copied(&table), ["spotify:track:t_0"]);

        // #when the filter is cleared and every row is selected again
        table.filter.clear();
        table.frame(vec![]);
        assert_eq!(table.app.picked_rows(&page), None);
        table.frame(select_all());
        table.app.actions.clear();
        table.frame(vec![egui::Event::Copy]);

        // #then every song is copied, in the list's order
        let every: Vec<String> = table
            .items
            .iter()
            .map(|(item, _, _)| item.uri().to_string())
            .collect();
        assert_eq!(copied(&table), every);

        // #when links are pasted into the editable playlist
        table.app.actions.clear();
        let links = "https://open.spotify.com/track/abc\nspotify:track:def";
        table.frame(vec![egui::Event::Paste(links.into())]);

        // #then the playlist is offered the pasted text
        assert!(matches!(
            table.app.actions.as_slice(),
            [Action::PasteSongs { playlist_id, text }] if playlist_id == "test" && text == links
        ));

        // #when a text field has focus
        table.app.actions.clear();
        table
            .ctx
            .memory_mut(|memory| memory.request_focus(egui::Id::unique("keyboard-filter")));
        table.frame(vec![]);
        table.frame(vec![egui::Event::Copy]);
        table.frame(vec![egui::Event::Paste("Queen".into())]);

        // #then the keys edit the text instead of the list
        assert!(table.app.actions.is_empty());
        assert_eq!(table.filter, "Queen");
        table
            .ctx
            .memory_mut(|memory| memory.surrender_focus(egui::Id::unique("keyboard-filter")));
        table.frame(vec![]);
        table.app.clear_picked_rows();
        table
            .ctx
            .memory_mut(|memory| memory.request_focus(egui::Id::unique("keyboard-filter")));
        table.frame(vec![]);
        table.frame(select_all());
        assert_eq!(table.app.picked_rows(&page), None);

        // #when a dialog is open over the list
        table
            .ctx
            .memory_mut(|memory| memory.surrender_focus(egui::Id::unique("keyboard-filter")));
        table.frame(vec![]);
        table.app.dialog = Some(Dialog::Shortcuts);
        table.frame(select_all());

        // #then the list behind it is left alone
        assert_eq!(table.app.picked_rows(&page), None);
        table.app.dialog = None;

        // #when the list is not an editable playlist
        table.editable = false;
        table.frame(vec![egui::Event::Paste(links.into())]);

        // #then nothing is pasted into it
        assert!(table.app.actions.is_empty());
    }

    /// Copying a row hidden in its playlist keeps the song's own
    /// availability: the destination playlist does not inherit this
    /// table's hide, and a genuinely unplayable song stays unplayable.
    #[test]
    fn copying_a_hidden_row_keeps_the_songs_availability() {
        let command = if cfg!(target_os = "macos") {
            egui::Modifiers::MAC_CMD | egui::Modifiers::COMMAND
        } else {
            egui::Modifiers::CTRL | egui::Modifiers::COMMAND
        };
        let select_all = vec![egui::Event::Key {
            key: egui::Key::A,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: command,
        }];
        let copied = |table: &KeyboardTable| match table.app.actions.as_slice() {
            [Action::CopySongs(items)] => items.clone(),
            other => panic!("expected one copy, got {other:?}"),
        };

        // #given one song hidden here and one really unplayable
        let mut table = KeyboardTable::new();
        table.editable = true;
        if let PlayableItem::Track(track) = &mut table.items[2].0 {
            track.is_playable = Some(false);
        }
        table.frame(vec![]);
        table.app.apply(
            Action::SetHiddenInPlaylist {
                playlist_uri: "spotify:playlist:test".into(),
                track_uri: "spotify:track:t_0".into(),
                hidden: true,
            },
            &table.ctx,
        );
        table.frame(vec![]);

        // #when every row is selected and copied
        table.frame(select_all);
        table.app.actions.clear();
        table.frame(vec![egui::Event::Copy]);

        // #then the hidden row carries the song's availability...
        let items = copied(&table);
        let hidden = items
            .iter()
            .find(|item| item.uri() == "spotify:track:t_0")
            .expect("the hidden song is copied");
        let PlayableItem::Track(hidden) = hidden else {
            panic!("expected a track");
        };
        assert_ne!(
            hidden.is_playable,
            Some(false),
            "the hide stays a display state"
        );
        // ...and the genuinely unplayable one keeps its state.
        let unplayable = items
            .iter()
            .find(|item| item.uri() == "spotify:track:t_2")
            .expect("the unplayable song is copied");
        let PlayableItem::Track(unplayable) = unplayable else {
            panic!("expected a track");
        };
        assert_eq!(unplayable.is_playable, Some(false));
    }

    /// Cut copies the picked songs and removes them from a playlist the
    /// account can edit; elsewhere it does nothing to the list (#539).
    #[test]
    fn cut_copies_and_removes_songs_from_an_editable_playlist() {
        let command = if cfg!(target_os = "macos") {
            egui::Modifiers::MAC_CMD | egui::Modifiers::COMMAND
        } else {
            egui::Modifiers::CTRL | egui::Modifiers::COMMAND
        };
        let select_all = vec![egui::Event::Key {
            key: egui::Key::A,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: command,
        }];

        // #given every song of an editable playlist is selected
        let mut table = KeyboardTable::new();
        table.editable = true;
        table.frame(vec![]);
        table.frame(select_all.clone());
        table.app.actions.clear();

        // #when the songs are cut
        table.frame(vec![egui::Event::Cut]);

        // #then they are copied and removed from the playlist
        let every: Vec<String> = table
            .items
            .iter()
            .map(|(item, _, _)| item.uri().to_string())
            .collect();
        match table.app.actions.as_slice() {
            [
                Action::CopySongs(copied),
                Action::RemoveFromPlaylist {
                    playlist_id, uris, ..
                },
            ] => {
                let copied: Vec<String> =
                    copied.iter().map(|item| item.uri().to_string()).collect();
                assert_eq!(copied, every);
                assert_eq!(playlist_id, "test");
                assert_eq!(uris, &every);
            }
            other => panic!("expected a copy and a removal, got {other:?}"),
        }

        // #when the list is not an editable playlist
        table.app.actions.clear();
        table.editable = false;
        table.frame(vec![]);
        table.frame(select_all);
        table.app.actions.clear();
        table.frame(vec![egui::Event::Cut]);

        // #then nothing is copied or removed
        assert!(table.app.actions.is_empty());
    }

    #[test]
    fn keyboard_arrows_follow_song_rows_and_enter_plays_the_focused_song() {
        let mut table = KeyboardTable::new();
        table.focus_song("Bohemian Rhapsody");
        table.key(egui::Key::ArrowUp);
        assert!(table.focused_label().starts_with("Play Bohemian Rhapsody,"));
        // Consecutive key frames cover repeat without relying on an idle pass
        // to establish a focus lock on each new row.
        table.key(egui::Key::ArrowDown);
        table.key(egui::Key::ArrowDown);
        assert!(table.focused_label().starts_with("Play Despacito,"));
        table.key(egui::Key::ArrowDown);
        table.key(egui::Key::ArrowDown);
        assert!(table.focused_label().starts_with("Play Ubermensch,"));
        table.key(egui::Key::ArrowUp);
        table.app.actions.clear();
        table.key(egui::Key::Enter);
        assert!(
            matches!(table.app.actions.as_slice(), [Action::PlayFromRow { uri, index: 2, .. }] if uri == "spotify:track:t_2")
        );
    }

    #[test]
    fn keyboard_arrows_follow_the_filtered_sorted_view() {
        let mut table = KeyboardTable::new();
        for index in [1, 3] {
            if let PlayableItem::Track(track) = &mut table.items[index].0 {
                track.artists[0].name = "Shared artist".into();
            }
        }
        table.filter = "Shared artist".into();
        table.app.table_sorts.insert(
            Page::Playlist("test".into()),
            TableSort {
                column: SortColumn::Title,
                ascending: false,
            },
        );
        table.focus_song("Ubermensch");
        table.key(egui::Key::ArrowDown);
        assert!(table.focused_label().starts_with("Play Cancion Animal,"));
        table.app.actions.clear();
        table.key(egui::Key::Enter);
        assert!(
            matches!(table.app.actions.as_slice(), [Action::PlayFromRow { context: RowContext::View { uris, .. }, uri, index: 1 }] if uri == "spotify:track:t_1" && uris.as_ref() == ["spotify:track:t_3", "spotify:track:t_1"])
        );
        table.filter = "Queen".into();
        table.focus_song("Bohemian Rhapsody");
        table.key(egui::Key::ArrowDown);
        assert!(table.focused_label().starts_with("Play Bohemian Rhapsody,"));
    }

    #[test]
    fn keyboard_arrows_work_after_clicking_a_song_body() {
        let mut table = KeyboardTable::new();
        let tree = table.frame(vec![]);
        let bounds = tree
            .nodes
            .iter()
            .find(|(_, node)| {
                node.label()
                    .is_some_and(|label| label.starts_with("Play Bohemian Rhapsody,"))
            })
            .unwrap()
            .1
            .bounds()
            .unwrap();
        let pos = pos2(bounds.x0 as f32 + 180.0, bounds.y0 as f32 + 8.0);
        for pressed in [true, false] {
            table.frame(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
        }
        assert!(table.app.actions.is_empty(), "a body click only selects");
        let page = Page::Playlist("test".into());
        assert_eq!(
            table.app.picked_rows(&page),
            Some(&[0].into_iter().collect())
        );
        table.key(egui::Key::ArrowDown);
        assert!(table.focused_label().starts_with("Play Cancion Animal,"));
        assert_eq!(
            table.app.picked_rows(&page),
            Some(&[1].into_iter().collect())
        );
        table.key(egui::Key::Enter);
        assert!(matches!(
            table.app.actions.as_slice(),
            [Action::PlayFromRow { index: 1, .. }]
        ));
    }

    #[test]
    fn shift_arrows_extend_and_shrink_selection_in_display_order() {
        let mut table = KeyboardTable::new();
        let page = Page::Playlist("test".into());
        table.app.table_sorts.insert(
            page.clone(),
            TableSort {
                column: SortColumn::Title,
                ascending: false,
            },
        );
        table.focus_song("Ubermensch");
        for (key, expected) in [
            (egui::Key::ArrowDown, vec![0, 1]),
            (egui::Key::ArrowDown, vec![0, 1, 2]),
            (egui::Key::ArrowUp, vec![0, 1]),
            (egui::Key::ArrowUp, vec![0]),
            (egui::Key::ArrowUp, vec![0]),
        ] {
            table.modified_key(key, egui::Modifiers::SHIFT);
            assert_eq!(
                table.app.picked_rows(&page),
                Some(&expected.into_iter().collect())
            );
        }
        table.key(egui::Key::ArrowDown);
        table.modified_key(egui::Key::ArrowDown, egui::Modifiers::SHIFT);
        assert_eq!(
            table.app.picked_rows(&page),
            Some(&[1, 2].into_iter().collect())
        );
    }

    #[test]
    fn delete_removes_selected_playlist_songs_and_respects_editing_guards() {
        let mut table = KeyboardTable::new();
        table.editable = true;
        table.focus_song("Bohemian Rhapsody");
        table.key(egui::Key::ArrowDown);
        table.key(egui::Key::Delete);
        assert!(matches!(table.app.actions.as_slice(),
            [Action::RemoveFromPlaylist { playlist_id, uris, .. }]
                if playlist_id == "test" && uris == &["spotify:track:t_1"]));
        table.app.actions.clear();
        table.modified_key(egui::Key::ArrowDown, egui::Modifiers::SHIFT);
        table.key(egui::Key::Delete);
        assert!(matches!(table.app.actions.as_slice(),
            [Action::RemoveFromPlaylist { playlist_id, uris, positions }]
                if playlist_id == "test" && uris == &["spotify:track:t_1", "spotify:track:t_2"]
                    && positions == &[1, 2]));
        table.app.actions.clear();
        table.editable = false;
        table.key(egui::Key::Delete);
        assert!(table.app.actions.is_empty());
        table.editable = true;
        table.app.dialog = Some(Dialog::Shortcuts);
        table.key(egui::Key::Delete);
        assert!(table.app.actions.is_empty());
        table.app.dialog = None;
        table
            .ctx
            .memory_mut(|memory| memory.request_focus(egui::Id::unique("keyboard-filter")));
        table.frame(vec![]);
        table.key(egui::Key::Delete);
        assert!(table.app.actions.is_empty());
    }

    #[test]
    fn backspace_removes_playlist_songs_only_on_macos_and_respects_editing_guards() {
        let mut table = KeyboardTable::new();
        table.editable = true;
        table.focus_song("Bohemian Rhapsody");
        table.key(egui::Key::ArrowDown);
        table.modified_key(egui::Key::ArrowDown, egui::Modifiers::SHIFT);
        table.key(egui::Key::Backspace);
        if cfg!(target_os = "macos") {
            assert!(matches!(table.app.actions.as_slice(),
                [Action::RemoveFromPlaylist { playlist_id, uris, .. }]
                    if playlist_id == "test" && uris == &["spotify:track:t_1", "spotify:track:t_2"]));
        } else {
            assert!(table.app.actions.is_empty());
        }
        table.app.actions.clear();
        table.editable = false;
        table.key(egui::Key::Backspace);
        assert!(table.app.actions.is_empty());
        table.editable = true;
        table.app.dialog = Some(Dialog::Shortcuts);
        table.key(egui::Key::Backspace);
        assert!(table.app.actions.is_empty());
        table.app.dialog = None;
        table
            .ctx
            .memory_mut(|memory| memory.request_focus(egui::Id::unique("keyboard-filter")));
        table.frame(vec![]);
        table.key(egui::Key::Backspace);
        assert!(table.app.actions.is_empty());
    }

    #[test]
    fn delete_does_not_remove_replacement_rows_after_a_refresh() {
        let mut table = KeyboardTable::new();
        table.editable = true;
        table.focus_song("Bohemian Rhapsody");
        table.key(egui::Key::ArrowDown);
        assert!(
            table
                .app
                .picked_rows(&Page::Playlist("test".into()))
                .is_some()
        );
        table.items.swap(1, 2);
        table.items_revision += 1;
        table.key(egui::Key::Delete);
        assert!(
            table
                .app
                .picked_rows(&Page::Playlist("test".into()))
                .is_none()
        );
        assert!(table.app.actions.is_empty());
    }

    #[test]
    fn delete_leaves_the_playlist_alone_while_a_row_menu_is_open() {
        let mut table = KeyboardTable::new();
        table.editable = true;
        table.focus_song("Bohemian Rhapsody");
        table.key(egui::Key::ArrowDown);
        let tree = table.frame(vec![]);
        let bounds = tree
            .nodes
            .iter()
            .find(|(id, _)| *id == tree.focus)
            .unwrap()
            .1
            .bounds()
            .unwrap();
        let pos = pos2(bounds.x0 as f32 + 180.0, bounds.y0 as f32 + 8.0);
        for pressed in [true, false] {
            table.frame(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Secondary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
        }
        assert!(egui::Popup::is_any_open(&table.ctx));
        table.key(egui::Key::Backspace);
        assert!(table.app.actions.is_empty());
        table.key(egui::Key::Delete);
        assert!(table.app.actions.is_empty());
    }

    #[test]
    fn keyboard_tab_reaches_row_controls_and_arrows_leave_the_filter_alone() {
        let mut table = KeyboardTable::new();
        let row = table.focus_song("Bohemian Rhapsody");
        table.key(egui::Key::Tab);
        let tree = table.frame(vec![]);
        assert_ne!(tree.focus, row);
        assert_eq!(table.focused_label(), "Queen");
        table
            .ctx
            .memory_mut(|memory| memory.request_focus(egui::Id::unique("keyboard-filter")));
        table.frame(vec![]);
        table.key(egui::Key::ArrowDown);
        assert!(
            table
                .ctx
                .memory(|memory| memory.has_focus(egui::Id::unique("keyboard-filter")))
        );
        assert!(table.app.actions.is_empty());
    }

    #[test]
    fn keyboard_arrows_scroll_through_virtual_rows_including_duplicate_songs() {
        let mut table = KeyboardTable::new();
        table.height = 240.0;
        table.items = vec![table.items[0].clone(); 40];
        let first = table.focus_song("Bohemian Rhapsody");
        for press in 1..=25 {
            // The focus moves on the key's own frame, and the next frame
            // shows the row whole: never cut off at the edge, as every
            // other press once left it, 4 points of it showing.
            let on_key = table.key(egui::Key::ArrowDown);
            let tree = table.frame(vec![]);
            assert_eq!(
                on_key.focus, tree.focus,
                "press {press}: the focus moved on the key"
            );
            let bounds = focused_bounds(&tree);
            assert!(
                shows_whole(bounds, table.height),
                "press {press}: the focused row shows whole: {bounds:?}"
            );
        }
        let tree = table.frame(vec![]);
        assert_ne!(
            tree.focus, first,
            "duplicate songs must have distinct row focus"
        );
        let node = &tree
            .nodes
            .iter()
            .find(|(id, _)| *id == tree.focus)
            .unwrap()
            .1;
        let bounds = node.bounds().unwrap();
        assert!(
            bounds.y0 >= 0.0 && bounds.y1 <= f64::from(table.height),
            "focused row must scroll into view: {bounds:?}"
        );
        table.app.actions.clear();
        table.key(egui::Key::Enter);
        assert!(matches!(
            table.app.actions.as_slice(),
            [Action::PlayFromRow { index: 25, .. }]
        ));
    }

    /// The row an arrow key reaches shows whole on the key's own frame:
    /// the table is asked to scroll there before it lays its rows out,
    /// and fastframe-ui's table scrolls a page that does not animate its
    /// scrolling (this test's) on the frame it is asked.
    #[test]
    fn the_row_an_arrow_key_reaches_shows_whole_on_the_keys_own_frame() {
        let mut table = KeyboardTable::new();
        table.height = 240.0;
        table.items = vec![table.items[0].clone(); 40];
        table.focus_song("Bohemian Rhapsody");
        for press in 1..=25 {
            let bounds = focused_bounds(&table.key(egui::Key::ArrowDown));
            assert!(
                shows_whole(bounds, table.height),
                "press {press}, on the key's frame: {bounds:?}"
            );
        }
    }

    /// The same on a page that animates its scrolling, as the app's own
    /// pages do (src/ui/mod.rs): the scroll to the arrowed row lands on the
    /// key's frame there too, instead of easing in over the next frames.
    #[test]
    fn the_arrowed_row_shows_whole_on_the_keys_own_frame_on_an_animated_page() {
        let mut table = KeyboardTable::new();
        table.animated = true;
        table.height = 240.0;
        table.items = vec![table.items[0].clone(); 40];
        table.focus_song("Bohemian Rhapsody");
        for press in 1..=25 {
            let bounds = focused_bounds(&table.key(egui::Key::ArrowDown));
            assert!(
                shows_whole(bounds, table.height),
                "press {press}, on the key's frame: {bounds:?}"
            );
        }
        for press in 1..=10 {
            let bounds = focused_bounds(&table.key(egui::Key::ArrowUp));
            assert!(
                shows_whole(bounds, table.height),
                "up press {press}, on the key's frame: {bounds:?}"
            );
        }
    }

    /// The bounds of the focused node.
    fn focused_bounds(tree: &egui::accesskit::TreeUpdate) -> egui::accesskit::Rect {
        tree.nodes
            .iter()
            .find(|(id, _)| *id == tree.focus)
            .and_then(|(_, node)| node.bounds())
            .expect("the focused row")
    }

    /// Whether a row at `bounds` shows whole in a page `height` tall.
    fn shows_whole(bounds: egui::accesskit::Rect, height: f32) -> bool {
        bounds.y0 >= 0.0
            && bounds.y1 <= f64::from(height)
            && bounds.y1 - bounds.y0 >= f64::from(theme::ROW_HEIGHT) - 0.5
    }

    /// The bounds of the node labelled `label`, if the frame has one.
    fn node_bounds(
        tree: &egui::accesskit::TreeUpdate,
        label: &str,
    ) -> Option<egui::accesskit::Rect> {
        tree.nodes
            .iter()
            .find(|(_, node)| node.label() == Some(label))
            .and_then(|(_, node)| node.bounds())
    }

    /// The album, date and play count columns leave a narrow window, as
    /// the song lists' columns always did, heading and cells alike.
    #[test]
    fn the_song_table_drops_the_album_column_in_a_narrow_window() {
        let mut table = KeyboardTable::new();
        let tree = table.frame(vec![]);
        assert!(
            node_bounds(&tree, "ALBUM").is_some(),
            "a wide table has the album"
        );
        assert!(node_bounds(&tree, "A Night at the Opera").is_some());
        table.width = 540.0;
        table.frame(vec![]);
        let tree = table.frame(vec![]);
        assert!(
            node_bounds(&tree, "ALBUM").is_none(),
            "a narrow table drops it"
        );
        assert!(node_bounds(&tree, "A Night at the Opera").is_none());
        assert!(node_bounds(&tree, "TITLE").is_some());
    }

    /// Dragging a column's heading sideways moves the column, cells and
    /// all, and the songs still play and pick from the rows.
    #[test]
    fn dragging_a_column_heading_moves_the_column() {
        let mut table = KeyboardTable::new();
        let tree = table.frame(vec![]);
        let album = node_bounds(&tree, "ALBUM").expect("the album heading");
        let title = node_bounds(&tree, "TITLE").expect("the title heading");
        assert!(album.x0 > title.x0);
        let from = pos2(
            ((album.x0 + album.x1) / 2.0) as f32,
            ((album.y0 + album.y1) / 2.0) as f32,
        );
        let to = pos2(title.x0 as f32 + 4.0, from.y);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        table.frame(vec![egui::Event::PointerMoved(from), button(from, true)]);
        table.frame(vec![egui::Event::PointerMoved(from - vec2(30.0, 0.0))]);
        table.frame(vec![egui::Event::PointerMoved(to)]);
        table.frame(vec![button(to, false)]);
        let tree = table.frame(vec![]);
        let album = node_bounds(&tree, "ALBUM").expect("the album heading");
        let title = node_bounds(&tree, "TITLE").expect("the title heading");
        assert!(album.x0 < title.x0, "the album moved before the title");
        let album_cell = node_bounds(&tree, "A Night at the Opera").expect("the album link");
        let artist = node_bounds(&tree, "Queen").expect("the artist link");
        assert!(album_cell.x0 < artist.x0, "the cells moved with it");
        assert_eq!(
            table.app.table_sorts.get(&Page::Playlist("test".into())),
            None,
            "a drag is not a click"
        );
    }

    /// The table has no scrolling of its own: a wheel over its rows
    /// scrolls the page, hero and all.
    #[test]
    fn a_wheel_over_the_song_table_scrolls_the_page() {
        let mut table = KeyboardTable::new();
        table.height = 300.0;
        let base = table.items[0].clone();
        table.items = (0..40)
            .map(|n| {
                let mut item = base.clone();
                if let PlayableItem::Track(track) = &mut item.0 {
                    track.name = format!("Song {n}");
                    track.uri = format!("spotify:track:s_{n}");
                }
                item
            })
            .collect();
        let first_shown = |tree: &egui::accesskit::TreeUpdate| {
            tree.nodes
                .iter()
                .filter_map(|(_, node)| {
                    let label = node.label()?;
                    let rest = label.strip_prefix("Play Song ")?;
                    let number: usize = rest.split(',').next()?.parse().ok()?;
                    let bounds = node.bounds()?;
                    (bounds.y1 > 60.0).then_some((bounds.y0, number))
                })
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .map(|(_, number)| number)
        };
        let tree = table.frame(vec![]);
        assert_eq!(first_shown(&tree), Some(0));
        let over = pos2(500.0, 200.0);
        table.frame(vec![
            egui::Event::PointerMoved(over),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0.0, -600.0),
                modifiers: egui::Modifiers::NONE,
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
            },
        ]);
        let mut tree = table.frame(vec![]);
        for _ in 0..30 {
            tree = table.frame(vec![]);
        }
        assert!(
            first_shown(&tree).is_some_and(|number| number >= 5),
            "the page scrolled: {:?}",
            first_shown(&tree)
        );
    }

    #[test]
    fn table_row_cache_hits_until_revision_or_generation_changes() {
        let mut app = test_app();
        let mut builds = 0;
        let page = Page::LikedSongs;
        cached_table_items(&mut app, page.clone(), 1, 0, 0, || {
            builds += 1;
            make_test_tracks()
        });
        cached_table_items(&mut app, page.clone(), 1, 0, 0, || {
            builds += 1;
            panic!("cache hit rebuilt the table");
        });
        assert_eq!(builds, 1);
        cached_table_items(&mut app, page.clone(), 1, 1, 0, || {
            builds += 1;
            make_test_tracks()
        });
        assert_eq!(builds, 2, "revision change must rebuild");
        cached_table_items(&mut app, page, 2, 1, 0, || {
            builds += 1;
            make_test_tracks()
        });
        assert_eq!(builds, 3, "generation change must rebuild");
    }

    #[test]
    fn table_row_cache_memory_counts_nested_metadata_on_a_large_collection() {
        let mut app = test_app();
        let items = make_large_tracks(500);
        let names_only = names_only_bytes(&items);
        assert_eq!(app.table_rows_retained_bytes(), 0);
        cached_table_items(&mut app, Page::LikedSongs, 0, 0, 0, || items);
        let after = app.table_rows_retained_bytes();
        assert!(
            after > names_only,
            "retained bytes must include nested album, artist, and image strings, not just titles: names_only={names_only} after={after}"
        );
        assert!(
            after > 80_000,
            "500 tracks with nested metadata should retain a substantial copy: {after}"
        );
    }

    /// A radio's More menu is as narrow as every other item menu, not as
    /// wide as the page.
    #[test]
    fn the_radio_menu_keeps_the_width_of_other_menus() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        theme::install(&ctx);
        let mut app = test_app();
        let mut frame = |events| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1240.0, 520.0))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    actions_row(
                        &mut app,
                        ui,
                        Actions {
                            play_uri: Some("spotify:station:track:seed".into()),
                            view: Some(vec!["spotify:track:a".to_string()].into()),
                            saved: None,
                            saved_icons: (Icon::CirclePlus, Icon::CircleCheck),
                            saved_tooltips: Default::default(),
                            owned_playlist: None,
                            reload: Some((Page::Radio("spotify:track:seed".into()), false)),
                            name: "Seed Radio",
                            save_radio: Some("spotify:track:seed".into()),
                            plays_shown_rows: false,
                            view_loading: false,
                        },
                        None,
                    )
                },
            );
            output.textures_delta.clear();
            output.platform_output.accesskit_update.unwrap()
        };
        frame(vec![]);
        let closed = frame(vec![]);
        let more = closed
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some("More"))
            .and_then(|(_, node)| node.bounds())
            .expect("a More button");
        let pos = pos2(
            ((more.x0 + more.x1) / 2.0) as f32,
            ((more.y0 + more.y1) / 2.0) as f32,
        );
        frame(vec![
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
        ]);
        let open = frame(vec![]);
        let refresh = open
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some("Refresh"))
            .and_then(|(_, node)| node.bounds())
            .expect("the open menu");
        assert!(
            refresh.width() <= 320.0,
            "the menu must not stretch across the page: {}",
            refresh.width()
        );
    }

    #[test]
    fn playlist_refresh_lives_in_more_and_accepts_pointer_and_keyboard() {
        use egui::accesskit::{Action as AccessibleAction, ActionRequest, TreeId};
        for width in [400.0, 800.0] {
            for activation in [None, Some(egui::Key::Enter), Some(egui::Key::Space)] {
                let ctx = egui::Context::default();
                ctx.enable_accesskit();
                theme::install(&ctx);
                let mut app = test_app();
                let mut filter = String::new();
                let mut frame = |loading, events| {
                    app.actions.clear();
                    let mut output = ctx.run_ui(
                        egui::RawInput {
                            screen_rect: Some(Rect::from_min_size(
                                egui::Pos2::ZERO,
                                vec2(width, 520.0),
                            )),
                            events,
                            ..Default::default()
                        },
                        |ui| {
                            actions_row(
                                &mut app,
                                ui,
                                Actions {
                                    play_uri: Some("spotify:playlist:test".into()),
                                    view: None,
                                    saved: None,
                                    saved_icons: (Icon::CirclePlus, Icon::CircleCheck),
                                    saved_tooltips: Default::default(),
                                    owned_playlist: None,
                                    reload: Some((Page::Playlist("test".into()), loading)),
                                    name: "Test",
                                    save_radio: None,
                                    plays_shown_rows: false,
                                    view_loading: false,
                                },
                                Some(&mut filter),
                            )
                        },
                    );
                    output.textures_delta.clear();
                    (
                        output.platform_output.accesskit_update.unwrap(),
                        std::mem::take(&mut app.actions),
                    )
                };
                let locate = |tree: &egui::accesskit::TreeUpdate, label: &str| {
                    let (id, node) = tree
                        .nodes
                        .iter()
                        .find(|(_, n)| n.label() == Some(label))
                        .unwrap_or_else(|| panic!("missing {label}"));
                    let b = node.bounds().unwrap();
                    (
                        *id,
                        pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32),
                    )
                };
                let click = |pos| {
                    vec![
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
                    ]
                };
                frame(false, vec![]);
                let (closed, _) = frame(false, vec![]);
                assert!(
                    !closed
                        .nodes
                        .iter()
                        .any(|(_, n)| n.label() == Some("Refresh")),
                    "no toolbar refresh control"
                );
                let (_, more) = locate(&closed, "More");
                frame(false, click(more));
                // A menu's first frame only measures it.
                frame(false, vec![]);
                let (open, _) = frame(false, vec![]);
                let (refresh, pos) = locate(&open, "Refresh");
                assert!(pos.x >= 0.0 && pos.x <= width && pos.y <= 520.0);
                let events = if let Some(key) = activation {
                    frame(
                        false,
                        vec![egui::Event::AccessKitActionRequest(ActionRequest {
                            action: AccessibleAction::Focus,
                            target_tree: TreeId::ROOT,
                            target_node: refresh,
                            data: None,
                        })],
                    );
                    vec![egui::Event::Key {
                        key,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }]
                } else {
                    click(pos)
                };
                let (_, actions) = frame(false, events);
                assert!(
                    matches!(actions.as_slice(), [Action::Reload(Page::Playlist(id))] if id == "test"),
                    "{activation:?} at {width}: {actions:?}"
                );
                frame(true, vec![]);
                frame(true, click(more));
                frame(true, vec![]);
                let (busy, _) = frame(true, vec![]);
                let (_, disabled) = locate(&busy, "Refreshing…");
                assert!(
                    busy.nodes
                        .iter()
                        .any(|(_, n)| n.label() == Some("Refreshing…") && n.is_disabled())
                );
                let (_, actions) = frame(true, click(disabled));
                assert!(
                    actions.is_empty(),
                    "an in-flight refresh cannot be repeated"
                );
                app.backend.shutdown();
            }
        }
    }

    #[test]
    fn collection_shuffle_button_changes_mode_without_starting_playback() {
        let ctx = egui::Context::default();
        let mut app = test_app();
        let input = |events| egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 600.0),
            )),
            events,
            ..Default::default()
        };
        let mut draw = |events| {
            let mut output = ctx.run_ui(input(events), |ui| {
                actions_row(
                    &mut app,
                    ui,
                    Actions {
                        play_uri: Some("spotify:playlist:test".into()),
                        view: None,
                        saved: None,
                        saved_icons: (Icon::CirclePlus, Icon::CircleCheck),
                        saved_tooltips: Default::default(),
                        owned_playlist: None,
                        reload: None,
                        name: "Test",
                        save_radio: None,
                        plays_shown_rows: false,
                        view_loading: false,
                    },
                    None,
                );
            });
            output.textures_delta.clear();
        };

        draw(vec![]);
        let pos = egui::pos2(87.0, 28.0);
        draw(vec![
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
        ]);

        assert!(
            matches!(app.actions.as_slice(), [Action::SetShuffle(true)]),
            "shuffle must not start playback: {:?}",
            app.actions
        );
    }

    #[test]
    fn hovered_collection_shuffle_button_stays_green_while_on() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut app = test_app();
        app.apply(Action::SetShuffle(true), &ctx);
        app.actions.clear();
        let mut draw = |events| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(800.0, 600.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    actions_row(
                        &mut app,
                        ui,
                        Actions {
                            play_uri: Some("spotify:playlist:test".into()),
                            view: None,
                            saved: None,
                            saved_icons: (Icon::CirclePlus, Icon::CircleCheck),
                            saved_tooltips: Default::default(),
                            owned_playlist: None,
                            reload: None,
                            name: "Test",
                            save_radio: None,
                            plays_shown_rows: false,
                            view_loading: false,
                        },
                        None,
                    );
                },
            );
            output.textures_delta.clear();
            output
                .shapes
                .into_iter()
                .filter_map(|shape| match shape.shape {
                    // Icons are textured rects tinted by their fill.
                    egui::Shape::Rect(rect) if rect.brush.is_some() => Some(rect.fill),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };

        draw(vec![]);
        let tints = draw(vec![egui::Event::PointerMoved(egui::pos2(87.0, 28.0))]);

        assert!(
            tints.contains(&app.palette.accent_hover),
            "a hovered shuffle button must still show that shuffle is on: {tints:?}"
        );
        assert!(!tints.contains(&app.palette.text), "{tints:?}");
    }

    #[test]
    fn sorted_collection_play_button_plays_context_when_shuffling() {
        let ctx = egui::Context::default();
        let mut app = test_app();
        app.apply(Action::SetShuffle(true), &ctx);
        app.actions.clear();

        let input_layout = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 600.0),
            )),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input_layout, |ui| {
            actions_row(
                &mut app,
                ui,
                Actions {
                    play_uri: Some("spotify:playlist:test".into()),
                    view: Some(Arc::from([
                        "spotify:track:1".into(),
                        "spotify:track:2".into(),
                    ])),
                    saved: None,
                    saved_icons: (Icon::CirclePlus, Icon::CircleCheck),
                    saved_tooltips: Default::default(),
                    owned_playlist: None,
                    reload: None,
                    name: "Test",
                    save_radio: None,
                    plays_shown_rows: false,
                    view_loading: false,
                },
                None,
            );
        });
        out.textures_delta.clear();

        let click_pos = egui::pos2(28.0, 28.0);
        let input_click = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 600.0),
            )),
            events: vec![
                egui::Event::PointerMoved(click_pos),
                egui::Event::PointerButton {
                    pos: click_pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos: click_pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            ..Default::default()
        };

        let mut output = ctx.run_ui(input_click, |ui| {
            actions_row(
                &mut app,
                ui,
                Actions {
                    play_uri: Some("spotify:playlist:test".into()),
                    view: Some(Arc::from([
                        "spotify:track:1".into(),
                        "spotify:track:2".into(),
                    ])),
                    saved: None,
                    saved_icons: (Icon::CirclePlus, Icon::CircleCheck),
                    saved_tooltips: Default::default(),
                    owned_playlist: None,
                    reload: None,
                    name: "Test",
                    save_radio: None,
                    plays_shown_rows: false,
                    view_loading: false,
                },
                None,
            );
        });
        output.textures_delta.clear();

        assert!(
            matches!(
                app.actions.as_slice(),
                [Action::PlayContext {
                    uri,
                    offset_uri: None,
                    offset_index: None,
                }] if uri == "spotify:playlist:test"
            ),
            "expected PlayContext, got {:?}",
            app.actions
        );
    }

    #[test]
    fn sorted_collection_play_button_plays_from_top_when_not_shuffling() {
        let ctx = egui::Context::default();
        let mut app = test_app();
        app.apply(Action::SetShuffle(false), &ctx);
        app.actions.clear();

        let input_layout = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 600.0),
            )),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input_layout, |ui| {
            actions_row(
                &mut app,
                ui,
                Actions {
                    play_uri: Some("spotify:playlist:test".into()),
                    view: Some(Arc::from([
                        "spotify:track:1".into(),
                        "spotify:track:2".into(),
                    ])),
                    saved: None,
                    saved_icons: (Icon::CirclePlus, Icon::CircleCheck),
                    saved_tooltips: Default::default(),
                    owned_playlist: None,
                    reload: None,
                    name: "Test",
                    save_radio: None,
                    plays_shown_rows: false,
                    view_loading: false,
                },
                None,
            );
        });
        out.textures_delta.clear();

        let click_pos = egui::pos2(28.0, 28.0);
        let input_click = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 600.0),
            )),
            events: vec![
                egui::Event::PointerMoved(click_pos),
                egui::Event::PointerButton {
                    pos: click_pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos: click_pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            ..Default::default()
        };

        let mut output = ctx.run_ui(input_click, |ui| {
            actions_row(
                &mut app,
                ui,
                Actions {
                    play_uri: Some("spotify:playlist:test".into()),
                    view: Some(Arc::from([
                        "spotify:track:1".into(),
                        "spotify:track:2".into(),
                    ])),
                    saved: None,
                    saved_icons: (Icon::CirclePlus, Icon::CircleCheck),
                    saved_tooltips: Default::default(),
                    owned_playlist: None,
                    reload: None,
                    name: "Test",
                    save_radio: None,
                    plays_shown_rows: false,
                    view_loading: false,
                },
                None,
            );
        });
        output.textures_delta.clear();

        assert!(
            matches!(
                app.actions.as_slice(),
                [Action::PlayFromRow {
                    context: RowContext::View { uris, context_uri, .. },
                    index: 0,
                    ..
                }] if uris.as_ref() == ["spotify:track:1", "spotify:track:2"] && context_uri == "spotify:playlist:test"
            ),
            "expected PlayFromRow, got {:?}",
            app.actions
        );
    }

    #[test]
    fn sorted_collection_play_button_preserves_filtered_view_when_shuffling() {
        let ctx = egui::Context::default();
        let mut app = test_app();
        app.apply(Action::SetShuffle(true), &ctx);
        app.actions.clear();

        let input_layout = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 600.0),
            )),
            ..Default::default()
        };
        let mut filter = "filter".to_string();
        let mut out = ctx.run_ui(input_layout, |ui| {
            actions_row(
                &mut app,
                ui,
                Actions {
                    play_uri: Some("spotify:playlist:test".into()),
                    view: Some(Arc::from([
                        "spotify:track:1".into(),
                        "spotify:track:2".into(),
                    ])),
                    saved: None,
                    saved_icons: (Icon::CirclePlus, Icon::CircleCheck),
                    saved_tooltips: Default::default(),
                    owned_playlist: None,
                    reload: None,
                    name: "Test",
                    save_radio: None,
                    plays_shown_rows: false,
                    view_loading: false,
                },
                Some(&mut filter),
            );
        });
        out.textures_delta.clear();

        let click_pos = egui::pos2(28.0, 28.0);
        let input_click = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 600.0),
            )),
            events: vec![
                egui::Event::PointerMoved(click_pos),
                egui::Event::PointerButton {
                    pos: click_pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos: click_pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            ..Default::default()
        };

        let mut output = ctx.run_ui(input_click, |ui| {
            actions_row(
                &mut app,
                ui,
                Actions {
                    play_uri: Some("spotify:playlist:test".into()),
                    view: Some(Arc::from([
                        "spotify:track:1".into(),
                        "spotify:track:2".into(),
                    ])),
                    saved: None,
                    saved_icons: (Icon::CirclePlus, Icon::CircleCheck),
                    saved_tooltips: Default::default(),
                    owned_playlist: None,
                    reload: None,
                    name: "Test",
                    save_radio: None,
                    plays_shown_rows: false,
                    view_loading: false,
                },
                Some(&mut filter),
            );
        });
        output.textures_delta.clear();

        assert!(
            matches!(
                app.actions.as_slice(),
                [Action::PlayFromRow {
                    context: RowContext::View { uris, context_uri, .. },
                    index: 0,
                    ..
                }] if uris.as_ref() == ["spotify:track:1", "spotify:track:2"] && context_uri == "spotify:playlist:test"
            ),
            "expected PlayFromRow with filtered view, got {:?}",
            app.actions
        );
    }

    #[test]
    fn table_row_cache_drops_when_the_backing_page_is_evicted() {
        let mut app = test_app();
        let page = Page::Playlist("pl-gone".into());
        app.playlist_pages
            .insert("pl-gone".into(), PlaylistPage::default());
        cached_table_items(&mut app, page.clone(), 1, 0, 0, make_test_tracks);
        assert!(app.table_rows.contains_key(&page));
        app.playlist_pages.remove("pl-gone");
        app.open(Page::LikedSongs);
        assert!(
            !app.table_rows.contains_key(&page),
            "evicting the page map must drop the table-row copy"
        );
    }

    #[test]
    fn table_row_cache_keeps_at_most_two_pages() {
        let mut app = test_app();
        for i in 0..5 {
            let page = Page::Playlist(format!("pl{i}"));
            app.playlist_pages
                .insert(format!("pl{i}"), PlaylistPage::default());
            app.history.push(page.clone());
            app.history_index = app.history.len() - 1;
            cached_table_items(&mut app, page, 1, 0, 0, make_test_tracks);
        }
        assert_eq!(app.table_rows.len(), 2);
        assert!(
            app.table_rows.contains_key(&Page::Playlist("pl4".into())),
            "the open page stays"
        );
    }

    #[test]
    fn album_with_hidden_first_page_loads_more_before_disabling_play() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        theme::install(&ctx);
        let mut app = test_app();
        app.network_reachable = true;
        app.local_ready = true;
        let album_id = "alb-more";
        let album_uri = format!("spotify:album:{album_id}");
        let mut tracks = Vec::new();
        for i in 0..50 {
            let track_uri = format!("spotify:track:{i}");
            app.hidden_songs
                .entry(album_uri.clone())
                .or_default()
                .insert(track_uri.clone());
            tracks.push(crate::api::models::Track {
                id: Some(format!("{i}")),
                uri: track_uri,
                name: format!("Track {i}"),
                is_playable: Some(true),
                ..Default::default()
            });
        }
        app.album_pages.insert(
            album_id.into(),
            crate::model::AlbumPage {
                album: crate::model::Loadable::Loaded(crate::api::models::Album {
                    id: album_id.into(),
                    uri: album_uri,
                    name: "Long Album".into(),
                    total_tracks: Some(120),
                    ..Default::default()
                }),
                tracks: crate::model::PagedList {
                    items: tracks,
                    total: Some(120),
                    next_offset: Some(50),
                    loaded_once: true,
                    ..Default::default()
                },
                ..Default::default()
            },
        );
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 900.0),
                )),
                ..Default::default()
            },
            |ui| album(&mut app, ui, album_id),
        );
        output.textures_delta.clear();
        assert!(
            app.actions.iter().any(
                |action| matches!(action, Action::LoadMore(Page::Album(id)) if id == album_id)
            ),
            "expected LoadMore for partially loaded album with hidden first page: {:?}",
            app.actions
        );
        let tree = output.platform_output.accesskit_update.unwrap();
        assert!(
            tree.nodes
                .iter()
                .any(|(_, node)| node.label() == Some("Loading…")),
            "expected Play button to show a loading spinner while fetching more tracks"
        );
        // Even with 49 playable rows loaded out of 120, keep loading the rest
        // before enabling Play so tracks 51-120 are not dropped.
        app.actions.clear();
        if let Some(hidden) = app
            .hidden_songs
            .get_mut(&format!("spotify:album:{album_id}"))
        {
            hidden.retain(|uri| uri == "spotify:track:0");
        }
        app.hidden_songs_revision = app.hidden_songs_revision.wrapping_add(1);
        let mut partial_output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 900.0),
                )),
                ..Default::default()
            },
            |ui| album(&mut app, ui, album_id),
        );
        partial_output.textures_delta.clear();
        let cache_id = egui::Id::unique("table-view-cache").with(Page::Album(album_id.to_string()));
        let cached_len = ctx.data(|data| {
            data.get_temp::<Arc<TableCache>>(cache_id)
                .and_then(|cache| cache.view_uris.as_ref().map(|uris| uris.len()))
        });
        assert_eq!(
            cached_len,
            Some(49),
            "expected rebuilt playback view to carry the 49 playable tracks"
        );
        assert!(
            app.actions.iter().any(
                |action| matches!(action, Action::LoadMore(Page::Album(id)) if id == album_id)
            ),
            "expected LoadMore for partially loaded album with one hidden track: {:?}",
            app.actions
        );
        let partial_tree = partial_output.platform_output.accesskit_update.unwrap();
        assert!(
            partial_tree
                .nodes
                .iter()
                .any(|(_, node)| node.label() == Some("Loading…")),
            "expected Play button to stay loading until every track window is loaded"
        );

        // An unloaded prefix (base_offset > 0, next_offset == None) is still
        // incomplete and triggers a LoadMore reset from offset 0.
        app.actions.clear();
        if let Some(page) = app.album_pages.get_mut(album_id) {
            page.tracks.base_offset = 70;
            page.tracks.next_offset = None;
        }
        let mut gap_output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 900.0),
                )),
                ..Default::default()
            },
            |ui| album(&mut app, ui, album_id),
        );
        gap_output.textures_delta.clear();
        assert!(
            app.actions.iter().any(
                |action| matches!(action, Action::LoadMore(Page::Album(id)) if id == album_id)
            ),
            "expected LoadMore when album prefix is missing: {:?}",
            app.actions
        );
        let gap_tree = gap_output.platform_output.accesskit_update.unwrap();
        assert!(
            gap_tree
                .nodes
                .iter()
                .any(|(_, node)| node.label() == Some("Loading…")),
            "expected Play button to stay loading while fetching the missing prefix"
        );
        // If a later page fails while the hidden album still holds its partial
        // track list, header Play stays disabled (no truncated playback) and
        // Retry is shown.
        app.actions.clear();
        if let Some(page) = app.album_pages.get_mut(album_id) {
            page.tracks.base_offset = 0;
            page.tracks.loading = false;
            page.tracks.next_offset = Some(50);
            page.tracks.error = Some("network timeout".into());
        }
        let mut failed_output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 900.0),
                )),
                ..Default::default()
            },
            |ui| album(&mut app, ui, album_id),
        );
        failed_output.textures_delta.clear();
        let failed_tree = failed_output.platform_output.accesskit_update.unwrap();
        assert!(
            failed_tree
                .nodes
                .iter()
                .any(|(_, node)| node.label() == Some("Retry")),
            "expected Retry button after failed album page"
        );
        let (_, play_node) = failed_tree
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some("Play"))
            .expect("expected header Play button");
        assert!(
            play_node.is_disabled(),
            "expected header Play to stay disabled after a failed album page"
        );

        // Retrying a missing prefix resets the album load to offset 0.
        if let Some(page) = app.album_pages.get_mut(album_id) {
            page.tracks.base_offset = 70;
            page.tracks.next_offset = None;
            page.tracks.error = None;
        }
        app.apply(Action::LoadMore(Page::Album(album_id.into())), &ctx);
        let page = app.album_pages.get(album_id).unwrap();
        assert_eq!(page.tracks.base_offset, 0);
        assert!(page.tracks.loading);
        app.backend.shutdown();
    }
}
