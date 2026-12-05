//! A string of warm lights down the right edge of the lyrics panel in the
//! holiday season, and the soft glow they and the sidebar's branches give.
//! It is only painted, so clicks go through it.

use egui::{Color32, Pos2, Rect, Shape, Stroke, pos2, vec2};

/// Where the string is held up, from one point to the next.
const HANGS_EVERY: f32 = 150.0;
/// How far the string droops sideways between those points.
const DROOP: f32 = 11.0;
/// How far apart the bulbs are along the string.
const BULB_EVERY: f32 = 24.0;
/// Red, orange and amber, in turn.
const COLOURS: [[u8; 3]; 4] = [
    [255, 70, 50],
    [255, 150, 40],
    [255, 195, 70],
    [255, 105, 45],
];

/// A soft light around a point: bright in the middle and fading smoothly to
/// nothing at `radius`.
pub(super) fn glow_dot(
    painter: &egui::Painter,
    centre: Pos2,
    radius: f32,
    rgb: [u8; 3],
    strength: f32,
) {
    const SIDES: u32 = 20;
    // Share of the radius and of the strength at each ring, middle first.
    const RINGS: [(f32, f32); 3] = [(0.0, 1.0), (0.3, 0.45), (1.0, 0.0)];
    let colour = |share: f32| {
        Color32::from_rgba_unmultiplied(rgb[0], rgb[1], rgb[2], (strength * share * 255.0) as u8)
    };
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(centre, colour(RINGS[0].1));
    for (reach, share) in &RINGS[1..] {
        for side in 0..SIDES {
            let angle = side as f32 / SIDES as f32 * std::f32::consts::TAU;
            mesh.colored_vertex(
                centre + vec2(angle.cos(), angle.sin()) * radius * *reach,
                colour(*share),
            );
        }
    }
    for side in 0..SIDES {
        let next = (side + 1) % SIDES;
        // The middle to the first ring, then the first ring to the last.
        mesh.add_triangle(0, 1 + side, 1 + next);
        let (inner, outer) = (1 + side, 1 + SIDES + side);
        let (inner_next, outer_next) = (1 + next, 1 + SIDES + next);
        mesh.add_triangle(inner, outer, outer_next);
        mesh.add_triangle(inner, outer_next, inner_next);
    }
    painter.add(Shape::mesh(mesh));
}

/// The string's sideways place at height `y`, for a string that starts at `top`.
fn droop(y: f32, top: f32) -> f32 {
    let along = ((y - top) / HANGS_EVERY).rem_euclid(1.0);
    -DROOP * (std::f32::consts::PI * along).sin()
}

/// Paints the string down the right edge of `plate`, from `top` to its foot.
pub fn string(ui: &egui::Ui, plate: Rect, top: f32) {
    if !super::player_bar::holiday_season(ui.ctx()) {
        return;
    }
    let edge = plate.right() - 7.0;
    let foot = plate.bottom() - 10.0;
    if foot - top < 60.0 {
        return;
    }
    let time = ui.input(|input| input.time) as f32;
    let painter = ui.painter().with_clip_rect(plate);
    let mut wire = Vec::new();
    let mut y = top;
    while y <= foot {
        wire.push(pos2(edge + droop(y, top), y));
        y += 4.0;
    }
    painter.add(Shape::line(
        wire,
        Stroke::new(1.2, Color32::from_rgb(70, 60, 52)),
    ));
    let mut index = 0usize;
    let mut y = top + 10.0;
    while y < foot {
        let spot = pos2(edge + droop(y, top), y);
        let rgb = COLOURS[index % COLOURS.len()];
        let shine = 0.65 + 0.35 * (time * 1.7 + index as f32 * 1.9).sin();
        glow_dot(&painter, spot, 15.0, rgb, 0.6 * shine);
        let [r, g, b] = rgb;
        painter.circle_filled(spot, 2.8, Color32::from_rgb(r / 2, g / 2, b / 2));
        painter.circle_filled(
            spot,
            2.2,
            Color32::from_rgb(
                (r as f32 * (0.6 + 0.4 * shine)) as u8,
                (g as f32 * (0.6 + 0.4 * shine)) as u8,
                (b as f32 * (0.6 + 0.4 * shine)) as u8,
            ),
        );
        painter.circle_filled(spot - vec2(0.6, 0.6), 0.9, Color32::from_white_alpha(170));
        index += 1;
        y += BULB_EVERY;
    }
    // The snow asks for a redraw many times a second, and it is on with these.
}
