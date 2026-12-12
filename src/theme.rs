//! Woofer's visual language: palette, typography, icons, base widgets.
//!
//! Inter carries the interface with real weights (egui's `strong()` only
//! brightens), display sizes set tight, and one Phosphor icon vocabulary —
//! bold outlines, filled when active — replaces Unicode lookalikes.
//! Everything colour-related goes through a [`Palette`] so light and dark
//! stay coherent, and every floating pane is cut from one glass material.

use egui::{Color32, CornerRadius, Response, Sense, Stroke, Vec2};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub dark: bool,
    pub window: Color32,
    pub panel: Color32,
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
    /// Liquid after dark: a near-black room the playing record's artwork
    /// glows through. Inks and surfaces are veils of white rather than
    /// greys, so the room's colour carries into every row and card.
    pub fn dark() -> Self {
        Self {
            dark: true,
            window: Color32::from_rgb(0x0a, 0x0a, 0x0d),
            panel: Color32::from_rgb(0x18, 0x18, 0x1d),
            surface: Color32::from_white_alpha(16),
            surface_hover: Color32::from_white_alpha(27),
            surface_active: Color32::from_white_alpha(40),
            outline: Color32::from_white_alpha(24),
            text: Color32::from_rgb(0xf5, 0xf5, 0xf7),
            secondary: Color32::from_white_alpha(170),
            dim: Color32::from_white_alpha(124),
            accent: SIGNATURE,
            accent_hover: SIGNATURE_HOVER,
            on_accent: Color32::from_rgb(0x10, 0x10, 0x1c),
            danger: Color32::from_rgb(0xff, 0x6b, 0x81),
            warning: Color32::from_rgb(0xf2, 0xc2, 0x6b),
            overlay: Color32::from_rgb(0x26, 0x26, 0x2d),
            shadow: Color32::from_black_alpha(150),
        }
    }

    /// Liquid by day: porcelain, with veils of ink for inks and surfaces.
    pub fn light() -> Self {
        Self {
            dark: false,
            window: Color32::from_rgb(0xf2, 0xf2, 0xf5),
            panel: Color32::from_rgb(0xfb, 0xfb, 0xfd),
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

    /// The fill of a floating pane: smoky glass after dark, milk glass by
    /// day. It is translucent, so the room's artwork shows through it.
    pub fn glass(&self) -> Color32 {
        if self.dark {
            Color32::from_rgba_unmultiplied(20, 20, 26, 124)
        } else {
            Color32::from_rgba_unmultiplied(255, 255, 255, 152)
        }
    }

    /// The lit one-pixel rim that gives a pane of glass its edge.
    pub fn rim(&self) -> Color32 {
        if self.dark {
            Color32::from_white_alpha(26)
        } else {
            Color32::from_white_alpha(215)
        }
    }

    /// The veil laid over the room's artwork so type stays legible on it.
    pub fn veil(&self) -> Color32 {
        let [r, g, b, _] = self.window.to_array();
        Color32::from_rgba_unmultiplied(r, g, b, if self.dark { 166 } else { 176 })
    }

    /// The ink that reads on a control filled with `text`: the primary
    /// buttons are ink-filled, so they sit well on any record's colour.
    pub fn on_text(&self) -> Color32 {
        if self.dark {
            Color32::from_rgb(0x0b, 0x0b, 0x0f)
        } else {
            Color32::WHITE
        }
    }

    /// `text`, a step quieter, for the hover of an ink-filled control.
    pub fn text_hover(&self) -> Color32 {
        if self.dark {
            Color32::from_rgb(0xd9, 0xd9, 0xde)
        } else {
            Color32::from_rgb(0x34, 0x34, 0x3e)
        }
    }

    /// The quietest line: between rows of a list, under a table's header.
    pub fn hairline(&self) -> Color32 {
        if self.dark {
            Color32::from_white_alpha(15)
        } else {
            Color32::from_black_alpha(16)
        }
    }

    /// Lets the playing record light the room: the artwork colour becomes
    /// the accent, saturated enough to read as a colour and pushed until
    /// the accent ink has contrast on it. `None` keeps the signature.
    pub fn lit_by(mut self, art: Option<Color32>) -> Self {
        if let Some(art) = art {
            (self.accent, self.accent_hover) = accent_from_art(art, self.dark);
        }
        self
    }

    /// A colour derived from album art, softened so it can sit behind text.
    pub fn tint_from_art(&self, rgb: [u8; 3]) -> Color32 {
        let [r, g, b] = rgb.map(|c| c as f32 / 255.0);
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let lightness = (max + min) / 2.0;
        let target = if self.dark { 0.30 } else { 0.72 };
        let (r, g, b) = if lightness < 0.01 {
            (target, target, target)
        } else {
            let scale = target / lightness;
            (
                (r * scale).min(1.0),
                (g * scale).min(1.0),
                (b * scale).min(1.0),
            )
        };
        Color32::from_rgb((r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8)
    }
}

/// Woofer's signature, a cool periwinkle, the accent while nothing plays.
pub const SIGNATURE: Color32 = Color32::from_rgb(0xa9, 0xb2, 0xff);
const SIGNATURE_HOVER: Color32 = Color32::from_rgb(0xc3, 0xc9, 0xff);
const SIGNATURE_LIGHT: Color32 = Color32::from_rgb(0x4b, 0x4f, 0xd8);
const SIGNATURE_LIGHT_HOVER: Color32 = Color32::from_rgb(0x3d, 0x40, 0xb8);

/// Concentric radii: a pane of glass holds cards, cards hold rows.
pub const RADIUS_PANE: u8 = 20;
pub const RADIUS: u8 = 12;
pub const RADIUS_SMALL: u8 = 8;
/// The gap a floating pane keeps from the window's edge and its neighbours.
pub const PANE_GAP: f32 = 8.0;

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

/// An accent and its hover from a cover colour. Dark mode lifts toward
/// white until dark ink reads on it (≥ 0.35 luminance); light mode presses
/// toward black until white ink does (≤ 0.18). A cover with no real hue
/// keeps the signature rather than inventing one.
pub fn accent_from_art(art: Color32, dark: bool) -> (Color32, Color32) {
    let mut hsva = egui::ecolor::Hsva::from(art);
    if hsva.s < 0.12 {
        return if dark {
            (SIGNATURE, SIGNATURE_HOVER)
        } else {
            (SIGNATURE_LIGHT, SIGNATURE_LIGHT_HOVER)
        };
    }
    hsva.s = hsva.s.clamp(0.45, 0.85);
    hsva.v = if dark { 0.95 } else { 0.62 };
    let mut accent = Color32::from(hsva);
    let toward = if dark { Color32::WHITE } else { Color32::BLACK };
    for _ in 0..12 {
        let lum = luminance(accent);
        if (dark && lum >= 0.35) || (!dark && lum <= 0.18) {
            break;
        }
        accent = accent.lerp_to_gamma(toward, 0.12);
    }
    (accent, accent.lerp_to_gamma(toward, 0.18))
}
pub const ROW_HEIGHT: f32 = 56.0;
pub const COMPACT_ROW_HEIGHT: f32 = 48.0;
/// The compact track list: one line, no cover.
pub const THIN_ROW_HEIGHT: f32 = 36.0;
/// The floating player at the foot of the page.
pub const DOCK_HEIGHT: f32 = 72.0;
/// The gap the dock keeps from the foot and sides of the page.
pub const DOCK_GAP: f32 = 12.0;
/// The strip along the top that the floating navigation rides on.
pub const TOP_BAR_HEIGHT: f32 = 60.0;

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

const INTER_MEDIUM: &str = "inter-medium";
const INTER_SEMIBOLD: &str = "inter-semibold";
const INTER_BOLD: &str = "inter-bold";

pub fn regular(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Proportional)
}

pub fn medium(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Name(INTER_MEDIUM.into()))
}

