//! Winamp Modern (`.wal` / Wasabi XML) skin parser and software preview compositor.
//!
//! A `.wal` archive is a ZIP containing `skin.xml`, nested `<include>` XML files
//! defining `<elements>` (bitmaps), `<groupdef>` reusable groups, and `<container>`
//! / `<layout>` windows with `<layer>`, `<AnimatedLayer>`, `<button>`, `<togglebutton>`,
//! `<slider>`, `<text>`, and `<vis>` controls.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::wmp::xml;
use super::{Bitmap, Sprite};

/// A bundled TrueType/OpenType font from a `.wal` archive together with its
/// non-ASCII Latin glyph coverage parsed from its `cmap` table.
#[derive(Clone)]
pub struct WalFont {
    pub bytes: Arc<[u8]>,
    covered_latin: HashSet<char>,
}

impl WalFont {
    fn from_bytes(bytes: Arc<[u8]>) -> Option<Self> {
        // Validate with skrifa (the same parser epaint uses) so invalid or empty
        // `.ttf`/`.otf` entries never panic when registered in egui.
        skrifa::FontRef::new(&bytes).ok()?;
        let covered_latin = parse_cmap_latin_coverage(&bytes);
        Some(Self {
            bytes,
            covered_latin,
        })
    }

    /// Keeps characters supported by the skin font verbatim, folds accented
    /// Latin letters (such as Turkish `ğ, ş, ı, İ, ö, ü, ç`) that are missing
    /// from this font's `cmap` onto their ASCII base letters so pixel fonts
    /// keep a uniform look, and leaves non-Latin scripts untouched for fallback.
    pub fn prepare_text(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        for c in text.chars() {
            if c.is_ascii() || self.covered_latin.contains(&c) {
                out.push(c);
            } else if let Some(folded) = fold_accented_latin(c) {
                out.push(folded);
            } else {
                out.push(c);
            }
        }
        out
    }
}

/// A parsed Winamp Modern (`.wal`) skin ready for the mini player.
pub struct Wal {
    pub width: u32,
    pub height: u32,
    pub bitmaps: HashMap<String, Arc<Bitmap>>,
    /// Bundled TrueType/OpenType fonts keyed by `<truetypefont id="...">`.
    pub fonts: HashMap<String, WalFont>,
    /// Preferred bundled font ID for playlist/title text when none is specified.
    pub default_font: Option<String>,
    pub nodes: Vec<WalNode>,
    pub equalizer: Option<WalEqualizer>,
    pub playlist: Option<WalPlaylist>,
    pub screenshot: Option<Bitmap>,
}

/// Skin-native Equalizer panel parsed from `<container id="egaliseur|eq|equalizer">`
/// or a `<groupdef id="player.normal.eq|player.eq|eq">` drawer.
pub struct WalEqualizer {
    pub width: u32,
    pub height: u32,
    pub nodes: Vec<WalNode>,
}

/// Skin-native Playlist Editor window parsed from `<container id="pledit">`
/// and/or `wasabi.standardframe.*` in the `.wal` archive.
pub struct WalPlaylist {
    pub width: u32,
    pub height: u32,
    pub nodes: Vec<WalNode>,
    /// Inner track-list rectangle `(x, y, w, h)` in skin coordinates.
    pub content: (i32, i32, u32, u32),
    pub colors: WalListColors,
}

#[derive(Clone, Copy, Debug)]
pub struct WalListColors {
    pub bg: [u8; 3],
    pub text: [u8; 3],
    pub current: [u8; 3],
    pub selected_bg: [u8; 3],
    pub selected_text: [u8; 3],
}

#[derive(Clone, Debug)]
pub enum WalNode {
    Layer {
        x: i32,
        y: i32,
        w: Option<u32>,
        h: Option<u32>,
        image: String,
    },
    AnimatedLayer {
        x: i32,
        y: i32,
        w: u32,
        h: u32,
        image: String,
        autoplay: bool,
        speed_ms: u32,
        id: String,
    },
    Button {
        id: String,
        x: i32,
        y: i32,
        w: Option<u32>,
        h: Option<u32>,
        action: String,
        param: String,
        image: Option<String>,
        hover_image: Option<String>,
        down_image: Option<String>,
        active_image: Option<String>,
        tooltip: String,
        toggle: bool,
    },
    Slider {
        id: String,
        x: i32,
        y: i32,
        w: u32,
        h: u32,
        action: String,
        param: String,
        thumb: Option<String>,
        hover_thumb: Option<String>,
        down_thumb: Option<String>,
        vertical: bool,
    },
    EqBar {
        x: i32,
        y: i32,
        w: Option<u32>,
        h: Option<u32>,
        image: String,
        /// `None` for preamp (`eq0`), `Some(0..10)` for the ten EQ bands (`eq1`..`eq10`).
        band: Option<usize>,
    },
    Text {
        x: i32,
        y: i32,
        w: u32,
        h: u32,
        display: String,
        font: Option<String>,
        color: [u8; 3],
        font_size: f32,
        align: TextAlign,
        ticker: bool,
    },
    Vis {
        x: i32,
        y: i32,
        w: u32,
        h: u32,
        band_color: [u8; 3],
        peak_color: [u8; 3],
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug)]
struct BitmapDef {
    file: String,
    crop: Option<(u32, u32, u32, u32)>,
}

#[derive(Clone, Copy, Debug, Default)]
struct RelGeom {
    relatx: bool,
    relaty: bool,
    relatw: bool,
    relath: bool,
    raw_w: Option<i32>,
    raw_h: Option<i32>,
}

#[derive(Clone, Copy, Debug)]
struct ContentSpec {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    relatx: bool,
    relaty: bool,
    relatw: bool,
    relath: bool,
}

#[derive(Clone, Debug)]
enum RawItem {
    GroupRef {
        id: String,
        x: i32,
        y: i32,
        geom: RelGeom,
        visible: bool,
    },
    Node(WalNode, RelGeom),
}

#[derive(Clone, Debug, Default)]
struct RawGroup {
    background: Option<String>,
    w: Option<u32>,
    h: Option<u32>,
    content_spec: Option<ContentSpec>,
    items: Vec<RawItem>,
}

#[derive(Clone, Debug)]
struct RawLayout {
    id: String,
    container_id: String,
    background: Option<String>,
    w: Option<u32>,
    h: Option<u32>,
    min_w: Option<u32>,
    min_h: Option<u32>,
    default_h: Option<u32>,
    items: Vec<RawItem>,
}

/// Maximum `<include>` nesting depth to prevent stack exhaustion on crafted archives.
const MAX_INCLUDE_DEPTH: usize = 16;
/// Maximum total `<include>` expansions per skin parse.
const MAX_TOTAL_INCLUDES: usize = 128;
/// Maximum `<group>` nesting depth during flattening.
const MAX_GROUP_DEPTH: usize = 16;
/// Maximum total flattened nodes per layout to prevent exponential group expansion.
const MAX_NODES: usize = 4096;
/// Maximum total decoded bitmap pixels across a single `.wal` archive (32M pixels).
const MAX_DECODED_PIXELS: usize = 32 * 1024 * 1024;
/// Maximum `<bitmap>` definitions accepted from a single `.wal` archive.
const MAX_BITMAP_DEFS: usize = 1024;

#[derive(Default)]
struct ParseState {
    screenshot: Option<String>,
    bitmap_defs: HashMap<String, BitmapDef>,
    font_defs: HashMap<String, String>,
    colors: HashMap<String, [u8; 3]>,
    groupdefs: HashMap<String, RawGroup>,
    layouts: Vec<RawLayout>,
    visited: HashSet<String>,
    include_stack: HashSet<String>,
    total_includes: usize,
}

/// Normalize an archive path to lowercase forward-slash form without leading `./` or `/`.
pub fn normalize_path(path: &str) -> String {
    let mut s = path.replace('\\', "/");
    while let Some(rest) = s.strip_prefix("./").or_else(|| s.strip_prefix('/')) {
        s = rest.to_string();
    }
    // Collapse any `dir/../` segments.
    let mut parts: Vec<&str> = Vec::new();
    for part in s.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/").to_ascii_lowercase()
}

/// Whether an archive contains a Winamp Modern (`skin.xml`) definition.
pub fn is_modern_skin<'a>(mut names: impl Iterator<Item = &'a str>) -> bool {
    names.any(|name| {
        let norm = normalize_path(name);
        norm == "skin.xml" || norm.ends_with("/skin.xml")
    })
}

