//! The winter scene of the holiday season: one picture laid over the whole
//! window, of which each place shows only the part that is under it. The
//! lyrics panel shows its part, and so do the strip at the top and the gaps
//! between the panels.

use egui::{Color32, CornerRadius, Rect, pos2};

/// The picture's width over its height.
const ASPECT: f32 = 2000.0 / 1120.0;

/// Paints the part of the picture that lies under `part`, in a window of the
/// size `window`, with corners `radius` wide. The picture covers the window,
/// and is dimmed so that what is on it stays easy to read.
pub fn paint(ui: &egui::Ui, window: Rect, part: Rect, radius: f32) {
    if window.width() < 1.0 || window.height() < 1.0 || part.width() < 1.0 || part.height() < 1.0 {
        return;
    }
    let wanted = window.width() / window.height();
    // The share of the picture that the window shows, and from where.
    let (across, down) = if wanted < ASPECT {
        (wanted / ASPECT, 1.0)
    } else {
        (1.0, ASPECT / wanted)
    };
    let (left, top) = ((1.0 - across) / 2.0, (1.0 - down) / 2.0);
    let at = |point: egui::Pos2| {
        pos2(
            left + across * (point.x - window.left()) / window.width(),
            top + down * (point.y - window.top()) / window.height(),
        )
    };
    let uv = Rect::from_min_max(at(part.min), at(part.max));
    egui::Image::from_bytes(
        "bytes://holiday-village.jpg",
        include_bytes!("../../assets/holiday/village.jpg"),
    )
    .uv(uv)
    .corner_radius(CornerRadius::same(radius.round().clamp(0.0, 255.0) as u8))
    .tint(Color32::from_rgb(110, 114, 128))
    .paint_at(ui, part);
}
