//! Pixel-aligned, unsmoothed text for the Winamp playlist.
//!
//! Each line is rasterized once at skin resolution with monochrome hinting and
//! no anti-aliasing, then cached and nearest-neighbor scaled with the skin.
//!
//! A bar only six skin pixels tall, the main window's marquee or the shaded
//! playlist, is too thin for that: shrinking the skin-sized line into it
//! drops rows from every kanji. Its lines are drawn in the screen's own
//! pixels instead, the same hard way, at the largest size that fits; only
//! a size too small for hard pixels to keep every stroke is smoothed.
//!
//! A line is shaped before it is drawn, with the shaper epaint itself uses, so
//! Arabic letters join instead of standing as isolated forms, and its runs are
//! placed in visual order, so a right-to-left title reads the way every other
//! view draws it.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::LazyLock;

use egui::{Color32, ColorImage, TextureHandle, TextureOptions};
use harfrust::{Direction, ShapeOptions, ShaperData, UnicodeBuffer};
use skrifa::MetadataProvider as _;
use skrifa::instance::{LocationRef, Size};
use skrifa::outline::{DrawSettings, HintingInstance, OutlinePen, Target};
use unicode_bidi::{Level, ParagraphBidiInfo};

/// Eight points at 96 dpi, as Windows rounded it.
pub const SIZE_PX: u32 = 11;
/// The smallest size, in pixels to the em, a bar's line is drawn at in
/// hard pixels; smaller, it is smoothed.
const MIN_HARD_PPEM: u32 = 8;
/// Lines kept before the cache is emptied; a queue is far shorter.
const CACHE_LIMIT: usize = 512;

/// A line of text as a bitmap the size it would be on a screen of skin
/// pixels: white ink on nothing, tinted when drawn.
pub struct Line {
    pub texture: TextureHandle,
    pub width: u32,
    pub height: u32,
    /// The rows that actually carry ink: the face's metrics pad the
    /// raster above and below, and a drawing scaled by the full height
    /// leaves the glyphs small (#104). `ink_top` is the first such row.
    pub ink_top: u32,
    pub ink_height: u32,
}

/// Font fallback order: Arial or a system equivalent, Inter, emoji, then
/// system script fallbacks. This mirrors Windows font linking.
static FACES: LazyLock<Vec<(&'static [u8], u32)>> = LazyLock::new(|| {
    let mut faces: Vec<(&'static [u8], u32)> = match crate::system_fonts::pledit_face() {
        Some(face) => vec![(&face.bytes, face.index)],
        None => vec![(fastframe_fonts::INTER, 0)],
    };
    faces.push((include_bytes!("../../../assets/fonts/NotoEmoji.ttf"), 0));
    for fallback in fastframe_fonts::system::fallbacks() {
        faces.push((fallback.bytes, fallback.index));
    }
    faces
});

/// A face opened for drawing, with its hinting programme at the size.
struct Face {
    font: skrifa::FontRef<'static>,
    hinting: Option<HintingInstance>,
    /// The hinting programme at the other sizes a line has been drawn at,
    /// made when a bar first needs one.
    sized_hinting: HashMap<u32, Option<HintingInstance>>,
    /// The shaper's parsed GSUB and GPOS tables, so a run is shaped by the
    /// same face that draws it.
    shaper: ShaperData,
    /// Font units to skin pixels at `SIZE_PX`.
    scale: f32,
}

impl Face {
    /// Readies the hinting programme for `ppem` pixels to the em.
    fn prepare(&mut self, ppem: u32) {
        if ppem == SIZE_PX {
            return;
        }
        let font = &self.font;
        self.sized_hinting.entry(ppem).or_insert_with(|| {
            HintingInstance::new(
                &font.outline_glyphs(),
                Size::new(ppem as f32),
                LocationRef::default(),
                Target::Mono,
            )
            .ok()
        });
    }

    /// The hinting programme for `ppem`, if the face has one and it is
    /// ready; without one the outlines are drawn as they are.
    fn hinting_at(&self, ppem: u32) -> Option<&HintingInstance> {
        if ppem == SIZE_PX {
            self.hinting.as_ref()
        } else {
            self.sized_hinting.get(&ppem).and_then(Option::as_ref)
        }
    }