/// Whether an archive entry is useful for a `.wal` skin.
pub fn wanted(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.ends_with(".xml")
        || lower.ends_with(".png")
        || lower.ends_with(".bmp")
        || lower.ends_with(".jpg")
        || lower.ends_with(".jpeg")
        || lower.ends_with(".gif")
        || lower.ends_with(".ttf")
        || lower.ends_with(".otf")
}

impl Wal {
    /// Parses a `.wal` skin from normalized `(path -> bytes)` archive entries.
    pub fn parse(raw_files: &HashMap<String, Vec<u8>>) -> Option<Self> {
        let files = strip_common_root(raw_files);
        let root_xml = if files.contains_key("skin.xml") {
            "skin.xml".to_string()
        } else {
            files
                .keys()
                .find(|key| key.ends_with("/skin.xml"))
                .cloned()?
        };

        let mut state = ParseState::default();
        parse_xml_file(&files, &root_xml, 0, &mut state);

        // Pick `<container id="main">` + `<layout id="normal">`, falling back gracefully.
        let layout = state
            .layouts
            .iter()
            .find(|l| l.container_id == "main" && l.id == "normal")
            .or_else(|| state.layouts.iter().find(|l| l.id == "normal"))
            .or_else(|| state.layouts.iter().find(|l| l.container_id == "main"))
            .or_else(|| state.layouts.first())?
            .clone();

        // Decode referenced bitmaps on demand within a pixel budget.
        let mut decoded_files: HashMap<String, Arc<Bitmap>> = HashMap::new();
        let mut bitmaps: HashMap<String, Arc<Bitmap>> = HashMap::new();
        let mut decoded_pixels: usize = 0;
        for (id, def) in state.bitmap_defs.iter().take(MAX_BITMAP_DEFS) {
            if let Some(bmp) = load_bitmap(&files, &mut decoded_files, &mut decoded_pixels, def) {
                bitmaps.insert(id.clone(), bmp);
            }
        }

        // Determine initial layout dimensions before flattening so relative
        // coordinates (`relatx`, `relaty`, `relatw`, `relath`) resolve on the main deck.
        let (mut width, mut height) = (layout.w.unwrap_or(0), layout.h.unwrap_or(0));
        if (width == 0 || height == 0)
            && let Some(bg) = layout.background.as_ref().and_then(|id| bitmaps.get(id))
        {
            if width == 0 {
                width = bg.width;
            }
            if height == 0 {
                height = bg.height;
            }
        }

        // Flatten layout items in XML draw order.
        let mut nodes = Vec::new();
        if let Some(bg) = &layout.background {
            nodes.push(WalNode::Layer {
                x: 0,
                y: 0,
                w: layout.w,
                h: layout.h,
                image: bg.clone(),
            });
        }
        let mut group_stack = HashSet::new();
        let mut ignored_content = None;
        flatten_items(
            &layout.items,
            0,
            0,
            width as i32,
            height as i32,
            width > 0 && height > 0,
            true,
            &state.groupdefs,
            &mut group_stack,
            &mut nodes,
            &mut ignored_content,
        );

        if width == 0 || height == 0 {
            for node in &nodes {
                let (nx, ny, nw, nh) = node_bounds(node, &bitmaps);
                if nx >= 0 && ny >= 0 && nx < 2000 && ny < 2000 {
                    width = width.max(nx as u32 + nw);
                    height = height.max(ny as u32 + nh);
                }
            }
        }
        if width == 0 || height == 0 {
            return None;
        }
        width = width.min(1600);
        height = height.min(1200);

        // Drop off-screen helper controls (such as HiddenVolume at x=500, y=500)
        // and static `<layer>` elements that duplicate an `<AnimatedLayer>` sprite strip
        // (such as `volumeaniminfo` drawing all 4 rotary knob frames stacked vertically).
        let animated_images: HashSet<String> = nodes
            .iter()
            .filter_map(|node| match node {
                WalNode::AnimatedLayer { image, .. } => Some(image.clone()),
                _ => None,
            })
            .collect();
        nodes.retain(|node| {
            if let WalNode::Layer { image, .. } = node
                && animated_images.contains(image)
            {
                return false;
            }
            let (nx, ny, nw, nh) = node_bounds(node, &bitmaps);
            let nw_i = i32::try_from(nw).unwrap_or(i32::MAX);
            let nh_i = i32::try_from(nh).unwrap_or(i32::MAX);
            nx < width as i32
                && ny < height as i32
                && nx.saturating_add(nw_i) > 0
                && ny.saturating_add(nh_i) > 0
        });

        // Draw non-interactive background layers & animations first, then interactive
        // buttons, sliders, visualizer, and text on top so opaque full-LCD animations
        // never cover the song ticker, timer, seekbar, or spectrum bars.
        nodes.sort_by_key(|node| match node {
            WalNode::Layer { .. } => 0u8,
            WalNode::AnimatedLayer { id, .. } if id.contains("volume") => 2u8,
            WalNode::AnimatedLayer { .. } => 1u8,
            WalNode::Button { .. } => 2u8,
            WalNode::Slider { .. } | WalNode::EqBar { .. } => 3u8,
            WalNode::Vis { .. } => 4u8,
            WalNode::Text { .. } => 5u8,
        });

        let screenshot = state
            .screenshot
            .as_deref()
            .and_then(|path| lookup_file(&files, path))
            .and_then(Bitmap::decode);

        let mut loaded_font_files: HashMap<String, WalFont> = HashMap::new();
        let mut fonts: HashMap<String, WalFont> = HashMap::new();
        for (id, file) in &state.font_defs {
            let key = normalize_path(file);
            let font = if let Some(existing) = loaded_font_files.get(&key) {
                existing.clone()
            } else if let Some(raw) = lookup_file(&files, file)
                && let Some(parsed) = WalFont::from_bytes(Arc::from(raw))
            {
                loaded_font_files.insert(key, parsed.clone());
                parsed
            } else {
                continue;
            };
            fonts.insert(id.clone(), font);
        }
        if fonts.is_empty() {
            for (k, raw) in &files {
                if (k.ends_with(".ttf") || k.ends_with(".otf"))
                    && let Some(parsed) = WalFont::from_bytes(Arc::from(raw.as_slice()))
                {
                    fonts.insert("default".into(), parsed);
                    break;
                }
            }
        }
        let default_font = [
            "component.font",
            "player.font",
            "player.oel.font",
            "player.font.pixel",
            "player.font2",
            "default",
        ]
        .into_iter()
        .find(|id| fonts.contains_key(*id))
        .map(str::to_string)
        .or_else(|| fonts.keys().next().cloned());

        let equalizer = build_equalizer(&state, &bitmaps);
        let playlist = build_playlist(&state, &bitmaps, width);

        Some(Self {
            width,
            height,
            bitmaps,
            fonts,
            default_font,
            nodes,
            equalizer,
            playlist,
            screenshot,
        })
    }

    /// Composites the normal layout into an RGBA preview bitmap for Settings cards.
    pub fn preview_bitmap(&self) -> Option<Bitmap> {
        let mut rgba = vec![0u8; (self.width * self.height * 4) as usize];
        for node in &self.nodes {
            match node {
                WalNode::Layer { x, y, w, h, image } => {
                    if let Some(bmp) = self.bitmaps.get(image) {
                        blit(
                            &mut rgba,
                            self.width,
                            self.height,
                            bmp,
                            *x,
                            *y,
                            w.unwrap_or(bmp.width),
                            h.unwrap_or(bmp.height),
                            0,
                            0,
                            bmp.width,
                            bmp.height,
                        );
                    }
                }
                WalNode::AnimatedLayer {
                    x,
                    y,
                    w,
                    h,
                    image,
                    autoplay,
                    ..
                } => {
                    if *autoplay && let Some(bmp) = self.bitmaps.get(image) {
                        let sw = (*w).min(bmp.width);
                        let sh = (*h).min(bmp.height);
                        blit(
                            &mut rgba,
                            self.width,
                            self.height,
                            bmp,
                            *x,
                            *y,
                            sw,
                            sh,
                            0,
                            0,
                            sw,
                            sh,
                        );
                    }
                }
                WalNode::Button {
                    x, y, w, h, image, ..
                } => {
                    if let Some(bmp) = image.as_ref().and_then(|id| self.bitmaps.get(id)) {
                        blit(
                            &mut rgba,
                            self.width,
                            self.height,
                            bmp,
                            *x,
                            *y,
                            w.unwrap_or(bmp.width),
                            h.unwrap_or(bmp.height),
                            0,
                            0,
                            bmp.width,
                            bmp.height,
                        );
                    }
                }
                WalNode::Slider {
                    x,
                    y,
                    w,
                    h,
                    thumb,
                    vertical,
                    ..
                } => {
                    if let Some(bmp) = thumb.as_ref().and_then(|id| self.bitmaps.get(id)) {
                        let (tx, ty) = if *vertical {
                            (*x, *y + ((*h).saturating_sub(bmp.height) * 4 / 10) as i32)
                        } else {
                            (*x + ((*w).saturating_sub(bmp.width) * 4 / 10) as i32, *y)
                        };
                        blit(
                            &mut rgba,
                            self.width,
                            self.height,
                            bmp,
                            tx,
                            ty,
                            bmp.width,
                            bmp.height,
                            0,
                            0,
                            bmp.width,
                            bmp.height,
                        );
                    }
                }
                WalNode::Text { .. } | WalNode::Vis { .. } | WalNode::EqBar { .. } => {}
            }
        }
        let solid = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[3] > 16)
            .count();
        if solid * 50 >= (self.width * self.height) as usize {
            Some(Bitmap {
                width: self.width,
                height: self.height,
                rgba,
            })
        } else {
            self.screenshot.clone()
        }
    }
}

