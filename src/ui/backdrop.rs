//! The room: the playing record's artwork, blurred and veiled, behind every
//! pane. A page dissolves back into it under the floating navigation and
//! the dock, so glass never has to sit on sharp type.

use egui::epaint::Vertex;
use egui::{Color32, Mesh, Pos2, Rect, Vec2, pos2};

use crate::app::App;

/// How long one record's artwork takes to give way to the next.
const CROSSFADE_SECONDS: f64 = 0.9;
/// Where the glow's middle row of colours sits, top to bottom.
const GLOW_ROWS: [f32; 3] = [0.0, 0.45, 1.0];

/// What was painted behind the window this frame, kept so the edge of a
/// page can be dissolved back into exactly the same picture.
#[derive(Clone)]
struct Room {
    window: Rect,
    /// The square the artwork is stretched over; it overhangs the window.
    wall: Rect,
    base: Color32,
    /// The artwork layers, bottom first, each with its opacity.
    art: Vec<(egui::TextureId, f32)>,
    /// The veil over the artwork, already scaled to how much of it shows.
    veil: Color32,
    /// The glow that stands in where no artwork covers the wall.
    glow: Option<[[Color32; 3]; 3]>,
}

/// Which artwork fills the room, and which it is fading from.
#[derive(Clone, Default)]
struct Hanging {
    current: Option<String>,
    previous: Option<String>,
    /// When the current artwork was ready to show; `None` while it loads.
    since: Option<f64>,
}

/// Paints the room on the background layer, under every panel.
pub fn paint(app: &App, ctx: &egui::Context) {
    let palette = app.palette;
    let window = ctx.content_rect();
    let side = window.width().max(window.height()) * 1.12;
    let wall = Rect::from_center_size(window.center(), Vec2::splat(side));
    let art = app
        .settings
        .accent_from_art
        .then(|| app.now_playing())
        .flatten()
        .and_then(|now| now.art_url.or(now.art_small));

    let hanging_id = egui::Id::new("room-hanging");
    let mut hanging = ctx
        .data(|data| data.get_temp::<Hanging>(hanging_id))
        .unwrap_or_default();
    let time = ctx.input(|input| input.time);
    if hanging.current != art {
        // only a picture that made it onto the wall is worth fading from.
        if hanging.since.is_some() {
            hanging.previous = hanging.current.take();
        }
        hanging.current = art;
        hanging.since = None;
    }
    let texture = |url: &str| {
        let image =
            egui::Image::new(crate::images::blurred_art_uri(url)).show_loading_spinner(false);
        match image.load_for_size(ctx, window.size()) {
            Ok(egui::load::TexturePoll::Ready { texture }) => Some(texture.id),
            _ => None,
        }
    };
    let current = hanging.current.as_deref().and_then(texture);
    // an empty wall is ready at once; a picture is ready once it has loaded.
    if hanging.since.is_none() && (current.is_some() || hanging.current.is_none()) {
        hanging.since = Some(time);
    }
    let arrived = hanging.since.map_or(0.0, |since| {
        let t = ((time - since) / CROSSFADE_SECONDS).clamp(0.0, 1.0) as f32;
        1.0 - (1.0 - t).powi(3)
    });
    let mut layers = Vec::new();
    let mut coverage = 0.0_f32;
    if arrived < 1.0 {
        if let Some(previous) = hanging.previous.as_deref().and_then(texture) {
            // under a new picture the old one stays whole; with nothing
            // to follow it, it fades away.
            let opacity = if current.is_some() {
                1.0
            } else {
                1.0 - arrived
            };
            layers.push((previous, opacity));
            coverage = opacity;
        }
        if hanging.since.is_some() {
            ctx.request_repaint();
        }
    } else {
        hanging.previous = None;
    }
    if let Some(current) = current {
        layers.push((current, arrived));
        coverage = coverage.max(arrived);
    }
    ctx.data_mut(|data| data.insert_temp(hanging_id, hanging));

    // with no artwork a quiet glow of the accent pools in the top corners,
    // so the room is never a flat box.
    let glow = (coverage < 1.0).then(|| {
        let strength = if palette.dark { 0.20 } else { 0.11 };
        let warm = palette.accent;
        let cool = {
            let mut hsva = egui::ecolor::Hsva::from(warm);
            hsva.h = (hsva.h + 0.06).fract();
            Color32::from(hsva)
        };
        let mix =
            |tint: Color32, amount: f32| super::blend(palette.window, tint, strength * amount);
        [
            [mix(warm, 1.0), mix(warm, 0.55), mix(cool, 0.7)],
            [mix(warm, 0.45), mix(warm, 0.2), mix(cool, 0.3)],
            [mix(warm, 0.12), palette.window, mix(cool, 0.08)],
        ]
    });
    let room = Room {
        window,
        wall,
        base: palette.window,
        art: layers,
        veil: palette.veil().gamma_multiply(coverage),
        glow,
    };
    let painter = ctx.layer_painter(egui::LayerId::background());
    for mesh in room.meshes(window, 1.0, 1.0) {
        painter.add(egui::Shape::mesh(mesh));
    }
    ctx.data_mut(|data| data.insert_temp(egui::Id::new("room"), room));
}

/// Dissolves whatever has been painted in `region` back into the room.
/// `top` and `bottom` are how far gone the page is at either edge, 0 to 1,
/// and the dissolve runs evenly between them.
pub fn dissolve(ui: &egui::Ui, region: Rect, top: f32, bottom: f32) {
    if !ui.is_rect_visible(region) || (top <= 0.0 && bottom <= 0.0) {
        return;
    }
    let Some(room) = ui
        .ctx()
        .data(|data| data.get_temp::<Room>(egui::Id::new("room")))
    else {
        return;
    };
    for mesh in room.meshes(region, top.clamp(0.0, 1.0), bottom.clamp(0.0, 1.0)) {
        ui.painter().add(egui::Shape::mesh(mesh));
    }
}