pub fn semibold(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Name(INTER_SEMIBOLD.into()))
}

pub fn bold(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Name(INTER_BOLD.into()))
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
    visuals.panel_fill = palette.panel;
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
    visuals.menu_corner_radius = CornerRadius::same(RADIUS + 2);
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
    visuals.widgets.noninteractive.bg_fill = palette.panel;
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
        floating_width: 6.0,
        floating_allocated_width: 0.0,
        handle_min_length: 28.0,
        bar_inner_margin: 3.0,
        bar_outer_margin: 2.0,
        dormant_background_opacity: 0.0,
        dormant_handle_opacity: 0.0,
        active_background_opacity: 0.0,
        active_handle_opacity: 0.55,
        interact_handle_opacity: 0.85,
        foreground_color: true,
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
    let inter = include_bytes!("../assets/fonts/InterVariable.ttf");
    let weighted = |weight: f32| {
        let mut data = FontData::from_static(inter);
        data.tweak.coords = VariationCoords::new([(b"wght", weight)]);
        Arc::new(data)
    };
    fonts.font_data.insert("inter".to_owned(), weighted(400.0));
    fonts
        .font_data
        .insert(INTER_MEDIUM.to_owned(), weighted(500.0));
    fonts
        .font_data
        .insert(INTER_SEMIBOLD.to_owned(), weighted(600.0));
    fonts
        .font_data
        .insert(INTER_BOLD.to_owned(), weighted(700.0));

    let noto_emoji = include_bytes!("../assets/fonts/NotoEmoji.ttf");
    fonts.font_data.insert(
        "noto_emoji".to_owned(),
        Arc::new(FontData::from_static(noto_emoji)),
    );

    fonts
        .families
        .entry(FontFamily::Proportional)
        .or_default()
        .insert(0, "inter".to_owned());
    fonts
        .families
        .entry(FontFamily::Proportional)
        .or_default()
        .insert(1, "noto_emoji".to_owned());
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
    for name in [INTER_MEDIUM, INTER_SEMIBOLD, INTER_BOLD] {
        let mut family = vec![name.to_owned()];
        family.extend(fallbacks.iter().cloned());
        fonts.families.insert(FontFamily::Name(name.into()), family);
    }

    // Inter draws Latin, Greek, and Cyrillic and nothing else, and the faces
    // egui bundles add no more, so a title in any other script arrives as a
    // row of tofu boxes. Shipping the fonts that would cover them is not an
    // option -- Noto CJK alone is ten times this binary -- but a desktop that
    // displays a script already carries a face for it. Borrow those and append
    // them to each family, after Inter so Latin text keeps its shape and after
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
    AudioLines,
    BadgeCheck,
    Bookmark,
    BookmarkFilled,
    Car,
    Cast,
    Check,
    ChevronDown,
    ChevronLeft,
    ChevronRight,
    ChevronUp,
    CircleAlert,
    CircleCheck,
    CirclePlay,
    CirclePlus,
    CircleX,
    Clock,
    Compass,
    Copy,
    Disc,
    Ellipsis,
    Expand,
    ExternalLink,
    Gamepad,
    Globe,
    GripVertical,
    Headphones,
    Heart,
    HeartFilled,
    House,
    HouseFilled,
    Info,
    Laptop,
    Library,
    LibraryFilled,
    ListEnd,
    ListMusic,
    ListPlus,
    ListVideo,
    Loader,
    Lock,
    LogOut,
    Mic,
    Minus,
    Monitor,
    Moon,
    Music,
    Pause,
    PauseFilled,
    PanelLeft,
    Pin,
    PinOff,
    Pencil,
    Play,
    PlayFilled,
    Plus,
    Puzzle,
    PuzzleFilled,
    Radio,
    Refresh,
    Repeat,
    Repeat1,
    Search,
    SearchFilled,
    Settings,
    SettingsFilled,
    Shrink,
    Shuffle,
    SkipBack,
    SkipBackFilled,
    SkipForward,
    SkipForwardFilled,
    Smartphone,
    Sparkles,
    Speaker,
    Square,
    SquarePen,
    Sun,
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
    Zap,
}

