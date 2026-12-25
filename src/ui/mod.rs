//! Window layout: panels, overlays, keyboard shortcuts.

pub mod artist;
pub mod collection;
mod devices;
mod dialogs;
pub mod home;
mod keys;
pub mod library;
pub mod login;
mod lyrics;
pub mod player_bar;
pub mod plugins;
pub mod queue;
pub mod search;
pub mod settings;
pub mod show;
pub mod sidebar;
mod stage;
pub mod topbar;
mod update;
pub mod widgets;
pub mod winamp;

use egui::{Align2, Color32, CornerRadius, Frame, Margin, Rect, Stroke, pos2, vec2};

use crate::app::App;
use crate::backend::AuthStatus;
use crate::model::{Action, Page, ToastKind};
use crate::theme::{self, Icon};

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    let ctx = &ctx;
    keys::handle(app, ctx);
    for path in winamp::dropped_skins(ctx) {
        app.actions.push(Action::InstallSkin(path));
    }
    let signed_in = app.is_connected() && app.user.is_some();
    let connecting = matches!(app.auth, AuthStatus::Connecting | AuthStatus::Starting)
        || (app.is_connected() && app.user.is_none());
    if !signed_in {
        if matches!(app.page(), Page::Plugins) {
            egui::CentralPanel::default()
                .frame(Frame::new().fill(app.palette.window))
                .show(ui, |ui| {
                    ui.add_space(theme::titlebar_inset(ctx) + 12.0);
                    ui.horizontal(|ui| {
                        ui.add_space(20.0);
                        if theme::soft_button(
                            ui,
                            &app.palette,
                            Some(Icon::ArrowLeft),
                            "Back to sign in",
                            false,
                        )
                        .clicked()
                        {
                            app.actions.push(if app.can_go_back() {
                                Action::Back
                            } else {
                                Action::Open(Page::Home)
                            });
                        }
                    });
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            let margin = ((ui.available_width() - 820.0) / 2.0).max(24.0);
                            ui.horizontal_top(|ui| {
                                ui.add_space(margin - 8.0);
                                ui.vertical(|ui| {
                                    ui.set_width((ui.available_width() - margin).max(0.0));
                                    plugins::show(app, ui);
                                });
                            });
                        });
                });
        } else {
            login::show(app, ui, connecting);
        }
        if matches!(
            app.dialog,
            Some(crate::model::Dialog::ConfirmInstall { .. } | crate::model::Dialog::Update)
        ) {
            dialogs::show(app, ctx);
        }
        toasts(app, ctx, 24.0);
        window_controls(ui, &app.palette);
        window_resize(ui);
        return;
    }
    let house = app.palette;
    // nothing under the full player is drawn: it could not be seen, but its
    // tooltips could, and it would cost as much as the page itself.
    let ground = if stage::covers(app, ctx) {
        house
    } else {
        pages(app, ui, ctx)
    };
    stage::show(app, ctx);
    if app.stage_open {
        app.palette = stage::palette(app, ctx);
    }
    devices::popup(app, ctx);
    app.palette = house;
    dialogs::show(app, ctx);
    widgets::drag_ghost(ctx, &app.palette);
    toasts(app, ctx, theme::PLAYER_BAR_HEIGHT + 16.0);
    // the buttons take the colour of whatever is behind them.
    let ground = if app.stage_open {
        stage::palette(app, ctx)
    } else {
        ground
    };
    window_controls(ui, &ground);
    window_resize(ui);
}

/// The page, its side sheets, and the player floating over them. Answers
/// the palette the page was set in.
fn pages(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context) -> theme::Palette {
    let house = app.palette;
    // a collection sets the whole window in its own colour; the side sheets
    // float over it beside the page.
    let page = app.page().clone();
    if let Some(hue) = collection::room_hue(app, ctx, &page) {
        app.palette = house.toned(hue, theme::Depth::Room);
    }
    ui.painter()
        .rect_filled(ctx.content_rect(), 0, app.palette.window);
    if app.show_queue_panel {
        queue::side_panel(app, ui);
    }
    if app.show_lyrics_panel {
        lyrics::side_panel(app, ui);
    }
    let sidebar = library_open(app, ui);
    if sidebar {
        sidebar::show(app, ui);
    }
    // the player floats over the pages, centred on everything right of the
    // library so the other side sheets never move it.
    let pages = ui.available_rect_before_wrap();
    central(app, ui, sidebar);
    let ground = app.palette;
    app.palette = house;
    player_bar::show(app, ui, pages.left()..=ctx.content_rect().right());
    ground
}