    /// The glyphs of a run in the order they are drawn, left to right: a
    /// right-to-left run comes back already in that order, with its letters
    /// joined and its ligatures formed.
    fn shape(&self, text: &str, rtl: bool) -> harfrust::GlyphBuffer {
        let mut buffer = UnicodeBuffer::new();
        buffer.push_str(text);
        buffer.guess_segment_properties();
        buffer.set_direction(if rtl {
            Direction::RightToLeft
        } else {
            Direction::LeftToRight
        });
        self.shaper
            .shaper(&self.font)
            .build()
            .shape(buffer, ShapeOptions::new())
    }
}

/// Lines drawn so far, and the faces they are drawn with.
#[derive(Default)]
pub struct PixelText {
    lines: HashMap<String, Line>,
    /// A width for each line measured, kept because a row too long to fit
    /// is measured once for every length it is cut back to, and shaping
    /// every candidate again each frame would cost more than the rest of
    /// the list.
    widths: HashMap<String, f32>,
    /// The longest piece of a row that fits its room, for that row and that
    /// room. Fitting cuts a long title back a character at a time, and the
    /// prefixes it measures would otherwise crowd `widths` while a long
    /// list is scrolled through, shaping the visible rows again each frame.
    fitted: HashMap<(String, u32), String>,
    /// Lines drawn for a bar's height on the screen, by that height.
    sized: HashMap<(String, u32), Line>,
    faces: Vec<Face>,
}

impl PixelText {
    /// Drops every texture, for when the window they belong to is gone.
    pub fn clear(&mut self) {
        self.lines.clear();
        self.widths.clear();
        self.fitted.clear();
        self.sized.clear();
    }

    fn faces(&mut self) -> &[Face] {
        if self.faces.is_empty() {
            let size = Size::new(SIZE_PX as f32);
            for (bytes, index) in FACES.iter() {
                let Ok(font) = skrifa::FontRef::from_index(bytes, *index) else {
                    continue;
                };
                let hinting = HintingInstance::new(
                    &font.outline_glyphs(),
                    size,
                    LocationRef::default(),
                    Target::Mono,
                )
                .ok();
                let units = font
                    .metrics(Size::unscaled(), LocationRef::default())
                    .units_per_em;
                let shaper = ShaperData::new(&font);
                let scale = SIZE_PX as f32 / f32::from(units.max(1));
                self.faces.push(Face {
                    font,
                    hinting,
                    sized_hinting: HashMap::new(),
                    shaper,
                    scale,
                });
            }
        }
        &self.faces
    }

    /// The face that draws a character, and the character it draws: one no
    /// face has is drawn as the question mark, the way the skin's own font
    /// says what it cannot show.
    fn face_for(faces: &[Face], character: char) -> (usize, char) {
        let index = faces
            .iter()
            .position(|face| face.font.charmap().map(character).is_some());
        match index {
            Some(index) => (index, character),
            None => (0, '?'),
        }
    }

    /// How wide a line would be, in skin pixels, from the shaped advances.
    pub fn width(&mut self, text: &str) -> f32 {
        if let Some(width) = self.widths.get(text) {
            return *width;
        }
        let width = self.measure(text);
        if self.widths.len() >= CACHE_LIMIT {
            self.widths.clear();
        }
        self.widths.insert(text.to_string(), width);
        width
    }

    /// The width of a line, shaped now and not kept: fitting asks for every
    /// prefix of a title, and those would crowd the cache above.
    fn measure(&mut self, text: &str) -> f32 {
        let faces = self.faces();
        let mut width = 0.0;
        for (rtl, run) in runs(text) {
            for (index, segment) in segments(faces, &text[run], rtl) {
                let face = &faces[index];
                width += advance(&face.shape(&segment, rtl), face.scale);
            }
        }
        width
    }