fn strip_common_root(raw: &HashMap<String, Vec<u8>>) -> HashMap<String, Vec<u8>> {
    let mut normalized: HashMap<String, Vec<u8>> = HashMap::with_capacity(raw.len());
    for (k, v) in raw {
        normalized.insert(normalize_path(k), v.clone());
    }
    if normalized.contains_key("skin.xml") {
        return normalized;
    }
    let Some(skin_path) = normalized
        .keys()
        .find(|k| k.ends_with("/skin.xml"))
        .cloned()
    else {
        return normalized;
    };
    let prefix = skin_path
        .strip_suffix("skin.xml")
        .unwrap_or_default()
        .to_string();
    let mut stripped = HashMap::with_capacity(normalized.len());
    for (k, v) in normalized {
        let key = k.strip_prefix(&prefix).unwrap_or(&k).to_string();
        stripped.insert(key, v);
    }
    stripped
}

fn lookup_file<'a>(files: &'a HashMap<String, Vec<u8>>, path: &str) -> Option<&'a [u8]> {
    let norm = normalize_path(path);
    if let Some(bytes) = files.get(&norm) {
        return Some(bytes.as_slice());
    }
    // Fallback: suffix match if a skin wrote `player/bg.png` vs `bg.png`.
    files
        .iter()
        .find(|(k, _)| k.ends_with(&format!("/{norm}")))
        .map(|(_, v)| v.as_slice())
}

fn resolve_include(
    files: &HashMap<String, Vec<u8>>,
    current_file: &str,
    target: &str,
) -> Option<String> {
    let target_norm = normalize_path(target);
    if let Some((dir, _)) = current_file.rsplit_once('/') {
        let rel = normalize_path(&format!("{dir}/{target}"));
        if files.contains_key(&rel) {
            return Some(rel);
        }
    }
    if files.contains_key(&target_norm) {
        return Some(target_norm);
    }
    files
        .keys()
        .find(|k| k.ends_with(&format!("/{target_norm}")))
        .cloned()
}

fn load_bitmap(
    files: &HashMap<String, Vec<u8>>,
    cache: &mut HashMap<String, Arc<Bitmap>>,
    decoded_pixels: &mut usize,
    def: &BitmapDef,
) -> Option<Arc<Bitmap>> {
    let key = normalize_path(&def.file);
    let full = if let Some(bmp) = cache.get(&key) {
        Arc::clone(bmp)
    } else {
        if *decoded_pixels >= MAX_DECODED_PIXELS {
            return None;
        }
        let bytes = lookup_file(files, &def.file)?;
        let bmp = Bitmap::decode(bytes)?;
        let pixels = (bmp.width as usize).saturating_mul(bmp.height as usize);
        if decoded_pixels.saturating_add(pixels) > MAX_DECODED_PIXELS {
            return None;
        }
        *decoded_pixels = decoded_pixels.saturating_add(pixels);
        let bmp = Arc::new(bmp);
        cache.insert(key, Arc::clone(&bmp));
        bmp
    };
    match def.crop {
        Some((x, y, w, h)) if w > 0 && h > 0 => full
            .crop(Sprite {
                sheet: super::Sheet::Main,
                x,
                y,
                width: w,
                height: h,
            })
            .map(Arc::new),
        _ => Some(full),
    }
}

fn attrs_map(node: &xml::Node) -> HashMap<String, String> {
    let mut map = HashMap::with_capacity(node.attrs.len());
    for (key, val) in &node.attrs {
        map.insert(key.clone(), val.clone());
    }
    map
}

fn attr_i32(attrs: &HashMap<String, String>, key: &str) -> i32 {
    attrs
        .get(key)
        .and_then(|v| v.trim().parse::<i32>().ok())
        .unwrap_or(0)
}

fn attr_u32(attrs: &HashMap<String, String>, key: &str) -> Option<u32> {
    attrs
        .get(key)
        .and_then(|v| v.trim().parse::<i32>().ok())
        .filter(|&v| v > 0)
        .map(|v| v as u32)
}

fn attr_opt_i32(attrs: &HashMap<String, String>, key: &str) -> Option<i32> {
    attrs.get(key).and_then(|v| v.trim().parse::<i32>().ok())
}

fn attr_flag(attrs: &HashMap<String, String>, key: &str) -> bool {
    attrs.get(key).is_some_and(|v| v.trim() == "1")
}

fn parse_rel_geom(attrs: &HashMap<String, String>) -> RelGeom {
    RelGeom {
        relatx: attr_flag(attrs, "relatx"),
        relaty: attr_flag(attrs, "relaty"),
        relatw: attr_flag(attrs, "relatw"),
        relath: attr_flag(attrs, "relath"),
        raw_w: attr_opt_i32(attrs, "w"),
        raw_h: attr_opt_i32(attrs, "h"),
    }
}

fn parse_content_spec(param: &str) -> Option<ContentSpec> {
    let vals: Vec<i32> = param
        .split(',')
        .filter_map(|p| p.trim().parse::<i32>().ok())
        .collect();
    if vals.len() < 4 {
        return None;
    }
    Some(ContentSpec {
        x: vals[0],
        y: vals[1],
        w: vals[2],
        h: vals[3],
        relatx: vals.get(4).copied().unwrap_or(0) != 0,
        relaty: vals.get(5).copied().unwrap_or(0) != 0,
        relatw: vals.get(6).copied().unwrap_or(1) != 0,
        relath: vals.get(7).copied().unwrap_or(1) != 0,
    })
}

fn attr_id(attrs: &HashMap<String, String>, key: &str) -> Option<String> {
    attrs
        .get(key)
        .map(|v| v.trim().to_ascii_lowercase())
        .filter(|v| !v.is_empty())
}

fn parse_rgb(s: Option<&String>, default: [u8; 3]) -> [u8; 3] {
    let Some(s) = s else {
        return default;
    };
    let parts: Vec<u8> = s
        .split(',')
        .filter_map(|p| p.trim().parse::<u8>().ok())
        .collect();
    if parts.len() >= 3 {
        [parts[0], parts[1], parts[2]]
    } else {
        default
    }
}

fn parse_xml_file(
    files: &HashMap<String, Vec<u8>>,
    path: &str,
    depth: usize,
    state: &mut ParseState,
) {
    if depth >= MAX_INCLUDE_DEPTH
        || state.total_includes >= MAX_TOTAL_INCLUDES
        || !state.visited.insert(path.to_string())
    {
        return;
    }
    state.total_includes += 1;
    let Some(bytes) = files.get(path) else {
        return;
    };
    let text = String::from_utf8_lossy(bytes);
    // Extract `<screenshot>path</screenshot>` if present (xml::Node drops text nodes).
    if state.screenshot.is_none()
        && let Some(start) = text.to_ascii_lowercase().find("<screenshot>")
    {
        let after = &text[start + "<screenshot>".len()..];
        if let Some(end) = after.to_ascii_lowercase().find("</screenshot>") {
            let s = after[..end].trim();
            if !s.is_empty() {
                state.screenshot = Some(s.to_string());
            }
        }
    }
    let root = xml::parse(&text);
    walk_xml(files, path, &root, None, depth, state);
}