/// The narrowest page the library opens beside.
const LIBRARY_MIN_WIDTH: f32 = 650.0;
/// The space around a side sheet.
const SHEET_GAP: i8 = 10;

/// Whether the library stands beside the page: because it was opened, or
/// because a song is being carried to the window's left edge, where it
/// comes out to take it.
fn library_open(app: &App, ui: &egui::Ui) -> bool {
    let id = egui::Id::new("library-reached-for");
    let carrying = egui::DragAndDrop::has_payload_of_type::<crate::model::DragTrack>(ui.ctx());
    let reached = carrying
        && (ui.data(|data| data.get_temp(id).unwrap_or(false))
            || ui
                .ctx()
                .pointer_latest_pos()
                .is_some_and(|pos| pos.x < 28.0));
    ui.data_mut(|data| data.insert_temp(id, reached));
    (app.settings.sidebar_visible || reached) && ui.available_width() >= LIBRARY_MIN_WIDTH
}

/// The player's own palette.
fn playing_palette(app: &mut App, ctx: &egui::Context) -> theme::Palette {
    let hue = app.playing_hue();
    let hue = theme::ease_color(ctx, egui::Id::new("playing-hue"), hue);
    app.palette.toned(hue, theme::Depth::Raised)
}

/// The palette of a sheet beside the page: the player's colour, a shade
/// deeper so the player still stands out where it floats over one.
fn sheet_palette(app: &mut App, ctx: &egui::Context) -> theme::Palette {
    let hue = app.playing_hue();
    let hue = theme::ease_color(ctx, egui::Id::new("sheet-hue"), hue);
    app.palette.toned(hue, theme::Depth::Room)
}

/// The frame of a sheet standing beside the page: rounded, and set in a
/// little from the window.
fn sheet(ctx: &egui::Context, palette: &theme::Palette, inner: Margin) -> Frame {
    let top = SHEET_GAP as f32 + theme::titlebar_inset(ctx);
    Frame::new()
        .fill(palette.window)
        .corner_radius(CornerRadius::same(theme::RADIUS_PANE + 4))
        .outer_margin(Margin {
            left: SHEET_GAP,
            right: SHEET_GAP,
            top: top as i8,
            bottom: SHEET_GAP,
        })
        .inner_margin(inner)
}

/// The scroll bar's own lane at a sheet's edge, so it never crosses rows.
const SHEET_GUTTER: f32 = 9.0;

/// The line every sheet opens with: its name, then `controls` laid out
/// from the right.
fn sheet_head(
    ui: &mut egui::Ui,
    palette: &theme::Palette,
    title: &str,
    controls: impl FnOnce(&mut egui::Ui),
) {
    let row = vec2(ui.available_width() - SHEET_GUTTER, 40.0);
    let layout = egui::Layout::right_to_left(egui::Align::Center);
    ui.allocate_ui_with_layout(row, layout, |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        controls(ui);
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.add_space(10.0);
            theme::title(ui, title, 22.0, palette.text);
        });
    });
}

/// Dissolves a sheet's list under its head and, `foot` points up, over its
/// lower edge.
fn sheet_melt(ui: &egui::Ui, list: Rect, ground: Color32, offset: f32, foot: f32) {
    let strength = (offset / 24.0).clamp(0.0, 1.0);
    let head = list.with_max_y(list.top() + 28.0);
    let shade = ground.gamma_multiply(strength);
    widgets::paint_melt(ui.painter(), head, shade, widgets::Melt::Up);
    // clear of the scroll bar and of the sheet's round corner.
    let foot = list
        .with_min_y(list.bottom() - foot)
        .with_max_x(list.right() - SHEET_GUTTER);
    widgets::paint_melt(ui.painter(), foot, ground, widgets::Melt::Down);
}