    /// The longest start of `label` that fits `width` skin pixels, cut at a
    /// character and ended with an ellipsis, as the list draws a title too
    /// long for its row. A shaped prefix is not always narrower than a
    /// shorter one, so each one is measured in turn rather than searched
    /// for. The answer is kept for the label and the room: a long list
    /// draws the same rows again on every scroll.
    pub fn fitted(&mut self, label: &str, width: f32) -> String {
        let key = (label.to_string(), width.to_bits());
        if let Some(fitted) = self.fitted.get(&key) {
            return fitted.clone();
        }
        let fitted = if self.width(label) <= width {
            label.to_string()
        } else {
            let chars: Vec<char> = label.chars().collect();
            let mut fitted = "\u{2026}".to_string();
            let mut keep = chars.len();
            while keep > 0 {
                keep -= 1;
                let candidate = format!("{}\u{2026}", chars[..keep].iter().collect::<String>());
                if self.measure(&candidate) <= width {
                    fitted = candidate;
                    break;
                }
            }
            fitted
        };
        if self.fitted.len() >= CACHE_LIMIT {
            self.fitted.clear();
        }
        self.fitted.insert(key, fitted.clone());
        fitted
    }

    /// A line, drawn now if it has not been.
    pub fn line(&mut self, ctx: &egui::Context, text: &str) -> &Line {
        if self.lines.len() >= CACHE_LIMIT {
            self.lines.clear();
            self.widths.clear();
        }
        if !self.lines.contains_key(text) {
            let image = self.rasterise(text);
            let line = upload(
                ctx,
                format!("pledit:{text}"),
                image,
                TextureOptions::NEAREST,
            );
            self.lines.insert(text.to_string(), line);
        }
        &self.lines[text]
    }

    /// A line for a bar `height` screen pixels tall, drawn in the screen's
    /// own pixels at the largest whole size whose ink fits the bar, to be
    /// shown one texel to a screen pixel. The skin-sized line shrunk into
    /// a six-pixel bar lost whole rows of every kanji, and stretched into
    /// a bar half as tall again it doubled every other row, so Japanese
    /// came out crushed (#104).
    pub fn line_for_height(&mut self, ctx: &egui::Context, text: &str, height: u32) -> &Line {
        let key = (text.to_string(), height.max(1));
        if self.sized.len() >= CACHE_LIMIT {
            self.sized.clear();
        }
        if !self.sized.contains_key(&key) {
            let image = self.rasterise_for_height(text, key.1);
            let name = format!("pledit:{}:{text}", key.1);
            let line = upload(ctx, name, image, TextureOptions::NEAREST);
            self.sized.insert(key.clone(), line);
        }
        &self.sized[&key]
    }

    /// The line at the largest whole pixel size whose ink is no taller than
    /// `height`, in hard pixels where the size allows them.
    fn rasterise_for_height(&mut self, text: &str, height: u32) -> ColorImage {
        let (ppem, image) = self.fit(text, height, false);
        if ppem >= MIN_HARD_PPEM {
            return image;
        }
        // Too small for hard pixels: a stroke thinner than a pixel misses
        // every pixel centre, and hinting this small can lose whole glyphs.
        // Smoothed, every stroke leaves at least a shade.
        self.fit(text, height, true).1
    }

    /// The largest whole pixel size whose ink is no taller than `height`,
    /// and the line drawn at it. Ink grows with the size, so the skin's
    /// size gives the first guess and the drawing moves it a pixel or so
    /// either way.
    fn fit(&mut self, text: &str, height: u32, smooth: bool) -> (u32, ColorImage) {
        let skin_ink = ink_rows(&self.rasterise_at(text, SIZE_PX, smooth)).1.max(1);
        let mut ppem = ((SIZE_PX * height) as f32 / skin_ink as f32)
            .round()
            .max(1.0) as u32;
        let mut image = self.rasterise_at(text, ppem, smooth);
        for _ in 0..4 {
            if ppem == 1 || ink_rows(&image).1 <= height {
                break;
            }
            ppem -= 1;
            image = self.rasterise_at(text, ppem, smooth);
        }
        for _ in 0..4 {
            let larger = self.rasterise_at(text, ppem + 1, smooth);
            if ink_rows(&larger).1 > height {
                break;
            }
            ppem += 1;
            image = larger;
        }
        (ppem, image)
    }

    /// The line at the skin's size, as the playlist draws it.
    fn rasterise(&mut self, text: &str) -> ColorImage {
        self.rasterise_at(text, SIZE_PX, false)
    }

