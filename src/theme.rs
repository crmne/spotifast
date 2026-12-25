//! Woofer's visual language: palette, typography, icons, base widgets.
//!
//! Figtree carries the interface with real weights (egui's `strong()` only
//! brightens), display sizes set tight, and one Phosphor icon vocabulary —
//! bold outlines, filled when active — replaces Unicode lookalikes.
//! Everything colour-related goes through a [`Palette`] so light and dark
//! stay coherent.

use egui::{Color32, CornerRadius, Response, Sense, Stroke, Vec2};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub dark: bool,
    pub window: Color32,
    pub surface: Color32,
    pub surface_hover: Color32,
    pub surface_active: Color32,
    pub outline: Color32,
    pub text: Color32,
    pub secondary: Color32,
    pub dim: Color32,
    pub accent: Color32,
    pub accent_hover: Color32,
    pub on_accent: Color32,
    pub danger: Color32,
    pub warning: Color32,
    pub overlay: Color32,
    pub shadow: Color32,
}

impl Palette {
    pub fn dark() -> Self {
        Self {
            dark: true,
            window: Color32::from_rgb(0x14, 0x15, 0x16),
            surface: Color32::from_white_alpha(16),
            surface_hover: Color32::from_white_alpha(27),
            surface_active: Color32::from_white_alpha(40),
            outline: Color32::from_white_alpha(24),
            text: Color32::from_rgb(0xf5, 0xf5, 0xf7),
            secondary: Color32::from_white_alpha(182),
            dim: Color32::from_white_alpha(140),
            accent: SIGNATURE,
            accent_hover: SIGNATURE_HOVER,
            on_accent: Color32::from_rgb(0x07, 0x1c, 0x13),
            danger: Color32::from_rgb(0xff, 0x6b, 0x81),
            warning: Color32::from_rgb(0xf2, 0xc2, 0x6b),
            overlay: Color32::from_rgb(0x24, 0x26, 0x28),
            shadow: Color32::from_black_alpha(150),
        }
    }

    pub fn light() -> Self {
        Self {
            dark: false,
            window: Color32::from_rgb(0xfa, 0xfb, 0xfa),
            surface: Color32::from_black_alpha(12),
            surface_hover: Color32::from_black_alpha(20),
            surface_active: Color32::from_black_alpha(30),
            outline: Color32::from_black_alpha(22),
            text: Color32::from_rgb(0x16, 0x16, 0x1d),
            secondary: Color32::from_black_alpha(168),
            dim: Color32::from_black_alpha(138),
            accent: SIGNATURE_LIGHT,
            accent_hover: SIGNATURE_LIGHT_HOVER,
            on_accent: Color32::WHITE,
            danger: Color32::from_rgb(0xd1, 0x2f, 0x4c),
            warning: Color32::from_rgb(0xa8, 0x6e, 0x0c),
            overlay: Color32::from_rgb(0xff, 0xff, 0xff),
            shadow: Color32::from_black_alpha(40),
        }
    }

    pub fn rim(&self) -> Color32 {
        self.outline
    }

    /// The ink that reads on a control filled with `text`: the primary
    /// buttons are ink-filled, so they sit well on any record's colour.
    pub fn on_text(&self) -> Color32 {
        if self.dark {
            // the page's own darkest shade, not black.
            self.on_accent
        } else {
            Color32::WHITE
        }
    }

    /// `text`, a step quieter, for the hover of an ink-filled control.
    pub fn text_hover(&self) -> Color32 {
        self.text.lerp_to_gamma(self.accent, 0.45)
    }

    /// The quietest line: between rows of a list, under a table's header.
    pub fn hairline(&self) -> Color32 {
        self.outline.gamma_multiply(0.7)
    }

    /// This palette set in one hue. The hue is all that is kept of the
    /// artwork: lightness comes from `depth`, so ink reads the same on
    /// every record, and a muted cover gives a muted page.
    pub fn toned(&self, hue: Color32, depth: Depth) -> Self {
        let [_, source, h] = to_oklch(hue);
        let vivid = (source / 0.07).min(1.0);
        let tone = |l: f32, c: f32| {
            let hue = if l < 0.6 { deepened(h) } else { h };
            oklch(l, c * vivid, hue)
        };
        let veil = |alpha: f32| {
            let ink = if self.dark {
                tone(0.88, 0.09)
            } else {
                tone(0.32, 0.10)
            };
            ink.gamma_multiply(alpha)
        };
        let (l, c) = match (self.dark, depth) {
            (true, Depth::Quiet) => (0.185, 0.018),
            (true, Depth::Room) => (0.305, 0.095),
            (true, Depth::Raised) => (0.385, 0.105),
            (false, Depth::Quiet) => (0.985, 0.006),
            (false, Depth::Room) => (0.915, 0.055),
            (false, Depth::Raised) => (0.945, 0.045),
        };
        // the quiet pages keep nearly neutral ink; rooms tint theirs.
        let ink = if matches!(depth, Depth::Quiet) {
            0.3
        } else {
            1.0
        };
        let (text, secondary, dim, accent, hover, on_accent, overlay) = if self.dark {
            (
                tone(0.975, 0.014),
                tone(0.835, 0.055 * ink),
                tone(0.785, 0.055 * ink),
                tone(0.86, 0.105),
                tone(0.92, 0.07),
                tone(0.25, 0.07),
                tone(l + 0.075, c * 1.02),
            )
        } else {
            (
                tone(0.24, 0.05),
                tone(0.42, 0.06 * ink),
                tone(0.485, 0.055 * ink),
                tone(0.45, 0.12),
                tone(0.38, 0.11),
                tone(0.985, 0.01),
                tone(0.99, 0.008),
            )
        };
        Self {
            window: tone(l, c),
            surface: veil(if self.dark { 0.075 } else { 0.06 }),
            surface_hover: veil(if self.dark { 0.13 } else { 0.10 }),
            surface_active: veil(if self.dark { 0.20 } else { 0.16 }),
            outline: veil(0.14),
            text,
            secondary,
            dim,
            accent,
            accent_hover: hover,
            on_accent,
            overlay,
            shadow: Color32::from_black_alpha(if self.dark { 110 } else { 36 }),
            ..*self
        }
    }

    /// The ink a print is drawn in: one step off its ground.
    pub fn print_ink(&self) -> Color32 {
        self.accent
            .gamma_multiply(if self.dark { 0.20 } else { 0.26 })
    }
}

