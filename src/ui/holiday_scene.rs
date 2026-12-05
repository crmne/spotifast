//! The winter scene of the holiday season: one picture laid over the whole
//! window, of which a place shows only the part that is under it. The lyrics
//! panel shows its part.

use egui::{Color32, CornerRadius, Rect, pos2};

/// The picture's width over its height.
const ASPECT: f32 = 2000.0 / 1120.0;

/// Paints the part of the picture that lies under `part`, in a window of the
/// size `window`, with corners `radius` wide. The picture covers the window,
/// and is toned dark so that what is on it stays easy to read. `opacity`, from
/// 0 to 1, lets it fade in, and `soft` takes the blurred picture.
pub fn paint(ui: &egui::Ui, window: Rect, part: Rect, radius: f32, opacity: f32, soft: bool) {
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
    // The soft one is small and blurred, for a backdrop that is not to be
    // looked at closely, as a cover blurred is not.
    let image = if soft {
        egui::Image::from_bytes(
            "bytes://holiday-village-soft.jpg",
            include_bytes!("../../assets/holiday/village-soft.jpg"),
        )
    } else {
        egui::Image::from_bytes(
            "bytes://holiday-village.jpg",
            include_bytes!("../../assets/holiday/village.jpg"),
        )
    };
    image
        .uv(uv)
        .corner_radius(CornerRadius::same(radius.round().clamp(0.0, 255.0) as u8))
        .tint(Color32::from_rgb(150, 155, 170).gamma_multiply(opacity))
        .paint_at(ui, part);
    // A dark tone over it, so that the words on the picture stay easy to read.
    ui.painter().rect_filled(
        part,
        CornerRadius::same(radius.round().clamp(0.0, 255.0) as u8),
        Color32::from_black_alpha((125.0 * opacity) as u8),
    );
}
