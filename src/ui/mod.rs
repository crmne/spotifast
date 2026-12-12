//! Window layout: panels, overlays, keyboard shortcuts.

pub mod artist;
mod backdrop;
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
        login::show(app, ui, connecting);
        toasts(app, ctx, 24.0);
        window_controls(ui, &app.palette);
        window_resize(ui);
        return;
    }
    backdrop::paint(app, ctx);
    if app.settings.sidebar_visible {
        sidebar::show(app, ui);
    }
    if app.show_queue_panel {
        queue::side_panel(app, ui);
    }
    if app.show_lyrics_panel {
        lyrics::side_panel(app, ui);
    }
    central(app, ui);
    stage::show(app, ctx);
    devices::popup(app, ctx);
    dialogs::show(app, ctx);
    widgets::drag_ghost(ctx, &app.palette);
    toasts(app, ctx, theme::DOCK_HEIGHT + theme::DOCK_GAP + 16.0);
    window_controls(ui, &app.palette);
    window_resize(ui);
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
const WINDOWS_WINDOW_CONTROLS_WIDTH: f32 = 3.0 * 36.0 + WINDOW_RESIZE_BORDER;

/// The height a right panel keeps clear under Windows' caption buttons.
pub(super) fn caption_height(ctx: &egui::Context) -> f32 {
    if windows_chrome_visible_here(ctx) {
        36.0 + WINDOW_RESIZE_BORDER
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

/// A floating pane's place in the paint order, taken before its contents
/// are laid out so the glass lands beneath them.
pub(super) fn pane_slot(ui: &egui::Ui) -> egui::layers::ShapeIdx {
    ui.painter().add(egui::Shape::Noop)
}

/// Fills a slot taken with [`pane_slot`] with a sheet of glass. Painted
/// from the window's own painter, so the pane's shadow is not clipped at
/// the panel's edge.
pub(super) fn paint_pane(
    ui: &egui::Ui,
    slot: egui::layers::ShapeIdx,
    rect: Rect,
    palette: &theme::Palette,
) {
    ui.painter()
        .set(slot, theme::glass_shape(palette, rect, theme::RADIUS_PANE));
}

/// The room a floating pane keeps around itself: a gap from the window's
/// edge on three sides, and none toward the page, which pads itself.
pub(super) fn pane_margin(left: bool) -> Margin {
    let gap = theme::PANE_GAP as i8;
    Margin {
        left: if left { gap } else { 0 },
        right: if left { 0 } else { gap },
        top: gap,
        bottom: gap,
    }
}

/// The glass of a pane, given the panel's outer rect and its margin.
pub(super) fn pane_rect(outer: Rect, left: bool) -> Rect {
    let gap = theme::PANE_GAP;
    Rect::from_min_max(
        pos2(
            outer.left() + if left { gap } else { 0.0 },
            outer.top() + gap,
        ),
        pos2(
            outer.right() - if left { 0.0 } else { gap },
            outer.bottom() - gap,
        ),
    )
}

/// How far down a page starts: under the floating navigation, and under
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
            ui.spacing_mut().item_spacing.x = 0.0;
            // the page can run an artist's banner under this corner, so the
            // buttons bring their own ground with them.
            let screen = ui.ctx().content_rect();
            let ground = Rect::from_min_size(
                pos2(
                    screen.right() - WINDOWS_WINDOW_CONTROLS_WIDTH,
                    screen.top() + WINDOW_RESIZE_BORDER,
                ),
                vec2(3.0 * 36.0, 36.0),
            );
            theme::paint_glass(ui, palette, ground, 12);
            ui.horizontal(|ui| {
                for (icon, tooltip, command) in [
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
                ] {
                    let image = icon.image(palette.secondary, 14.0).alt_text(tooltip);
                    let button = egui::Button::image(image).frame_when_inactive(false);
                    if ui
                        .add_sized(egui::Vec2::splat(36.0), button)
                        .on_hover_text(tooltip)
                        .clicked()
                    {
                        ui.ctx().send_viewport_cmd(command);
                    }
                }
            });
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

/// The page, with the navigation floating over its head and the dock over
/// its foot. The page scrolls beneath both and dissolves into the room
/// where they ride.
fn central(app: &mut App, ui: &mut egui::Ui) {
    egui::CentralPanel::default()
        .frame(Frame::new())
        .show(ui, |ui| {
            let rect = ui.max_rect();
            let top = content_top(ui.ctx());
            let dock = player_bar::dock_rect(rect);
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            let page = app.page().clone();
            let side = if rect.width() < 440.0 {
                16
            } else {
                widgets::PAGE_PADDING as i8
            };
            let scroll = egui::ScrollArea::vertical()
                .id_salt(("page", page.encode()))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    Frame::new()
                        .inner_margin(Margin {
                            left: side,
                            right: side,
                            top: top as i8 + 8,
                            bottom: (theme::DOCK_HEIGHT + 2.0 * theme::DOCK_GAP + 28.0) as i8,
                        })
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            // a new page arrives: it fades up and rises 16 points.
                            let arrival = page_arrival(ui, &page.encode());
                            ui.set_opacity(arrival);
                            ui.add_space((1.0 - arrival) * 16.0);
                            match page {
                                Page::Home => home::show(app, ui),
                                Page::TopSongs => collection::top_songs(app, ui),
                                Page::Search => search::show(app, ui),
                                Page::LikedSongs => collection::liked(app, ui),
                                Page::Albums | Page::Artists | Page::Podcasts | Page::Episodes => {
                                    library::show(app, ui, page)
                                }
                                Page::Playlist(id) => collection::playlist(app, ui, &id),
                                Page::Album(id) => collection::album(app, ui, &id),
                                Page::Artist(id) => artist::show(app, ui, &id),
                                Page::Show(id) => show::show(app, ui, &id),
                                Page::Queue => queue::page(app, ui),
                                Page::Settings => settings::show(app, ui),
                                Page::Plugins => plugins::show(app, ui),
                            }
                        });
                });

            // at rest a page's header shows whole under the navigation; once
            // it has scrolled, what passes beneath dissolves into the room.
            let scrolled = ui.ctx().animate_bool_with_time(
                egui::Id::new("page-scrolled"),
                scroll.state.offset.y > 4.0,
                0.18,
            );
            let solid = rect.top() + top - 14.0;
            backdrop::dissolve(
                ui,
                Rect::from_min_max(rect.min, pos2(rect.right(), solid)),
                scrolled,
                scrolled,
            );
            backdrop::dissolve(
                ui,
                Rect::from_min_max(pos2(rect.left(), solid), pos2(rect.right(), solid + 34.0)),
                scrolled,
                0.0,
            );
            // the foot always dissolves: nothing sharp reaches the dock.
            let sunk = dock.top() + 10.0;
            backdrop::dissolve(
                ui,
                Rect::from_min_max(pos2(rect.left(), sunk - 64.0), pos2(rect.right(), sunk)),
                0.0,
                1.0,
            );
            backdrop::dissolve(
                ui,
                Rect::from_min_max(pos2(rect.left(), sunk), rect.max),
                1.0,
                1.0,
            );

            let bar = Rect::from_min_size(rect.min, vec2(rect.width(), top));
            // the drag handle goes down after the page and before the
            // controls, so it wins over what scrolled under it and loses
            // to the buttons that float on it.
            titlebar_drag(ui, bar);
            topbar::show(app, ui, bar);
            player_bar::show(app, ui, dock);
        });
}

