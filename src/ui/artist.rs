//! The artist page.

use crate::api::models::{PlayableItem, pick_image};
use crate::app::App;
use crate::model::{Action, DiscographyFilter, Loadable, Page, RowContext};
use crate::theme::{self, Icon};
use crate::util;

use super::collection::{Hero, hero};
use super::widgets::{self, TrackRow};

pub fn show(app: &mut App, ui: &mut egui::Ui, id: &str) {
    let Some(page) = app.artist_pages.remove(id) else {
        app.ensure_loaded(Page::Artist(id.to_string()));
        return;
    };
    let palette = app.palette;
    match &page.artist {
        Loadable::Loaded(artist) => {
            let mut byline = Vec::new();
            if let Some(listeners) = page.monthly_listeners {
                byline.push((
                    format!("{} monthly listeners", util::format_count(listeners)),
                    None,
                ));
            } else if let Some(followers) = &artist.followers {
                byline.push((
                    format!("{} followers", util::format_count(followers.total)),
                    None,
                ));
            }
            if !artist.genres.is_empty() {
                byline.push((
                    artist
                        .genres
                        .iter()
                        .take(3)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(", "),
                    None,
                ));
            }
            if let Some(header) = page.header.as_deref() {
                banner(ui, header, &artist.name, &byline);
            } else {
                hero(
                    app,
                    ui,
                    Hero {
                        image: pick_image(&artist.images, 300),
                        liked: false,
                        kind: "Artist",
                        title: &artist.name,
                        description: None,
                        byline,
                        round: true,
                    },
                );
                ui.add_space(24.0);
            }
            let following = app.is_saved(&artist.uri).unwrap_or(false);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                if app.play_pending(&artist.uri) {
                    theme::circle_spinner(ui, 44.0, palette.text, palette.on_text(), "Starting…");
                } else if theme::icon_pill(ui, &palette, Icon::PlayFilled, "Play", true, false)
                    .clicked()
                {
                    app.actions.push(Action::PlayContext {
                        uri: artist.uri.clone(),
                        offset_uri: None,
                        offset_index: None,
                    });
                }
                if theme::icon_pill(
                    ui,
                    &palette,
                    if following { Icon::Check } else { Icon::Plus },
                    if following { "Following" } else { "Follow" },
                    false,
                    following,
                )
                .clicked()
                {
                    app.actions.push(Action::ToggleSaved(artist.uri.clone()));
                }
                let more =
                    theme::round_icon(ui, &palette, Icon::Ellipsis, palette.secondary, "More");
                egui::Popup::menu(&more)
                    .frame(widgets::menu_frame(&palette))
                    .show(|ui| {
                        widgets::context_menu_items(ui, app, &artist.uri, &artist.name, None)
                    });
            });
            ui.add_space(28.0);

            // Popular.
            widgets::section_header(ui, &palette, "Popular", None);
            match &page.top_tracks {
                Loadable::Loaded(tracks) if !tracks.is_empty() => {
                    let uris: Vec<String> = tracks.iter().map(|track| track.uri.clone()).collect();
                    let context = RowContext::Uris(uris);
                    let items: Vec<PlayableItem> =
                        tracks.iter().cloned().map(PlayableItem::Track).collect();
                    let limit = if page.show_all_top { items.len() } else { 5 };
                    for (index, item) in items.iter().take(limit).enumerate() {
                        widgets::track_row(
                            ui,
                            app,
                            TrackRow {
                                index,
                                number: Some(index + 1),
                                item,
                                context: &context,
                                show_cover: !app.settings.tracklist_compact,
                                show_album: false,
                                added_at: None,
                                added_by: None,
                                show_added_by: false,
                                compact: false,
                                thin: app.settings.tracklist_compact,
                                shift: 0.0,
                            },
                        );
                    }
                    if items.len() > 5 {
                        ui.add_space(6.0);
                        if theme::soft_button(
                            ui,
                            &palette,
                            None,
                            if page.show_all_top {
                                "Show less"
                            } else {
                                "See more"
                            },
                            false,
                        )
                        .clicked()
                        {
                            app.actions.push(Action::ToggleShowAllTop(id.to_string()));
                        }
                    }
                }
                Loadable::Loaded(_) => {
                    theme::subtle(ui, &palette, "No popular songs to show.");
                }
                Loadable::Loading | Loadable::NotLoaded => widgets::loading_row(ui, &palette),
                Loadable::Failed(error) => {
                    let error = error.clone();
                    widgets::error_row(ui, app, &error, None);
                }
            }
            ui.add_space(32.0);

            // Discography.
            widgets::section_header(ui, &palette, "Discography", None);
            let options: Vec<(DiscographyFilter, &str)> = DiscographyFilter::ALL
                .iter()
                .map(|f| (*f, f.label()))
                .collect();
            if let Some(filter) = widgets::chips(ui, &palette, &options, page.filter) {
                app.actions.push(Action::SetDiscographyFilter {
                    artist_id: id.to_string(),
                    filter,
                });
            }
            ui.add_space(16.0);
            match page.albums.get(page.filter.groups()) {
                Some(list) => {
                    let mut seen = std::collections::HashSet::new();
                    let albums: Vec<_> = list
                        .items
                        .iter()
                        .filter(|album| seen.insert(album.name.to_lowercase()))
                        .collect();
                    widgets::grid(ui, |ui| {
                        for album in &albums {
                            let subtitle =
                                format!("{} • {}", album.year().unwrap_or(""), album.kind_label());
                            let card = widgets::card(
                                ui,
                                app,
                                pick_image(&album.images, 300),
                                &album.name,
                                subtitle.trim_start_matches(" • "),
                                false,
                                true,
                            );
                            if card.play {
                                app.actions.push(Action::PlayContext {
                                    uri: album.uri.clone(),
                                    offset_uri: None,
                                    offset_index: None,
                                });
                            }
                            if card.clicked {
                                app.actions
                                    .push(Action::Open(Page::Album(album.id.clone())));
                            }
                        }
                    });
                    if list.loading {
                        widgets::loading_row(ui, &palette);
                    } else if let Some(error) = &list.error {
                        let error = error.clone();
                        widgets::error_row(ui, app, &error, None);
                    } else if list.items.is_empty() {
                        theme::subtle(ui, &palette, "Nothing in this category.");
                    } else if list.can_load_more() {
                        ui.add_space(8.0);
                        if theme::soft_button(ui, &palette, None, "Load more", false).clicked() {
                            app.actions
                                .push(Action::LoadMoreArtistAlbums(id.to_string()));
                        }
                    }
                }
                None => widgets::loading_row(ui, &palette),
            }
            ui.add_space(12.0);

            // Related.
            if let Loadable::Loaded(related) = &page.related
                && !related.is_empty()
            {
                widgets::shelf(ui, &palette, "related", "Fans also like", |ui| {
                    for artist in related {
                        let card = widgets::card(
                            ui,
                            app,
                            pick_image(&artist.images, 300),
                            &artist.name,
                            "Artist",
                            true,
                            true,
                        );
                        if card.play {
                            app.actions.push(Action::PlayContext {
                                uri: artist.uri.clone(),
                                offset_uri: None,
                                offset_index: None,
                            });
                        }
                        if card.clicked {
                            app.actions
                                .push(Action::Open(Page::Artist(artist.id.clone())));
                        }
                    }
                });
            }
        }
        Loadable::Loading | Loadable::NotLoaded => {
            ui.add_space(40.0);
            widgets::loading_row(ui, &palette);
        }
        Loadable::Failed(error) => {
            let error = error.clone();
            ui.add_space(40.0);
            widgets::error_row(ui, app, &error, Some(Page::Artist(id.to_string())));
        }
    }
    app.artist_pages.insert(id.to_string(), page);
}