    /// The line with its face `ppem` pixels to the em: in hard pixels from
    /// the outlines hinted for that size, or from the outlines as they are
    /// with smoothed edges when `smooth`.
    fn rasterise_at(&mut self, text: &str, ppem: u32, smooth: bool) -> ColorImage {
        self.faces();
        if !smooth && ppem != SIZE_PX {
            let mut used: Vec<usize> = text
                .chars()
                .map(|character| Self::face_for(&self.faces, character).0)
                .collect();
            used.sort_unstable();
            used.dedup();
            for index in used {
                self.faces[index].prepare(ppem);
            }
        }
        let faces = &self.faces;
        let Some(primary) = faces.first() else {
            return ColorImage::filled([1, 1], Color32::TRANSPARENT);
        };
        let size = Size::new(ppem as f32);
        let location = LocationRef::default();
        let metrics = primary.font.metrics(size, location);
        let ascent = metrics.ascent.ceil();
        let height = (ascent + (-metrics.descent).ceil()).max(1.0) as u32;

        let mut paths = Vec::new();
        let mut x = 0.0f32;
        let placement = Placement {
            ascent,
            ppem,
            hinted: !smooth,
        };
        for (rtl, run) in runs(text) {
            draw_run(faces, &text[run], rtl, placement, &mut x, &mut paths);
        }

        let width = (x.ceil() as u32).max(1);
        let mut image = ColorImage::filled([width as usize, height as usize], Color32::TRANSPARENT);
        let Some(mut pixmap) = tiny_skia::Pixmap::new(width, height) else {
            return image;
        };
        let mut paint = tiny_skia::Paint {
            anti_alias: smooth,
            ..tiny_skia::Paint::default()
        };
        paint.set_color_rgba8(255, 255, 255, 255);
        for path in &paths {
            pixmap.fill_path(
                path,
                &paint,
                tiny_skia::FillRule::Winding,
                tiny_skia::Transform::identity(),
                None,
            );
        }
        for y in 0..height {
            for x in 0..width {
                let alpha = pixmap.pixel(x, y).map_or(0, |pixel| pixel.alpha());
                if alpha > 0 {
                    image[(x as usize, y as usize)] = if smooth {
                        Color32::from_white_alpha(alpha)
                    } else {
                        Color32::WHITE
                    };
                }
            }
        }
        image
    }
}

/// The first row that carries ink, and how many rows the ink spans.
fn ink_rows(image: &ColorImage) -> (u32, u32) {
    let [width, height] = image.resolution();
    let inked: Vec<u32> = (0..height)
        .filter(|y| (0..width).any(|x| image[(x, *y)].a() > 0))
        .map(|y| y as u32)
        .collect();
    match (inked.first(), inked.last()) {
        (Some(first), Some(last)) => (*first, last - first + 1),
        _ => (0, height as u32),
    }
}

/// A drawn line made a texture, with the rows its ink covers.
fn upload(ctx: &egui::Context, name: String, image: ColorImage, options: TextureOptions) -> Line {
    let [width, height] = image.resolution();
    let (ink_top, ink_height) = ink_rows(&image);
    Line {
        texture: ctx.load_texture(name, image, options),
        width: width as u32,
        height: height as u32,
        ink_top,
        ink_height,
    }
}

/// Where and how a run's glyphs are drawn: the baseline's depth in the
/// raster, the face's pixels to the em, and whether its hinting applies.
#[derive(Clone, Copy)]
struct Placement {
    ascent: f32,
    ppem: u32,
    hinted: bool,
}

/// A line's runs in the order they are drawn, each with whether it reads
/// right to left. A row that mixes scripts, a Latin artist and an Arabic
/// title say, is one run each, and every run keeps its own direction.
fn runs(text: &str) -> Vec<(bool, Range<usize>)> {
    if text.is_ascii() {
        return vec![(false, 0..text.len())];
    }
    let info = ParagraphBidiInfo::new(text, None);
    let (levels, runs) = info.visual_runs(0..text.len());
    runs.into_iter()
        .map(|run| {
            let level = levels.get(run.start).copied().unwrap_or(Level::ltr());
            (level.is_rtl(), run)
        })
        .collect()
}

