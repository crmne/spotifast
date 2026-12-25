//! the navigation: three pills floating over the page, for history, the
//! places to go with search as the last of them, and the account.

use egui::{Align, Layout, Rect, Sense, UiBuilder, Vec2, pos2, vec2};

use crate::api::models::pick_image;
use crate::app::App;
use crate::model::{Action, Page};
use crate::theme::{self, Icon, Palette};

use super::widgets;

const PILL: f32 = 46.0;
/// The space between a pill's edge and what sits in it.
const INSET: f32 = 4.0;
const SEGMENT: f32 = PILL - INSET * 2.0;

fn pill(ui: &egui::Ui, palette: &Palette, rect: Rect) {
    ui.painter().add(
        egui::epaint::Shadow {
            offset: [0, 4],
            blur: 18,
            spread: 0,
            color: palette.shadow.gamma_multiply(0.5),
        }
        .as_shape(rect, PILL / 2.0),
    );
    ui.painter()
        .rect_filled(rect, PILL / 2.0, palette.overlay.gamma_multiply(0.94));
}

/// One round control inside the history pill.
fn step(
    ui: &mut egui::Ui,
    palette: &Palette,
    rect: Rect,
    icon: Icon,
    enabled: bool,
    tooltip: &str,
) -> bool {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let response = ui.interact(rect, ui.id().with(tooltip), sense);
    if !enabled {
        theme::paint_icon(ui, icon, rect, 18.0, palette.dim.gamma_multiply(0.45));
        return false;
    }
    let ink = theme::chip(ui, palette, rect, &response, false);
    theme::paint_icon(ui, icon, rect, 18.0, ink);
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tooltip)
        .clicked()
}

fn is_library(page: &Page) -> bool {
    matches!(
        page,
        Page::Library | Page::Albums | Page::Artists | Page::Podcasts | Page::Episodes
    )
}

pub fn show(app: &mut App, ui: &mut egui::Ui, bar: Rect, library_open: bool) {
    let palette = app.palette;
    let padding = if bar.width() < 560.0 { 14.0 } else { 24.0 };
    // the bar is the outermost header unless a side sheet is open, so it
    // keeps the caption buttons' corner clear.
    let caption = if app.show_queue_panel || app.show_lyrics_panel {
        0.0
    } else {
        super::caption_width(ui.ctx())
    };
    let top = bar.bottom() - theme::TOP_BAR_HEIGHT + (theme::TOP_BAR_HEIGHT - PILL) / 2.0;

    // history, and the library's door while it is closed.
    let doors = if library_open { 2 } else { 3 };
    let history = Rect::from_min_size(
        pos2(bar.left() + padding, top),
        vec2(SEGMENT * doors as f32 + INSET * 2.0, PILL),
    );
    pill(ui, &palette, history);
    let mut cells = (0..doors).map(|index| {
        Rect::from_min_size(
            history.min + vec2(INSET + SEGMENT * index as f32, INSET),
            Vec2::splat(SEGMENT),
        )
    });
    if let Some(cell) = cells.next().filter(|_| !library_open)
        && step(
            ui,
            &palette,
            cell,
            Icon::PanelLeft,
            true,
            super::keys::platform_shortcut("Open the library (Ctrl+B)", "Open the library (Cmd+B)"),
        )
    {
        // a narrow window has room for one sheet at a time.
        if bar.width() < super::LIBRARY_MIN_WIDTH {
            if app.show_lyrics_panel {
                app.actions.push(Action::ToggleLyricsPanel);
            } else if app.show_queue_panel {
                app.actions.push(Action::ToggleQueuePanel);
            }
        }
        if !app.settings.sidebar_visible {
            app.actions.push(Action::ToggleSidebar);
        }
    }
    let offset = doors - 2;
    let cell = |index: usize| {
        Rect::from_min_size(
            history.min + vec2(INSET + SEGMENT * (offset + index) as f32, INSET),
            Vec2::splat(SEGMENT),
        )
    };
    if step(
        ui,
        &palette,
        cell(0),
        Icon::ChevronLeft,
        app.can_go_back(),
        "Back",
    ) {
        app.actions.push(Action::Back);
    }
    if step(
        ui,
        &palette,
        cell(1),
        Icon::ChevronRight,
        app.can_go_forward(),
        "Forward",
    ) {
        app.actions.push(Action::Forward);
    }

    let account = Rect::from_min_size(
        pos2(bar.right() - padding - caption - PILL, top),
        Vec2::splat(PILL),
    );
    places(
        app,
        ui,
        bar,
        history.right() + 12.0,
        account.left() - 12.0,
        top,
    );
    account_menu(app, ui, account);
}

