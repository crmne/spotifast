//! The navigation that floats over the head of every page: history, the
//! search field, and the account menu, each cut from glass. The page
//! scrolls beneath them.

use egui::{Align, Layout, Rect, Sense, UiBuilder, Vec2, pos2};

use crate::api::models::pick_image;
use crate::app::App;
use crate::model::{Action, Page};
use crate::theme::{self, Icon, Palette};

/// The diameter of the round controls on the bar.
const CONTROL: f32 = 36.0;

fn nav_button(
    ui: &mut egui::Ui,
    palette: &Palette,
    icon: Icon,
    enabled: bool,
    tooltip: &str,
) -> egui::Response {
    theme::glass_button(ui, palette, icon, CONTROL, enabled, tooltip)
}

pub fn show(app: &mut App, ui: &mut egui::Ui, bar: Rect) {
    let palette = app.palette;
    let width = bar.width();
    let padding = if width < 440.0 {
        16.0
    } else {
        super::widgets::PAGE_PADDING
    };
    // the bar is the outermost header unless a side panel is open, so it
    // keeps the caption buttons' corner clear.
    let caption = if app.show_queue_panel || app.show_lyrics_panel {
        0.0
    } else {
        super::caption_width(ui.ctx())
    };
    // the controls ride the foot of the strip, under any titlebar inset.
    let row = Rect::from_min_max(
        pos2(bar.left(), bar.bottom() - theme::TOP_BAR_HEIGHT),
        bar.max,
    );
    let mut ui = ui.new_child(
        UiBuilder::new()
            .id_salt("top-bar")
            .max_rect(row)
            .layout(Layout::left_to_right(Align::Center)),
    );
    let ui = &mut ui;
    ui.add_space(padding);
    ui.spacing_mut().item_spacing.x = 8.0;
    if !app.settings.sidebar_visible && width >= 216.0 {
        if nav_button(
            ui,
            &palette,
            Icon::PanelLeft,
            true,
            super::keys::platform_shortcut("Show sidebar (Ctrl+B)", "Show sidebar (Cmd+B)"),
        )
        .clicked()
        {
            app.actions.push(Action::ToggleSidebar);
        }
        ui.add_space(2.0);
    }
    if !app.settings.sidebar_visible
        && width >= 440.0
        && nav_button(ui, &palette, Icon::House, true, "Home").clicked()
    {
        app.actions.push(Action::Open(Page::Home));
    }
    if width >= 216.0
        && nav_button(ui, &palette, Icon::ChevronLeft, app.can_go_back(), "Back").clicked()
    {
        app.actions.push(Action::Back);
    }
    if width >= 360.0
        && nav_button(
            ui,
            &palette,
            Icon::ChevronRight,
            app.can_go_forward(),
            "Forward",
        )
        .clicked()
    {
        app.actions.push(Action::Forward);
    }
    if width >= 216.0 {
        ui.add_space(4.0);
    }

    // reserve the account and caption controls before sizing the search.
    let room = ui.available_width() - padding - caption - 48.0;
    let search_width = room.clamp(0.0, 400.0);
    if search_width >= 100.0 {
        // the field centres on the page where the navigation leaves it room.
        let slack = bar.center().x - search_width / 2.0 - ui.cursor().left();
        if slack > 0.0 {
            ui.add_space(slack.min(room - search_width));
        }
        let id = egui::Id::new("global-search");
        let before = app.search.query.clone();
        let response = super::widgets::floating_search_field(
            ui,
            &palette,
            id,
            &mut app.search.query,
            "Search",
            search_width,
        );
        if app.search.focus_requested {
            app.search.focus_requested = false;
            response.request_focus();
        }
        if response.gained_focus() && !matches!(app.page(), Page::Search) {
            app.actions.push(Action::Open(Page::Search));
        }
        if app.search.query != before {
            app.search.typed_at = Some(std::time::Instant::now());
            if !matches!(app.page(), Page::Search) {
                app.actions.push(Action::Open(Page::Search));
            }
        }
        if response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)) {
            let query = app.search.query.clone();
            app.actions.push(Action::Search(query));
        }
        if response.has_focus() && ui.input(|input| input.key_pressed(egui::Key::Escape)) {
            response.surrender_focus();
        }
    } else if nav_button(ui, &palette, Icon::Search, true, "Search music").clicked() {
        app.actions.push(Action::FocusSearch);
        if app.settings.sidebar_visible {
            app.actions.push(Action::ToggleSidebar);
        }
    }

    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        ui.add_space(padding + caption);
        // account and secondary actions share one menu.
        let (name, avatar) = app
            .user
            .as_ref()
            .map(|user| {
                (
                    user.name().to_string(),
                    pick_image(&user.images, 64).map(str::to_string),
                )
            })
            .unwrap_or_default();
        let (rect, response) = ui.allocate_exact_size(Vec2::splat(CONTROL), Sense::click());
        if ui.is_rect_visible(rect) {
            theme::paint_glass(ui, &palette, rect, (CONTROL / 2.0) as u8);
            if response.hovered() {
                ui.painter()
                    .circle_filled(rect.center(), CONTROL / 2.0, palette.surface_hover);
            }
            if response.has_focus() {
                ui.painter().circle_stroke(
                    rect.center(),
                    CONTROL / 2.0,
                    egui::Stroke::new(2.0, palette.accent),
                );
            }
            // concentric: the portrait sits 3 in from the glass.
            let inner = rect.shrink(3.0);
            match avatar.as_deref() {
                Some(url) => super::widgets::paint_cover(
                    ui,
                    &palette,
                    Some(url),
                    inner,
                    inner.width() / 2.0,
                    Icon::User,
                ),
                None => {
                    let initial = name
                        .chars()
                        .next()
                        .unwrap_or('?')
                        .to_uppercase()
                        .to_string();
                    ui.painter()
                        .circle_filled(inner.center(), inner.width() / 2.0, palette.accent);
                    ui.painter().text(
                        inner.center(),
                        egui::Align2::CENTER_CENTER,
                        initial,
                        theme::bold(13.0),
                        palette.on_accent,
                    );
                }
            }
        }
        let response = response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(&name);
        egui::Popup::menu(&response)
            .frame(super::widgets::menu_frame(&palette))
            .align(egui::RectAlign::BOTTOM_END)
            .show(|ui| {
                ui.set_width(200.0);
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.add_space(10.0);
                    theme::text(ui, &name, theme::semibold(14.0), palette.text);
                });
                if let Some(product) = app.user.as_ref().and_then(|user| user.product.clone()) {
                    ui.horizontal(|ui| {
                        ui.add_space(10.0);
                        theme::text(
                            ui,
                            capitalize(&product),
                            theme::regular(12.0),
                            palette.secondary,
                        );
                    });
                }
                super::widgets::menu_separator(ui, &palette);
                if super::widgets::menu_item(ui, &palette, Some(Icon::Puzzle), "Plugins") {
                    app.actions.push(Action::Open(Page::Plugins));
                }
                if super::widgets::menu_item(ui, &palette, Some(Icon::Settings), "Settings") {
                    app.actions.push(Action::Open(Page::Settings));
                }
                if super::widgets::menu_item(ui, &palette, Some(Icon::Info), "Keyboard shortcuts") {
                    app.actions
                        .push(Action::ShowDialog(crate::model::Dialog::Shortcuts));
                }
                if let Some(update) = app.update.clone()
                    && super::widgets::menu_item(
                        ui,
                        &palette,
                        Some(Icon::Info),
                        &format!("Update to {}", update.version),
                    )
                {
                    app.actions.push(Action::OpenUrl(update.url));
                }
                super::widgets::menu_separator(ui, &palette);
                if super::widgets::menu_item(ui, &palette, Some(Icon::LogOut), "Sign out") {
                    app.actions.push(Action::SignOut);
                }
            });
    });
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}