/// How far forward a coloured surface stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Depth {
    /// a page with no colour of its own: a trace of what is playing.
    Quiet,
    /// a playlist, album, artist or podcast page.
    Room,
    /// what floats over either: the player, a card, a side sheet.
    Raised,
}

/// A colour from OKLCH, giving up chroma until it fits the screen.
pub fn oklch(l: f32, mut c: f32, h: f32) -> Color32 {
    loop {
        let (a, b) = (c * h.cos(), c * h.sin());
        let long = (l + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
        let medium = (l - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
        let short = (l - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
        let rgb = [
            4.076_741_7 * long - 3.307_711_6 * medium + 0.230_969_94 * short,
            -1.268_438 * long + 2.609_757_4 * medium - 0.341_319_4 * short,
            -0.004_196_086_3 * long - 0.703_418_6 * medium + 1.707_614_7 * short,
        ];
        if c < 0.004 || rgb.iter().all(|v| (-0.001..=1.001).contains(v)) {
            return Color32::from(egui::Rgba::from_rgb(
                rgb[0].clamp(0.0, 1.0),
                rgb[1].clamp(0.0, 1.0),
                rgb[2].clamp(0.0, 1.0),
            ));
        }
        c *= 0.94;
    }
}

/// The hue a colour keeps as it darkens. Deep yellow reads as olive, so
/// yellows lean to amber, the way pigment does.
fn deepened(hue: f32) -> f32 {
    let degrees = hue.to_degrees();
    let leaned = match degrees {
        60.0..110.0 => 60.0 + (degrees - 60.0) * 0.3,
        110.0..135.0 => 75.0 + (degrees - 110.0) * 2.4,
        _ => degrees,
    };
    leaned.to_radians()
}

/// Lightness, chroma, and hue (in radians) of a colour.
fn to_oklch(color: Color32) -> [f32; 3] {
    let rgb = egui::Rgba::from(color);
    let (r, g, b) = (rgb.r(), rgb.g(), rgb.b());
    let long = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let medium = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let short = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    let l = 0.210_454_26 * long + 0.793_617_8 * medium - 0.004_072_047 * short;
    let a = 1.977_998_5 * long - 2.428_592_2 * medium + 0.450_593_7 * short;
    let b = 0.025_904_037 * long + 0.782_771_77 * medium - 0.808_675_77 * short;
    [l, a.hypot(b), b.atan2(a)]
}

/// Eases a colour that arrives late, so artwork's hue washes in.
pub fn ease_color(ctx: &egui::Context, id: egui::Id, target: Color32) -> Color32 {
    let [r, g, b, _] = target.to_array();
    let ease = |channel: usize, value: u8| {
        ctx.animate_value_with_time(id.with(channel), f32::from(value), 0.4) as u8
    };
    Color32::from_rgb(ease(0, r), ease(1, g), ease(2, b))
}

pub const SIGNATURE: Color32 = Color32::from_rgb(0x54, 0xe5, 0x96);
const SIGNATURE_HOVER: Color32 = Color32::from_rgb(0x7e, 0xf4, 0xb0);
const SIGNATURE_LIGHT: Color32 = Color32::from_rgb(0x00, 0x77, 0x45);
const SIGNATURE_LIGHT_HOVER: Color32 = Color32::from_rgb(0x00, 0x60, 0x34);

/// The colours a collection is set in before, or without, its artwork's
/// own: chosen by name, so a playlist keeps its colour between visits.
const FIELDS: [Color32; 8] = [
    Color32::from_rgb(0x1f, 0x5f, 0xbf),
    Color32::from_rgb(0x7a, 0x2f, 0xa8),
    Color32::from_rgb(0xb8, 0x44, 0x1f),
    Color32::from_rgb(0x1f, 0x8a, 0x5c),
    Color32::from_rgb(0x1d, 0x80, 0x9a),
    Color32::from_rgb(0xb0, 0x7c, 0x1a),
    Color32::from_rgb(0xa8, 0x2f, 0x55),
    Color32::from_rgb(0x4a, 0x5a, 0x98),
];

pub fn field_for(seed: &str) -> Color32 {
    FIELDS[hash(seed) as usize % FIELDS.len()]
}

fn hash(seed: &str) -> u32 {
    seed.bytes().fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    })
}

/// A family of fine sine lines, the sign-in poster's own drawing. The seed
/// sets its frequencies, so everything without artwork has a print that is
/// its alone. `fade` answers how strongly a line shows at a point, both
/// given as shares of `rect`. Lines end at the panel's edge, `corner` being
/// how round it is there.
pub fn paint_print(
    painter: &egui::Painter,
    rect: egui::Rect,
    corner: f32,
    seed: &str,
    ink: Color32,
    spacing: f32,
    fade: impl Fn(f32, f32) -> f32 + Clone + Send + Sync + 'static,
) {
    let painter = painter.with_clip_rect(rect.intersect(painter.clip_rect()));
    let bits = hash(seed);
    let pick = |shift: u32, from: f32, to: f32| {
        egui::lerp(from..=to, ((bits >> shift) & 0xff) as f32 / 255.0)
    };
    let (long, sweep) = (pick(0, 3.6, 6.8), pick(8, 2.4, 4.2));
    let (short, turn) = (pick(16, 1.8, 4.4), pick(24, 2.6, 4.6));
    let rows = (rect.height() * 1.7 / spacing).ceil() as usize;
    let steps = (rect.width() / 9.0).clamp(24.0, 72.0) as usize;
    for row in 0..rows {
        let t = row as f32 / rows as f32;
        let points: Vec<egui::Pos2> = (0..=steps)
            .map(|step| {
                let x = step as f32 / steps as f32;
                let wave =
                    (x * long + t * sweep).sin() * 0.20 + (x * short - t * turn).cos() * 0.12;
                rect.min + Vec2::new(x * rect.width(), (t * 1.7 - 0.35 + wave) * rect.height())
            })
            .collect();
        for points in within_corners(&points, rect, corner) {
            let fade = fade.clone();
            painter.add(egui::epaint::PathShape {
                points,
                closed: false,
                fill: Color32::TRANSPARENT,
                stroke: egui::epaint::PathStroke::new_uv((spacing * 0.2).max(1.1), move |_, at| {
                    let share = (at - rect.min) / rect.size();
                    ink.gamma_multiply(fade(share.x, share.y).clamp(0.0, 1.0))
                }),
            });
        }
    }
}

/// The parts of a line that lie inside a rounded rectangle. A clip rect has
/// square corners, so it would let the line past a round one.
fn within_corners(line: &[egui::Pos2], rect: egui::Rect, corner: f32) -> Vec<Vec<egui::Pos2>> {
    let corner = corner.min(rect.width().min(rect.height()) / 2.0);
    let core = rect.shrink(corner);
    let inside = |at: egui::Pos2| {
        rect.contains(at) && (corner <= 0.0 || at.distance(core.clamp(at)) <= corner)
    };
    // where the line crosses the edge, to a fraction of a pixel.
    let crossing = |mut within: egui::Pos2, mut beyond: egui::Pos2| {
        for _ in 0..8 {
            let middle = within.lerp(beyond, 0.5);
            if inside(middle) {
                within = middle;
            } else {
                beyond = middle;
            }
        }
        within
    };
    let mut parts = Vec::new();
    let mut part = Vec::new();
    for (index, &at) in line.iter().enumerate() {
        let before = index.checked_sub(1).map(|before| line[before]);
        if inside(at) {
            if part.is_empty()
                && let Some(before) = before
            {
                part.push(crossing(at, before));
            }
            part.push(at);
        } else if let Some(before) = before
            && !part.is_empty()
        {
            part.push(crossing(before, at));
            parts.push(std::mem::take(&mut part));
        }
    }
    parts.push(part);
    parts.retain(|part| part.len() > 1);
    parts
}

/// Sheets and cards; what sits inside one is rounder by less, so corners
/// stay concentric.
pub const RADIUS_PANE: u8 = 22;
pub const RADIUS: u8 = 14;
pub const RADIUS_SMALL: u8 = 8;

pub const ROW_HEIGHT: f32 = 60.0;
pub const COMPACT_ROW_HEIGHT: f32 = 56.0;
/// The compact track list: one line, no cover.
pub const THIN_ROW_HEIGHT: f32 = 38.0;
pub const PLAYER_BAR_HEIGHT: f32 = 88.0;
pub const TOP_BAR_HEIGHT: f32 = 72.0;

/// macOS hides the titlebar and draws app content to the top edge. Reserve
/// room for the traffic lights there; other platforms and fullscreen have no
/// inset.
pub fn titlebar_inset(ctx: &egui::Context) -> f32 {
    if cfg!(target_os = "macos") && !ctx.input(|input| input.viewport().fullscreen.unwrap_or(false))
    {
        28.0
    } else {
        0.0
    }
}

const FACE_MEDIUM: &str = "figtree-medium";
const FACE_SEMIBOLD: &str = "figtree-semibold";
const FACE_BOLD: &str = "figtree-bold";

pub fn regular(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Proportional)
}