/// The artist's own banner, full-bleed: it runs from the top of the page,
/// under the floating navigation, to both edges, and its foot dissolves
/// into the room. The name stands large on a shade above the dissolve, and
/// the actions that follow sit on the dissolving foot itself.
fn banner(ui: &mut egui::Ui, url: &str, name: &str, byline: &[(String, Option<Page>)]) {
    use egui::{Color32, Rect, Sense, pos2, vec2};
    use widgets::{ON_ART, ON_ART_QUIET};
    /// How much of the banner's foot the actions row rides on.
    const OVERLAP: f32 = 64.0;
    let clip = ui.clip_rect();
    // what the page was padded by, which the banner reaches back over.
    let lead = super::content_top(ui.ctx()) + 8.0;
    let width = ui.available_width();
    let height = (clip.width() * 0.38).clamp(320.0, 480.0);
    let (slot, _) = ui.allocate_exact_size(
        vec2(width, (height - lead - OVERLAP).max(80.0)),
        Sense::hover(),
    );
    let rect = Rect::from_min_max(
        pos2(clip.left(), slot.top() - lead),
        pos2(clip.right(), slot.top() - lead + height),
    );
    if !ui.is_rect_visible(rect) {
        return;
    }
    if let Some(texture) = widgets::texture(ui, url, rect.size()) {
        // crop to cover: keep the middle band the frame can show.
        let frame = rect.width() / rect.height();
        let source = texture.size.x / texture.size.y.max(1.0);
        let uv = if source > frame {
            let keep = frame / source;
            Rect::from_min_max(pos2((1.0 - keep) / 2.0, 0.0), pos2((1.0 + keep) / 2.0, 1.0))
        } else {
            let keep = source / frame;
            // banners frame faces in their upper part; favour it.
            Rect::from_min_max(
                pos2(0.0, (1.0 - keep) * 0.3),
                pos2(1.0, (1.0 - keep) * 0.3 + keep),
            )
        };
        egui::Image::new(texture).uv(uv).paint_at(ui, rect);
    } else {
        ui.painter()
            .rect_filled(rect, 0.0, Color32::from_rgb(0x1c, 0x1c, 0x22));
    }
    // a shade the name stands on, deepening to where the dissolve begins.
    let dissolve_top = rect.bottom() - height * 0.27;
    widgets::paint_vertical_gradient(
        ui,
        Rect::from_min_max(
            pos2(rect.left(), rect.top() + height * 0.28),
            pos2(rect.right(), dissolve_top),
        ),
        Color32::TRANSPARENT,
        Color32::from_black_alpha(150),
    );
    ui.painter().rect_filled(
        Rect::from_min_max(pos2(rect.left(), dissolve_top), rect.max),
        0.0,
        Color32::from_black_alpha(150),
    );
    super::backdrop::dissolve(
        ui,
        Rect::from_min_max(pos2(rect.left(), dissolve_top), rect.max),
        0.0,
        1.0,
    );

    let left = slot.left();
    let right = slot.right();
    let mut size = 84.0;
    while size > 36.0
        && theme::title_galley(ui.painter(), name, size, ON_ART, f32::INFINITY, 1)
            .size()
            .x
            > right - left
    {
        size -= 4.0;
    }
    let title = theme::title_galley(ui.painter(), name, size, ON_ART, right - left, 1);
    let title_top = dissolve_top - 10.0 - title.size().y;
    let x = match title.job.halign {
        egui::Align::RIGHT => right,
        egui::Align::Center => (left + right) / 2.0,
        _ => left,
    };
    ui.painter().galley(pos2(x, title_top), title, ON_ART);
    let line = byline
        .iter()
        .map(|(text, _)| text.as_str())
        .collect::<Vec<_>>()
        .join(" · ");
    ui.painter().with_clip_rect(rect.intersect(clip)).text(
        pos2(left + 2.0, title_top - 4.0),
        egui::Align2::LEFT_BOTTOM,
        &line,
        theme::semibold(14.0),
        ON_ART_QUIET,
    );
}