/// Home, Library, and the search field, centred on the page while there is
/// room beside the other two pills.
fn places(app: &mut App, ui: &mut egui::Ui, bar: Rect, left: f32, right: f32, top: f32) {
    let palette = app.palette;
    let room = right - left;
    let mut segments = vec![
        ("Home", Page::Home, matches!(app.page(), Page::Home)),
        ("Library", Page::Library, is_library(app.page())),
    ];
    let font = theme::semibold(14.5);
    let widths: Vec<f32> = segments
        .iter()
        .map(|(label, ..)| {
            ui.painter()
                .layout_no_wrap((*label).into(), font.clone(), palette.text)
                .size()
                .x
                + 34.0
        })
        .collect();
    // search is the last thing to go; the places are a menu away.
    let mut fixed = widths.iter().sum::<f32>();
    while !segments.is_empty() && room - fixed - INSET * 2.0 < 120.0 {
        segments.pop();
        fixed -= widths[segments.len()];
    }
    let field_width = (room - fixed - INSET * 2.0).clamp(60.0, 280.0);
    let width = fixed + field_width + INSET * 2.0;
    let x = (bar.center().x - width / 2.0).min(right - width).max(left);
    let rect = Rect::from_min_size(pos2(x, top), vec2(width, PILL));
    pill(ui, &palette, rect);

    let mut x = rect.left() + INSET;
    for ((label, page, here), width) in segments.iter().zip(&widths) {
        let cell = Rect::from_min_size(pos2(x, rect.top() + INSET), vec2(*width, SEGMENT));
        x += width;
        let response = ui
            .interact(cell, ui.id().with(("place", label)), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let ink = theme::chip(ui, &palette, cell, &response, *here);
        ui.painter().text(
            cell.center(),
            egui::Align2::CENTER_CENTER,
            label,
            font.clone(),
            ink,
        );
        if response.clicked() {
            app.actions.push(Action::Open(page.clone()));
        }
    }

    let field = Rect::from_min_size(pos2(x, rect.top() + INSET), vec2(field_width, SEGMENT));
    search(app, ui, field);
}

fn search(app: &mut App, ui: &mut egui::Ui, field: Rect) {
    let palette = app.palette;
    let mut child = ui.new_child(
        UiBuilder::new()
            .id_salt("pill-search")
            .max_rect(field)
            .layout(Layout::left_to_right(Align::Center)),
    );
    let before = app.search.query.clone();
    let response = widgets::search_field(
        &mut child,
        &palette,
        egui::Id::new("global-search"),
        &mut app.search.query,
        "Search",
        field.width(),
    );
    if app.search.query.is_empty() && !response.has_focus() {
        ui.painter().text(
            pos2(field.right() - 18.0, field.center().y),
            egui::Align2::CENTER_CENTER,
            "/",
            theme::medium(13.0),
            palette.dim,
        );
    }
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
}

/// The avatar, and behind it everything about the account and the app.
fn account_menu(app: &mut App, ui: &mut egui::Ui, rect: Rect) {
    let palette = app.palette;
    let (name, avatar, product) = app
        .user
        .as_ref()
        .map(|user| {
            (
                user.name().to_string(),
                pick_image(&user.images, 64).map(str::to_string),
                user.product.clone(),
            )
        })
        .unwrap_or_default();
    let response = ui
        .interact(rect, ui.id().with("account"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(&name);
    pill(ui, &palette, rect);
    theme::chip(ui, &palette, rect.shrink(INSET / 2.0), &response, false);
    let face = rect.shrink(INSET);
    if avatar.is_some() {
        widgets::paint_cover(
            ui,
            &palette,
            avatar.as_deref(),
            face,
            face.width() / 2.0,
            Icon::User,
        );
    } else {
        ui.painter()
            .circle_filled(face.center(), face.width() / 2.0, palette.accent);
        ui.painter().text(
            face.center(),
            egui::Align2::CENTER_CENTER,
            name.chars().next().unwrap_or('?').to_uppercase(),
            theme::bold(15.0),
            palette.on_accent,
        );
    }
    // a turning ring once the app has been talking to Spotify for a while,
    // long enough that fast requests never flash it.
    let patience = std::time::Duration::from_millis(1000);
    if app.backend.activity().busy(patience) {
        theme::paint_spinner(ui, rect.center(), PILL + 4.0, palette.accent);
    }
    // a newer release waits in the menu behind this dot.
    if app.update.is_some() {
        let at = face.center() + vec2(1.0, -1.0) * face.width() * 0.36;
        ui.painter().circle_filled(at, 7.0, palette.window);
        ui.painter().circle_filled(at, 5.0, palette.accent);
    }
    egui::Popup::menu(&response)
        .frame(widgets::menu_frame(&palette))
        .align(egui::RectAlign::BOTTOM_END)
        .show(|ui| {
            ui.set_width(216.0);
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.add_space(10.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    theme::text(ui, &name, theme::semibold(15.0), palette.text);
                    if let Some(product) = &product {
                        theme::text(
                            ui,
                            format!("Spotify {}", capitalize(product)),
                            theme::regular(13.0),
                            palette.secondary,
                        );
                    }
                });
            });
            widgets::menu_separator(ui, &palette);
            for (icon, label, action) in [
                (Icon::House, "Home", Action::Open(Page::Home)),
                (Icon::Library, "Library", Action::Open(Page::Library)),
                (Icon::TrendingUp, "Top songs", Action::Open(Page::TopSongs)),
                (Icon::Puzzle, "Plugins", Action::Open(Page::Plugins)),
                (Icon::Settings, "Settings", Action::Open(Page::Settings)),
                (
                    Icon::Info,
                    "Keyboard shortcuts",
                    Action::ShowDialog(crate::model::Dialog::Shortcuts),
                ),
            ] {
                if widgets::menu_item(ui, &palette, Some(icon), label) {
                    app.actions.push(action);
                }
            }
            if let Some(update) = app.update.clone()
                && widgets::menu_item(
                    ui,
                    &palette,
                    Some(Icon::Sparkles),
                    &format!("Update to {}", update.version),
                )
            {
                app.actions.push(Action::OpenUrl(update.url));
            }
            widgets::menu_separator(ui, &palette);
            if widgets::menu_item(ui, &palette, Some(Icon::LogOut), "Sign out") {
                app.actions.push(Action::SignOut);
            }
        });
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}