/// The stretches of a run one face draws, in the order they are drawn: a
/// character the first face lacks comes from the first later one that has
/// it, and shaping cannot carry from one face to another. A right-to-left
/// run is laid out from the right, so its stretches are taken from the last.
fn segments(faces: &[Face], text: &str, rtl: bool) -> Vec<(usize, String)> {
    let mut segments: Vec<(usize, String)> = Vec::new();
    for character in text.chars() {
        let (index, drawn) = PixelText::face_for(faces, character);
        match segments.last_mut() {
            Some((face, run)) if *face == index => run.push(drawn),
            _ => segments.push((index, drawn.to_string())),
        }
    }
    if rtl {
        segments.reverse();
    }
    segments
}

/// How far the glyphs of a shaped run carry the pen, in skin pixels.
fn advance(glyphs: &harfrust::GlyphBuffer, scale: f32) -> f32 {
    glyphs
        .glyph_positions()
        .iter()
        .map(|position| (position.x_advance as f32 * scale).round())
        .sum()
}

/// Draws a run from `x` on, and leaves `x` past its last glyph. Each glyph
/// is rounded to a whole skin pixel, which is what keeps the drawing sharp.
fn draw_run(
    faces: &[Face],
    text: &str,
    rtl: bool,
    placement: Placement,
    x: &mut f32,
    paths: &mut Vec<tiny_skia::Path>,
) {
    let Placement {
        ascent,
        ppem,
        hinted,
    } = placement;
    let size = Size::new(ppem as f32);
    let location = LocationRef::default();
    for (index, segment) in segments(faces, text, rtl) {
        let face = &faces[index];
        let glyphs = face.shape(&segment, rtl);
        // `face.scale` turns font units into pixels at the skin's size;
        // this turns them into pixels at the size asked for.
        let scale = face.scale * ppem as f32 / SIZE_PX as f32;
        let hinting = face.hinting_at(ppem).filter(|_| hinted);
        for (info, position) in glyphs.glyph_infos().iter().zip(glyphs.glyph_positions()) {
            let glyph = skrifa::GlyphId::new(info.glyph_id);
            // A mark rides above or below its base, so it starts where the
            // shaper puts it rather than on the pen's own baseline.
            let dx = (position.x_offset as f32 * scale).round();
            let rise = (position.y_offset as f32 * scale).round();
            if let Some(outline) = face.font.outline_glyphs().get(glyph) {
                let mut pen = Pen::new((*x + dx).round(), ascent - rise);
                match hinting {
                    Some(hinting) => {
                        let _ = outline.draw(DrawSettings::hinted(hinting, false), &mut pen);
                    }
                    None => {
                        let _ = outline.draw(DrawSettings::unhinted(size, location), &mut pen);
                    }
                }
                if let Some(path) = pen.builder.finish() {
                    paths.push(path);
                }
            }
            *x += (position.x_advance as f32 * scale).round();
        }
    }
}

/// Collects an outline into a path, moved to its place on the line and
/// turned the right way up.
struct Pen {
    builder: tiny_skia::PathBuilder,
    x: f32,
    baseline: f32,
}

impl Pen {
    fn new(x: f32, baseline: f32) -> Self {
        Self {
            builder: tiny_skia::PathBuilder::new(),
            x,
            baseline,
        }
    }

    fn at(&self, x: f32, y: f32) -> (f32, f32) {
        (self.x + x, self.baseline - y)
    }
}