/// Makes the restored macOS titlebar area behave like a native drag region.
/// The live mouse-down must start the drag; waiting for egui's threshold loses
/// the event before AppKit receives it. Other platforms use their native
/// titlebar and need no overlay.
pub fn titlebar_drag(ui: &mut egui::Ui, rect: egui::Rect) {
    let fullscreen = ui
        .ctx()
        .input(|input| input.viewport().fullscreen.unwrap_or(false));
    if !cfg!(any(target_os = "macos", windows)) || fullscreen {
        return;
    }
    let response = ui.interact(
        rect,
        ui.id().with("titlebar-drag"),
        egui::Sense::click_and_drag(),
    );
    if cfg!(windows) && response.double_clicked() {
        let maximized = ui
            .ctx()
            .input(|input| input.viewport().maximized.unwrap_or(false));
        ui.ctx()
            .send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
    } else {
        let drag_started = (cfg!(windows) && response.drag_started())
            || (cfg!(target_os = "macos")
                && response.is_pointer_button_down_on()
                && ui.input(|input| input.pointer.primary_pressed()));
        if drag_started {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
    }
}

const WINDOW_RESIZE_BORDER: f32 = 5.0;
const WINDOW_RESIZE_CORNER: f32 = 10.0;
/// One caption button.
const CAPTION: f32 = 36.0;
const WINDOWS_WINDOW_CONTROLS_WIDTH: f32 = 3.0 * CAPTION + WINDOW_RESIZE_BORDER;

/// The height a right panel keeps clear under Windows' caption buttons.
pub(super) fn caption_height(ctx: &egui::Context) -> f32 {
    if windows_chrome_visible_here(ctx) {
        CAPTION + WINDOW_RESIZE_BORDER
    } else {
        0.0
    }
}

/// The width the top bar keeps clear for Windows' caption buttons.
pub(super) fn caption_width(ctx: &egui::Context) -> f32 {
    if windows_chrome_visible_here(ctx) {
        WINDOWS_WINDOW_CONTROLS_WIDTH
    } else {
        0.0
    }
}

const fn windows_chrome_visible(on_windows: bool, fullscreen: bool) -> bool {
    on_windows && !fullscreen
}

fn windows_chrome_visible_here(ctx: &egui::Context) -> bool {
    let fullscreen = ctx.input(|input| input.viewport().fullscreen.unwrap_or(false));
    windows_chrome_visible(cfg!(windows), fullscreen)
}

/// How far down a page starts: under the navigation, and under
/// the traffic lights where the platform draws them over the content.
pub(super) fn content_top(ctx: &egui::Context) -> f32 {
    theme::TOP_BAR_HEIGHT + theme::titlebar_inset(ctx)
}

/// Draws Windows' caption controls over the outermost top-right header.
pub fn window_controls(ui: &mut egui::Ui, palette: &theme::Palette) {
    if !windows_chrome_visible_here(ui.ctx()) {
        return;
    }
    let maximized = ui
        .ctx()
        .input(|input| input.viewport().maximized.unwrap_or(false));
    egui::Area::new(egui::Id::new("windows-window-controls"))
        .anchor(
            Align2::RIGHT_TOP,
            vec2(-WINDOW_RESIZE_BORDER, WINDOW_RESIZE_BORDER),
        )
        .order(egui::Order::Foreground)
        .show(ui.ctx(), |ui| {
            // a page can run its artwork under this corner, so the buttons
            // stand on a capsule of their own, and their hovers fit inside it.
            let (plate, _) =
                ui.allocate_exact_size(vec2(3.0 * CAPTION, CAPTION), egui::Sense::hover());
            ui.painter()
                .rect_filled(plate, CAPTION / 2.0, palette.overlay);
            for (index, (icon, tooltip, command)) in [
                (
                    Icon::Minus,
                    "Minimize",
                    egui::ViewportCommand::Minimized(true),
                ),
                (
                    if maximized { Icon::Copy } else { Icon::Square },
                    if maximized { "Restore" } else { "Maximize" },
                    egui::ViewportCommand::Maximized(!maximized),
                ),
                (Icon::X, "Close", egui::ViewportCommand::Close),
            ]
            .into_iter()
            .enumerate()
            {
                let cell = Rect::from_min_size(
                    plate.min + vec2(CAPTION * index as f32, 0.0),
                    egui::Vec2::splat(CAPTION),
                );
                let id = egui::Id::new(("window-control", index));
                let response = ui
                    .interact(cell, id, egui::Sense::click())
                    .on_hover_text(tooltip);
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Button, true, tooltip)
                });
                let lit = response.hovered() || response.has_focus();
                let lit = ui.ctx().animate_bool_with_time(id.with("lit"), lit, 0.12);
                let radius = if response.is_pointer_button_down_on() {
                    14.0
                } else {
                    16.0
                };
                let face = palette.surface_active.gamma_multiply(lit);
                ui.painter().circle_filled(cell.center(), radius, face);
                let ink = palette.secondary.lerp_to_gamma(palette.text, lit);
                theme::paint_icon(ui, icon, cell, 14.0, ink);
                if response.clicked() {
                    ui.ctx().send_viewport_cmd(command);
                }
            }
        });
}

