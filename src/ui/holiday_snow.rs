//! Snow falling over the whole window in the holiday season. It is only
//! painted, above everything but the pop-ups, so clicks go through it.

use egui::{Color32, Id, LayerId, Order, Rect, pos2};

/// How many flakes are in the air at once.
const FLAKES: u32 = 90;
/// How often the window is redrawn while it is in use, so the snow moves
/// smoothly.
const FRAME_MS: u64 = 33;

/// A number from 0 to 1 that stays the same for `index` and `salt`.
fn unit(index: u32, salt: u32) -> f32 {
    let mut x = index.wrapping_mul(0x9E37_79B1) ^ salt.wrapping_mul(0x85EB_CA6B);
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^= x >> 12;
    x = x.wrapping_mul(0x297A_2D39);
    x ^= x >> 15;
    (x >> 8) as f32 / (1u32 << 24) as f32
}

/// Where flake `index` is `time` seconds in, how big it is and how bright, in
/// an area of this size. Bigger flakes are nearer, so they fall faster.
fn flake(index: u32, time: f32, area: Rect) -> (egui::Pos2, f32, f32) {
    let near = unit(index, 1);
    let radius = 1.0 + near * near * 2.4;
    let speed = 18.0 + near * 42.0;
    let sway = 8.0 + unit(index, 2) * 18.0;
    let pace = 0.3 + unit(index, 3) * 0.6;
    let phase = unit(index, 4) * std::f32::consts::TAU;
    // The whole way down, with a little room above and below.
    let cycle = area.height() + 24.0;
    let fallen = (time * speed + unit(index, 5) * cycle).rem_euclid(cycle);
    let x = area.left() + unit(index, 6) * area.width() + (time * pace + phase).sin() * sway;
    let y = area.top() - 12.0 + fallen;
    let alpha = 0.3 + 0.5 * unit(index, 7);
    (pos2(x, y), radius, alpha)
}

/// Paints the snow over `area`.
pub fn fall(ui: &egui::Ui, area: Rect) {
    if !super::player_bar::holiday_season(ui.ctx()) {
        return;
    }
    let time = ui.input(|input| input.time) as f32;
    let painter = ui
        .ctx()
        .layer_painter(LayerId::new(Order::Foreground, Id::new("holiday-snow")))
        .with_clip_rect(area);
    for index in 0..FLAKES {
        let (centre, radius, alpha) = flake(index, time, area);
        let tint = |share: f32| {
            Color32::from_rgba_unmultiplied(235, 242, 255, (alpha * share * 255.0) as u8)
        };
        painter.circle_filled(centre, radius * 2.2, tint(0.18));
        painter.circle_filled(centre, radius, tint(1.0));
    }
    if ui.input(|input| input.focused) {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(FRAME_MS));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flakes_stay_in_the_window_and_fall_down() {
        let area = Rect::from_min_max(pos2(0.0, 0.0), pos2(1000.0, 600.0));
        for index in 0..FLAKES {
            let mut last = None;
            for step in 0..40 {
                let (centre, radius, alpha) = flake(index, step as f32 * 0.05, area);
                assert!((-30.0..=area.width() + 30.0).contains(&centre.x));
                assert!((-12.0..=area.height() + 12.0).contains(&centre.y));
                assert!((1.0..=3.5).contains(&radius));
                assert!((0.0..=1.0).contains(&alpha));
                if let Some(before) = last {
                    // Down, unless it has come round to the top again.
                    assert!(centre.y >= before || before > area.height() - 10.0);
                }
                last = Some(centre.y);
            }
        }
    }
}