impl Room {
    /// The room as it shows through `region`, bottom layer first, at the
    /// given opacity along the region's top and bottom edges.
    fn meshes(&self, region: Rect, top: f32, bottom: f32) -> Vec<Mesh> {
        let mut meshes = Vec::with_capacity(self.art.len() + 2);
        match &self.glow {
            Some(glow) => meshes.push(self.glow_mesh(glow, region, top, bottom)),
            None => meshes.push(flat(region, self.base, top, bottom)),
        }
        for (texture, opacity) in &self.art {
            let mut mesh = Mesh::with_texture(*texture);
            for (pos, alpha) in corners(region, top, bottom) {
                mesh.vertices.push(Vertex {
                    pos,
                    uv: pos2(
                        (pos.x - self.wall.left()) / self.wall.width(),
                        (pos.y - self.wall.top()) / self.wall.height(),
                    ),
                    color: Color32::WHITE.gamma_multiply(alpha * opacity),
                });
            }
            mesh.add_triangle(0, 1, 2);
            mesh.add_triangle(0, 2, 3);
            meshes.push(mesh);
        }
        if self.veil != Color32::TRANSPARENT {
            meshes.push(flat(region, self.veil, top, bottom));
        }
        meshes
    }

    /// The glow through `region`: a strip with a column at each of the
    /// glow's own columns that falls inside it, and a row at each of its
    /// rows, so the strip blends the way the whole wall does.
    fn glow_mesh(&self, glow: &[[Color32; 3]; 3], region: Rect, top: f32, bottom: f32) -> Mesh {
        let window = self.window;
        let stops = |from: f32, to: f32, inner: &[f32]| {
            let mut stops = vec![from];
            stops.extend(inner.iter().copied().filter(|at| *at > from && *at < to));
            stops.push(to);
            stops
        };
        let xs = stops(region.left(), region.right(), &[window.center().x]);
        let ys = stops(
            region.top(),
            region.bottom(),
            &[egui::lerp(window.y_range(), GLOW_ROWS[1])],
        );
        let mut mesh = Mesh::default();
        for y in &ys {
            let v = ((y - window.top()) / window.height().max(1.0)).clamp(0.0, 1.0);
            let down = ((y - region.top()) / region.height().max(1.0)).clamp(0.0, 1.0);
            let alpha = egui::lerp(top..=bottom, down);
            for x in &xs {
                let u = ((x - window.left()) / window.width().max(1.0)).clamp(0.0, 1.0);
                mesh.colored_vertex(pos2(*x, *y), sample(glow, u, v).gamma_multiply(alpha));
            }
        }
        let columns = xs.len() as u32;
        for row in 0..ys.len() as u32 - 1 {
            for column in 0..columns - 1 {
                let i = row * columns + column;
                mesh.add_triangle(i, i + 1, i + columns + 1);
                mesh.add_triangle(i, i + columns + 1, i + columns);
            }
        }
        mesh
    }
}

/// The glow's colour at a point of the window, both axes 0 to 1.
fn sample(glow: &[[Color32; 3]; 3], u: f32, v: f32) -> Color32 {
    let (row, down) = if v < GLOW_ROWS[1] {
        (0, v / GLOW_ROWS[1])
    } else {
        (1, (v - GLOW_ROWS[1]) / (1.0 - GLOW_ROWS[1]))
    };
    let (column, across) = if u < 0.5 {
        (0, u * 2.0)
    } else {
        (1, (u - 0.5) * 2.0)
    };
    let along = |row: usize| glow[row][column].lerp_to_gamma(glow[row][column + 1], across);
    along(row).lerp_to_gamma(along(row + 1), down)
}

/// The corners of `region`, clockwise from the top left, each with the
/// opacity of the edge it sits on.
fn corners(region: Rect, top: f32, bottom: f32) -> [(Pos2, f32); 4] {
    [
        (region.left_top(), top),
        (region.right_top(), top),
        (region.right_bottom(), bottom),
        (region.left_bottom(), bottom),
    ]
}

/// One colour over `region`, at the given opacity along each edge.
fn flat(region: Rect, color: Color32, top: f32, bottom: f32) -> Mesh {
    let mut mesh = Mesh::default();
    for (pos, alpha) in corners(region, top, bottom) {
        mesh.colored_vertex(pos, color.gamma_multiply(alpha));
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    mesh
}

#[cfg(test)]
mod tests {
    use super::*;

    /// the glow sampled at its own grid points is the grid, so a dissolved
    /// strip lines up with the wall it dissolves into.
    #[test]
    fn glow_samples_meet_the_grid() {
        let grid = [
            [Color32::RED, Color32::GREEN, Color32::BLUE],
            [Color32::WHITE, Color32::GRAY, Color32::BLACK],
            [Color32::YELLOW, Color32::BROWN, Color32::GOLD],
        ];
        assert_eq!(sample(&grid, 0.0, 0.0), Color32::RED);
        assert_eq!(sample(&grid, 0.5, 0.0), Color32::GREEN);
        assert_eq!(sample(&grid, 1.0, 0.0), Color32::BLUE);
        assert_eq!(sample(&grid, 0.5, GLOW_ROWS[1]), Color32::GRAY);
        assert_eq!(sample(&grid, 0.0, 1.0), Color32::YELLOW);
        assert_eq!(sample(&grid, 1.0, 1.0), Color32::GOLD);
    }
}