fn walk_xml(
    files: &HashMap<String, Vec<u8>>,
    path: &str,
    node: &xml::Node,
    container_id: Option<&str>,
    depth: usize,
    state: &mut ParseState,
) {
    let attrs = attrs_map(node);
    match node.name.as_str() {
        "include" => {
            if let Some(file) = attrs.get("file")
                && let Some(resolved) = resolve_include(files, path, file)
            {
                parse_xml_file(files, &resolved, depth + 1, state);
            }
            return;
        }
        "bitmap" => {
            register_bitmap(&attrs, state);
            return;
        }
        "truetypefont" => {
            if let (Some(id), Some(file)) = (attr_id(&attrs, "id"), attrs.get("file")) {
                state.font_defs.insert(id, file.trim().to_string());
            }
            return;
        }
        "color" => {
            if let Some(id) = attr_id(&attrs, "id")
                && let Some(val) = attrs.get("value")
            {
                state
                    .colors
                    .insert(id, parse_rgb(Some(val), [255, 255, 255]));
            }
            return;
        }
        "container" => {
            let cid = attr_id(&attrs, "id");
            for child in &node.children {
                walk_xml(files, path, child, cid.as_deref(), depth, state);
            }
            return;
        }
        "layout" => {
            let mut items = Vec::new();
            let mut ignored_spec = None;
            collect_items(
                files,
                path,
                &node.children,
                depth,
                state,
                &mut items,
                &mut ignored_spec,
            );
            state.layouts.push(RawLayout {
                id: attr_id(&attrs, "id").unwrap_or_else(|| "normal".into()),
                container_id: container_id.unwrap_or_default().to_string(),
                background: attr_id(&attrs, "background"),
                w: attr_u32(&attrs, "w"),
                h: attr_u32(&attrs, "h"),
                min_w: attr_u32(&attrs, "minimum_w"),
                min_h: attr_u32(&attrs, "minimum_h"),
                default_h: attr_u32(&attrs, "default_h"),
                items,
            });
            return;
        }
        "groupdef" => {
            if let Some(id) = attr_id(&attrs, "id") {
                let mut items = Vec::new();
                let mut content_spec = None;
                collect_items(
                    files,
                    path,
                    &node.children,
                    depth,
                    state,
                    &mut items,
                    &mut content_spec,
                );
                state.groupdefs.insert(
                    id,
                    RawGroup {
                        background: attr_id(&attrs, "background"),
                        w: attr_u32(&attrs, "w"),
                        h: attr_u32(&attrs, "h"),
                        content_spec,
                        items,
                    },
                );
            }
            return;
        }
        _ => {}
    }
    for child in &node.children {
        walk_xml(files, path, child, container_id, depth, state);
    }
}

fn include_into_items(
    files: &HashMap<String, Vec<u8>>,
    path: &str,
    depth: usize,
    state: &mut ParseState,
    out: &mut Vec<RawItem>,
    content_spec: &mut Option<ContentSpec>,
) {
    if depth >= MAX_INCLUDE_DEPTH
        || state.total_includes >= MAX_TOTAL_INCLUDES
        || !state.include_stack.insert(path.to_string())
    {
        return;
    }
    state.total_includes += 1;
    if let Some(bytes) = files.get(path) {
        let text = String::from_utf8_lossy(bytes);
        let root = xml::parse(&text);
        collect_items(files, path, &root.children, depth, state, out, content_spec);
    }
    state.include_stack.remove(path);
}

fn collect_items(
    files: &HashMap<String, Vec<u8>>,
    path: &str,
    children: &[xml::Node],
    depth: usize,
    state: &mut ParseState,
    out: &mut Vec<RawItem>,
    content_spec: &mut Option<ContentSpec>,
) {
    for child in children {
        let attrs = attrs_map(child);
        match child.name.as_str() {
            "include" => {
                if let Some(file) = attrs.get("file")
                    && let Some(resolved) = resolve_include(files, path, file)
                {
                    include_into_items(files, &resolved, depth + 1, state, out, content_spec);
                }
            }
            "bitmap" | "truetypefont" | "color" | "container" | "layout" | "groupdef" => {
                walk_xml(files, path, child, None, depth, state);
            }
            "script" => {
                if attrs
                    .get("file")
                    .is_some_and(|f| f.to_ascii_lowercase().contains("standardframe"))
                    && let Some(param) = attrs.get("param")
                    && let Some(spec) = parse_content_spec(param)
                {
                    *content_spec = Some(spec);
                }
            }
            _ => {
                if let Some(item) = parse_item(&child.name, &attrs) {
                    out.push(item);
                } else {
                    collect_items(
                        files,
                        path,
                        &child.children,
                        depth,
                        state,
                        out,
                        content_spec,
                    );
                }
            }
        }
    }
}

fn register_bitmap(attrs: &HashMap<String, String>, state: &mut ParseState) {
    let (Some(id), Some(file)) = (attr_id(attrs, "id"), attrs.get("file")) else {
        return;
    };
    let crop = match (attr_u32(attrs, "w"), attr_u32(attrs, "h")) {
        (Some(w), Some(h)) => Some((
            attr_i32(attrs, "x").max(0) as u32,
            attr_i32(attrs, "y").max(0) as u32,
            w,
            h,
        )),
        _ => None,
    };
    state.bitmap_defs.insert(
        id,
        BitmapDef {
            file: file.trim().to_string(),
            crop,
        },
    );
}