fn window_resize(ui: &mut egui::Ui) {
    let (fullscreen, maximized) = ui.ctx().input(|input| {
        (
            input.viewport().fullscreen.unwrap_or(false),
            input.viewport().maximized.unwrap_or(false),
        )
    });
    if !window_resize_enabled(cfg!(windows), fullscreen, maximized) {
        return;
    }
    let Some(position) = ui.input(|input| input.pointer.hover_pos()) else {
        return;
    };
    let Some(direction) = resize_direction(ui.ctx().content_rect(), position) else {
        return;
    };
    ui.ctx().set_cursor_icon(direction.1);
    if ui.input(|input| input.pointer.primary_pressed()) {
        ui.ctx()
            .send_viewport_cmd(egui::ViewportCommand::BeginResize(direction.0));
    }
}

const fn window_resize_enabled(on_windows: bool, fullscreen: bool, maximized: bool) -> bool {
    on_windows && !fullscreen && !maximized
}

fn resize_direction(
    window: Rect,
    position: egui::Pos2,
) -> Option<(egui::ResizeDirection, egui::CursorIcon)> {
    if !window.contains(position) {
        return None;
    }
    let [left, right, top, bottom] = [
        position.x - window.left(),
        window.right() - position.x,
        position.y - window.top(),
        window.bottom() - position.y,
    ];
    let mut x = i8::from(right <= WINDOW_RESIZE_BORDER) - i8::from(left <= WINDOW_RESIZE_BORDER);
    let mut y = i8::from(bottom <= WINDOW_RESIZE_BORDER) - i8::from(top <= WINDOW_RESIZE_BORDER);
    if y != 0 {
        x = i8::from(right <= WINDOW_RESIZE_CORNER) - i8::from(left <= WINDOW_RESIZE_CORNER);
    }
    if x != 0 {
        y = i8::from(bottom <= WINDOW_RESIZE_CORNER) - i8::from(top <= WINDOW_RESIZE_CORNER);
    }
    use egui::{CursorIcon as C, ResizeDirection as D};
    match (x, y) {
        (-1, -1) => Some((D::NorthWest, C::ResizeNwSe)),
        (1, -1) => Some((D::NorthEast, C::ResizeNeSw)),
        (-1, 1) => Some((D::SouthWest, C::ResizeNeSw)),
        (1, 1) => Some((D::SouthEast, C::ResizeNwSe)),
        (-1, 0) => Some((D::West, C::ResizeHorizontal)),
        (1, 0) => Some((D::East, C::ResizeHorizontal)),
        (0, -1) => Some((D::North, C::ResizeVertical)),
        (0, 1) => Some((D::South, C::ResizeVertical)),
        _ => None,
    }
}