pub fn medium(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Name(FACE_MEDIUM.into()))
}

pub fn semibold(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Name(FACE_SEMIBOLD.into()))
}

pub fn bold(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Name(FACE_BOLD.into()))
}

/// Install fonts, icons, and the base style once.
pub fn install(ctx: &egui::Context) {
    install_fonts(ctx);
    register_icons(ctx);
    egui_extras::install_image_loaders(ctx);
}

/// Applies the palette to egui's own widgets so dialogs, menus, and text
/// fields agree with the custom views.
pub fn apply(ctx: &egui::Context, palette: &Palette) {
    let mut style = (*ctx.global_style()).clone();
    let visuals = &mut style.visuals;
    *visuals = if palette.dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    visuals.dark_mode = palette.dark;
    visuals.panel_fill = palette.window;
    visuals.window_fill = palette.overlay;
    visuals.extreme_bg_color = palette.surface;
    visuals.faint_bg_color = palette.surface;
    visuals.code_bg_color = palette.surface;
    visuals.override_text_color = Some(palette.text);
    visuals.weak_text_color = Some(palette.secondary);
    visuals.hyperlink_color = palette.text;
    visuals.selection.bg_fill = palette.accent.gamma_multiply(0.35);
    visuals.selection.stroke = Stroke::new(1.0, palette.accent);
    visuals.window_stroke = Stroke::new(1.0, palette.rim());
    visuals.window_corner_radius = CornerRadius::same(RADIUS_PANE);
    visuals.menu_corner_radius = CornerRadius::same(18);
    visuals.window_shadow = egui::epaint::Shadow {
        offset: [0, 16],
        blur: 48,
        spread: 0,
        color: palette.shadow,
    };
    visuals.popup_shadow = egui::epaint::Shadow {
        offset: [0, 10],
        blur: 30,
        spread: 0,
        color: palette.shadow,
    };
    let corner = CornerRadius::same(RADIUS_SMALL + 2);
    for widget in [
        &mut visuals.widgets.inactive,
        &mut visuals.widgets.hovered,
        &mut visuals.widgets.active,
        &mut visuals.widgets.open,
    ] {
        widget.corner_radius = corner;
        widget.bg_stroke = Stroke::NONE;
        widget.fg_stroke = Stroke::new(1.0, palette.text);
        widget.expansion = 0.0;
    }
    visuals.widgets.noninteractive.corner_radius = corner;
    visuals.widgets.noninteractive.bg_fill = palette.window;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, palette.outline);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, palette.text);
    visuals.widgets.inactive.bg_fill = palette.surface;
    visuals.widgets.inactive.weak_bg_fill = palette.surface;
    visuals.widgets.hovered.bg_fill = palette.surface_hover;
    visuals.widgets.hovered.weak_bg_fill = palette.surface_hover;
    visuals.widgets.active.bg_fill = palette.surface_active;
    visuals.widgets.active.weak_bg_fill = palette.surface_active;
    visuals.widgets.open.bg_fill = palette.surface_hover;
    visuals.widgets.open.weak_bg_fill = palette.surface_hover;
    visuals.text_cursor.stroke = Stroke::new(2.0, palette.accent);
    visuals.striped = false;
    visuals.slider_trailing_fill = true;
    visuals.handle_shape = egui::style::HandleShape::Circle;

    use egui::FontFamily::{Monospace, Proportional};
    use egui::{FontId, TextStyle};
    style.text_styles = [
        (TextStyle::Small, FontId::new(11.5, Proportional)),
        (TextStyle::Body, FontId::new(14.0, Proportional)),
        (TextStyle::Button, FontId::new(14.0, Proportional)),
        (TextStyle::Heading, FontId::new(22.0, Proportional)),
        (TextStyle::Monospace, FontId::new(13.0, Monospace)),
    ]
    .into();
    style.spacing.item_spacing = Vec2::new(8.0, 6.0);
    style.spacing.button_padding = Vec2::new(12.0, 6.0);
    style.spacing.interact_size = Vec2::new(40.0, 28.0);
    style.spacing.menu_margin = egui::Margin::same(6);
    style.spacing.window_margin = egui::Margin::same(20);
    style.spacing.scroll = egui::style::ScrollStyle {
        bar_width: 8.0,
        floating_width: 5.0,
        floating_allocated_width: 0.0,
        handle_min_length: 28.0,
        bar_inner_margin: 3.0,
        bar_outer_margin: 2.0,
        dormant_background_opacity: 0.0,
        dormant_handle_opacity: 0.0,
        active_background_opacity: 0.0,
        active_handle_opacity: 0.22,
        interact_handle_opacity: 0.5,
        foreground_color: true,
        // pages melt at their own edges.
        fade: egui::style::ScrollFadeStyle {
            strength: 0.0,
            ..Default::default()
        },
        ..egui::style::ScrollStyle::floating()
    };
    style.interaction.selectable_labels = false;
    style.interaction.tooltip_delay = 0.4;
    style.animation_time = 0.12;
    style.url_in_tooltip = false;
    ctx.set_global_style(style);
}

