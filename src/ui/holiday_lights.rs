//! A string of small warm lights all round the lyrics panel in the holiday
//! season, and the soft glow they and the sidebar's branches give. It is only
//! painted, so clicks go through it.

use egui::{Color32, Pos2, Rect, Shape, Stroke, Vec2, pos2, vec2};

/// How far the string hangs down along the top edge.
const SAG: f32 = 18.0;
/// How far the string wanders sideways along the other edges.
const WANDER: f32 = 3.0;
/// How far in from the edge of the panel the string is held.
const INSET: f32 = 6.0;
/// How far apart the bulbs are along the string.
const BULB_EVERY: f32 = 42.0;
/// The short holder a bulb is on, and how long and wide the bulb is.
const SOCKET: f32 = 4.0;
const BULB: f32 = 10.0;
const BULB_WIDTH: f32 = 6.5;
const SOCKET_COLOUR: Color32 = Color32::from_rgb(96, 82, 60);
/// How far a bulb may be turned from hanging straight in, either way.
const MAX_TURN: f32 = 1.3;
/// The bulbs, mostly warm yellow with some orange and red.
const COLOURS: [[u8; 3]; 8] = [
    [255, 215, 120],
    [255, 225, 140],
    [255, 150, 50],
    [255, 220, 130],
    [255, 70, 60],
    [255, 215, 120],
    [255, 160, 60],
    [255, 75, 65],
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

/// A number from 0 to 1 that stays the same for bulb `index` and `salt`.
pub(super) fn chance(index: usize, salt: u32) -> f32 {
    let x = (index as u32)
        .wrapping_mul(2_654_435_761)
        .wrapping_add(salt.wrapping_mul(40_503));
    ((x >> 8) & 0xFFFF) as f32 / 65_535.0
}

/// `v` turned by `angle`.
fn rotate(v: Vec2, angle: f32) -> Vec2 {
    vec2(
        v.x * angle.cos() - v.y * angle.sin(),
        v.x * angle.sin() + v.y * angle.cos(),
    )
}

/// A gentle wandering from 0 to 0 over `share` from 0 to 1, with `waves` ups
/// and downs, so a string hung loosely is not straight.
fn sway(share: f32, waves: f32, phase: f32) -> f32 {
    (std::f32::consts::PI * share).sin() * (share * std::f32::consts::TAU * waves + phase).sin()
}

/// A quarter turn round a corner, from angle `from`, in turns of a circle.
fn arc(points: &mut Vec<Pos2>, centre: Pos2, from: f32, radius: f32) {
    for step in 0..=6 {
        let angle = from + step as f32 / 6.0 * std::f32::consts::FRAC_PI_2;
        points.push(centre + vec2(angle.cos(), angle.sin()) * radius);
    }
}

/// The string's path round `plate`, clockwise from the top left: along the
/// top it sags a little, then down the right side, along the bottom and up the
/// left side, with round corners of `radius`.
fn path(plate: Rect, top: f32, radius: f32) -> Vec<Pos2> {
    const STEP: f32 = 3.0;
    let (left, right) = (plate.left() + INSET, plate.right() - INSET);
    let (top, bottom) = (top + INSET - 3.0, plate.bottom() - INSET);
    let radius = (radius * 0.6)
        .min((right - left) / 2.0)
        .min((bottom - top) / 2.0);
    let mut points = Vec::new();
    let length = right - left - 2.0 * radius;
    let across = (length / STEP).ceil().max(1.0) as usize;
    let mut top_edge = Vec::new();
    for step in 0..=across {
        let share = step as f32 / across as f32;
        top_edge.push(pos2(
            left + radius + share * length,
            top + SAG * (std::f32::consts::PI * share).sin() + 2.0 * sway(share, 1.5, 0.7),
        ));
    }
    points.extend(top_edge);
    arc(
        &mut points,
        pos2(right - radius, top + radius),
        -std::f32::consts::FRAC_PI_2,
        radius,
    );
    let down = ((bottom - top - 2.0 * radius) / STEP).ceil().max(1.0) as usize;
    for step in 1..down {
        let share = step as f32 / down as f32;
        points.push(pos2(
            right + WANDER * sway(share, 1.5, 1.1),
            top + radius + share * (bottom - top - 2.0 * radius),
        ));
    }
    arc(
        &mut points,
        pos2(right - radius, bottom - radius),
        0.0,
        radius,
    );
    for step in 1..across {
        let share = step as f32 / across as f32;
        points.push(pos2(
            right - radius - share * length,
            bottom + 0.75 * WANDER * sway(share, 2.0, 2.3),
        ));
    }
    arc(
        &mut points,
        pos2(left + radius, bottom - radius),
        std::f32::consts::FRAC_PI_2,
        radius,
    );
    for step in 1..down {
        let share = step as f32 / down as f32;
        points.push(pos2(
            left + WANDER * sway(share, 1.5, 3.1),
            bottom - radius - share * (bottom - top - 2.0 * radius),
        ));
    }
    arc(
        &mut points,
        pos2(left + radius, top + radius),
        std::f32::consts::PI,
        radius,
    );
    points
}

/// Paints the string round `plate`, from `top` down.
pub fn string(ui: &egui::Ui, plate: Rect, top: f32, radius: f32) {
    if !super::player_bar::holiday_season(ui.ctx()) || plate.bottom() - top < 80.0 {
        return;
    }
    let time = ui.input(|input| input.time) as f32;
    let painter = ui.painter().with_clip_rect(plate.expand(2.0));
    let points = path(plate, top, radius);
    let wire = Color32::from_rgba_unmultiplied(222, 204, 158, 170);
    painter.add(Shape::line(points.clone(), Stroke::new(1.0, wire)));
    let centre = plate.center();
    let mut index = 0usize;
    let mut until_next = BULB_EVERY / 2.0;
    for pair in points.windows(2) {
        let piece = pair[1] - pair[0];
        until_next -= piece.length();
        if until_next > 0.0 {
            continue;
        }
        // Not quite even, as they are hung by hand.
        until_next += BULB_EVERY * (0.8 + 0.4 * ((index * 7 % 10) as f32 / 10.0));
        let on_wire = pair[1];
        // Each bulb hangs its own way, but never away from the panel's inside.
        let inward = (centre - on_wire).normalized();
        let turn = (chance(index, 1) - 0.5) * 2.0 * MAX_TURN;
        let along = rotate(inward, turn);
        let across = vec2(-along.y, along.x);
        let socket = on_wire + along * SOCKET;
        let spot = socket + along * (BULB / 2.0);
        let rgb = COLOURS[index % COLOURS.len()];
        let shine = 0.7 + 0.3 * (time * 1.6 + index as f32 * 2.1).sin();
        // A wide soft bloom and a tight bright one, so the bulb reads as a light.
        glow_dot(&painter, spot, 22.0, rgb, 0.32 * shine);
        glow_dot(&painter, spot, 10.0, rgb, 0.7 * shine);
        painter.line_segment([on_wire, socket], Stroke::new(2.4, SOCKET_COLOUR));
        let [r, g, b] = rgb;
        // Lit through: its colour, washed towards white.
        let lit = |share: f32| {
            let mix = |channel: u8| (channel as f32 * 0.55 + 255.0 * 0.45) * share;
            Color32::from_rgb(mix(r) as u8, mix(g) as u8, mix(b) as u8)
        };
        // A bulb is longer than it is wide, a little pointed at its tip.
        let outline: Vec<Pos2> = (0..12)
            .map(|step| {
                let angle = step as f32 / 12.0 * std::f32::consts::TAU;
                let (long, wide) = (angle.cos(), angle.sin());
                let tip = 1.0 - 0.18 * long.max(0.0);
                spot + along * long * BULB / 2.0 + across * wide * BULB_WIDTH / 2.0 * tip
            })
            .collect();
        painter.add(Shape::convex_polygon(
            outline,
            lit(0.85 + 0.15 * shine),
            Stroke::NONE,
        ));
        painter.circle_filled(
            spot - along * 1.2 + across * 0.8,
            1.4,
            Color32::from_white_alpha((120.0 + 100.0 * shine) as u8),
        );
        index += 1;
    }
    // The snow asks for a redraw many times a second, and it is on with these.
}