/// The page: its content first, running up under the navigation, then an
/// edge that dissolves what scrolls beneath, then the navigation itself.
fn central(app: &mut App, ui: &mut egui::Ui, sidebar: bool) {
    let page = app.page().clone();
    let ground = app.palette.window;
    egui::CentralPanel::default()
        .frame(Frame::new().fill(ground))
        .show(ui, |ui| {
            let rect = ui.max_rect();
            let top = content_top(ui.ctx());
            let bar = Rect::from_min_size(rect.min, vec2(rect.width(), top));
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            let arrival = arrival(ui.ctx(), &page);
            ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
                ui.set_opacity(arrival);
                let rise = 12.0 * (1.0 - arrival);
                match &page {
                    Page::Playlist(id) => collection::playlist(app, ui, id),
                    Page::Album(id) => collection::album(app, ui, id),
                    Page::LikedSongs => collection::liked(app, ui),
                    Page::TopSongs => collection::top_songs(app, ui),
                    Page::Artist(id) => artist::show(app, ui, id),
                    Page::Show(id) => show::show(app, ui, id),
                    Page::Queue => queue::page(app, ui),
                    _ => plain(app, ui, &page, rise),
                }
            });
            // claim the strip, so what has scrolled under it takes no clicks.
            ui.interact(bar, ui.id().with("top-strip"), egui::Sense::click());
            titlebar_drag(ui, bar);
            topbar::show(app, ui, bar, sidebar);
        });
}

/// A page without a colour of its own: one centred column that scrolls.
fn plain(app: &mut App, ui: &mut egui::Ui, page: &Page, rise: f32) {
    let rect = ui.max_rect();
    let measure = match page {
        Page::Settings | Page::Plugins => 760.0,
        _ => 1480.0,
    };
    let side = widgets::page_side(rect.width()).max((rect.width() - measure) / 2.0);
    let top = content_top(ui.ctx());
    let scroll = egui::ScrollArea::vertical()
        .id_salt(("page", page.encode()))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // a page that opens on a shelf brings the shelf's own space.
            let lead = if matches!(page, Page::Home) {
                -20.0
            } else {
                14.0
            };
            ui.add_space(top + lead + rise);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.add_space(side);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                    ui.set_width((rect.width() - side * 2.0).max(0.0));
                    match page {
                        Page::Search => search::show(app, ui),
                        Page::Library
                        | Page::Albums
                        | Page::Artists
                        | Page::Podcasts
                        | Page::Episodes => library::show(app, ui, page.clone()),
                        Page::Settings => settings::show(app, ui),
                        Page::Plugins => plugins::show(app, ui),
                        _ => home::show(app, ui),
                    }
                });
            });
            ui.add_space(collection::PLAYER_CLEARANCE);
        });
    scroll_edge(ui, rect, app.palette.window, scroll.state.offset.y);
    list_foot(ui, rect, app.palette.window);
}

/// Dissolves the top of a scrolling column under the navigation.
/// It comes in with the scroll, so artwork at rest reaches the top.
fn scroll_edge(ui: &egui::Ui, column: Rect, ground: Color32, offset: f32) {
    let strength = (offset / 36.0).clamp(0.0, 1.0);
    if strength == 0.0 {
        return;
    }
    // solid behind the pills' upper half, gone just under them.
    let turn = column.top() + theme::titlebar_inset(ui.ctx()) + 34.0;
    let edge = Rect::from_min_max(
        pos2(column.left(), turn),
        pos2(column.right(), column.top() + content_top(ui.ctx()) + 14.0),
    );
    let ground = ground.gamma_multiply(strength);
    ui.painter().rect_filled(column.with_max_y(turn), 0, ground);
    widgets::paint_melt(ui.painter(), edge, ground, widgets::Melt::Up);
}

/// Dissolves a list's foot under the player, all but a trace of it.
fn list_foot(ui: &egui::Ui, column: Rect, ground: Color32) {
    let mut foot = column;
    foot.min.y = column.bottom() - collection::PLAYER_CLEARANCE - 12.0;
    let ground = ground.gamma_multiply(0.92);
    widgets::paint_melt(ui.painter(), foot, ground, widgets::Melt::Down);
}

/// How far a newly opened page has come into place: it rises a few
/// points and fades in over a fifth of a second, then stays put.
fn arrival(ctx: &egui::Context, page: &Page) -> f32 {
    const SECONDS: f64 = 0.24;
    let id = egui::Id::new("page-arrival");
    let now = ctx.input(|input| input.time);
    let key = page.encode();
    let since = match ctx.data(|data| data.get_temp::<(String, f64)>(id)) {
        Some((last, since)) if last == key => since,
        _ => {
            ctx.data_mut(|data| data.insert_temp(id, (key, now)));
            now
        }
    };
    let t = ((now - since) / SECONDS).clamp(0.0, 1.0) as f32;
    if t < 1.0 {
        ctx.request_repaint();
    }
    // never wholly transparent, so a page is legible from its first frame.
    0.35 + 0.65 * (1.0 - (1.0 - t).powi(3))
}