fn install_fonts(ctx: &egui::Context) {
    use egui::epaint::text::VariationCoords;
    use egui::{FontData, FontDefinitions, FontFamily};
    use std::sync::Arc;

    let mut fonts = FontDefinitions::default();
    let figtree = include_bytes!("../assets/fonts/FigtreeVariable.ttf");
    let inter = include_bytes!("../assets/fonts/InterVariable.ttf");
    let weighted = |face: &'static [u8], weight: f32| {
        let mut data = FontData::from_static(face);
        data.tweak.coords = VariationCoords::new([(b"wght", weight)]);
        Arc::new(data)
    };
    fonts
        .font_data
        .insert("figtree".to_owned(), weighted(figtree, 430.0));
    // inter stands behind it for the greek and cyrillic figtree lacks.
    fonts
        .font_data
        .insert("inter".to_owned(), weighted(inter, 450.0));
    fonts
        .font_data
        .insert(FACE_MEDIUM.to_owned(), weighted(figtree, 500.0));
    fonts
        .font_data
        .insert(FACE_SEMIBOLD.to_owned(), weighted(figtree, 600.0));
    fonts
        .font_data
        .insert(FACE_BOLD.to_owned(), weighted(figtree, 700.0));

    let noto_emoji = include_bytes!("../assets/fonts/NotoEmoji.ttf");
    fonts.font_data.insert(
        "noto_emoji".to_owned(),
        Arc::new(FontData::from_static(noto_emoji)),
    );

    fonts
        .families
        .entry(FontFamily::Proportional)
        .or_default()
        .splice(0..0, ["figtree", "inter", "noto_emoji"].map(String::from));
    fonts
        .families
        .entry(FontFamily::Monospace)
        .or_default()
        .insert(1, "noto_emoji".to_owned());
    let fallbacks: Vec<String> = fonts.families[&FontFamily::Proportional]
        .iter()
        .skip(1)
        .cloned()
        .collect();
    for name in [FACE_MEDIUM, FACE_SEMIBOLD, FACE_BOLD] {
        let mut family = vec![name.to_owned()];
        family.extend(fallbacks.iter().cloned());
        fonts.families.insert(FontFamily::Name(name.into()), family);
    }

    // Figtree and Inter draw Latin, Greek, and Cyrillic and nothing else, and the faces
    // egui bundles add no more, so a title in any other script arrives as a
    // row of tofu boxes. Shipping the fonts that would cover them is not an
    // option -- Noto CJK alone is ten times this binary -- but a desktop that
    // displays a script already carries a face for it. Borrow those and append
    // them to each family, after them so Latin text keeps its shape and after
    // the emoji faces so emoji keep their colour.
    for font in crate::system_fonts::fallbacks() {
        // Lending epaint the cached bytes rather than handing it owned ones
        // saves copying them into its own blob, paid again every time it
        // rebuilds the glyph atlas -- which a twenty-megabyte CJK collection
        // makes expensive and CJK text, filling the atlas fast, provokes.
        let mut data = FontData::from_static(&font.bytes);
        data.index = font.index;
        fonts.font_data.insert(font.name.clone(), Arc::new(data));
        for family in fonts.families.values_mut() {
            family.push(font.name.clone());
        }
    }

    ctx.set_fonts(fonts);
}

macro_rules! icons {
    ($($variant:ident => $file:literal),* $(,)?) => {
        &[$((
            Icon::$variant,
            concat!("bytes://woofer-icon-", $file, ".svg"),
            include_bytes!(concat!("../assets/icons/", $file, ".svg")).as_slice(),
        )),*]
    };
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Icon {
    ArrowLeft,
    ArrowRight,
    Bookmark,
    Car,
    Cast,
    Check,
    ChevronDown,
    ChevronLeft,
    ChevronRight,
    ChevronUp,
    CircleAlert,
    CircleCheck,
    CirclePlus,
    CircleX,
    Clock,
    Copy,
    Disc,
    Ellipsis,
    ExternalLink,
    Gamepad,
    Globe,
    Heart,
    HeartFilled,
    House,
    Info,
    Laptop,
    Library,
    ListEnd,
    ListMusic,
    ListVideo,
    Lock,
    LogOut,
    Mic,
    Minus,
    Monitor,
    Music,
    PauseFilled,
    PanelLeft,
    Pin,
    PinOff,
    Pencil,
    Play,
    PlayFilled,
    Plus,
    Puzzle,
    Refresh,
    Repeat,
    Repeat1,
    Search,
    Settings,
    Shuffle,
    SkipBackFilled,
    SkipForwardFilled,
    Smartphone,
    Sparkles,
    Speaker,
    Square,
    Tablet,
    Trash,
    TrendingUp,
    Tv,
    User,
    Users,
    Volume,
    Volume1,
    Volume2,
    VolumeX,
    Watch,
    X,
}

const ICONS: &[(Icon, &str, &[u8])] = icons! {
    ArrowLeft => "arrow-left",
    ArrowRight => "arrow-right",
    Bookmark => "bookmark",
    Car => "car",
    Cast => "cast",
    Check => "check",
    ChevronDown => "chevron-down",
    ChevronLeft => "chevron-left",
    ChevronRight => "chevron-right",
    ChevronUp => "chevron-up",
    CircleAlert => "circle-alert",
    CircleCheck => "circle-check",
    CirclePlus => "circle-plus",
    CircleX => "circle-x",
    Clock => "clock",
    Copy => "copy",
    Disc => "disc-3",
    Ellipsis => "ellipsis",
    ExternalLink => "external-link",
    Gamepad => "gamepad-2",
    Globe => "globe",
    Heart => "heart",
    HeartFilled => "heart-filled",
    House => "house",
    Info => "info",
    Laptop => "laptop",
    Library => "library",
    ListEnd => "list-end",
    ListMusic => "list-music",
    ListVideo => "list-video",
    Lock => "lock",
    LogOut => "log-out",
    Mic => "mic",
    Minus => "minus",
    Monitor => "monitor",
    Music => "music",
    PauseFilled => "pause-filled",
    PanelLeft => "panel-left",
    Pin => "pin",
    PinOff => "pin-off",
    Pencil => "pencil",
    Play => "play",
    PlayFilled => "play-filled",
    Plus => "plus",
    Puzzle => "puzzle",
    Refresh => "refresh-cw",
    Repeat => "repeat",
    Repeat1 => "repeat-1",
    Search => "search",
    Settings => "settings",
    Shuffle => "shuffle",
    SkipBackFilled => "skip-back-filled",
    SkipForwardFilled => "skip-forward-filled",
    Smartphone => "smartphone",
    Sparkles => "sparkles",
    Speaker => "speaker",
    Square => "square",
    Tablet => "tablet",
    Trash => "trash-2",
    TrendingUp => "trending-up",
    Tv => "tv",
    User => "user",
    Users => "users",
    Volume => "volume",
    Volume1 => "volume-1",
    Volume2 => "volume-2",
    VolumeX => "volume-x",
    Watch => "watch",
    X => "x",
};

impl Icon {
    pub fn uri(self) -> &'static str {
        ICONS
            .iter()
            .find(|(icon, _, _)| *icon == self)
            .map_or("", |(_, uri, _)| *uri)
    }

    pub fn image(self, color: Color32, size: f32) -> egui::Image<'static> {
        egui::Image::new(self.uri())
            .tint(color)
            .fit_to_exact_size(Vec2::splat(size))
    }
}

