//! Playlist, album, and Liked Songs pages: a hero, actions, and a track table.

use egui::{Align, Layout, Rect, Sense, Vec2, pos2, vec2};

use crate::api::models::{Album, PlayableItem, Playlist, pick_image};
use crate::app::App;
use crate::model::{
    Action, Dialog, DragTrack, Loadable, Page, PagedList, RowContext, SortColumn, TableSort,
};
use crate::theme::{self, Icon, Palette};
use crate::util;

use super::widgets::{self, TrackRow};

pub struct Hero<'a> {
    pub image: Option<&'a str>,
    pub liked: bool,
    pub kind: &'a str,
    pub title: &'a str,
    pub description: Option<String>,
    pub byline: Vec<(String, Option<Page>)>,
    pub round: bool,
}

/// The colour Liked Songs washes its page with, having no cover to blur.
const LIKED_WASH: egui::Color32 = egui::Color32::from_rgb(0x50, 0x38, 0xc8);

/// The head of a page with artwork of its own: a blur of that artwork
/// washes the top of the page, the cover stands large on a deep shadow,
/// and the kind, title, description, and byline rise from its foot.
pub fn hero(app: &mut App, ui: &mut egui::Ui, hero: Hero<'_>) {
    let palette = app.palette;
    let width = ui.available_width();
    let wide = width > 720.0;
    let cover_size = if wide { 232.0 } else { 148.0 };
    widgets::header_wash(
        ui,
        app,
        hero.image,
        hero.liked.then_some(LIKED_WASH),
        cover_size + 280.0,
    );
    ui.add_space(8.0);
    let (card, _) = ui.allocate_exact_size(vec2(width, cover_size), Sense::hover());
    let cover = Rect::from_min_size(card.min, Vec2::splat(cover_size));
    let radius = if hero.round {
        cover_size / 2.0
    } else if wide {
        16.0
    } else {
        12.0
    };
    widgets::paint_shadow(ui, &palette, cover, radius);
    if hero.liked {
        super::sidebar::liked_cover(ui, cover, radius);
    } else {
        widgets::paint_cover(
            ui,
            &palette,
            hero.image,
            cover,
            radius,
            if hero.round { Icon::User } else { Icon::Music },
        );
    }
    let column = Rect::from_min_max(
        pos2(cover.right() + if wide { 32.0 } else { 20.0 }, cover.top()),
        pos2(card.right(), cover.bottom() - 2.0),
    );
    // laid out from the foot up, so the text stands on the cover's baseline
    // however many lines it runs to.
    let mut ui = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("hero-text")
            .max_rect(column)
            .layout(Layout::bottom_up(Align::Min)),
    );
    let ui = &mut ui;
    ui.set_clip_rect(column.intersect(ui.clip_rect()));
    let width = column.width();
    ui.spacing_mut().item_spacing.y = 6.0;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        for (index, (text, page)) in hero.byline.iter().enumerate() {
            if index > 0 {
                theme::text(ui, "·", theme::regular(13.5), palette.dim);
            }
            match page {
                Some(page) => {
                    if theme::link(ui, text, theme::semibold(13.5), palette.text).clicked() {
                        app.actions.push(Action::Open(page.clone()));
                    }
                }
                None => {
                    theme::text(ui, text, theme::regular(13.5), palette.secondary);
                }
            }
        }
    });
    if let Some(description) = &hero.description
        && !description.is_empty()
    {
        ui.add(
            egui::Label::new(
                egui::RichText::new(description.as_str())
                    .font(theme::regular(14.0))
                    .color(palette.secondary),
            )
            .truncate(),
        );
    }
    // the title takes the largest size that fits on one line.
    let mut size = if wide { 56.0 } else { 34.0 };
    while size > 24.0
        && theme::title_galley(
            ui.painter(),
            hero.title,
            size,
            palette.text,
            f32::INFINITY,
            1,
        )
        .size()
        .x > width
    {
        size -= 4.0;
    }
    ui.spacing_mut().item_spacing.y = 2.0;
    theme::title(ui, hero.title, size, palette.text);
    theme::text(ui, hero.kind, theme::semibold(13.0), palette.secondary);
}

