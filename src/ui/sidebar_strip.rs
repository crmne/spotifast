//! The collapsed Library: a narrow strip of covers, named on hover.

use egui::{CornerRadius, Rect, Sense, Vec2, pos2, vec2};

use super::sidebar::{
    Entry, ROW_ART, RowDrag, entry_is_playing_context, finish_entry_interaction, library_listing,
    liked_cover, load_shelf, row_id, row_label, selected_sort, shelf_filter,
};
use crate::app::App;
use crate::i18n::gettext;
use crate::model::{Action, DragAlbum, DragEntry, DragTrack, Page};
use crate::settings::LibraryShelf;
use crate::theme::{self, Icon, Palette};

/// A row holds one cover and the space around it.
const ROW_HEIGHT: f32 = ROW_ART + 8.0;

/// Draw the way back to the full sidebar, the two destinations, and the
/// covers of the shelf the open Library shows, in the same order. The
/// Library's search text, grid and compact list wait for it to open again.
pub(super) fn contents(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let locale = app.locale;
    let page = app.page().clone();
    ui.add_space(4.0);
    if icon_row(
        ui,
        &palette,
        Icon::PanelLeft,
        &gettext(locale, "Expand Library"),
        None,
    )
    .clicked()
    {
        app.actions.push(Action::SetSidebarStrip(false));
    }
    if icon_row(
        ui,
        &palette,
        Icon::House,
        &gettext(locale, "Home"),
        Some(page == Page::Home),
    )
    .clicked()
    {
        app.actions.push(Action::Open(Page::Home));
    }
    if icon_row(
        ui,
        &palette,
        Icon::Search,
        &gettext(locale, "Search"),
        Some(page == Page::Search),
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
    covers(app, ui, &page);
}

/// An icon on its own line, named on hover. `selected` is set for a
/// destination, which lights up like its row in the open sidebar.
fn icon_row(
    ui: &mut egui::Ui,
    palette: &Palette,
    icon: Icon,
    label: &str,
    selected: Option<bool>,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let color = if selected == Some(true) || response.hovered() {
            palette.text
        } else {
            palette.secondary
        };
        icon.image(color, 22.0)
            .paint_at(ui, Rect::from_center_size(rect.center(), Vec2::splat(22.0)));
    }
    response.widget_info(|| match selected {
        Some(selected) => {
            egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), selected, label)
        }
        None => egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label),
    });
    theme::focus_ring(ui, &response);
    response.on_hover_text(label)
}

fn covers(app: &mut App, ui: &mut egui::Ui, current_page: &Page) {
    let palette = app.palette;
    let filter = shelf_filter(ui);
    let sort = selected_sort(app, filter);
    load_shelf(app, filter, sort);
    let listing = library_listing(app, filter, sort, "");
    let custom_order =
        filter == LibraryShelf::Playlists && sort == crate::settings::LibrarySort::Local;
    let pins = app.settings.library_pins();
    let pinned_rows = listing
        .entries
        .iter()
        .take_while(|entry| pins.iter().any(|key| key == entry.ordering_key()))
        .count();
    let playing_context = app.playing_context_uri();
    let context_playing = app.believed_playing();
    let entries = &listing.entries;

    crate::autoscroll::show(
        ui,
        "sidebar-strip",
        // A scroll bar would cover the edge of every cover.
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden),
        egui::Vec2b::new(false, true),
        |ui| {
            if egui::DragAndDrop::has_payload_of_type::<DragTrack>(ui.ctx())
                || egui::DragAndDrop::has_payload_of_type::<DragAlbum>(ui.ctx())
                || egui::DragAndDrop::has_payload_of_type::<DragEntry>(ui.ctx())
            {
                super::widgets::scroll_during_drag(ui);
            }
            if listing.loading {
                ui.vertical_centered(|ui| theme::spinner(ui, 18.0, palette.accent));
            }
            if let Some(error) = &listing.error {
                let message = super::widgets::sanitize_error_message(error, app.locale);
                ui.vertical_centered(|ui| {
                    let response = theme::icon(ui, Icon::CircleAlert, 16.0, palette.danger);
                    response.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::Label, true, message.as_ref())
                    });
                    response.on_hover_text(message.as_ref());
                });
            }
            if entries.is_empty() && !listing.loading && listing.error.is_none() {
                let message = gettext(app.locale, "Nothing here yet.");
                ui.vertical_centered(|ui| {
                    let response = theme::icon(ui, Icon::Library, 16.0, palette.secondary);
                    response.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::Label, true, message.as_ref())
                    });
                    response.on_hover_text(message.as_ref());
                });
            }
            let drag = RowDrag::new(ui, entries, ROW_HEIGHT);
            let art = app.backend.art().clone();
            super::widgets::virtual_rows(ui, entries.len(), ROW_HEIGHT, |ui, index| {
                let entry = &entries[index];
                if let Some(image) = &entry.image {
                    // Prepare the enlarged preview before this row is opened.
                    app.softened_covers.texture(ui.ctx(), &art, image);
                }
                let active = entry.folder.is_none() && entry.page == *current_page;
                let current = entry_is_playing_context(entry, playing_context.as_deref());
                let playing = context_playing && current;
                let pinned = pins.iter().any(|key| key == entry.ordering_key());
                let (_, rect) = ui.allocate_space(vec2(ui.available_width(), ROW_HEIGHT));
                let response = ui.interact(rect, row_id(ui, entry), Sense::click_and_drag());
                response.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::Role::Button,
                        ui.is_enabled(),
                        active,
                        row_label(app.locale, entry),
                    )
                });
                let rect = rect.translate(vec2(0.0, drag.shift(ui, index)));
                if ui.is_rect_visible(rect) {
                    paint_row(
                        app,
                        ui,
                        entry,
                        rect,
                        &response,
                        RowState {
                            active,
                            playing,
                            pinned,
                        },
                        (&drag, index),
                    );
                    drag.paint_over(ui, &palette, entry, rect);
                    if drag.is_over(index) {
                        drop_name(ui, &entry.name, rect);
                    }
                }
                let response = response.on_hover_ui(|ui| {
                    theme::text(ui, &entry.name, theme::medium(14.0), palette.text);
                    if !entry.subtitle.is_empty() {
                        theme::subtle(ui, &palette, &entry.subtitle);
                    }
                });
                finish_entry_interaction(app, ui, &response, entry, false, custom_order, true);
            });
            drag.finish(app, ui, entries, filter, pinned_rows);
            if let Some(page) = listing.more_page.clone() {
                super::widgets::load_more_when_near_end(ui, app, page, true);
            }
        },
    );
}