fn register_icons(ctx: &egui::Context) {
    for (_, uri, bytes) in ICONS {
        ctx.include_bytes(*uri, *bytes);
    }
}

/// A static icon.
pub fn icon(ui: &mut egui::Ui, icon: Icon, size: f32, color: Color32) -> Response {
    ui.add(icon.image(color, size))
}

/// Paints an icon centred in `rect` without allocating space.
pub fn paint_icon(ui: &egui::Ui, icon: Icon, rect: egui::Rect, size: f32, color: Color32) {
    let icon_rect = egui::Rect::from_center_size(
        rect.center() + play_glyph_offset(icon, size),
        Vec2::splat(size),
    );
    icon.image(color, size).paint_at(ui, icon_rect);
}

/// A frameless icon control: the glyph lifts to `hover` over a faint disc,
/// and dips a little while it is held.
pub fn icon_button(
    ui: &mut egui::Ui,
    icon: Icon,
    size: f32,
    color: Color32,
    hover: Color32,
    tooltip: &str,
) -> Response {
    let edge = size + 12.0;
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(edge), Sense::click());
    if ui.is_rect_visible(rect) {
        let lit = ui.ctx().animate_bool_with_time(
            response.id.with("lit"),
            response.hovered() || response.has_focus(),
            0.12,
        );
        if lit > 0.0 {
            ui.painter()
                .circle_filled(rect.center(), edge / 2.0, hover.gamma_multiply(0.11 * lit));
        }
        let scale = if response.is_pointer_button_down_on() {
            0.96
        } else {
            1.0
        };
        paint_icon(
            ui,
            icon,
            rect,
            size * scale,
            color.lerp_to_gamma(hover, lit),
        );
    }
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if tooltip.is_empty() {
        response
    } else {
        response.on_hover_text(tooltip)
    }
}

/// The horizontal nudge that visually centres a play triangle. A
/// right-pointing triangle's mass sits left of its bounding box, so a
/// geometrically centred glyph reads as pushed left and a full optical
/// shift reads as pushed right. Lucide bakes about one viewBox unit
/// (1/24) of right shift into the artwork; replacing it with a measured
/// 3% of the icon size lands the glyph centred at every size used here.
/// Every place that paints the glyph must use this, or the login-logo
/// bug returns: hand-tuned nudges drifted apart per call site.
pub fn play_glyph_offset(icon: Icon, icon_size: f32) -> Vec2 {
    if matches!(icon, Icon::PlayFilled | Icon::Play) {
        Vec2::new(icon_size * (0.03 - 1.0 / 24.0), 0.0)
    } else {
        Vec2::ZERO
    }
}

/// five slanted strokes give the wordmark its waveform.
pub fn logo(ui: &egui::Ui, center: egui::Pos2, size: f32, color: Color32) {
    for (index, length) in [0.28, 0.64, 0.9, 0.54, 0.32].into_iter().enumerate() {
        let middle = center + Vec2::new((index as f32 - 2.0) * 0.195 * size, 0.0);
        let half = Vec2::new(-0.095, 0.5) * length * size;
        ui.painter().line_segment(
            [middle - half, middle + half],
            Stroke::new(size * 0.13, color),
        );
    }
}

/// A round, filled control such as a card's play button. It swells a
/// touch under the pointer and dips while held.
pub fn circle_button(
    ui: &mut egui::Ui,
    icon: Icon,
    diameter: f32,
    fill: Color32,
    fill_hover: Color32,
    icon_color: Color32,
    tooltip: &str,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(diameter), Sense::click());
    if ui.is_rect_visible(rect) {
        let hovered = response.hovered() || response.has_focus();
        let grow = if response.is_pointer_button_down_on() {
            0.96
        } else {
            1.0 + 0.05
                * ui.ctx()
                    .animate_bool_with_time(response.id.with("grow"), hovered, 0.12)
        };
        let radius = diameter / 2.0 * grow;
        let fill = if hovered { fill_hover } else { fill };
        ui.painter().add(
            egui::epaint::Shadow {
                offset: [0, 4],
                blur: 14,
                spread: 0,
                color: Color32::from_black_alpha(70),
            }
            .as_shape(
                egui::Rect::from_center_size(rect.center(), Vec2::splat(radius * 2.0)),
                CornerRadius::same(radius.min(127.0) as u8),
            ),
        );
        ui.painter().circle_filled(rect.center(), radius, fill);
        let icon_size = diameter * 0.44 * grow;
        let offset = play_glyph_offset(icon, icon_size);
        let icon_rect =
            egui::Rect::from_center_size(rect.center() + offset, Vec2::splat(icon_size));
        icon.image(icon_color, icon_size).paint_at(ui, icon_rect);
    }
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if tooltip.is_empty() {
        response
    } else {
        response.on_hover_text(tooltip)
    }
}