fn parse_item(tag: &str, attrs: &HashMap<String, String>) -> Option<RawItem> {
    if attrs.get("visible").is_some_and(|v| v.trim() == "0") {
        return None;
    }
    let x = attr_i32(attrs, "x");
    let y = attr_i32(attrs, "y");
    let geom = parse_rel_geom(attrs);
    match tag {
        "wasabi:standardframe:status" => Some(RawItem::GroupRef {
            id: "wasabi.standardframe.statusbar".into(),
            x,
            y,
            geom,
            visible: true,
        }),
        "wasabi:standardframe:nostatus" => Some(RawItem::GroupRef {
            id: "wasabi.standardframe.nostatusbar".into(),
            x,
            y,
            geom,
            visible: true,
        }),
        "group" => {
            let id = attr_id(attrs, "id")?;
            let visible = !attrs.get("visible").is_some_and(|v| v.trim() == "0");
            Some(RawItem::GroupRef {
                id,
                x,
                y,
                geom,
                visible,
            })
        }
        "layer" => {
            // Skip window cutout region masks (sysregion="-2") and LCD popup overlays.
            if attrs.get("sysregion").is_some_and(|v| v.trim() == "-2") {
                return None;
            }
            let id = attr_id(attrs, "id").unwrap_or_default();
            if id.contains("popup") {
                return None;
            }
            let image = attr_id(attrs, "image")?;
            if id == "eq0" {
                return Some(RawItem::Node(
                    WalNode::EqBar {
                        x,
                        y,
                        w: attr_u32(attrs, "w"),
                        h: attr_u32(attrs, "h"),
                        image,
                        band: None,
                    },
                    geom,
                ));
            }
            if let Some(n) = id
                .strip_prefix("eq")
                .and_then(|s| s.parse::<usize>().ok())
                .filter(|&n| (1..=10).contains(&n))
            {
                return Some(RawItem::Node(
                    WalNode::EqBar {
                        x,
                        y,
                        w: attr_u32(attrs, "w"),
                        h: attr_u32(attrs, "h"),
                        image,
                        band: Some(n - 1),
                    },
                    geom,
                ));
            }
            Some(RawItem::Node(
                WalNode::Layer {
                    x,
                    y,
                    w: attr_u32(attrs, "w"),
                    h: attr_u32(attrs, "h"),
                    image,
                },
                geom,
            ))
        }
        "animatedlayer" => {
            let image = attr_id(attrs, "image")?;
            let w = attr_u32(attrs, "w").unwrap_or(0);
            let h = attr_u32(attrs, "h").unwrap_or(0);
            let autoplay = attrs.get("autoplay").is_some_and(|v| v.trim() == "1");
            let speed_ms = attr_u32(attrs, "speed").unwrap_or(100).max(20);
            let id = attr_id(attrs, "id").unwrap_or_default();
            Some(RawItem::Node(
                WalNode::AnimatedLayer {
                    x,
                    y,
                    w,
                    h,
                    image,
                    autoplay,
                    speed_ms,
                    id,
                },
                geom,
            ))
        }
        "button" | "togglebutton" => {
            let id = attr_id(attrs, "id").unwrap_or_default();
            let action = attrs
                .get("action")
                .map(|s| s.trim().to_ascii_uppercase())
                .unwrap_or_default();
            let param = attrs.get("param").cloned().unwrap_or_default();
            let image = attr_id(attrs, "image");
            let hover_image = attr_id(attrs, "hoverimage");
            let down_image = attr_id(attrs, "downimage");
            let active_image = attr_id(attrs, "activeimage");
            let tooltip = attrs.get("tooltip").cloned().unwrap_or_default();
            Some(RawItem::Node(
                WalNode::Button {
                    id,
                    x,
                    y,
                    w: attr_u32(attrs, "w"),
                    h: attr_u32(attrs, "h"),
                    action,
                    param,
                    image,
                    hover_image,
                    down_image,
                    active_image,
                    tooltip,
                    toggle: tag == "togglebutton",
                },
                geom,
            ))
        }
        "slider" => {
            let id = attr_id(attrs, "id").unwrap_or_default();
            let action = attrs
                .get("action")
                .map(|s| s.trim().to_ascii_uppercase())
                .unwrap_or_default();
            let param = attrs.get("param").cloned().unwrap_or_default();
            let w = attr_u32(attrs, "w").unwrap_or(60);
            let h = attr_u32(attrs, "h").unwrap_or(12);
            let vertical = attrs
                .get("orientation")
                .is_some_and(|v| v.eq_ignore_ascii_case("vertical"))
                || h > w * 2;
            Some(RawItem::Node(
                WalNode::Slider {
                    id,
                    x,
                    y,
                    w,
                    h,
                    action,
                    param,
                    thumb: attr_id(attrs, "thumb"),
                    hover_thumb: attr_id(attrs, "hoverthumb"),
                    down_thumb: attr_id(attrs, "downthumb"),
                    vertical,
                },
                geom,
            ))
        }
        "text" => {
            let display = attrs
                .get("display")
                .map(|s| s.trim().to_ascii_lowercase())
                .unwrap_or_default();
            let default_text = attrs
                .get("default")
                .map(|s| s.trim().to_ascii_lowercase())
                .unwrap_or_default();
            let id = attr_id(attrs, "id").unwrap_or_default();
            let w = attr_u32(attrs, "w").unwrap_or(0);
            let h = attr_u32(attrs, "h").unwrap_or(0);
            if w == 0 && !geom.relatw {
                return None;
            }
            if h == 0 && !geom.relath {
                return None;
            }
            let effective_display = if !display.is_empty() {
                display
            } else if default_text.contains("componentname") || id.contains("titlebar") {
                "componentname".into()
            } else if id.contains("bitrate") {
                "songbitrate".into()
            } else if id.contains("freq") || id.contains("sample") {
                "songsamplerate".into()
            } else {
                String::new()
            };
            if effective_display.is_empty() {
                return None;
            }
            let color = parse_rgb(attrs.get("color"), [220, 220, 220]);
            let font_size = attrs
                .get("fontsize")
                .and_then(|v| v.trim().parse::<f32>().ok())
                .unwrap_or(12.0)
                .clamp(8.0, 28.0);
            let align = match attrs
                .get("align")
                .map(|s| s.trim().to_ascii_lowercase())
                .as_deref()
            {
                Some("center") => TextAlign::Center,
                Some("right") => TextAlign::Right,
                _ => TextAlign::Left,
            };
            let ticker = attrs.get("ticker").is_some_and(|v| v.trim() == "1");
            Some(RawItem::Node(
                WalNode::Text {
                    x,
                    y,
                    w,
                    h,
                    display: effective_display,
                    font: attr_id(attrs, "font"),
                    color,
                    font_size,
                    align,
                    ticker,
                },
                geom,
            ))
        }
        "vis" => {
            let w = attr_u32(attrs, "w").unwrap_or(72);
            let h = attr_u32(attrs, "h").unwrap_or(20);
            let band_color = parse_rgb(attrs.get("colorband1"), [0x1e, 0xd7, 0x60]);
            let peak_color = parse_rgb(attrs.get("colorbandpeak"), band_color);
            Some(RawItem::Node(
                WalNode::Vis {
                    x,
                    y,
                    w,
                    h,
                    band_color,
                    peak_color,
                },
                geom,
            ))
        }
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn flatten_items(
    items: &[RawItem],
    ox: i32,
    oy: i32,
    pw: i32,
    ph: i32,
    resolve_relative: bool,
    skip_eq_groups: bool,
    groupdefs: &HashMap<String, RawGroup>,
    stack: &mut HashSet<String>,
    out: &mut Vec<WalNode>,
    content_rect: &mut Option<(i32, i32, u32, u32)>,
) {
    for item in items {
        if out.len() >= MAX_NODES {
            return;
        }
        match item {
            RawItem::GroupRef {
                id,
                x,
                y,
                geom,
                visible,
            } => {
                if !*visible || stack.len() >= MAX_GROUP_DEPTH || !stack.insert(id.clone()) {
                    continue;
                }
                // Skip tucked-away EQ drawers only when flattening the main deck.
                if skip_eq_groups && (id.ends_with(".eq") || id == "eq" || id.contains("equalizer"))
                {
                    stack.remove(id);
                    continue;
                }
                if let Some(group) = groupdefs.get(id) {
                    let gx = ox
                        + if resolve_relative && geom.relatx {
                            pw + *x
                        } else {
                            *x
                        };
                    let gy = oy
                        + if resolve_relative && geom.relaty {
                            ph + *y
                        } else {
                            *y
                        };
                    let gw = if resolve_relative && geom.relatw {
                        (pw + geom.raw_w.unwrap_or(0)).max(0)
                    } else {
                        geom.raw_w
                            .filter(|&v| v > 0)
                            .or_else(|| group.w.map(|v| v as i32))
                            .unwrap_or(pw)
                    };
                    let gh = if resolve_relative && geom.relath {
                        (ph + geom.raw_h.unwrap_or(0)).max(0)
                    } else {
                        geom.raw_h
                            .filter(|&v| v > 0)
                            .or_else(|| group.h.map(|v| v as i32))
                            .unwrap_or(ph)
                    };
                    if resolve_relative
                        && let Some(spec) = group.content_spec
                        && gw > 0
                        && gh > 0
                    {
                        let cx = gx + if spec.relatx { gw + spec.x } else { spec.x };
                        let cy = gy + if spec.relaty { gh + spec.y } else { spec.y };
                        let cw = if spec.relatw { gw + spec.w } else { spec.w }.max(0) as u32;
                        let ch = if spec.relath { gh + spec.h } else { spec.h }.max(0) as u32;
                        if cw > 24 && ch > 24 {
                            *content_rect = Some((cx, cy, cw, ch));
                        }
                    }
                    if let Some(bg) = &group.background {
                        out.push(WalNode::Layer {
                            x: gx,
                            y: gy,
                            w: if resolve_relative && gw > 0 {
                                Some(gw as u32)
                            } else {
                                group.w
                            },
                            h: if resolve_relative && gh > 0 {
                                Some(gh as u32)
                            } else {
                                group.h
                            },
                            image: bg.clone(),
                        });
                    }
                    flatten_items(
                        &group.items,
                        gx,
                        gy,
                        gw,
                        gh,
                        resolve_relative,
                        skip_eq_groups,
                        groupdefs,
                        stack,
                        out,
                        content_rect,
                    );
                }
                stack.remove(id);
            }
            RawItem::Node(node, geom) => {
                // Skip explicitly zero-sized non-relative layers (e.g. `cfg.bg` with h="0").
                if resolve_relative
                    && ((geom.raw_w == Some(0) && !geom.relatw)
                        || (geom.raw_h == Some(0) && !geom.relath))
                {
                    continue;
                }
                let mut shifted = node.clone();
                let dx = if resolve_relative && geom.relatx {
                    ox.saturating_add(pw)
                } else {
                    ox
                };
                let dy = if resolve_relative && geom.relaty {
                    oy.saturating_add(ph)
                } else {
                    oy
                };
                match &mut shifted {
                    WalNode::Layer { x, y, w, h, .. }
                    | WalNode::Button { x, y, w, h, .. }
                    | WalNode::EqBar { x, y, w, h, .. } => {
                        *x = x.saturating_add(dx);
                        *y = y.saturating_add(dy);
                        if resolve_relative && geom.relatw {
                            let max_w = ox.saturating_add(pw).saturating_sub(*x).max(0);
                            let rw = pw.saturating_add(geom.raw_w.unwrap_or(0)).clamp(0, max_w);
                            *w = Some(rw as u32);
                        }
                        if resolve_relative && geom.relath {
                            let max_h = oy.saturating_add(ph).saturating_sub(*y).max(0);
                            let rh = ph.saturating_add(geom.raw_h.unwrap_or(0)).clamp(0, max_h);
                            *h = Some(rh as u32);
                        }
                    }
                    WalNode::Text { x, y, w, h, .. }
                    | WalNode::AnimatedLayer { x, y, w, h, .. }
                    | WalNode::Slider { x, y, w, h, .. }
                    | WalNode::Vis { x, y, w, h, .. } => {
                        *x = x.saturating_add(dx);
                        *y = y.saturating_add(dy);
                        if resolve_relative && geom.relatw {
                            *w = pw.saturating_add(geom.raw_w.unwrap_or(0)).max(0) as u32;
                        }
                        if resolve_relative && geom.relath {
                            *h = ph.saturating_add(geom.raw_h.unwrap_or(0)).max(0) as u32;
                        }
                    }
                }
                out.push(shifted);
            }
        }
    }
}

fn build_equalizer(
    state: &ParseState,
    bitmaps: &HashMap<String, Arc<Bitmap>>,
) -> Option<WalEqualizer> {
    // 1. Prefer a dedicated EQ container layout (e.g. `<container id="egaliseur">` or `"equalizer"`).
    let eq_layout = state
        .layouts
        .iter()
        .find(|l| {
            let c = l.container_id.as_str();
            (c == "eq" || c == "equalizer" || c == "egaliseur") && l.id == "normal"
        })
        .or_else(|| {
            state.layouts.iter().find(|l| {
                let c = l.container_id.as_str();
                (c == "eq" || c == "equalizer" || c == "egaliseur") && !l.id.contains("shade")
            })
        });

    let mut nodes = Vec::new();
    let mut ignored_content = None;
    let mut stack = HashSet::new();
    let mut width;
    let mut height;

    if let Some(layout) = eq_layout {
        width = layout.w.unwrap_or(0);
        height = layout.h.unwrap_or(0);
        if let Some(bg) = &layout.background {
            if let Some(bmp) = bitmaps.get(bg) {
                if width == 0 {
                    width = bmp.width;
                }
                if height == 0 {
                    height = bmp.height;
                }
            }
            nodes.push(WalNode::Layer {
                x: 0,
                y: 0,
                w: layout.w,
                h: layout.h,
                image: bg.clone(),
            });
        }
        flatten_items(
            &layout.items,
            0,
            0,
            width as i32,
            height as i32,
            width > 0 && height > 0,
            false,
            &state.groupdefs,
            &mut stack,
            &mut nodes,
            &mut ignored_content,
        );
    } else {
        // 2. Otherwise use a docked EQ drawer groupdef (e.g. `player.normal.eq`, `player.eq`).
        let group_id = ["player.normal.eq", "player.eq", "equalizer", "eq"]
            .into_iter()
            .find(|id| state.groupdefs.contains_key(*id))
            .map(str::to_string)
            .or_else(|| {
                state
                    .groupdefs
                    .keys()
                    .find(|id| id.ends_with(".eq") && !id.contains("shade"))
                    .cloned()
            })?;
        let group = state.groupdefs.get(&group_id)?;
        width = group.w.unwrap_or(0);
        height = group.h.unwrap_or(0);
        if let Some(bg) = &group.background {
            if let Some(bmp) = bitmaps.get(bg) {
                if width == 0 {
                    width = bmp.width;
                }
                if height == 0 {
                    height = bmp.height;
                }
            }
            nodes.push(WalNode::Layer {
                x: 0,
                y: 0,
                w: group.w,
                h: group.h,
                image: bg.clone(),
            });
        }
        flatten_items(
            &group.items,
            0,
            0,
            width as i32,
            height as i32,
            width > 0 && height > 0,
            false,
            &state.groupdefs,
            &mut stack,
            &mut nodes,
            &mut ignored_content,
        );
    }

    if width == 0 || height == 0 {
        for node in &nodes {
            let (nx, ny, nw, nh) = node_bounds(node, bitmaps);
            if nx >= 0 && ny >= 0 && nx < 1600 && ny < 1200 {
                width = width.max(nx as u32 + nw);
                height = height.max(ny as u32 + nh);
            }
        }
    }
    if width == 0 || height == 0 {
        return None;
    }
    width = width.min(1600);
    height = height.min(600);

    nodes.retain(|node| {
        let (nx, ny, nw, nh) = node_bounds(node, bitmaps);
        nw > 0
            && nh > 0
            && nx < width as i32
            && ny < height as i32
            && nx + nw as i32 > 0
            && ny + nh as i32 > 0
    });
    if nodes.is_empty() {
        return None;
    }

    Some(WalEqualizer {
        width,
        height,
        nodes,
    })
}

fn build_playlist(
    state: &ParseState,
    bitmaps: &HashMap<String, Arc<Bitmap>>,
    deck_width: u32,
) -> Option<WalPlaylist> {
    let pledit_layout = state
        .layouts
        .iter()
        .find(|l| l.container_id == "pledit" && (l.id == "normal" || l.id == "plnormal"))
        .or_else(|| {
            state
                .layouts
                .iter()
                .find(|l| l.container_id == "pledit" && !l.id.contains("shade"))
        });

    let frame_fallback_id = [
        "wasabi.standardframe.statusbar",
        "wasabi.standardframe.nostatusbar",
        "wasabi.frame.layout",
        "studio.standardframe",
    ]
    .into_iter()
    .find(|id| state.groupdefs.contains_key(*id));

    if pledit_layout.is_none() && frame_fallback_id.is_none() {
        return None;
    }

    let pl_w = pledit_layout
        .and_then(|l| l.min_w)
        .unwrap_or(deck_width)
        .max(deck_width)
        .clamp(275, 1600);
    let pl_h = pledit_layout
        .and_then(|l| l.default_h.or(l.min_h))
        .unwrap_or(230)
        .clamp(192, 320);

    let mut nodes = Vec::new();
    let mut content_rect: Option<(i32, i32, u32, u32)> = None;
    let mut stack = HashSet::new();

    if let Some(layout) = pledit_layout {
        if let Some(bg) = &layout.background {
            nodes.push(WalNode::Layer {
                x: 0,
                y: 0,
                w: Some(pl_w),
                h: Some(pl_h),
                image: bg.clone(),
            });
        }
        flatten_items(
            &layout.items,
            0,
            0,
            pl_w as i32,
            pl_h as i32,
            true,
            true,
            &state.groupdefs,
            &mut stack,
            &mut nodes,
            &mut content_rect,
        );
    } else if let Some(frame_id) = frame_fallback_id {
        let synthetic = [RawItem::GroupRef {
            id: frame_id.to_string(),
            x: 0,
            y: 0,
            geom: RelGeom {
                relatx: false,
                relaty: false,
                relatw: true,
                relath: true,
                raw_w: Some(0),
                raw_h: Some(0),
            },
            visible: true,
        }];
        flatten_items(
            &synthetic,
            0,
            0,
            pl_w as i32,
            pl_h as i32,
            true,
            true,
            &state.groupdefs,
            &mut stack,
            &mut nodes,
            &mut content_rect,
        );
    }

    nodes.retain(|node| {
        let (nx, ny, nw, nh) = node_bounds(node, bitmaps);
        nw > 0
            && nh > 0
            && nx < pl_w as i32
            && ny < pl_h as i32
            && nx + nw as i32 > 0
            && ny + nh as i32 > 0
    });

    if nodes.is_empty() {
        return None;
    }

    let content =
        content_rect.unwrap_or((16, 36, pl_w.saturating_sub(32), pl_h.saturating_sub(68)));

    let bg = state
        .colors
        .get("wasabi.list.background")
        .or_else(|| state.colors.get("pledit.background"))
        .copied()
        .unwrap_or([0, 0, 0]);
    let text = state
        .colors
        .get("pledit.text")
        .or_else(|| state.colors.get("wasabi.list.text"))
        .or_else(|| state.colors.get("studio.list.text"))
        .copied()
        .unwrap_or([0x85, 0xc0, 0x62]);
    let current = state
        .colors
        .get("pledit.text.current")
        .or_else(|| state.colors.get("wasabi.list.text.current"))
        .or_else(|| state.colors.get("wasabi.list.text.selected"))
        .copied()
        .unwrap_or([255, 255, 255]);
    let selected_bg = state
        .colors
        .get("wasabi.list.text.selected.background")
        .or_else(|| state.colors.get("studio.list.item.selected"))
        .copied()
        .unwrap_or([0x18, 0x30, 0x58]);
    let selected_text = state
        .colors
        .get("wasabi.list.text.selected")
        .or_else(|| state.colors.get("studio.list.item.selected.fg"))
        .copied()
        .unwrap_or(current);

    Some(WalPlaylist {
        width: pl_w,
        height: pl_h,
        nodes,
        content,
        colors: WalListColors {
            bg,
            text,
            current,
            selected_bg,
            selected_text,
        },
    })
}

fn node_bounds(node: &WalNode, bitmaps: &HashMap<String, Arc<Bitmap>>) -> (i32, i32, u32, u32) {
    match node {
        WalNode::Layer { x, y, w, h, image }
        | WalNode::EqBar {
            x, y, w, h, image, ..
        } => {
            let bmp = bitmaps.get(image);
            let bw = w.unwrap_or_else(|| bmp.map_or(0, |b| b.width));
            let bh = h.unwrap_or_else(|| bmp.map_or(0, |b| b.height));
            (*x, *y, bw, bh)
        }
        WalNode::AnimatedLayer {
            x, y, w, h, image, ..
        } => {
            let bmp = bitmaps.get(image);
            let bw = if *w > 0 {
                *w
            } else {
                bmp.map_or(0, |b| b.width)
            };
            let bh = if *h > 0 {
                *h
            } else {
                bmp.map_or(0, |b| b.height)
            };
            (*x, *y, bw, bh)
        }
        WalNode::Button {
            x, y, w, h, image, ..
        } => {
            let bmp = image.as_ref().and_then(|id| bitmaps.get(id));
            let bw = w.unwrap_or_else(|| bmp.map_or(16, |b| b.width));
            let bh = h.unwrap_or_else(|| bmp.map_or(16, |b| b.height));
            (*x, *y, bw, bh)
        }
        WalNode::Slider { x, y, w, h, .. }
        | WalNode::Text { x, y, w, h, .. }
        | WalNode::Vis { x, y, w, h, .. } => (*x, *y, *w, *h),
    }
}

fn fold_accented_latin(c: char) -> Option<char> {
    Some(match c {
        'ğ' => 'g',
        'Ğ' => 'G',
        'ş' => 's',
        'Ş' => 'S',
        'ı' | 'î' | 'í' | 'ì' | 'ï' => 'i',
        'İ' | 'Î' | 'Í' | 'Ì' | 'Ï' => 'I',
        'ö' | 'ô' | 'ó' | 'ò' | 'õ' | 'ø' => 'o',
        'Ö' | 'Ô' | 'Ó' | 'Ò' | 'Õ' | 'Ø' => 'O',
        'ü' | 'û' | 'ú' | 'ù' => 'u',
        'Ü' | 'Û' | 'Ú' | 'Ù' => 'U',
        'ç' => 'c',
        'Ç' => 'C',
        'â' | 'á' | 'à' | 'ä' | 'ã' | 'å' => 'a',
        'Â' | 'Á' | 'À' | 'Ä' | 'Ã' | 'Å' => 'A',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'É' | 'È' | 'Ê' | 'Ë' => 'E',
        'ñ' => 'n',
        'Ñ' => 'N',
        'ý' | 'ÿ' => 'y',
        'Ý' => 'Y',
        '\u{2018}' | '\u{2019}' => '\'',
        '\u{201c}' | '\u{201d}' => '"',
        '\u{2013}' | '\u{2014}' | '\u{2212}' => '-',
        _ => return None,
    })
}

fn read_be_u16(data: &[u8], off: usize) -> Option<u16> {
    Some(u16::from_be_bytes([*data.get(off)?, *data.get(off + 1)?]))
}

fn read_be_u32(data: &[u8], off: usize) -> Option<u32> {
    Some(u32::from_be_bytes([
        *data.get(off)?,
        *data.get(off + 1)?,
        *data.get(off + 2)?,
        *data.get(off + 3)?,
    ]))
}

/// Scans an OpenType/TrueType font's `cmap` (formats 4 and 12) for non-ASCII
/// Latin/punctuation characters that map to a non-`.notdef` glyph.
fn parse_cmap_latin_coverage(data: &[u8]) -> HashSet<char> {
    let mut covered = HashSet::new();
    let Some(num_tables) = read_be_u16(data, 4) else {
        return covered;
    };
    let mut cmap_off = None;
    for i in 0..usize::from(num_tables) {
        let rec = 12 + i * 16;
        if data.get(rec..rec + 4) == Some(b"cmap") {
            cmap_off = read_be_u32(data, rec + 8).map(|v| v as usize);
            break;
        }
    }
    let Some(cmap_off) = cmap_off else {
        return covered;
    };
    let Some(num_sub) = read_be_u16(data, cmap_off + 2) else {
        return covered;
    };

    const CANDIDATES: &[char] = &[
        'ğ', 'Ğ', 'ş', 'Ş', 'ı', 'İ', 'ö', 'Ö', 'ü', 'Ü', 'ç', 'Ç', 'â', 'Â', 'á', 'Á', 'à', 'À',
        'ä', 'Ä', 'ã', 'Ã', 'å', 'Å', 'é', 'É', 'è', 'È', 'ê', 'Ê', 'ë', 'Ë', 'î', 'Î', 'í', 'Í',
        'ì', 'Ì', 'ï', 'Ï', 'ô', 'Ô', 'ó', 'Ó', 'ò', 'Ò', 'õ', 'Õ', 'ø', 'Ø', 'û', 'Û', 'ú', 'Ú',
        'ù', 'Ù', 'ñ', 'Ñ', 'ý', 'Ý', 'ÿ', '\u{2018}', '\u{2019}', '\u{201c}', '\u{201d}',
        '\u{2013}', '\u{2014}', '\u{2212}',
    ];

    for i in 0..usize::from(num_sub) {
        let rec = cmap_off + 4 + i * 8;
        let Some(sub_rel) = read_be_u32(data, rec + 4) else {
            continue;
        };
        let off = cmap_off + sub_rel as usize;
        let Some(fmt) = read_be_u16(data, off) else {
            continue;
        };
        if fmt == 4 {
            let Some(seg_x2) = read_be_u16(data, off + 6) else {
                continue;
            };
            let seg_count = usize::from(seg_x2 / 2);
            let end_base = off + 14;
            let start_base = end_base + 2 * seg_count + 2;
            let delta_base = start_base + 2 * seg_count;
            let range_base = delta_base + 2 * seg_count;
            for &ch in CANDIDATES {
                let code = ch as u32;
                if code > 0xFFFE {
                    continue;
                }
                let code16 = code as u16;
                for s in 0..seg_count {
                    let (Some(end_c), Some(start_c)) = (
                        read_be_u16(data, end_base + s * 2),
                        read_be_u16(data, start_base + s * 2),
                    ) else {
                        break;
                    };
                    if code16 < start_c || code16 > end_c || end_c == 0xFFFF {
                        continue;
                    }
                    let (Some(delta), Some(range_off)) = (
                        read_be_u16(data, delta_base + s * 2),
                        read_be_u16(data, range_base + s * 2),
                    ) else {
                        break;
                    };
                    let gid = if range_off == 0 {
                        code16.wrapping_add(delta)
                    } else {
                        let idx_pos = range_base
                            + s * 2
                            + usize::from(range_off)
                            + usize::from(code16 - start_c) * 2;
                        match read_be_u16(data, idx_pos) {
                            Some(0) | None => 0,
                            Some(raw_gid) => raw_gid.wrapping_add(delta),
                        }
                    };
                    if gid != 0 {
                        covered.insert(ch);
                    }
                    break;
                }
            }
        } else if fmt == 12 {
            let Some(num_groups) = read_be_u32(data, off + 12) else {
                continue;
            };
            let max_groups = data.len().saturating_sub(off + 16) / 12;
            let count = (num_groups as usize).min(max_groups).min(65_536);
            for g in 0..count {
                let g_off = off + 16 + g * 12;
                let (Some(start_c), Some(end_c), Some(start_gid)) = (
                    read_be_u32(data, g_off),
                    read_be_u32(data, g_off + 4),
                    read_be_u32(data, g_off + 8),
                ) else {
                    break;
                };
                for &ch in CANDIDATES {
                    let code = ch as u32;
                    if code >= start_c
                        && code <= end_c
                        && start_gid
                            .checked_add(code - start_c)
                            .is_some_and(|gid| gid != 0)
                    {
                        covered.insert(ch);
                    }
                }
            }
        }
    }
    covered
}

#[allow(clippy::too_many_arguments)]
fn blit(
    dst: &mut [u8],
    dst_w: u32,
    dst_h: u32,
    src: &Bitmap,
    dx: i32,
    dy: i32,
    dw: u32,
    dh: u32,
    sx0: u32,
    sy0: u32,
    sw: u32,
    sh: u32,
) {
    let copy_w = dw.min(sw).min(src.width.saturating_sub(sx0));
    let copy_h = dh.min(sh).min(src.height.saturating_sub(sy0));
    for row in 0..copy_h {
        let ty = dy + row as i32;
        if ty < 0 || ty >= dst_h as i32 {
            continue;
        }
        for col in 0..copy_w {
            let tx = dx + col as i32;
            if tx < 0 || tx >= dst_w as i32 {
                continue;
            }
            let si = 4 * ((sy0 + row) * src.width + (sx0 + col)) as usize;
            let sa = src.rgba[si + 3] as u32;
            if sa == 0 {
                continue;
            }
            let di = 4 * (ty as u32 * dst_w + tx as u32) as usize;
            if sa == 255 {
                dst[di..di + 4].copy_from_slice(&src.rgba[si..si + 4]);
            } else {
                let da = dst[di + 3] as u32;
                let inv = 255 - sa;
                let out_a = sa + (da * inv) / 255;
                if let Some(denom) = std::num::NonZeroU32::new(out_a) {
                    for c in 0..3 {
                        let s = src.rgba[si + c] as u32;
                        let d = dst[di + c] as u32;
                        dst[di + c] = ((s * sa + d * da * inv / 255) / denom.get()) as u8;
                    }
                    dst[di + 3] = out_a as u8;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tiny_png(width: u32, height: u32) -> Vec<u8> {
        let img =
            image::RgbaImage::from_pixel(width, height, image::Rgba([0x20, 0x80, 0xc0, 0xff]));
        let mut out = Vec::new();
        let mut cursor = std::io::Cursor::new(&mut out);
        img.write_to(&mut cursor, image::ImageFormat::Png).unwrap();
        out
    }

    #[test]
    fn normalize_and_detect_modern_skin() {
        assert_eq!(normalize_path(r".\xml\..\skin.xml"), "skin.xml");
        assert!(is_modern_skin(["skin.xml", "player/bg.png"].into_iter()));
        assert!(is_modern_skin(["MySkin/skin.xml"].into_iter()));
        assert!(!is_modern_skin(["main.bmp", "pledit.txt"].into_iter()));
        assert!(!is_modern_skin(["main.bmp", "noskin.xml"].into_iter()));
        assert!(WalFont::from_bytes(Arc::from(&[][..])).is_none());
    }

    #[test]
    fn parses_main_eq_playlist_and_filters_masks() {
        let skin_xml = r#"
<WinampAbstractionLayer version="1.3">
  <include file="xml/elements.xml"/>
  <include file="xml/player.xml"/>
</WinampAbstractionLayer>
"#;
        let elements_xml = r#"
<elements>
  <bitmap id="player.bg" file="player/bg.png"/>
  <bitmap id="player.knob" file="player/knob.png"/>
  <bitmap id="player.popup" file="player/popup.png"/>
  <bitmap id="eq.bg" file="eq/bg.png"/>
  <bitmap id="eq.bar" file="eq/bar.png"/>
  <bitmap id="pl.top" file="pl/top.png"/>
  <bitmap id="pl.mask" file="pl/mask.png"/>
  <color id="wasabi.list.background" value="10,12,14"/>
  <color id="wasabi.list.text" value="133,192,98"/>
  <color id="wasabi.list.text.current" value="103,154,197"/>
</elements>
"#;
        let player_xml = r#"
<groupdef id="player.normal.eq" background="eq.bg">
  <layer id="eq0" x="10" y="10" image="eq.bar"/>
  <layer id="eq1" x="24" y="10" image="eq.bar"/>
</groupdef>
<groupdef id="wasabi.frame.layout">
  <layer id="top" x="0" y="0" w="0" relatw="1" image="pl.top"/>
  <layer id="region.tl" x="0" y="0" image="pl.mask" sysregion="-2"/>
  <text id="window.titlebar.title" x="10" y="4" w="-20" relatw="1" h="14" default=":componentname"/>
</groupdef>
<groupdef id="wasabi.standardframe.statusbar">
  <group id="wasabi.frame.layout" x="0" y="0" w="0" h="0" relatw="1" relath="1"/>
  <script file="scripts/standardframe.maki" param="12,24,-24,-40,0,0,1,1"/>
</groupdef>
<container id="main">
  <layout id="normal" background="player.bg">
    <group id="player.normal.eq" x="0" y="0"/>
    <layer id="volumeaniminfo" x="10" y="10" image="player.knob"/>
    <AnimatedLayer id="volumeanim" x="10" y="10" w="20" h="20" image="player.knob"/>
    <layer id="popup" x="50" y="15" image="player.popup"/>
    <text id="title" x="40" y="8" w="120" h="14" display="songname" color="133,192,98"/>
  </layout>
</container>
"#;
        let mut files = HashMap::new();
        files.insert("skin.xml".into(), skin_xml.as_bytes().to_vec());
        files.insert("xml/elements.xml".into(), elements_xml.as_bytes().to_vec());
        files.insert("xml/player.xml".into(), player_xml.as_bytes().to_vec());
        files.insert("player/bg.png".into(), tiny_png(300, 100));
        files.insert("player/knob.png".into(), tiny_png(20, 80));
        files.insert("player/popup.png".into(), tiny_png(40, 20));
        files.insert("eq/bg.png".into(), tiny_png(280, 70));
        files.insert("eq/bar.png".into(), tiny_png(8, 40));
        files.insert("pl/top.png".into(), tiny_png(32, 20));
        files.insert("pl/mask.png".into(), tiny_png(16, 16));

        let wal = Wal::parse(&files).expect("wal should parse");
        assert_eq!((wal.width, wal.height), (300, 100));
        assert!(
            !wal.nodes
                .iter()
                .any(|n| matches!(n, WalNode::Layer { image, .. } if image == "player.knob" || image == "player.popup"))
        );
        assert!(matches!(wal.nodes.last(), Some(WalNode::Text { .. })));

        let eq = wal.equalizer.as_ref().expect("equalizer should be parsed");
        assert_eq!((eq.width, eq.height), (280, 70));
        assert!(
            eq.nodes
                .iter()
                .any(|n| matches!(n, WalNode::EqBar { band: None, .. }))
        );
        assert!(
            eq.nodes
                .iter()
                .any(|n| matches!(n, WalNode::EqBar { band: Some(0), .. }))
        );

        let pl = wal.playlist.as_ref().expect("playlist should be parsed");
        assert_eq!(pl.width, 300);
        assert_eq!(pl.content, (12, 24, 276, pl.height - 40));
        assert_eq!(pl.colors.bg, [10, 12, 14]);
        assert_eq!(pl.colors.text, [133, 192, 98]);
        assert_eq!(pl.colors.current, [103, 154, 197]);
        assert!(
            !pl.nodes
                .iter()
                .any(|n| matches!(n, WalNode::Layer { image, .. } if image == "pl.mask"))
        );
    }

    #[test]
    fn folds_only_uncovered_accented_latin_letters() {
        let mut covered = HashSet::new();
        covered.insert('ö');
        covered.insert('ü');
        let font = WalFont {
            bytes: Arc::from(&[][..]),
            covered_latin: covered,
        };
        assert_eq!(font.prepare_text("Şarkı Gözü Çığ"), "Sarki Gözü Cig");
        // Non-Latin scripts stay intact for Proportional fallback.
        assert_eq!(font.prepare_text("東京"), "東京");
    }

    #[test]
    fn collects_nested_layout_includes_resolves_relative_main_deck_and_caps_depth() {
        let mut files = HashMap::new();
        // Build a chain deeper than MAX_INCLUDE_DEPTH to verify we never overflow the stack.
        let mut skin_xml = String::from(
            r#"<WinampAbstractionLayer version="1.3">
  <elements>
    <bitmap id="bg" file="bg.png"/>
    <bitmap id="btn" file="btn.png"/>
  </elements>
  <include file="chain_0.xml"/>
  <container id="main">
    <layout id="normal" background="bg">
      <include file="controls.xml"/>
    </layout>
  </container>
</WinampAbstractionLayer>"#,
        );
        files.insert("skin.xml".into(), skin_xml.split_off(0).into_bytes());
        for i in 0..32 {
            let next = format!(r#"<include file="chain_{}.xml"/>"#, i + 1);
            files.insert(format!("chain_{i}.xml"), next.into_bytes());
        }
        files.insert(
            "controls.xml".into(),
            br#"<button id="close" action="CLOSE" x="-20" y="4" relatx="1" image="btn"/>
<text id="title" x="10" y="4" w="-40" h="14" relatw="1" display="songname"/>"#
                .to_vec(),
        );
        files.insert("bg.png".into(), tiny_png(300, 100));
        files.insert("btn.png".into(), tiny_png(16, 16));

        let wal = Wal::parse(&files).expect("wal should parse with deep include chain");
        assert_eq!((wal.width, wal.height), (300, 100));
        // Included button resolved `x="-20" relatx="1"` against 300 -> x = 280.
        assert!(
            wal.nodes
                .iter()
                .any(|n| matches!(n, WalNode::Button { id, x: 280, .. } if id == "close"))
        );
        // Included text resolved `w="-40" relatw="1"` against 300 -> w = 260.
        assert!(
            wal.nodes
                .iter()
                .any(|n| matches!(n, WalNode::Text { w: 260, .. }))
        );
    }
}