impl OutlinePen for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.at(x, y);
        self.builder.move_to(x, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.at(x, y);
        self.builder.line_to(x, y);
    }

    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        let (cx0, cy0) = self.at(cx0, cy0);
        let (x, y) = self.at(x, y);
        self.builder.quad_to(cx0, cy0, x, y);
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        let (cx0, cy0) = self.at(cx0, cy0);
        let (cx1, cy1) = self.at(cx1, cy1);
        let (x, y) = self.at(x, y);
        self.builder.cubic_to(cx0, cy0, cx1, cy1, x, y);
    }

    fn close(&mut self) {
        self.builder.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_ink_on_nothing_at_the_skin_size() {
        let mut text = PixelText::default();
        let image = text.rasterise("Bonobo - Rosewood");
        assert!(
            image.resolution()[1] >= SIZE_PX as usize
                && image.resolution()[1] <= 2 * SIZE_PX as usize
        );
        let ink = image
            .pixels()
            .iter()
            .filter(|pixel| **pixel == Color32::WHITE)
            .count();
        assert!(ink > 40, "only {ink} pixels of ink");
        assert!(
            image
                .pixels()
                .iter()
                .all(|pixel| *pixel == Color32::WHITE || *pixel == Color32::TRANSPARENT),
            "a pixel is neither ink nor nothing"
        );
        let blank = text.rasterise("");
        assert_eq!(blank.resolution()[0], 1);
        assert!(
            blank
                .pixels()
                .iter()
                .all(|pixel| *pixel == Color32::TRANSPARENT)
        );
    }

    #[test]
    fn a_script_the_face_lacks_comes_from_a_borrowed_face() {
        let mut text = PixelText::default();
        let character = '\u{591c}';
        let question = text.rasterise("?").resolution()[0];
        let kanji = text.rasterise(&character.to_string()).resolution()[0];
        // Whether any face on this machine has the character at all: a
        // CI runner has fallback faces but no CJK one, and then the kanji
        // is drawn as the question mark on purpose.
        let covered = text
            .faces()
            .iter()
            .any(|face| face.font.charmap().map(character).is_some());
        if covered {
            // A CJK glyph is square, so far wider than a question mark.
            assert!(kanji > question, "the kanji drew as a question mark");
        } else {
            assert_eq!(kanji, question);
        }
    }

    /// A row of two scripts is a run each, and the right-to-left run is
    /// drawn where it is read, at the right.
    #[test]
    fn a_line_of_two_scripts_is_a_run_each_in_drawing_order() {
        let word = "\u{633}\u{644}\u{627}\u{645}";
        let line = format!("Dallo - {word}");
        assert_eq!(runs("Bonobo"), vec![(false, 0..6)]);
        let mixed = runs(&line);
        assert_eq!(mixed.len(), 2, "runs {mixed:?}");
        let (left_rtl, left) = mixed[0].clone();
        let (right_rtl, right) = mixed[1].clone();
        assert!(!left_rtl && left.start == 0 && line[left].trim_end() == "Dallo -");
        assert!(right_rtl && &line[right] == word);
    }

    /// Arabic letters take their joined shapes, and a right-to-left run
    /// comes back in the order it is drawn: its last letter first.
    #[test]
    fn arabic_letters_join_and_read_from_the_right() {
        let mut text = PixelText::default();
        let word = "\u{633}\u{644}\u{627}\u{645}";
        // A machine with no Arabic face draws the word as question marks,
        // and then there is nothing here to check.
        let Some(index) = text.faces().iter().position(|face| {
            word.chars()
                .all(|character| face.font.charmap().map(character).is_some())
        }) else {
            return;
        };
        let faces = text.faces();
        let face = &faces[index];
        let shaped = face.shape(word, true);
        let clusters: Vec<u32> = shaped
            .glyph_infos()
            .iter()
            .map(|info| info.cluster)
            .collect();
        assert!(
            clusters.windows(2).all(|pair| pair[0] >= pair[1]),
            "clusters {clusters:?} are not in drawing order"
        );
        assert!(
            clusters
                .first()
                .zip(clusters.last())
                .is_some_and(|(first, last)| first > last),
            "the run starts at its first letter, not its last: {clusters:?}"
        );
        let shapes: Vec<u32> = shaped
            .glyph_infos()
            .iter()
            .map(|info| info.glyph_id)
            .collect();
        let isolated: Vec<u32> = word
            .chars()
            .filter_map(|character| face.font.charmap().map(character))
            .map(|glyph| glyph.to_u32())
            .collect();
        assert_ne!(shapes, isolated, "the word was drawn letter by letter");
    }

    /// A right-to-left run's stretches are drawn from the right, so a line
    /// a fallback face and the skin font share still reaches the screen in
    /// reading order.
    #[test]
    fn a_right_to_left_run_draws_its_face_stretches_from_the_right() {
        let mut text = PixelText::default();
        // The emoji is last in reading order, so it is leftmost on the
        // screen. It also comes from the bundled emoji face, so the run is
        // one stretch per face even on a machine with no Arabic face.
        let line = "\u{633}\u{644}\u{627}\u{645} \u{1F525}";
        let mut runs = runs(line);
        assert_eq!(runs.len(), 1, "{runs:?}");
        let (rtl, run) = runs.remove(0);
        assert!(rtl, "the line does not read right to left");
        let faces = text.faces();
        let drawn = segments(faces, &line[run], rtl);
        assert!(drawn.len() > 1, "the line is one face's: {drawn:?}");
        assert_eq!(drawn[0].1, "\u{1F525}", "drawn {drawn:?}");
    }

    #[test]
    fn width_grows_with_the_text_and_matches_the_drawing_roughly() {
        let mut text = PixelText::default();
        let short = text.width("Otomo");
        let long = text.width("Khruangbin - Otomo");
        assert!(long > short && short > 0.0);
        let drawn = text.rasterise("Khruangbin - Otomo").resolution()[0] as f32;
        assert!(
            (drawn - long).abs() <= long * 0.15,
            "drawn {drawn}, measured {long}"
        );
    }

    /// Fitting keeps its answer for a row and a room: a long list draws the
    /// same rows again on every scroll, and measuring their prefixes again
    /// would crowd the width cache with candidates no other row uses.
    #[test]
    fn a_fitted_title_is_the_longest_start_that_fits_its_room() {
        let mut text = PixelText::default();
        let label = "1. Khruangbin - Otomo";
        let room = text.width("1. Khruan") + 1.0;
        let fitted = text.fitted(label, room);
        assert!(fitted.ends_with('\u{2026}'), "fitted {fitted:?}");
        let prefix = fitted.trim_end_matches('\u{2026}');
        assert!(label.starts_with(prefix), "{fitted:?} is not a start of it");
        assert!(prefix.chars().count() < label.chars().count());
        assert!(text.width(&fitted) <= room, "{fitted:?} does not fit");
        assert_eq!(text.fitted(label, room), fitted, "the kept answer changed");
        assert_eq!(text.fitted("Otomo", 10_000.0), "Otomo");
    }

    /// A bar a few screen pixels tall gets a line drawn to fit it, not the
    /// skin-sized line shrunk into it, which drops whole rows of every
    /// kanji (#104), and in the same hard pixels the playlist uses. On a
    /// machine with no CJK face the kanji are question marks, and their
    /// ink must fit the bar all the same.
    #[test]
    fn a_line_for_a_bar_is_drawn_as_tall_as_the_bar() {
        let mut text = PixelText::default();
        for line in [
            "Otomo",
            "\u{661f}\u{91ce} \u{900f} - \u{591c}\u{660e}\u{3051}\u{306e}\u{8857}\u{89d2} (4:25)",
        ] {
            let mut widths = Vec::new();
            for height in [6, 12, 18, 24] {
                let image = text.rasterise_for_height(line, height);
                let (_, ink) = ink_rows(&image);
                assert!(
                    ink <= height && ink + 2 >= height,
                    "{line:?} for {height} pixels has {ink} rows of ink"
                );
                // A twelve-pixel bar, the skin at its usual double size,
                // is tall enough for the hard pixels the playlist uses.
                let hard = image
                    .pixels()
                    .iter()
                    .all(|pixel| *pixel == Color32::WHITE || *pixel == Color32::TRANSPARENT);
                assert!(
                    hard || height < 12,
                    "{line:?} for {height} pixels is not in hard pixels"
                );
                widths.push(image.resolution()[0]);
            }
            assert!(
                widths.windows(2).all(|pair| pair[0] < pair[1]),
                "{line:?} does not grow with the bar: {widths:?}"
            );
        }
    }

    #[test]
    fn emojis_are_drawn_from_bundled_emoji_face() {
        let mut text = PixelText::default();
        let image = text.rasterise("🔥 🎵 ❤️ 🚀");
        assert!(image.resolution()[0] > 0 && image.resolution()[1] > 0);
        // Ensure not all pixels are transparent (i.e. ink is drawn)
        assert!(image.pixels().contains(&Color32::WHITE));
    }
}