pub struct Actions<'a> {
    pub play_uri: Option<String>,
    /// A sorted or filtered view: the exact list on screen, which the big
    /// button plays instead of the context's own order.
    pub view: Option<Vec<String>>,
    pub saved: Option<(String, bool)>,
    pub saved_icons: (Icon, Icon),
    pub saved_tooltips: (&'a str, &'a str),
    pub owned_playlist: Option<Playlist>,
    pub name: &'a str,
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
    ui.add_space(24.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        if let Some(uri) = &actions.play_uri {
            let context_here = app.playing_context_uri().as_deref() == Some(uri.as_str());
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
            } else if theme::icon_pill(ui, &palette, icon, label, true, false).clicked() {
                // the context this page belongs to resumes where it was, paused
                // or playing; only another context starts over.
                if context_here {
                    app.actions.push(Action::TogglePlay);
                } else if let Some(uris) = actions.view.clone() {
                    app.actions.push(Action::PlayFromRow {
                        context: RowContext::View {
                            uris,
                            context_uri: uri.clone(),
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
            let shuffling_here = context_here && app.playing_context_shuffle();
            if theme::icon_pill(
                ui,
                &palette,
                Icon::Shuffle,
                "Shuffle",
                false,
                shuffling_here,
            )
            .on_hover_text(if shuffling_here {
                "Shuffle off"
            } else if context_here {
                "Shuffle"
            } else {
                "Shuffle play"
            })
            .clicked()
            {
                if context_here {
                    app.actions.push(Action::SetShuffle(!shuffling_here));
                } else {
                    app.actions.push(Action::ShufflePlay(uri.clone()));
                }
            }
        }
        if let Some((uri, saved)) = &actions.saved {
            let (icon, tooltip, color) = if *saved {
                (
                    actions.saved_icons.1,
                    actions.saved_tooltips.1,
                    palette.accent,
                )
            } else {
                (
                    actions.saved_icons.0,
                    actions.saved_tooltips.0,
                    palette.secondary,
                )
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
                    widgets::context_menu_items(
                        ui,
                        app,
                        uri,
                        actions.name,
                        actions.owned_playlist.as_ref(),
                    )
                });
        }
        if let Some(filter) = filter {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                widgets::search_field(
                    ui,
                    &palette,
                    egui::Id::new(("collection-filter", actions.name)),
                    filter,
                    "Filter",
                    220.0,
                );
            });
        }
    });
    ui.add_space(18.0);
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

    if !table.items.is_empty()
        && let Some(column) = widgets::table_header(
            ui,
            &palette,
            table.show_album,
            table.show_added,
            table.show_added_by,
            show_cover,
            sort,
        )
    {
        // Ascending, descending, back to the list's own order.
        let next = match sort {
            Some(sort) if sort.column == column && sort.ascending => Some(TableSort {
                column,
                ascending: false,
            }),
            Some(sort) if sort.column == column => None,
            // The # stands for the list's own order: from any other sort
            // it returns there rather than layering a sort of its own.
            Some(_) if column == SortColumn::Index => None,
            // Ascending by # is the list's own order, a click that would
            // change nothing; the first click on # reverses instead.
            _ => Some(TableSort {
                column,
                ascending: column != SortColumn::Index,
            }),
        };
        match next {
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
    // What is displayed is what plays: a sorted view plays in its own
    // order, as a plain list of tracks, and its rows cannot edit server
    // positions that no longer match the screen.
    let context = if sort.is_some() {
        let uris: Vec<String> = visible
            .iter()
            .map(|&index| table.items[index].0.uri().to_string())
            .collect();
        match &table.context {
            RowContext::Context { uri, .. } => RowContext::View {
                uris,
                context_uri: uri.clone(),
            },
            _ => RowContext::Uris(uris),
        }
    } else {
        table.context.clone()
    };
    let sorted = sort.is_some();
    // Dragging a row within an owned playlist moves it, but only while
    // the rows on screen sit at their server positions: no sort and no
    // filter, the same rule the menu's move items live by.
    let move_playlist = (sort.is_none() && needle.is_empty())
        .then(|| match &table.context {
            RowContext::Context {
                editable_playlist: Some((id, _)),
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
                index: if sorted { row } else { index },
                number: Some(if sorted { row + 1 } else { index + 1 }),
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
    } else if visible.is_empty() && !needle.is_empty() && table.can_load_more && !table.loading {
        // Filtering a partially loaded list: keep fetching so matches appear.
        app.actions.push(Action::LoadMore(table.page));
    } else {
        widgets::load_more_when_near_end(
            ui,
            app,
            table.page,
            table.can_load_more && !table.loading,
        );
    }
}

/// The indices of `items` as a view presents them: filtered by `needle`
/// (already lowercased), then ordered by `sort`.
fn view_indices(items: &[TableItem], needle: &str, sort: Option<TableSort>) -> Vec<usize> {
    let mut visible: Vec<usize> = items
        .iter()
        .enumerate()
        .filter(|(_, (item, _, _))| {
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

/// A complete, ranked view of the listener's current top tracks.
pub fn top_songs(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    ui.add_space(4.0);
    theme::page_title(ui, &palette, "Top songs");
    theme::text(
        ui,
        "Your most-listened tracks from the last four weeks.",
        theme::regular(14.0),
        palette.secondary,
    );
    ui.add_space(22.0);

    let tracks = match &app.home.top_songs {
        Loadable::Loaded(tracks) => tracks.clone(),
        Loadable::Loading | Loadable::NotLoaded => {
            widgets::loading_row(ui, &palette);
            return;
        }
        Loadable::Failed(error) => {
            let error = error.clone();
            widgets::error_row(ui, app, &error, Some(Page::TopSongs));
            return;
        }
    };
    let items: Vec<TableItem> = tracks
        .iter()
        .cloned()
        .map(|track| (PlayableItem::Track(track), None, None))
        .collect();
    let uris = tracks.into_iter().map(|track| track.uri).collect();
    table(
        app,
        ui,
        Table {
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
            byline.push((count_text, None));
            hero(
                app,
                ui,
                Hero {
                    image: pick_image(&playlist.images, 300),
                    liked: false,
                    kind: if made_together {
                        "Collaborative Playlist"
                    } else if playlist.public == Some(true) {
                        "Public Playlist"
                    } else {
                        "Playlist"
                    },
                    title: &playlist.name,
                    description: playlist.description.as_deref().map(util::strip_html),
                    byline,
                    round: false,
                },
            );
            let owned = playlist.owned_by(&user_id);
            let saved = app.is_saved(&playlist.uri).unwrap_or(false);
            let view_play = app
                .table_sorts
                .get(&Page::Playlist(id.to_string()))
                .copied()
                .map(|sort| {
                    let needle = page.filter.trim().to_lowercase();
                    view_indices(&items, &needle, Some(sort))
                        .iter()
                        .map(|&index| items[index].0.uri().to_string())
                        .collect::<Vec<_>>()
                });
            let playlist_clone = playlist.clone();
            actions_row(
                app,
                ui,
                Actions {
                    play_uri: Some(playlist.uri.clone()),
                    view: view_play,
                    saved: (!owned).then(|| (playlist.uri.clone(), saved)),
                    saved_icons: (Icon::CirclePlus, Icon::CircleCheck),
                    saved_tooltips: ("Add to Your Library", "Remove from Your Library"),
                    owned_playlist: owned.then_some(playlist_clone),
                    name: &playlist.name,
                },
                Some(&mut page.filter),
            );
            let editable = (owned || playlist.collaborative)
                .then(|| (playlist.id.clone(), playlist.snapshot_id.clone()));
            table(
                app,
                ui,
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
                    page: Page::Playlist(id.to_string()),
                    loading: page.items.loading,
                    error: page.items.error.as_deref(),
                    can_load_more: page.items.can_load_more(),
                    filter: &page.filter,
                },
            );
        }
        Loadable::Loading | Loadable::NotLoaded => {
            ui.add_space(40.0);
            widgets::loading_row(ui, &palette);
        }
        Loadable::Failed(error) => {
            let error = error.clone();
            ui.add_space(40.0);
            widgets::error_row(ui, app, &error, Some(Page::Playlist(id.to_string())));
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
            album_hero(app, ui, album, &page.tracks);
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
            let album_view = app
                .table_sorts
                .get(&Page::Album(id.to_string()))
                .copied()
                .map(|sort| {
                    view_indices(&items, "", Some(sort))
                        .iter()
                        .map(|&index| items[index].0.uri().to_string())
                        .collect::<Vec<_>>()
                });
            actions_row(
                app,
                ui,
                Actions {
                    play_uri: Some(album.uri.clone()),
                    view: album_view,
                    saved: Some((album.uri.clone(), saved)),
                    saved_icons: (Icon::CirclePlus, Icon::CircleCheck),
                    saved_tooltips: ("Save to Your Library", "Remove from Your Library"),
                    owned_playlist: None,
                    name: &album.name,
                },
                None,
            );
            table(
                app,
                ui,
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
            );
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
        Loadable::Loading | Loadable::NotLoaded => {
            ui.add_space(40.0);
            widgets::loading_row(ui, &palette);
        }
        Loadable::Failed(error) => {
            let error = error.clone();
            ui.add_space(40.0);
            widgets::error_row(ui, app, &error, Some(Page::Album(id.to_string())));
        }
    }
    app.album_pages.insert(id.to_string(), page);
}

fn album_hero(
    app: &mut App,
    ui: &mut egui::Ui,
    album: &Album,
    tracks: &PagedList<crate::api::models::Track>,
) {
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
    byline.push((count_text, None));
    hero(
        app,
        ui,
        Hero {
            image: pick_image(&album.images, 300),
            liked: false,
            kind: album.kind_label(),
            title: &album.name,
            description: None,
            byline,
            round: false,
        },
    );
}

pub fn liked(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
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
    hero(
        app,
        ui,
        Hero {
            image: None,
            liked: true,
            kind: "Playlist",
            title: "Liked Songs",
            description: None,
            byline: vec![(user, None), (count_text, None)],
            round: false,
        },
    );
    let collection_uri = app
        .user
        .as_ref()
        .map(|user| format!("spotify:user:{}:collection", user.id));
    let filter_id = egui::Id::new("liked-filter");
    let mut filter = ui
        .data(|data| data.get_temp::<String>(filter_id))
        .unwrap_or_default();
    actions_row(
        app,
        ui,
        Actions {
            play_uri: collection_uri.clone(),
            view: None,
            saved: None,
            saved_icons: (Icon::Heart, Icon::HeartFilled),
            saved_tooltips: ("", ""),
            owned_playlist: None,
            name: "Liked Songs",
        },
        Some(&mut filter),
    );
    ui.data_mut(|data| data.insert_temp(filter_id, filter.clone()));
    let uris: Vec<String> = items
        .iter()
        .map(|(item, _, _)| item.uri().to_string())
        .collect();
    let context = match collection_uri {
        Some(uri) if app.library.liked.is_complete() => RowContext::Context {
            uri,
            editable_playlist: None,
        },
        _ => RowContext::Uris(uris),
    };
    let loading = app.library.liked.loading;
    let error = app.library.liked.error.clone();
    let can_load_more = app.library.liked.can_load_more();
    let _ = &palette;
    table(
        app,
        ui,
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
            filter: &filter,
        },
    );
}

#[allow(dead_code)]
fn playlist_dialog(app: &mut App, playlist: &Playlist) {
    app.actions.push(Action::ShowDialog(Dialog::EditPlaylist {
        id: playlist.id.clone(),
        name: playlist.name.clone(),
        description: playlist.description.clone().unwrap_or_default(),
        public: playlist.public.unwrap_or(false),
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