/// The player's signature control: a wide pill in the page's lightest ink,
/// laid out by the caller at `rect`. It gives a little under a press.
pub fn play_pill(
    ui: &mut egui::Ui,
    palette: &Palette,
    rect: egui::Rect,
    id: egui::Id,
    icon: Icon,
    tooltip: &str,
) -> Response {
    let response = ui
        .interact(rect, id, Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let lit = ui.ctx().animate_bool_with_time(
        response.id.with("lit"),
        response.hovered() || response.has_focus(),
        0.12,
    );
    let held = ui.ctx().animate_bool_with_time(
        response.id.with("held"),
        response.is_pointer_button_down_on(),
        0.08,
    );
    let face = rect.shrink2(Vec2::new(3.0, 2.0) * held);
    ui.painter().rect_filled(
        face,
        face.height() / 2.0,
        palette.text.lerp_to_gamma(palette.accent, 0.45 * lit),
    );
    if response.has_focus() {
        ui.painter().rect_stroke(
            face.expand(3.0),
            face.height() / 2.0 + 3.0,
            Stroke::new(2.0, palette.accent),
            egui::StrokeKind::Inside,
        );
    }
    paint_icon(
        ui,
        icon,
        face,
        (rect.height() * 0.42).round(),
        palette.on_text(),
    );
    if tooltip.is_empty() {
        response
    } else {
        response.on_hover_text(tooltip)
    }
}

/// The ground of one choice in a row of them, and the ink to set on it.
pub fn chip(
    ui: &egui::Ui,
    palette: &Palette,
    rect: egui::Rect,
    response: &Response,
    chosen: bool,
) -> Color32 {
    let on = ui
        .ctx()
        .animate_bool_with_time(response.id.with("on"), chosen, 0.16);
    let lit = ui.ctx().animate_bool_with_time(
        response.id.with("lit"),
        response.hovered() || response.has_focus(),
        0.12,
    );
    let ground = palette
        .surface
        .gamma_multiply(lit)
        .lerp_to_gamma(palette.surface_active, on);
    ui.painter()
        .rect_filled(pressed(rect, response), rect.height() / 2.0, ground);
    palette
        .secondary
        .lerp_to_gamma(palette.text, lit)
        .lerp_to_gamma(palette.accent, on)
}

/// A disc the size of a [`circle_button`] whose icon is replaced by a
/// spinner: the pressed play button itself shows that Spotify is reacting.
pub fn circle_spinner(
    ui: &mut egui::Ui,
    diameter: f32,
    fill: Color32,
    spin: Color32,
    tooltip: &str,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(diameter), Sense::hover());
    if ui.is_rect_visible(rect) {
        ui.painter()
            .circle_filled(rect.center(), diameter / 2.0, fill);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(
            egui::Layout::centered_and_justified(egui::Direction::LeftToRight),
        ));
        spinner(&mut child, diameter * 0.5, spin);
    }
    if tooltip.is_empty() {
        response
    } else {
        response.on_hover_text(tooltip)
    }
}

pub fn overlay_button(
    ui: &mut egui::Ui,
    palette: &Palette,
    icon: Icon,
    diameter: f32,
    enabled: bool,
    tooltip: &str,
) -> Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(diameter), sense);
    if ui.is_rect_visible(rect) {
        let radius = (diameter / 2.0).min(127.0) as u8;
        let hovered = enabled && (response.hovered() || response.has_focus());
        let face = if response.is_pointer_button_down_on() {
            rect.shrink(1.5)
        } else {
            rect
        };
        ui.painter().rect_filled(face, radius, palette.overlay);
        if hovered {
            ui.painter()
                .circle_filled(face.center(), face.width() / 2.0, palette.surface_hover);
        }
        if response.has_focus() {
            ui.painter().circle_stroke(
                face.center(),
                face.width() / 2.0,
                Stroke::new(2.0, palette.accent),
            );
        }
        let ink = if !enabled {
            palette.dim.gamma_multiply(0.6)
        } else if hovered {
            palette.text
        } else {
            palette.secondary
        };
        paint_icon(ui, icon, face, (diameter * 0.44).round(), ink);
    }
    if !enabled {
        return response;
    }
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if tooltip.is_empty() {
        response
    } else {
        response.on_hover_text(tooltip)
    }
}

/// The face of a button while it is held: a point smaller all round.
fn pressed(rect: egui::Rect, response: &Response) -> egui::Rect {
    if response.is_pointer_button_down_on() {
        rect.shrink(1.0)
    } else {
        rect
    }
}

/// A pill-shaped text button: ink-filled for the primary action, a tonal
/// veil otherwise.
pub fn pill_button(ui: &mut egui::Ui, palette: &Palette, label: &str, primary: bool) -> Response {
    let font = semibold(13.0);
    let color = if primary {
        palette.on_accent
    } else {
        palette.text
    };
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, color);
    let padding = Vec2::new(18.0, 9.0);
    let size = galley.size() + padding * 2.0;
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        let hovered = response.hovered() || response.has_focus();
        let face = pressed(rect, &response);
        let fill = match (primary, hovered) {
            (true, false) => palette.accent,
            (true, true) => palette.accent_hover,
            (false, false) => palette.surface_hover,
            (false, true) => palette.surface_active,
        };
        ui.painter().rect_filled(face, face.height() / 2.0, fill);
        let pos = rect.center() - galley.size() / 2.0;
        ui.painter().galley(pos, galley, color);
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A 44-tall pill with a glyph and a label: ink-filled for the page's
/// primary action, a tonal veil for the one beside it. `lit` tints the
/// tonal pill's ink with the accent, for a mode that is on.
pub fn icon_pill(
    ui: &mut egui::Ui,
    palette: &Palette,
    icon: Icon,
    label: &str,
    primary: bool,
    lit: bool,
) -> Response {
    let fills = if primary {
        (palette.accent, palette.accent_hover, palette.on_accent)
    } else {
        let ink = if lit { palette.accent } else { palette.text };
        (palette.surface_hover, palette.surface_active, ink)
    };
    filled_pill(ui, icon, label, primary, fills)
}