const ICONS: &[(Icon, &str, &[u8])] = icons! {
    ArrowLeft => "arrow-left",
    ArrowRight => "arrow-right",
    AudioLines => "audio-lines",
    BadgeCheck => "badge-check",
    Bookmark => "bookmark",
    BookmarkFilled => "bookmark-filled",
    Car => "car",
    Cast => "cast",
    Check => "check",
    ChevronDown => "chevron-down",
    ChevronLeft => "chevron-left",
    ChevronRight => "chevron-right",
    ChevronUp => "chevron-up",
    CircleAlert => "circle-alert",
    CircleCheck => "circle-check",
    CirclePlay => "circle-play",
    CirclePlus => "circle-plus",
    CircleX => "circle-x",
    Clock => "clock",
    Compass => "compass",
    Copy => "copy",
    Disc => "disc-3",
    Ellipsis => "ellipsis",
    Expand => "expand",
    ExternalLink => "external-link",
    Gamepad => "gamepad-2",
    Globe => "globe",
    GripVertical => "grip-vertical",
    Headphones => "headphones",
    Heart => "heart",
    HeartFilled => "heart-filled",
    House => "house",
    HouseFilled => "house-filled",
    Info => "info",
    Laptop => "laptop",
    Library => "library",
    LibraryFilled => "library-filled",
    ListEnd => "list-end",
    ListMusic => "list-music",
    ListPlus => "list-plus",
    ListVideo => "list-video",
    Loader => "loader-circle",
    Lock => "lock",
    LogOut => "log-out",
    Mic => "mic",
    Minus => "minus",
    Monitor => "monitor",
    Moon => "moon",
    Music => "music",
    Pause => "pause",
    PauseFilled => "pause-filled",
    PanelLeft => "panel-left",
    Pin => "pin",
    PinOff => "pin-off",
    Pencil => "pencil",
    Play => "play",
    PlayFilled => "play-filled",
    Plus => "plus",
    Puzzle => "puzzle",
    PuzzleFilled => "puzzle-filled",
    Radio => "radio",
    Refresh => "refresh-cw",
    Repeat => "repeat",
    Repeat1 => "repeat-1",
    Search => "search",
    SearchFilled => "search-filled",
    Settings => "settings",
    SettingsFilled => "settings-filled",
    Shrink => "shrink",
    Shuffle => "shuffle",
    SkipBack => "skip-back",
    SkipBackFilled => "skip-back-filled",
    SkipForward => "skip-forward",
    SkipForwardFilled => "skip-forward-filled",
    Smartphone => "smartphone",
    Sparkles => "sparkles",
    Speaker => "speaker",
    Square => "square",
    SquarePen => "square-pen",
    Sun => "sun",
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
    Zap => "zap",
};