/// How far the page has arrived, 0 to 1 (ease-out cubic over 260 ms),
/// counted from the frame its key first appeared.
fn page_arrival(ui: &egui::Ui, key: &str) -> f32 {
    const SECONDS: f64 = 0.26;
    let id = egui::Id::new("page-arrival");
    let time = ui.input(|input| input.time);
    let (last, since) = ui
        .data(|data| data.get_temp::<(String, f64)>(id))
        .unwrap_or_default();
    let since = if last == key {
        since
    } else {
        ui.data_mut(|data| data.insert_temp(id, (key.to_string(), time)));
        time
    };
    let t = ((time - since) / SECONDS).clamp(0.0, 1.0) as f32;
    if t < 1.0 {
        ui.ctx().request_repaint();
    }
    1.0 - (1.0 - t).powi(3)
}

pub fn blend(base: Color32, tint: Color32, amount: f32) -> Color32 {
    let a = egui::Rgba::from(base);
    let b = egui::Rgba::from(tint);
    let mixed = a * (1.0 - amount) + b * amount;
    let mut color = Color32::from(mixed);
    color[3] = 255;
    color
}

fn toasts(app: &mut App, ctx: &egui::Context, bottom_offset: f32) {
    if app.toasts.is_empty() {
        return;
    }
    let palette = app.palette;
    egui::Area::new(egui::Id::new("toasts"))
        .anchor(Align2::RIGHT_BOTTOM, vec2(-20.0, -bottom_offset))
        .order(egui::Order::Tooltip)
        .interactable(false)
        .show(ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            for toast in &app.toasts {
                let age = toast.created.elapsed().as_secs_f32();
                let alpha = if age < 0.15 {
                    age / 0.15
                } else if age > 2.8 {
                    ((3.2 - age) / 0.4).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                ui.set_opacity(alpha);
                Frame::new()
                    .fill(palette.overlay)
                    .stroke(Stroke::new(1.0, palette.rim()))
                    .corner_radius(CornerRadius::same(theme::RADIUS + 4))
                    .inner_margin(Margin::symmetric(16, 11))
                    .shadow(egui::epaint::Shadow {
                        offset: [0, 10],
                        blur: 30,
                        spread: 0,
                        color: palette.shadow,
                    })
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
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
                        });
                    });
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