/// The primary action on a page set in its own colour: filled with the
/// page's ink rather than the accent, so it sits on any room.
pub fn ink_pill(ui: &mut egui::Ui, palette: &Palette, icon: Icon, label: &str) -> Response {
    let fills = (palette.text, palette.text_hover(), palette.on_text());
    filled_pill(ui, icon, label, true, fills)
}

fn filled_pill(
    ui: &mut egui::Ui,
    icon: Icon,
    label: &str,
    primary: bool,
    (rest, hover, ink): (Color32, Color32, Color32),
) -> Response {
    let font = semibold(14.5);
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, ink);
    let icon_size = 16.0;
    let content = icon_size + 8.0 + galley.size().x;
    // a primary pill never shrinks below a comfortable target.
    let width = (content + 44.0).max(if primary { 124.0 } else { 0.0 });
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 44.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let hovered = response.hovered() || response.has_focus();
        let face = pressed(rect, &response);
        let fill = if hovered { hover } else { rest };
        ui.painter().rect_filled(face, face.height() / 2.0, fill);
        let left = rect.center().x - content / 2.0;
        let icon_rect = egui::Rect::from_center_size(
            egui::pos2(left + icon_size / 2.0, rect.center().y)
                + play_glyph_offset(icon, icon_size),
            Vec2::splat(icon_size),
        );
        icon.image(ink, icon_size).paint_at(ui, icon_rect);
        let pos = egui::pos2(
            left + icon_size + 8.0,
            rect.center().y - galley.size().y / 2.0,
        );
        ui.painter().galley(pos, galley, ink);
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A 44-point round button on a tonal veil, for the secondary actions that
/// sit beside the pills.
pub fn round_icon(
    ui: &mut egui::Ui,
    palette: &Palette,
    icon: Icon,
    color: Color32,
    tooltip: &str,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(44.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let hovered = response.hovered() || response.has_focus();
        let face = pressed(rect, &response);
        let veil = if hovered {
            palette.surface_active
        } else {
            palette.surface
        };
        ui.painter()
            .circle_filled(face.center(), face.width() / 2.0, veil);
        paint_icon(
            ui,
            icon,
            face,
            19.0,
            if hovered { palette.text } else { color },
        );
    }
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tooltip)
}

/// A pill-shaped toggle whose accent fill is the on state; while `busy`, a
/// small spinner takes the label's place, for a toggle waiting on its data.
pub fn pill_toggle(
    ui: &mut egui::Ui,
    palette: &Palette,
    label: &str,
    on: bool,
    busy: bool,
) -> Response {
    let font = semibold(13.0);
    let color = if on { palette.on_accent } else { palette.text };
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, color);
    let padding = Vec2::new(16.0, 8.0);
    let size = galley.size() + padding * 2.0;
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        let hovered = response.hovered() || response.has_focus();
        let face = pressed(rect, &response);
        let fill = match (on, hovered) {
            (true, false) => palette.accent,
            (true, true) => palette.accent_hover,
            (false, false) => palette.surface_hover,
            (false, true) => palette.surface_active,
        };
        ui.painter().rect_filled(face, face.height() / 2.0, fill);
        if busy {
            paint_spinner(ui, rect.center(), galley.size().y, color);
        } else {
            let pos = rect.center() - galley.size() / 2.0;
            ui.painter().galley(pos, galley, color);
        }
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A muted button with an icon and label, for chips and row actions. The
/// active one is ink-filled, the way a chosen segment is.
pub fn soft_button(
    ui: &mut egui::Ui,
    palette: &Palette,
    icon: Option<Icon>,
    label: &str,
    active: bool,
) -> Response {
    let font = medium(13.0);
    let color = if active {
        palette.on_text()
    } else {
        palette.text
    };
    let galley =
        ui.painter()
            .layout_no_wrap(crate::bidi::display_text(label).into_owned(), font, color);
    let icon_size = 15.0;
    let icon_width = if icon.is_some() { icon_size + 6.0 } else { 0.0 };
    let padding = Vec2::new(14.0, 8.0);
    let size = Vec2::new(galley.size().x + icon_width, galley.size().y) + padding * 2.0;
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        let hovered = response.hovered() || response.has_focus();
        let face = pressed(rect, &response);
        let fill = match (active, hovered) {
            (true, false) => palette.text,
            (true, true) => palette.text_hover(),
            (false, false) => palette.surface,
            (false, true) => palette.surface_hover,
        };
        ui.painter().rect_filled(face, face.height() / 2.0, fill);
        let mut x = rect.left() + padding.x;
        if let Some(icon) = icon {
            let icon_rect = egui::Rect::from_center_size(
                egui::pos2(x + icon_size / 2.0, rect.center().y),
                Vec2::splat(icon_size),
            );
            icon.image(color, icon_size).paint_at(ui, icon_rect);
            x += icon_width;
        }
        let pos = egui::pos2(x, rect.center().y - galley.size().y / 2.0);
        ui.painter().galley(pos, galley, color);
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// An animated busy indicator paced independently of the graphics driver.
pub fn spinner(ui: &mut egui::Ui, size: f32, color: Color32) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    if ui.is_rect_visible(rect) {
        paint_spinner(ui, rect.center(), size, color);
    }
    response
}

/// The arc of a spinner around `center`, asking for the repaints that turn it.
pub fn paint_spinner(ui: &egui::Ui, center: egui::Pos2, size: f32, color: Color32) {
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_millis(33));
    let radius = size / 2.0 - 2.0;
    let start = ui.input(|input| input.time) * std::f64::consts::TAU * 1.2;
    let sweep = 250_f64.to_radians();
    let points = (0..20)
        .map(|index| {
            let angle = start + sweep * f64::from(index) / 19.0;
            let (sin, cos) = angle.sin_cos();
            center + radius * egui::vec2(cos as f32, sin as f32)
        })
        .collect();
    ui.painter()
        .add(egui::Shape::line(points, Stroke::new(2.0, color)));
}

/// Truncated single-line text in a given font and colour.
pub fn text(
    ui: &mut egui::Ui,
    text: impl Into<String>,
    font: egui::FontId,
    color: Color32,
) -> Response {
    let text = text.into();
    if crate::bidi::is_rtl(&text) {
        // Laid out here so a cut lands at the reading end, on the left.
        let galley = crate::bidi::layout(
            ui.painter(),
            &text,
            font,
            color,
            ui.available_width(),
            1,
            Some(crate::bidi::ELLIPSIS),
        );
        return ui.add(egui::Label::new(galley).selectable(false));
    }
    ui.add(
        egui::Label::new(egui::RichText::new(text).font(font).color(color))
            .truncate()
            .selectable(false),
    )
}