impl Icon {
    pub fn uri(self) -> &'static str {
        ICONS
            .iter()
            .find(|(icon, _, _)| *icon == self)
            .map_or("", |(_, uri, _)| *uri)
    }

    /// The solid companion an active navigation item wears, if it has one.
    pub fn filled(self) -> Self {
        match self {
            Icon::House => Icon::HouseFilled,
            Icon::Search => Icon::SearchFilled,
            Icon::Library => Icon::LibraryFilled,
            Icon::Puzzle => Icon::PuzzleFilled,
            Icon::Settings => Icon::SettingsFilled,
            Icon::Heart => Icon::HeartFilled,
            Icon::Bookmark => Icon::BookmarkFilled,
            other => other,
        }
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

/// The floating material every pane, dock, and round control is cut from:
/// a soft shadow, a translucent sheet, and a lit rim. Nothing is blurred
/// here; the room behind it already is.
pub fn glass_shape(palette: &Palette, rect: egui::Rect, radius: u8) -> egui::Shape {
    let corner = CornerRadius::same(radius);
    let shadow = egui::epaint::Shadow {
        offset: [0, 10],
        blur: 34,
        spread: 0,
        color: Color32::from_black_alpha(if palette.dark { 86 } else { 26 }),
    };
    egui::Shape::Vec(vec![
        shadow.as_shape(rect, corner).into(),
        egui::epaint::RectShape::new(
            rect,
            corner,
            palette.glass(),
            Stroke::new(1.0, palette.rim()),
            egui::StrokeKind::Inside,
        )
        .into(),
    ])
}

pub fn paint_glass(ui: &egui::Ui, palette: &Palette, rect: egui::Rect, radius: u8) {
    ui.painter().add(glass_shape(palette, rect, radius));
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
            0.9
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

/// The app's mark, the accent disc with the play triangle, drawn the same
/// wherever it appears.
pub fn logo(ui: &egui::Ui, center: egui::Pos2, diameter: f32, disc: Color32, glyph: Color32) {
    ui.painter().circle_filled(center, diameter / 2.0, disc);
    let icon_size = diameter * 0.45;
    let icon_rect = egui::Rect::from_center_size(
        center + play_glyph_offset(Icon::PlayFilled, icon_size),
        Vec2::splat(icon_size),
    );
    Icon::PlayFilled
        .image(glyph, icon_size)
        .paint_at(ui, icon_rect);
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
            0.94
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

/// A round button cut from glass: the navigation arrows, a shelf's
/// paddles, the stage's chevron. Disabled, it keeps its place and dims.
pub fn glass_button(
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
        paint_glass(ui, palette, face, radius);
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
        palette.on_text()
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
            (true, false) => palette.text,
            (true, true) => palette.text_hover(),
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
    let font = semibold(14.5);
    let ink = if primary {
        palette.on_text()
    } else if lit {
        palette.accent
    } else {
        palette.text
    };
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, ink);
    let icon_size = 16.0;
    let content = icon_size + 8.0 + galley.size().x;
    // a primary pill never shrinks below a comfortable target.
    let width = (content + 44.0).max(if primary { 124.0 } else { 0.0 });
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 44.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let hovered = response.hovered() || response.has_focus();
        let face = pressed(rect, &response);
        let fill = match (primary, hovered) {
            (true, false) => palette.text,
            (true, true) => palette.text_hover(),
            (false, false) => palette.surface_hover,
            (false, true) => palette.surface_active,
        };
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
        let fill = if hovered {
            palette.surface_active
        } else {
            palette.surface_hover
        };
        ui.painter()
            .circle_filled(face.center(), face.width() / 2.0, fill);
        paint_icon(
            ui,
            icon,
            face,
            18.0,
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
fn paint_spinner(ui: &mut egui::Ui, center: egui::Pos2, size: f32, color: Color32) {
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

/// A truncated single-line title: bold, and set tight.
pub fn title(ui: &mut egui::Ui, label: impl Into<String>, size: f32, color: Color32) -> Response {
    let label = label.into();
    // joined scripts keep their natural spacing.
    if crate::bidi::is_rtl(&label) {
        return text(ui, label, bold(size), color);
    }
    ui.add(
        egui::Label::new(
            egui::RichText::new(label)
                .font(bold(size))
                .extra_letter_spacing(tracking(size))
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
            font_id: bold(size),
            extra_letter_spacing: tracking(size),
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
    title(ui, label, 38.0, palette.text)
}

pub fn section_title(ui: &mut egui::Ui, palette: &Palette, label: &str) -> Response {
    title(ui, label, 22.0, palette.text)
}

pub fn subtle(ui: &mut egui::Ui, palette: &Palette, label: &str) -> Response {
    text(ui, label, regular(13.0), palette.secondary)
}
