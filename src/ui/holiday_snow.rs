//! Snow falling over the whole window in the holiday season. It is only
//! painted, above everything but the pop-ups, so clicks go through it.

use egui::{Color32, Id, LayerId, Order, Pos2, Rect, Stroke, Vec2, pos2, vec2};

/// How many flakes are in the air at once: the first ones are snowflakes with
/// six arms, the rest are specks of snow.
const FLAKES: u32 = 80;
const CRYSTALS: u32 = 26;
/// How often the window is redrawn while it is in use, so the snow moves
/// smoothly.
const FRAME_MS: u64 = 33;

/// How far above and below the window a flake goes before it comes round.
const MARGIN: f32 = 14.0;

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
fn flake(index: u32, time: f32, area: Rect) -> (Pos2, f32, f32) {
    let near = unit(index, 1);
    let (radius, speed) = if index < CRYSTALS {
        (4.0 + near * near * 5.0, 14.0 + near * 26.0)
    } else {
        (1.0 + near * near * 2.0, 18.0 + near * 42.0)
    };
    let sway = 8.0 + unit(index, 2) * 18.0;
    let pace = 0.3 + unit(index, 3) * 0.6;
    let phase = unit(index, 4) * std::f32::consts::TAU;
    // The whole way down, with a little room above and below.
    let cycle = area.height() + 2.0 * MARGIN;
    let fallen = (time * speed + unit(index, 5) * cycle).rem_euclid(cycle);
    let x = area.left() + unit(index, 6) * area.width() + (time * pace + phase).sin() * sway;
    let y = area.top() - MARGIN + fallen;
    let alpha = 0.3 + 0.5 * unit(index, 7);
    (pos2(x, y), radius, alpha)
}

/// A snowflake: six arms, each with a pair of small branches, slowly turning.
fn snowflake(
    painter: &egui::Painter,
    centre: Pos2,
    radius: f32,
    alpha: f32,
    time: f32,
    index: u32,
) {
    let turn = (unit(index, 8) - 0.5) * 0.8;
    let spin = unit(index, 9) * std::f32::consts::TAU + time * turn;
    let rotate = |v: Vec2, angle: f32| {
        vec2(
            v.x * angle.cos() - v.y * angle.sin(),
            v.x * angle.sin() + v.y * angle.cos(),
        )
    };
    let tint = |share: f32| {
        Color32::from_rgba_unmultiplied(
            235,
            242,
            255,
            ((alpha + 0.15).min(1.0) * share * 255.0) as u8,
        )
    };
    let stroke = Stroke::new(1.0 + radius * 0.06, tint(1.0));
    painter.circle_filled(centre, radius * 1.2, tint(0.07));
    for arm in 0..6 {
        let direction = rotate(
            vec2(1.0, 0.0),
            spin + arm as f32 * std::f32::consts::TAU / 6.0,
        );
        painter.line_segment([centre, centre + direction * radius], stroke);
        let fork = centre + direction * radius * 0.55;
        for side in [-1.0, 1.0] {
            let branch = rotate(direction, side * std::f32::consts::FRAC_PI_3);
            painter.line_segment([fork, fork + branch * radius * 0.38], stroke);
        }
    }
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
        if index < CRYSTALS {
            snowflake(&painter, centre, radius, alpha, time, index);
        } else {
            painter.circle_filled(centre, radius * 2.2, tint(0.18));
            painter.circle_filled(centre, radius, tint(1.0));
        }
    }
    if ui.input(|input| input.focused) {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(FRAME_MS));
    }
}

/// How thick the snow on an edge is at its thinnest and at its thickest.
const CAP_THIN: f32 = 3.0;
const CAP_THICK: f32 = 9.0;

/// How thick the snow is `across` the edge from its left end, in a lumpy way
/// that stays the same for the same place.
fn cap_thickness(across: f32) -> f32 {
    let lumps = 0.5
        + 0.28 * (across / 23.0).sin()
        + 0.14 * (across / 9.0 + 1.3).sin()
        + 0.08 * (across / 4.7 + 0.4).sin();
    CAP_THIN + (CAP_THICK - CAP_THIN) * lumps.clamp(0.0, 1.0)
}

/// Snow lying along the top edge of `plate`, round its corners of `radius`,
/// with a lumpy lower edge. It is only painted.
pub fn cap(ui: &egui::Ui, plate: Rect, radius: f32) {
    if !super::holiday_decor_on(ui.ctx()) || plate.width() < 40.0 {
        return;
    }
    const STEP: f32 = 2.0;
    let radius = radius.clamp(0.0, plate.width() / 2.0);
    let steps = (plate.width() / STEP).ceil() as usize;
    let mut mesh = egui::Mesh::default();
    let (top_colour, foot_colour) = (
        Color32::from_rgba_unmultiplied(250, 252, 255, 245),
        Color32::from_rgba_unmultiplied(205, 220, 244, 235),
    );
    for step in 0..=steps {
        let across = (step as f32 * STEP).min(plate.width());
        let x = plate.left() + across;
        // How far down the plate's own edge is here, round the corners.
        let from_end = across.min(plate.width() - across);
        let drop = if from_end < radius {
            radius
                - (radius * radius - (radius - from_end) * (radius - from_end))
                    .max(0.0)
                    .sqrt()
        } else {
            0.0
        };
        // The snow is thinner over the corners, where it has little to rest on.
        let corner = (from_end / radius.max(1.0)).clamp(0.35, 1.0);
        let edge = plate.top() + drop;
        mesh.colored_vertex(pos2(x, edge - 1.0), top_colour);
        mesh.colored_vertex(pos2(x, edge + cap_thickness(across) * corner), foot_colour);
        if step > 0 {
            let at = (step * 2) as u32;
            mesh.add_triangle(at - 2, at - 1, at);
            mesh.add_triangle(at - 1, at + 1, at);
        }
    }
    ui.painter()
        .with_clip_rect(plate.expand(2.0))
        .add(egui::Shape::mesh(mesh));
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
                assert!((-MARGIN..=area.height() + MARGIN).contains(&centre.y));
                assert!((1.0..=9.0).contains(&radius));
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