/// How much tighter than its natural spacing display type is set. Large
/// bold type reads loose at the tracking body text needs; text sizes are
/// left alone.
pub fn tracking(size: f32) -> f32 {
    if size >= 18.0 { -size * 0.022 } else { 0.0 }
}

/// A truncated single-line title: semibold and set tight, so large type
/// reads calm rather than heavy.
pub fn title(ui: &mut egui::Ui, label: impl Into<String>, size: f32, color: Color32) -> Response {
    styled_title(ui, label.into(), semibold(size), tracking(size), color)
}

/// The sign-in screen's heavier title, kept as it was drawn.
pub fn title_bold(
    ui: &mut egui::Ui,
    label: impl Into<String>,
    size: f32,
    color: Color32,
) -> Response {
    styled_title(ui, label.into(), bold(size), -size * 0.022, color)
}

fn styled_title(
    ui: &mut egui::Ui,
    label: String,
    font: egui::FontId,
    spacing: f32,
    color: Color32,
) -> Response {
    // joined scripts keep their natural spacing.
    if crate::bidi::is_rtl(&label) {
        return text(ui, label, font, color);
    }
    ui.add(
        egui::Label::new(
            egui::RichText::new(label)
                .font(font)
                .extra_letter_spacing(spacing)
                .color(color),
        )
        .truncate()
        .selectable(false),
    )
}

/// A title laid out for painting: bold, set tight, wrapped to `width`, and
/// cut with an ellipsis after `rows` lines.
pub fn title_galley(
    painter: &egui::Painter,
    label: &str,
    size: f32,
    color: Color32,
    width: f32,
    rows: usize,
) -> std::sync::Arc<egui::Galley> {
    if crate::bidi::is_rtl(label) {
        return crate::bidi::layout(
            painter,
            label,
            bold(size),
            color,
            width,
            rows,
            Some(crate::bidi::ELLIPSIS),
        );
    }
    let mut job = egui::text::LayoutJob::single_section(
        label.to_string(),
        egui::TextFormat {
            font_id: semibold(size),
            extra_letter_spacing: tracking(size),
            color,
            ..Default::default()
        },
    );
    job.wrap.max_width = width;
    job.wrap.max_rows = rows;
    painter.layout_job(job)
}

/// [`title_galley`] in the sign-in screen's heavier cut.
pub fn title_galley_bold(
    painter: &egui::Painter,
    label: &str,
    size: f32,
    color: Color32,
    width: f32,
    rows: usize,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::single_section(
        label.to_string(),
        egui::TextFormat {
            font_id: bold(size),
            extra_letter_spacing: -size * 0.022,
            color,
            ..Default::default()
        },
    );
    job.wrap.max_width = width;
    job.wrap.max_rows = rows;
    painter.layout_job(job)
}

/// Single-line text that acts like a link: underlines on hover, clickable.
pub fn link(
    ui: &mut egui::Ui,
    text: impl Into<String>,
    font: egui::FontId,
    color: Color32,
) -> Response {
    let text = text.into();
    let response = if crate::bidi::is_rtl(&text) {
        let galley = crate::bidi::layout(
            ui.painter(),
            &text,
            font,
            color,
            ui.available_width(),
            1,
            Some(crate::bidi::ELLIPSIS),
        );
        ui.add(
            egui::Label::new(galley)
                .selectable(false)
                .sense(Sense::click()),
        )
    } else {
        ui.add(
            egui::Label::new(egui::RichText::new(text).font(font).color(color))
                .truncate()
                .selectable(false)
                .sense(Sense::click()),
        )
    };
    if response.hovered() {
        let rect = response.rect;
        ui.painter()
            .hline(rect.x_range(), rect.bottom() - 1.0, Stroke::new(1.0, color));
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The large title that opens a page.
pub fn page_title(ui: &mut egui::Ui, palette: &Palette, label: &str) -> Response {
    title(ui, label, 40.0, palette.text)
}

pub fn subtle(ui: &mut egui::Ui, palette: &Palette, label: &str) -> Response {
    text(ui, label, regular(13.0), palette.secondary)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WCAG relative luminance, for keeping accent ink legible.
    fn luminance(color: Color32) -> f32 {
        let channel = |c: u8| {
            let c = c as f32 / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(color.r()) + 0.7152 * channel(color.g()) + 0.0722 * channel(color.b())
    }

    fn contrast(a: Color32, b: Color32) -> f32 {
        let (a, b) = (luminance(a) + 0.05, luminance(b) + 0.05);
        a.max(b) / a.min(b)
    }

    /// whatever the cover, words read on the page it colours.
    #[test]
    fn every_hue_keeps_its_ink_legible() {
        let hues = (0..36)
            .map(|step| oklch(0.6, 0.2, step as f32 / 36.0 * std::f32::consts::TAU))
            .chain([Color32::from_gray(90), Color32::BLACK, Color32::WHITE]);
        for hue in hues {
            for base in [Palette::dark(), Palette::light()] {
                for depth in [Depth::Quiet, Depth::Room, Depth::Raised] {
                    let page = base.toned(hue, depth);
                    for (name, ink, needed) in [
                        ("text", page.text, 7.0),
                        ("secondary", page.secondary, 4.5),
                        ("dim", page.dim, 4.5),
                        ("accent", page.accent, 4.5),
                    ] {
                        let got = contrast(ink, page.window);
                        assert!(got >= needed, "{name} on {hue:?} {depth:?}: {got}");
                    }
                    assert!(contrast(page.on_accent, page.accent) >= 4.5);
                    assert!(contrast(page.on_text(), page.text) >= 7.0);
                }
            }
        }
    }

    /// a print's lines stop at the panel's round corners, not past them.
    #[test]
    fn a_line_is_cut_at_the_round_corners() {
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(100.0, 60.0));
        let along = |y: f32| {
            [
                egui::pos2(-10.0, y),
                egui::pos2(50.0, y),
                egui::pos2(110.0, y),
            ]
        };
        let ends = |y: f32| {
            let parts = within_corners(&along(y), rect, 20.0);
            assert_eq!(parts.len(), 1);
            (parts[0][0].x, parts[0].last().unwrap().x)
        };
        let (left, right) = ends(30.0);
        assert!(left.abs() < 0.5 && (right - 100.0).abs() < 0.5);
        let (left, right) = ends(2.0);
        assert!(left > 10.0 && right < 90.0, "{left} {right}");
        assert!(within_corners(&along(80.0), rect, 20.0).is_empty());
    }
}