#[derive(Clone, Copy)]
struct RowState {
    active: bool,
    playing: bool,
    pinned: bool,
}

/// One cover with its marks: selection behind it, the playing ring around
/// it, the pin and folder badges over its corners.
fn paint_row(
    app: &App,
    ui: &mut egui::Ui,
    entry: &Entry,
    rect: Rect,
    response: &egui::Response,
    state: RowState,
    (drag, index): (&RowDrag, usize),
) {
    let palette = app.palette;
    let cover = Rect::from_center_size(rect.center(), Vec2::splat(ROW_ART));
    let radius: f32 = if entry.round { ROW_ART / 2.0 } else { 6.0 };
    if state.active || response.hovered() {
        let fill = if state.active {
            palette.surface_hover
        } else {
            palette.surface_hover.gamma_multiply(0.6)
        };
        ui.painter()
            .rect_filled(cover.expand(4.0), CornerRadius::same(8), fill);
    }
    drag.paint_target(ui, &palette, index, rect);
    if entry.folder.is_some() {
        ui.painter()
            .rect_filled(cover, CornerRadius::same(6), palette.surface);
        Icon::Library.image(palette.secondary, 22.0).paint_at(
            ui,
            Rect::from_center_size(cover.center(), Vec2::splat(22.0)),
        );
    } else if entry.liked {
        liked_cover(ui, cover, radius);
    } else {
        super::widgets::paint_cover(
            ui,
            &palette,
            entry.image.as_deref(),
            cover,
            radius,
            if entry.round { Icon::User } else { Icon::Music },
            Some(app.backend.art()),
        );
    }
    if state.playing {
        ui.painter().rect_stroke(
            cover,
            CornerRadius::same(radius as u8),
            egui::Stroke::new(2.0, palette.accent),
            egui::StrokeKind::Outside,
        );
    }
    // A line down the side marks what sits inside a folder, at full size.
    if entry.depth > 0 {
        ui.painter().rect_filled(
            Rect::from_min_max(
                pos2(rect.left(), cover.top() - 2.0),
                pos2(rect.left() + 2.0, cover.bottom() + 2.0),
            ),
            CornerRadius::same(1),
            palette.dim,
        );
    }
    if state.pinned {
        badge(ui, &palette, cover.left_top() + Vec2::splat(7.0), Icon::Pin);
    }
    if let Some((_, collapsed, _)) = &entry.folder {
        let chevron = if *collapsed {
            Icon::ChevronRight
        } else {
            Icon::ChevronDown
        };
        badge(
            ui,
            &palette,
            cover.right_bottom() - Vec2::splat(7.0),
            chevron,
        );
    }
}

/// Name the cover something is held over: egui shows no tooltips during a
/// drag. It looks like one, sits beside the cover and never takes the pointer.
fn drop_name(ui: &egui::Ui, name: &str, row: Rect) {
    let Some(pointer) = ui
        .input(|input| input.pointer.any_down())
        .then(|| ui.ctx().pointer_latest_pos())
        .flatten()
    else {
        return;
    };
    // Centred on the cover, but kept above the chip that rides the pointer.
    let bottom = (row.center().y + 14.0).min(pointer.y + 2.0);
    egui::Area::new(egui::Id::unique("strip-drop-name"))
        .order(egui::Order::Tooltip)
        .interactable(false)
        .fade_in(false)
        .pivot(egui::Align2::LEFT_BOTTOM)
        .fixed_pos(pos2(row.center().x + ROW_ART / 2.0 + 10.0, bottom))
        .show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_max_width(240.0);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(name)
                            .font(theme::medium(14.0))
                            .color(ui.visuals().text_color()),
                    )
                    .truncate()
                    .selectable(false),
                );
            });
        });
}

fn badge(ui: &egui::Ui, palette: &Palette, center: egui::Pos2, icon: Icon) {
    ui.painter()
        .circle(center, 8.0, palette.panel, (1.0, palette.outline));
    icon.image(palette.text, 12.0)
        .paint_at(ui, Rect::from_center_size(center, Vec2::splat(12.0)));
}