fn toasts(app: &mut App, ctx: &egui::Context, bottom_offset: f32) {
    if app.toasts.is_empty() {
        return;
    }
    let palette = app.palette;
    egui::Area::new(egui::Id::new("toasts"))
        .anchor(Align2::CENTER_BOTTOM, vec2(0.0, -bottom_offset))
        .order(egui::Order::Tooltip)
        // a plain toast lets clicks through to what it covers.
        .interactable(app.toasts.iter().any(|toast| toast.undo.is_some()))
        .show(ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            let mut undone = None;
            for (index, toast) in app.toasts.iter().enumerate() {
                let age = toast.created.elapsed().as_secs_f32();
                let leaves = toast.lifetime();
                let alpha = if age < 0.15 {
                    age / 0.15
                } else if age > leaves - 0.4 {
                    ((leaves - age) / 0.4).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                ui.set_opacity(alpha);
                Frame::new()
                    .fill(palette.overlay)
                    .stroke(Stroke::new(1.0, palette.rim()))
                    .corner_radius(CornerRadius::same(theme::RADIUS_PANE))
                    .inner_margin(if toast.undo.is_some() {
                        Margin {
                            left: 18,
                            right: 7,
                            top: 7,
                            bottom: 7,
                        }
                    } else {
                        Margin::symmetric(18, 12)
                    })
                    .shadow(egui::epaint::Shadow {
                        offset: [0, 10],
                        blur: 30,
                        spread: 0,
                        color: palette.shadow,
                    })
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            if toast.undo.is_some() {
                                // as tall as the button, so the words centre on it.
                                ui.set_min_height(34.0);
                            }
                            let (icon, color) = match toast.kind {
                                ToastKind::Info => (Icon::CircleCheck, palette.accent),
                                ToastKind::Error => (Icon::CircleAlert, palette.danger),
                            };
                            theme::icon(ui, icon, 16.0, color);
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(&toast.message)
                                        .font(theme::medium(13.5))
                                        .color(palette.text),
                                )
                                .wrap(),
                            );
                            if toast.undo.is_some() {
                                ui.add_space(6.0);
                                if theme::soft_button(ui, &palette, None, "Undo", false).clicked() {
                                    undone = Some(index);
                                }
                            }
                        });
                    });
            }
            if let Some(action) = undone.and_then(|index| app.toasts.remove(index).undo) {
                app.actions.push(action);
            }
        });
}

#[cfg(test)]
mod window_chrome_tests {
    use super::*;

    #[test]
    fn chrome_visibility_matches_window_state() {
        assert!(windows_chrome_visible(true, false));
        assert!(!windows_chrome_visible(true, true));
        assert!(!windows_chrome_visible(false, false));
        assert!(window_resize_enabled(true, false, false));
        assert!(!window_resize_enabled(true, false, true));
        assert!(!window_resize_enabled(true, true, false));
        assert!(!window_resize_enabled(false, false, false));
    }

    #[test]
    fn resize_hit_test_covers_edges_and_corners() {
        use egui::ResizeDirection as Direction;

        let window = Rect::from_min_max(egui::pos2(20.0, 30.0), egui::pos2(120.0, 110.0));
        for (position, expected) in [
            (egui::pos2(21.0, 31.0), Some(Direction::NorthWest)),
            (egui::pos2(70.0, 31.0), Some(Direction::North)),
            (egui::pos2(119.0, 31.0), Some(Direction::NorthEast)),
            (egui::pos2(21.0, 70.0), Some(Direction::West)),
            (egui::pos2(70.0, 70.0), None),
            (egui::pos2(119.0, 70.0), Some(Direction::East)),
            (egui::pos2(21.0, 109.0), Some(Direction::SouthWest)),
            (egui::pos2(70.0, 109.0), Some(Direction::South)),
            (egui::pos2(119.0, 109.0), Some(Direction::SouthEast)),
        ] {
            assert_eq!(
                resize_direction(window, position).map(|hit| hit.0),
                expected
            );
        }
    }
}
