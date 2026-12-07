//! The soft light around a syllable being sung, after the text shadow of
//! Spicy Lyrics. egui cannot blur, so the light of a piece of text is a
//! picture, made once from its glyphs in the font texture and then drawn behind
//! the text.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use egui::{Color32, ColorImage, Pos2, Rect, TextureHandle, TextureOptions, pos2, vec2};

use super::lyric_blur::{self, Stamp};
use super::lyric_motion::Placement;

/// A picture not wanted for this long is let go.
const KEEP_SECONDS: f64 = 20.0;

/// The light of one piece of text: the picture, and where it goes, measured
/// from the text's corner.
#[derive(Clone)]
pub(super) struct Halo {
    texture: TextureHandle,
    place: Rect,
}

/// What makes one picture differ from another.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    text: String,
    font_size: u32,
    pixels_per_point: u32,
    spread: u32,
}

/// The pictures made so far, each with when it was last wanted.
#[derive(Clone, Default)]
struct Kept(Arc<Mutex<HashMap<Key, (f64, Option<Halo>)>>>);

/// The light of each of `pieces`, a text and its layout in a font of
/// `font_size`, spread by `spread` of that size. Pictures not made yet are made
/// together, from one copy of the font texture.
pub(super) fn halos(
    ctx: &egui::Context,
    pieces: &[(&str, &egui::Galley)],
    font_size: f32,
    spread: f32,
) -> Vec<Option<Halo>> {
    let now = ctx.input(|input| input.time);
    let pixels_per_point = ctx.pixels_per_point();
    let kept = ctx.data_mut(|data| {
        data.get_temp_mut_or_default::<Kept>(egui::Id::new("lyric-halos"))
            .clone()
    });
    let mut kept = kept.0.lock().unwrap_or_else(PoisonError::into_inner);
    let keys: Vec<Key> = pieces
        .iter()
        .map(|(text, _)| Key {
            text: (*text).to_owned(),
            font_size: font_size.to_bits(),
            pixels_per_point: pixels_per_point.to_bits(),
            spread: spread.to_bits(),
        })
        .collect();
    for key in &keys {
        if let Some((wanted, _)) = kept.get_mut(key) {
            *wanted = now;
        }
    }
    if keys.iter().any(|key| !kept.contains_key(key)) {
        kept.retain(|_, (wanted, _)| now - *wanted < KEEP_SECONDS);
        // The glyphs are in the texture once their text has been laid out.
        let atlas = ctx.fonts(|fonts| fonts.image());
        for (key, (_, galley)) in keys.iter().zip(pieces) {
            kept.entry(key.clone()).or_insert_with(|| {
                let sigma = spread * font_size * pixels_per_point;
                let halo = picture(ctx, galley, &atlas, pixels_per_point, sigma);
                (now, halo)
            });
        }
    }
    keys.iter()
        .map(|key| kept.get(key).and_then(|(_, halo)| halo.clone()))
        .collect()
}

/// Makes the picture of one layout's light, spread by `sigma` pixels.
fn picture(
    ctx: &egui::Context,
    galley: &egui::Galley,
    atlas: &ColorImage,
    pixels_per_point: f32,
    sigma: f32,
) -> Option<Halo> {
    let mut stamps = Vec::new();
    for line in &galley.rows {
        let visuals = &line.row.visuals;
        // Four corners a glyph, saying where in the text it is drawn and from
        // where in the font texture, which counts in pixels.
        for corners in visuals.mesh.vertices[visuals.glyph_vertex_range.clone()].chunks_exact(4) {
            let mut at = Rect::NOTHING;
            let mut from = Rect::NOTHING;
            for corner in corners {
                at.extend_with(corner.pos + line.pos.to_vec2());
                from.extend_with(corner.uv);
            }
            let (x, y) = (from.min.x.round() as usize, from.min.y.round() as usize);
            let (width, height) = (
                from.width().round() as usize,
                from.height().round() as usize,
            );
            if x + width > atlas.resolution()[0] || y + height > atlas.resolution()[1] {
                continue;
            }
            stamps.push(Stamp {
                at: (
                    (at.min.x * pixels_per_point).round() as i32,
                    (at.min.y * pixels_per_point).round() as i32,
                ),
                from: (x, y),
                size: (width, height),
            });
        }
    }
    let coverage = |x: usize, y: usize| atlas.pixels()[y * atlas.resolution()[0] + x].a();
    let light = lyric_blur::light(&stamps, coverage, sigma)?;
    let image = ColorImage::new(
        [light.width, light.height],
        light
            .alpha
            .iter()
            .map(|alpha| Color32::from_white_alpha(*alpha))
            .collect(),
    );
    let corner = pos2(light.corner.0 as f32, light.corner.1 as f32);
    let size = vec2(light.width as f32, light.height as f32);
    Some(Halo {
        texture: ctx.load_texture("lyric-halo", image, TextureOptions::LINEAR),
        place: Rect::from_min_size(
            pos2(corner.x / pixels_per_point, corner.y / pixels_per_point),
            size / pixels_per_point,
        ),
    })
}

/// Draws `halo` in `colour` behind a text painted at `at` and moved by
/// `placement`.
pub(super) fn paint(
    painter: &egui::Painter,
    at: Pos2,
    halo: &Halo,
    placement: Placement,
    colour: Color32,
) {
    let moved = |point: Pos2| {
        let (x, y) = placement.apply((point.x, point.y));
        at + vec2(x, y)
    };
    painter.image(
        halo.texture.id(),
        Rect::from_min_max(moved(halo.place.min), moved(halo.place.max)),
        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
        colour,
    );
}
