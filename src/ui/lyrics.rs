//! The words of the playing track, in a side panel that follows the song.

use egui::{Align, Color32, Frame, Layout, Margin, Rect, Sense, UiBuilder, pos2, vec2};

use crate::app::App;
use crate::i18n::{gettext, pgettext};
use crate::lyrics::Spot;
use crate::model::{Action, Loadable};
use crate::theme::{self, Icon};

use super::lyric_dots;
use super::lyric_glow;
use super::lyric_motion::{self, Motion, Placement};
use super::widgets;

const LINE_SIZE: f32 = 33.0;
const LINE_GAP: f32 = 20.0;
/// The room left at each side of the lyrics in the panel, in points.
const LYRICS_SIDE_PAD: i8 = 16;
/// The gap between lines in full screen, wider than the panel's.
const FULLSCREEN_LINE_GAP: f32 = 27.0;
/// Where the line being sung sits, as a fraction of the visible lyrics from
/// the top: high up, so the lines to come fill most of the view.
const SUNG_LINE_AT: f32 = 0.2;
/// Where the line being sung sits in the side panel, as a share of the way
/// down it: a little above the middle, as in Spicy Lyrics.
const PANEL_SUNG_AT: f32 = 0.42;

/// How much bigger the line being sung is in full screen.
const SUNG_LINE_GROWTH: f32 = 1.15;

/// How far the top of a `line_height` row sits from the top of the view when
/// it is scrolled to where a sung line sits. A row too tall to rise that far
/// sits at the top instead.
fn above_sung_line(viewport: f32, line_height: f32) -> f32 {
    (viewport * SUNG_LINE_AT - line_height / 2.0).max(0.0)
}

/// Scrolls so the middle of `line` sits `at` of the way down the visible
/// lyrics.
fn show_sung_line(
    ui: &egui::Ui,
    line: Rect,
    at: f32,
    animation: Option<egui::style::ScrollAnimation>,
) {
    let above = (ui.clip_rect().height() * at - line.height() / 2.0).max(0.0);
    let target = Rect::from_min_max(pos2(line.left(), line.top() - above), line.max);
    match animation {
        Some(animation) => ui.scroll_to_rect_animation(target, Some(Align::Min), animation),
        None => ui.scroll_to_rect(target, Some(Align::Min)),
    }
}
/// Whether the lyrics take up following again by themselves after a scroll by
/// hand. Off: only the Follow button, or a click on a line, brings them back.
const FOLLOWS_AGAIN_BY_ITSELF: bool = false;
/// How long the lyrics are left alone after a scroll by hand before they may
/// follow the song again, as in Spicy Lyrics.
const FOLLOW_AGAIN_SECONDS: f64 = 0.75;
/// How much of the line being sung has to show for that, in points.
const FOLLOW_AGAIN_SHOWING: f32 = 5.0;

/// Takes up following again after a scroll by hand, once the lyrics have been
/// left alone for a moment and some of `line`, the one being sung, is in view.
/// A reader who is further off keeps their place until the song gets there.
fn follow_again(app: &mut App, ui: &egui::Ui, line: Rect) {
    if !FOLLOWS_AGAIN_BY_ITSELF || app.lyrics_following {
        return;
    }
    let Some(scrolled_at) = app.lyrics_scrolled_at else {
        return;
    };
    let (now, holding) = ui.input(|input| (input.time, input.pointer.primary_down()));
    let wait = scrolled_at + FOLLOW_AGAIN_SECONDS - now;
    if wait > 0.0 {
        // A paused song draws nothing new by itself, so ask for the frame.
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f64(wait));
        return;
    }
    let view = ui.clip_rect();
    let showing = line.bottom().min(view.bottom()) - line.top().max(view.top());
    if !holding && showing >= FOLLOW_AGAIN_SHOWING {
        app.actions.push(Action::ResumeLyricsFollow);
        ui.ctx().request_repaint();
    }
}

/// The empty room to leave past the last line so the line being sung can
/// rise to where a sung line sits. `content_below` runs from that line's
/// centre to the last line's bottom plus the gap after it: once it already
/// reaches that far, no room is needed, and none is needed when no line is
/// being sung. A row too tall to rise to that position uses the same clamped
/// target as `show_sung_line`.
fn room_after_sung_line(viewport: f32, line_height: f32, content_below: Option<f32>) -> f32 {
    content_below.map_or(0.0, |below| {
        (viewport - above_sung_line(viewport, line_height) - line_height / 2.0 - below).max(0.0)
    })
}

/// The room from the sung line's centre to the last line's bottom, plus the
/// gap the drawing loop leaves after the last line.
fn content_below_sung_line(
    sung_center: Option<f32>,
    last_bottom: f32,
    trailing_gap: f32,
) -> Option<f32> {
    sung_center.map(|center| (last_bottom - center).max(0.0) + trailing_gap)
}

/// The room to leave past the last lyric line. Timed words leave only what
/// the sung line still needs to rise; words without timing have no line to
/// raise, so they keep just this small floor.
const UNSYNCED_END_ROOM: f32 = 60.0;

fn end_room(viewport: f32, synced: bool, line_height: f32, content_below: Option<f32>) -> f32 {
    if synced {
        room_after_sung_line(viewport, line_height, content_below)
    } else {
        UNSYNCED_END_ROOM
    }
}

/// How long a line takes to light up when it starts being sung.
const LIGHT_UP_SECONDS: f32 = 0.22;
/// How long a line that has been sung takes to let its light go: slowly, so
/// it lingers while the next one starts instead of snapping dim.
const LIGHT_DOWN_SECONDS: f32 = 0.8;
/// How long the panel takes to move to the next line.
const LINE_SCROLL_SECONDS: f32 = 0.6;
/// A timed syllable lights up over at least this long, so a short one does
/// not flick on; longer is softer.
const MIN_LIGHT_MS: f32 = 320.0;
/// It starts this much before the syllable is sung, so the light arrives
/// with the voice rather than after it.
const LIGHT_LEAD_MS: f32 = 60.0;

/// How long a line takes to settle to its place in the fall-off.
const FADE_SECONDS: f32 = 0.6;

/// How long a unit of weight (about one syllable) takes to sing at an
/// ordinary pace, to tell a line sung to its end from one followed by a
/// pause.
const NATURAL_MS_PER_WEIGHT: f32 = 330.0;

/// A line whose gap to the next is longer than this many times its natural
/// time is taken as followed by a pause, and its words light up at the
/// natural pace.
const PAUSE_FACTOR: f32 = 1.5;

/// How much of a gap the words of a line that fills it light up in, so the
/// last one is lit a little before the next line starts.
const FILLED_GAP: f32 = 0.92;

fn blend(from: egui::Color32, to: egui::Color32, t: f32) -> egui::Color32 {
    let t = t.clamp(0.0, 1.0);
    egui::Color32::from(egui::Rgba::from(from) * (1.0 - t) + egui::Rgba::from(to) * t)
}

/// What a line `grown` times its quiet size is drawn from: the size its
/// letters are laid out at, as a multiple of the quiet size, and how far
/// that picture is then scaled. Letters are only ever drawn at the quiet
/// and the sung size. The font atlas keeps every letter at every size it
/// was asked for until it is full, so a line growing through a size of its
/// own each frame fills it with letters used once, up to a gigabyte (#954).
fn drawn_from(grown: f32) -> (f32, f32) {
    if grown < (1.0 + SUNG_LINE_GROWTH) / 2.0 {
        (1.0, grown)
    } else {
        (SUNG_LINE_GROWTH, grown / SUNG_LINE_GROWTH)
    }
}

/// `galley` drawn `scale` times as large, from the letters it already has
/// in the font atlas.
fn scaled(galley: std::sync::Arc<egui::Galley>, scale: f32) -> std::sync::Arc<egui::Galley> {
    if scale == 1.0 {
        return galley;
    }
    let mut shape = egui::epaint::TextShape::new(pos2(0.0, 0.0), galley, Color32::TRANSPARENT);
    shape.transform(egui::emath::TSTransform::from_scaling(scale));
    // That scales the rows and their letters, and leaves each glyph where
    // and as large as it was laid out. The emoji plugin paints its pictures
    // from the glyphs, so they go along.
    for placed in &mut std::sync::Arc::make_mut(&mut shape.galley).rows {
        for glyph in &mut std::sync::Arc::make_mut(&mut placed.row).glyphs {
            glyph.pos *= scale;
            glyph.advance_width *= scale;
            glyph.line_height *= scale;
            glyph.font_ascent *= scale;
            glyph.font_height *= scale;
            glyph.font_face_ascent *= scale;
            glyph.font_face_height *= scale;
            glyph.uv_rect.offset *= scale;
            glyph.uv_rect.size *= scale;
        }
    }
    shape.galley
}

/// How the cover is made into the backdrop under the lyrics: softer, more
/// vivid and a little darker than the one behind the window, as in Spicy
/// Lyrics.
const PANEL_LOOK: crate::images::BackdropLook = crate::images::BackdropLook {
    blur: 10.0,
    saturation: 2.0,
    contrast: 1.3,
    brightness: 0.7,
};
/// How much of the plate that backdrop covers, from 0 to 1; 0 turns it off.
const PANEL_BACKGROUND_ALPHA: f32 = 0.92;
/// The layers of the backdrop, each the cover turning and drifting at its
/// own pace, the upper ones fainter: how fast it turns (radians a second,
/// negative the other way), how much larger than the panel it is drawn so it
/// has room to move, how far it drifts, where its drift starts, and how much
/// of the backdrop's opacity it has.
const PANEL_BACKGROUND_LAYERS: [(f32, f32, f32, f32, f32); 2] =
    [(0.16, 1.25, 0.07, 0.0, 1.0), (-0.11, 1.6, 0.08, 2.0, 0.55)];
/// How much of the panel's height is left empty above the first line, so
/// the song starts without a wide blank.
const PANEL_TOP_ROOM: f32 = 0.26;

/// The backdrop under the lyrics: the playing song's cover, blurred and
/// vivid, slowly turning, filling the plate `plate` with corners `radius`
/// wide. A new cover comes up over the old one.
fn panel_background(app: &mut App, ui: &egui::Ui, plate: Rect, radius: f32, top_room: f32) {
    if PANEL_BACKGROUND_ALPHA <= 0.0 || !app.palette.dark {
        return;
    }
    if app.settings.holiday_decor && super::player_bar::holiday_season(ui.ctx()) {
        // The part of the winter scene that lies under the panel. Over the
        // window buttons it darkens towards the top, so that the picture
        // does not show as a grey bar there and the buttons stay clear.
        super::holiday_scene::paint(ui, ui.ctx().viewport_rect(), plate, radius, 1.0, false);
        if top_room > 0.0 {
            top_shade(ui, plate, radius, top_room + 12.0);
        }
        return;
    }
    let art = app
        .now_playing()
        .and_then(|now| now.art_small.or(now.art_url));
    let art = super::steady_art(ui, "lyrics", art);
    let Some(texture) = app
        .lyrics_backdrop
        .texture_with(ui.ctx(), app.backend.art(), art.as_deref(), PANEL_LOOK)
        .cloned()
    else {
        return;
    };
    let (from, to, progress) = super::fade_between(ui, "lyrics", texture);
    let time = ui.input(|input| input.time) as f32;
    let painter = ui.painter().with_clip_rect(plate.expand(1.0));
    let alpha = PANEL_BACKGROUND_ALPHA.clamp(0.0, 1.0);
    let covers = from
        .into_iter()
        .map(|from| (from, 1.0))
        .chain([(to, progress)]);
    for (cover, opacity) in covers {
        for (turn, zoom, drift, phase, share) in PANEL_BACKGROUND_LAYERS {
            paint_background(
                &painter,
                plate,
                radius,
                cover.id(),
                (time, turn, zoom, drift, phase),
                Color32::WHITE.gamma_multiply(alpha * opacity * share),
            );
        }
    }
    // It keeps moving, so the panel redraws while it is open.
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_millis(33));
}

/// A shade over the top of `plate`, darkest at its upper edge and gone
/// `height` lower, that follows the rounded top corners of radius `radius`.
fn top_shade(ui: &egui::Ui, plate: Rect, radius: f32, height: f32) {
    const ROWS: usize = 24;
    const DARKEST: f32 = 190.0;
    let radius = radius.clamp(0.0, plate.width() / 2.0).min(height);
    let mut mesh = egui::Mesh::default();
    for row in 0..=ROWS {
        let share = row as f32 / ROWS as f32;
        let down = share * height;
        // How far in the plate's edge is at this depth, round the corner.
        let inset = if down < radius {
            radius
                - (radius * radius - (radius - down) * (radius - down))
                    .max(0.0)
                    .sqrt()
        } else {
            0.0
        };
        let fade = (1.0 - share) * (1.0 - share) * (3.0 - 2.0 * (1.0 - share));
        let colour = Color32::from_black_alpha((DARKEST * fade) as u8);
        let y = plate.top() + down;
        mesh.colored_vertex(pos2(plate.left() + inset, y), colour);
        mesh.colored_vertex(pos2(plate.right() - inset, y), colour);
        if row > 0 {
            let at = (row * 2) as u32;
            mesh.add_triangle(at - 2, at - 1, at);
            mesh.add_triangle(at - 1, at + 1, at);
        }
    }
    ui.painter().add(egui::Shape::mesh(mesh));
}

/// A rounded rectangle filled with a square picture that covers it, turned
/// by an angle that follows `time`. The shape is a fan of triangles from its
/// middle, and each point takes its colour from where it falls on the turned
/// picture.
fn paint_background(
    painter: &egui::Painter,
    rect: Rect,
    radius: f32,
    texture: egui::TextureId,
    (time, turn, zoom, drift, phase): (f32, f32, f32, f32, f32),
    tint: Color32,
) {
    use std::f32::consts::{FRAC_PI_2, PI};
    let radius = radius.clamp(0.0, rect.width().min(rect.height()) / 2.0);
    let mut outline = Vec::new();
    for (corner, start) in [
        (pos2(rect.right() - radius, rect.top() + radius), -FRAC_PI_2),
        (pos2(rect.right() - radius, rect.bottom() - radius), 0.0),
        (
            pos2(rect.left() + radius, rect.bottom() - radius),
            FRAC_PI_2,
        ),
        (pos2(rect.left() + radius, rect.top() + radius), PI),
    ] {
        for step in 0..=6 {
            let angle = start + FRAC_PI_2 * step as f32 / 6.0;
            outline.push(corner + vec2(angle.cos(), angle.sin()) * radius);
        }
    }
    let centre = rect.center();
    let side = rect.width().max(rect.height()) * zoom;
    let (sin, cos) = (time * turn).sin_cos();
    // The picture also wanders a little, in a loop that does not repeat.
    let shift = vec2((time * 0.21 + phase).sin(), (time * 0.17 + phase).cos()) * drift;
    let uv = |point: egui::Pos2| {
        let away = (point - centre) / side;
        pos2(
            0.5 + away.x * cos - away.y * sin + shift.x,
            0.5 + away.x * sin + away.y * cos + shift.y,
        )
    };
    let vertex = |pos: egui::Pos2| egui::epaint::Vertex {
        pos,
        uv: uv(pos),
        color: tint,
    };
    let mut mesh = egui::epaint::Mesh::with_texture(texture);
    mesh.vertices.push(vertex(centre));
    mesh.vertices
        .extend(outline.iter().map(|point| vertex(*point)));
    let count = outline.len() as u32;
    for index in 0..count {
        mesh.indices.extend([0, 1 + index, 1 + (index + 1) % count]);
    }
    painter.add(egui::Shape::mesh(mesh));
}

/// How tall the row of an interlude's dots is.
const DOTS_HEIGHT: f32 = 34.0;
/// A full dot's radius, and the space from one dot's centre to the next, as
/// shares of the lyrics' font size.
const DOT_RADIUS: f32 = 0.22;
const DOT_SPACING: f32 = 0.72;

/// The row of dots of an interlude, as laid out this frame.
struct DotsRow {
    /// Where the row is once open, for the view to scroll to.
    place: Rect,
    /// The height it has yet to lose after its wait, which the lines below
    /// will move up by.
    closing: f32,
}

/// The three dots shown while nobody sings, as in Spicy Lyrics, in a row
/// that opens for the wait and closes after it, at the `right` edge when the
/// other voice of a duet comes next. `id` keeps the dots' springs from one
/// frame to the next. `None` outside the wait.
fn interlude_row(
    ui: &mut egui::Ui,
    palette: &theme::Palette,
    id: egui::Id,
    wait: crate::lyrics::Interlude,
    position_ms: u32,
    right: bool,
) -> Option<DotsRow> {
    let Some(open) = wait.openness(position_ms) else {
        ui.data_mut(|data| data.remove::<lyric_dots::Dots>(id));
        return None;
    };
    let waiting = wait.contains(position_ms);
    // With less motion asked for, the row opens and closes at once and the
    // dots only fill.
    let still = crate::motion::reduced(ui.ctx());
    let open = match still {
        true if waiting => 1.0,
        true => 0.0,
        false => open,
    };
    let full = DOTS_HEIGHT + LINE_GAP;
    // The row's height is all the room it takes, so none of it is left to
    // jump away when it goes.
    let gap = std::mem::replace(&mut ui.spacing_mut().item_spacing.y, 0.0);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), full * open), Sense::hover());
    ui.spacing_mut().item_spacing.y = gap;
    let place = Rect::from_min_size(rect.min, vec2(rect.width(), DOTS_HEIGHT));
    let row = DotsRow {
        place,
        closing: if waiting { 0.0 } else { full * open },
    };
    if !waiting {
        return Some(row);
    }
    let (from, to) = (wait.from_ms, wait.to_ms);
    let targets = lyric_dots::targets(position_ms, from, to);
    let (poses, (size, fade)) = if still {
        (targets, (1.0, 1.0))
    } else {
        // The time since the last frame, however long ago that was.
        let dt = ui.input(|input| input.unstable_dt);
        let mut dots = ui
            .data(|data| data.get_temp::<lyric_dots::Dots>(id))
            .unwrap_or_else(lyric_dots::Dots::waiting);
        let poses = dots.follow(targets, dt);
        ui.data_mut(|data| data.insert_temp(id, dots));
        (poses, lyric_dots::group(position_ms, from, to))
    };
    if size > 0.01 {
        paint_dots(ui.painter(), palette, place, right, poses, size, fade);
    }
    Some(row)
}

/// How far the light round a dot reaches, in dot radii, and how bright it is
/// at the dot, from 0 to 1.
const DOT_GLOW_REACH: f32 = 3.2;
const DOT_GLOW_STRENGTH: f32 = 0.45;

/// Draws the three dots at one side of `place`, the group `size` times its
/// full size about its middle.
fn paint_dots(
    painter: &egui::Painter,
    palette: &theme::Palette,
    place: Rect,
    right: bool,
    poses: [lyric_dots::Pose; 3],
    size: f32,
    fade: f32,
) {
    let radius = LINE_SIZE * DOT_RADIUS;
    let spacing = LINE_SIZE * DOT_SPACING;
    let from_edge = 4.0 + spacing + radius;
    let x = if right {
        place.right() - from_edge
    } else {
        place.left() + from_edge
    };
    let middle = pos2(x, place.center().y);
    for (index, pose) in poses.into_iter().enumerate() {
        let away = vec2((index as f32 - 1.0) * spacing, pose.lift * LINE_SIZE);
        let centre = middle + away * size;
        let reach = radius * pose.scale * size;
        // A soft light round the dot, as round the words being sung: it
        // comes with the dot's own brightness.
        let [r, g, b, _] = palette.text.to_array();
        super::holiday_lights::glow_dot(
            painter,
            centre,
            reach * DOT_GLOW_REACH,
            [r, g, b],
            DOT_GLOW_STRENGTH * pose.opacity * fade,
        );
        painter.circle_filled(
            centre,
            reach,
            palette.text.gamma_multiply(0.85 * pose.opacity * fade),
        );
    }
}

/// How visible a line is by where it sits from what is being sung: the lines
/// to come, from `started` on, stay readable and fall away with distance; the
/// ones sung fall away faster, counted back from `reference`. A line being
/// sung returns the part of it still to be sung, which its words light up
/// from.
fn line_opacity(index: usize, sung: bool, started: usize, reference: usize, synced: bool) -> f32 {
    if !synced {
        return 0.75;
    }
    // The lines to come stay readable but well below the white of what is
    // sung, and so does the part of the line still to be sung.
    if sung {
        UNSUNG_PART
    } else if index >= started {
        (UPCOMING_NEXT - 0.08 * (index - started) as f32).max(UPCOMING_LEAST)
    } else {
        (SUNG_NEXT - 0.07 * reference.saturating_sub(index + 1) as f32).max(0.08)
    }
}

/// How many lines away from what is being sung a line is, for how blurred it
/// is: 0 for the line being sung and for lyrics with no times.
fn line_distance(
    index: usize,
    sung: bool,
    started: usize,
    reference: usize,
    synced: bool,
) -> usize {
    if !synced || sung {
        0
    } else if index >= started {
        index + 1 - started
    } else {
        reference.saturating_sub(index).max(1)
    }
}

/// A line out of focus is blurred by this much for each line it is from the
/// one being sung, up to `BLUR_LEVELS` lines, a hair less than in Spicy Lyrics
/// (1.25). The blurs are whole steps, so each is made once and kept.
const BLUR_STEP: f32 = 1.22;
const BLUR_LEVELS: f32 = 5.0;
/// How much of that the lines still to come are blurred.
const BLUR_AHEAD: f32 = 0.4;

/// How bright, from 0 to 1, the line after the one being sung is, and how
/// low the lines further on fall.
const UPCOMING_NEXT: f32 = 0.46;
const UPCOMING_LEAST: f32 = 0.14;
/// The part of the line being sung that has not been sung yet.
const UNSUNG_PART: f32 = 0.30;
/// The line just before the one being sung, once it has faded.
const SUNG_NEXT: f32 = 0.30;

/// A background voice's size next to the line's, how bright its sung words
/// get, and how much dimmer its other words are than the line's.
const BACKGROUND_SIZE: f32 = 0.75;
const BACKGROUND_LIT: f32 = 0.72;
const BACKGROUND_DIM: f32 = 0.85;
/// How much of the width the two voices of a duet leave free on the far side.
const DUET_INSET: f32 = 0.15;

/// Where across the panel a line goes: the width it leaves free, and whether
/// it hugs the right edge, as the other voice of a duet does.
#[derive(Clone, Copy, Default)]
struct Side {
    inset: f32,
    right: bool,
}

/// The plate under the pointer on a line that can be clicked: how long it
/// takes to come, how far it reaches past the line, its corners, and how
/// opaque white it is, out of 255.
const HOVER_SECONDS: f32 = 0.15;
const HOVER_PAD: (f32, f32) = (10.0, 6.0);
const HOVER_RADIUS: f32 = 12.0;
const HOVER_ALPHA: f32 = 26.0;
/// How far toward lit a line under the pointer is brightened.
const HOVER_LIGHT: f32 = 0.7;

/// How long after its end a syllable is still moving: by then its springs have
/// come to rest.
const SETTLE_MS: f32 = 1_800.0;
/// How strong the light around the words being sung is: 1 as in Spicy Lyrics,
/// 0 turns it off.
const GLOW_STRENGTH: f32 = 1.0;
/// How opaque a syllable's light is when its glow is 1, and how far it
/// spreads, as a share of the font size.
const WORD_GLOW: f32 = 0.35;
const WORD_GLOW_SPREAD: f32 = 0.075;
/// The same for each letter of a held syllable, which shines far more.
const LETTER_GLOW: f32 = 1.85;
const LETTER_GLOW_SPREAD: f32 = 0.2;
/// A light fainter than this is not drawn.
const FAINTEST_GLOW: f32 = 0.02;
/// The soft edge of the fill inside a letter of a held syllable, as a share of
/// the font size.
const LETTER_FEATHER: f32 = 0.15;

/// How far through its words the line being sung is, by the clock: the
/// lyrics carry a time for each line, not for each word. Used for lines that
/// have no end time of their own.
fn line_progress(lyrics: &crate::lyrics::Lyrics, index: usize, position_ms: u32) -> f32 {
    let Some(at) = lyrics.lines[index].at_ms else {
        return 0.0;
    };
    let until = lyrics
        .lines
        .get(index + 1)
        .and_then(|next| next.at_ms)
        .unwrap_or(at + 4_000);
    let gap = until.saturating_sub(at).max(1) as f32;
    // A line that fills its gap is sung across all of it; one followed by a
    // pause is sung at an ordinary pace and then waits.
    let natural = lyric_units(&lyrics.lines[index].text)
        .iter()
        .map(|unit| unit.weight)
        .sum::<f32>()
        .max(1.0)
        * NATURAL_MS_PER_WEIGHT;
    let sung = if gap <= natural * PAUSE_FACTOR {
        gap * FILLED_GAP
    } else {
        natural * 1.25
    };
    (position_ms.saturating_sub(at) as f32 / sung).clamp(0.0, 1.0)
}

/// The position the lyrics follow: the song's, moved by the setting.
fn lyric_position(app: &App, position_ms: u32) -> u32 {
    (i64::from(position_ms) + i64::from(app.settings.lyrics_offset_ms))
        .clamp(0, i64::from(u32::MAX)) as u32
}

/// A piece of a line that lights up as one: a word, or one character of a
/// script written without spaces.
struct Unit {
    text: String,
    space_after: bool,
    /// How long it takes to sing next to the others: about one for a
    /// syllable.
    weight: f32,
    /// When it is sung, in the song's milliseconds, if the source times it.
    span: Option<(u32, u32)>,
    /// Stuck to the next unit: a line does not break between them.
    glue: bool,
}

/// The weight of one character of a script written without spaces: a small
/// kana or a mark is sung with the one before it, and punctuation barely
/// takes time.
fn wide_weight(c: char) -> f32 {
    match c {
        'ゃ' | 'ゅ' | 'ょ' | 'ぁ' | 'ぃ' | 'ぅ' | 'ぇ' | 'ぉ' | 'ゎ' | 'ャ' | 'ュ' | 'ョ'
        | 'ァ' | 'ィ' | 'ゥ' | 'ェ' | 'ォ' | 'ヮ' => 0.4,
        'っ' | 'ッ' => 0.6,
        '、' | '。' | '，' | '．' | '！' | '？' | '・' | '「' | '」' | '『' | '』' | '（'
        | '）' => 0.2,
        _ => 1.0,
    }
}

/// The weight of a word: its syllables, counted as groups of vowels.
fn word_weight(word: &str) -> f32 {
    let mut groups = 0;
    let mut in_group = false;
    for c in word.chars() {
        let vowel = matches!(
            c.to_lowercase().next().unwrap_or(c),
            'a' | 'e'
                | 'i'
                | 'o'
                | 'u'
                | 'y'
                | 'à'
                | 'á'
                | 'â'
                | 'ã'
                | 'ä'
                | 'å'
                | 'è'
                | 'é'
                | 'ê'
                | 'ë'
                | 'ì'
                | 'í'
                | 'î'
                | 'ï'
                | 'ò'
                | 'ó'
                | 'ô'
                | 'õ'
                | 'ö'
                | 'ù'
                | 'ú'
                | 'û'
                | 'ü'
                | 'ý'
                | 'ÿ'
                | 'а'
                | 'е'
                | 'ё'
                | 'и'
                | 'о'
                | 'у'
                | 'ы'
                | 'э'
                | 'ю'
                | 'я'
        );
        if vowel && !in_group {
            groups += 1;
        }
        in_group = vowel;
    }
    if groups == 0 {
        // No vowels: a word of consonants, a number or a mark.
        if word.chars().any(char::is_alphanumeric) {
            1.0
        } else {
            0.2
        }
    } else {
        groups as f32
    }
}

/// Whether `c` is written without spaces between words, so each character
/// is its own unit.
fn is_wide(c: char) -> bool {
    matches!(
        c as u32,
        0x3040..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xAC00..=0xD7AF | 0xFF00..=0xFFEF
    )
}

fn lyric_units(text: &str) -> Vec<Unit> {
    fn push(units: &mut Vec<Unit>, word: &mut String, space_after: bool) {
        if !word.is_empty() {
            let weight = if word.chars().count() == 1 && word.chars().all(is_wide) {
                word.chars().next().map_or(1.0, wide_weight)
            } else {
                word_weight(word)
            };
            units.push(Unit {
                text: std::mem::take(word),
                space_after,
                weight,
                span: None,
                glue: false,
            });
        } else if space_after && let Some(last) = units.last_mut() {
            last.space_after = true;
        }
    }
    let mut units = Vec::new();
    let mut word = String::new();
    for c in text.chars() {
        if c.is_whitespace() {
            push(&mut units, &mut word, true);
        } else if is_wide(c) {
            push(&mut units, &mut word, false);
            word.push(c);
            push(&mut units, &mut word, false);
        } else if matches!(c, '-' | '\u{2010}' | '\u{2013}' | '\u{2014}') {
            // A line may break after a hyphen or a dash, and each part of
            // "oh-oh-oh" lights up on its own.
            word.push(c);
            push(&mut units, &mut word, false);
        } else {
            word.push(c);
        }
    }
    push(&mut units, &mut word, false);
    units
}

/// One line of words laid out by hand, so each word can take its own colour:
/// `base` for the words still to come, `lit` for the ones sung, and the one
/// being sung between. `progress` is how much of the line is sung and `glow`
/// how much the line is the one being sung at all. With `timed`, the
/// syllables and the song's position, each syllable lights up at its own time
/// instead of by the line's `progress`.
#[allow(clippy::too_many_arguments)]
fn flow_line(
    ui: &mut egui::Ui,
    text: &str,
    font: egui::FontId,
    base: Color32,
    lit: Color32,
    glow: f32,
    progress: f32,
    blur: f32,
    timed: Option<(&[crate::lyrics::Word], u32)>,
    side: Side,
    salt: egui::Id,
    sense: Sense,
) -> egui::Response {
    let full = ui.available_width();
    let width = (full - side.inset).max(0.0);
    let source: Vec<Unit> = match timed {
        Some((words, _)) if !words.is_empty() => words
            .iter()
            .map(|word| Unit {
                text: word.text.clone(),
                space_after: !word.joined,
                weight: 1.0,
                span: Some((word.from_ms, word.to_ms)),
                glue: word.joined,
            })
            .collect(),
        _ => lyric_units(text),
    };
    let units = {
        let measure = |text: &str| {
            ui.painter()
                .layout_no_wrap(text.to_owned(), font.clone(), Color32::PLACEHOLDER)
                .size()
                .x
        };
        let mut fitted = Vec::new();
        for unit in source {
            let wide = measure(&unit.text);
            // A panel too narrow to say anything about (not laid out yet)
            // cuts nothing: the words stay whole.
            if wide <= width || width < 60.0 {
                fitted.push(unit);
                continue;
            }
            // A word wider than the line, like a long "wooooah" or a line of
            // Japanese with no spaces, is cut into pieces that fit rather than
            // running off the panel. Each piece takes as many letters as the
            // row holds, so the rest is left for the next one.
            let mut chunks: Vec<String> = vec![String::new()];
            let mut used = 0.0;
            for letter in unit.text.chars() {
                let size = measure(letter.encode_utf8(&mut [0; 4]));
                if used + size > width * 0.96 && !chunks.last().is_some_and(String::is_empty) {
                    chunks.push(String::new());
                    used = 0.0;
                }
                chunks.last_mut().expect("one piece").push(letter);
                used += size;
            }
            let count = chunks.len();
            for (index, chunk) in chunks.into_iter().enumerate() {
                fitted.push(Unit {
                    text: chunk,
                    space_after: unit.space_after && index + 1 == count,
                    weight: unit.weight / count as f32,
                    span: unit.span,
                    glue: false,
                });
            }
        }
        fitted
    };
    let galleys: Vec<_> = units
        .iter()
        .map(|unit| {
            ui.painter()
                .layout_no_wrap(unit.text.clone(), font.clone(), Color32::PLACEHOLDER)
        })
        .collect();
    let space = ui
        .painter()
        .layout_no_wrap(" ".to_owned(), font.clone(), Color32::PLACEHOLDER)
        .size()
        .x;
    let line_height = galleys
        .iter()
        .map(|galley| galley.size().y)
        .fold(font.size * 1.2, f32::max);
    // A word cut into syllables moves to the next row whole.
    let widths: Vec<f32> = galleys.iter().map(|galley| galley.size().x).collect();
    let mut run = widths.clone();
    for index in (0..units.len().saturating_sub(1)).rev() {
        if units[index].glue {
            run[index] += run[index + 1];
        }
    }
    // A word wider than a whole row cannot move to the next one and fit, so
    // it is broken between its syllables, as Spicy Lyrics breaks it.
    let mut too_long = vec![false; units.len()];
    let mut word_start = 0;
    for index in 0..units.len() {
        if index == 0 || !units[index - 1].glue {
            word_start = index;
        }
        too_long[index] = width >= 60.0 && run[word_start] > width;
    }
    let (mut x, mut y) = (0.0f32, 0.0f32);
    let mut places = Vec::with_capacity(units.len());
    for (index, unit) in units.iter().enumerate() {
        let starts_word = index == 0 || !units[index - 1].glue;
        let needed = if too_long[index] {
            widths[index]
        } else {
            run[index]
        };
        if (starts_word || too_long[index]) && x > 0.0 && x + needed > width {
            x = 0.0;
            y += line_height * 1.1;
        }
        places.push(vec2(x, y));
        x += widths[index] + if unit.space_after { space } else { 0.0 };
    }
    if side.right {
        // Each row ends at the right edge.
        let mut start = 0;
        while start < places.len() {
            let row = places[start].y;
            let end = places[start..]
                .iter()
                .position(|place| place.y != row)
                .map_or(places.len(), |count| start + count);
            let spare = (width - places[end - 1].x - widths[end - 1]).max(0.0);
            for place in &mut places[start..end] {
                place.x += spare;
            }
            start = end;
        }
    }
    let offset = vec2(if side.right { side.inset } else { 0.0 }, 0.0);
    let (rect, response) = ui.allocate_exact_size(vec2(full, y + line_height), sense);
    if ui.is_rect_visible(rect) {
        // A line that can be clicked to seek shows a soft plate under the
        // pointer, as in Spicy Lyrics.
        let hovered = sense.senses_click() && response.hovered();
        let plate = ui
            .ctx()
            .animate_bool_with_time(salt.with("hover"), hovered, HOVER_SECONDS);
        if plate > 0.0 {
            ui.painter().rect_filled(
                rect.expand2(vec2(HOVER_PAD.0, HOVER_PAD.1)),
                HOVER_RADIUS,
                Color32::from_white_alpha((HOVER_ALPHA * plate) as u8),
            );
        }
        // Under the pointer the line lights up and comes into focus.
        let base = blend(base, lit, HOVER_LIGHT * plate);
        let blur = blur * (1.0 - plate);
        // A line out of focus is drawn as pictures of its words, blurred by
        // the two whole steps its blur lies between, one fading into the next.
        let blur = blur.clamp(0.0, BLUR_LEVELS);
        let steps = (blur.floor() as usize, (blur.ceil() as usize).max(1));
        let into = if steps.0 == steps.1 {
            1.0
        } else {
            blur - blur.floor()
        };
        let blurred = if blur > 0.02 {
            let pieces: Vec<(&str, &egui::Galley)> = units
                .iter()
                .zip(&galleys)
                .map(|(unit, galley)| (unit.text.as_str(), &**galley))
                .collect();
            let made = |step: usize| {
                if step == 0 {
                    return Vec::new();
                }
                let spread = step as f32 * BLUR_STEP / font.size;
                lyric_glow::halos(ui.ctx(), &pieces, font.size, spread)
            };
            Some((made(steps.0), made(steps.1)))
        } else {
            None
        };
        let dt = ui.input(|input| input.stable_dt);
        for (unit_index, ((unit, galley), place)) in
            units.iter().zip(galleys).zip(places).enumerate()
        {
            let at = rect.min + offset + place;
            if let Some((near, far)) = &blurred {
                // Only what is filled takes the lit colour: a line that has just
                // begun to be sung is not lit whole while its blur goes.
                let tint = blend(base, lit, glow * progress);
                if steps.0 == 0 {
                    ui.painter()
                        .galley(at, galley.clone(), tint.gamma_multiply(1.0 - into));
                }
                for (halos, share) in [(near, 1.0 - into), (far, into)] {
                    if let Some(Some(halo)) = halos.get(unit_index) {
                        let colour = tint.gamma_multiply(share);
                        lyric_glow::paint(ui.painter(), at, halo, Placement::STILL, colour);
                    }
                }
                continue;
            }
            // A timed syllable fills from left to right as it is sung, with a
            // soft edge; the others light up all at once, one after another.
            if let (Some((begin, end)), Some((_, position))) = (unit.span, timed) {
                let length = (end.saturating_sub(begin) as f32 + LIGHT_LEAD_MS).max(MIN_LIGHT_MS);
                let elapsed = position as f32 - (begin as f32 - LIGHT_LEAD_MS);
                let wipe = (elapsed / length).clamp(0.0, 1.0);
                let lit = blend(base, lit, glow);
                let held = end.saturating_sub(begin) >= lyric_motion::HELD_MS;
                let id = salt.with(unit_index);
                // A syllable that is being sung, and a moment either side of
                // it, is carried by springs; the rest stay put, waiting small
                // or sung at full size.
                let settled = elapsed >= length + SETTLE_MS;
                let moving = elapsed > -150.0 && !settled;
                let target = lyric_motion::word_target(wipe);
                let pose = if moving {
                    let mut motion: Motion = ui
                        .data(|data| data.get_temp(id))
                        .unwrap_or_else(|| Motion::resting(lyric_motion::word_target(0.0)));
                    let pose = motion.follow(target, dt);
                    ui.data_mut(|data| data.insert_temp(id, motion));
                    pose
                } else {
                    // Seeking back starts from rest again.
                    ui.data_mut(|data| data.remove::<Motion>(id));
                    target
                };
                // Only the line being sung shines.
                let shine = glow * GLOW_STRENGTH;
                let size = galley.size();
                let joined_before = unit_index > 0 && units[unit_index - 1].glue;
                let anchor = lyric_motion::anchor(joined_before, unit.glue);
                let word = Placement::around((size.x * anchor, size.y * 0.5), pose, font.size);
                if held && !settled {
                    // A held note: each letter swells and rises in its turn,
                    // on its own springs, inside the movement of the whole.
                    let letters = id.with("letters");
                    let mut springs: Vec<Motion> = ui
                        .data(|data| data.get_temp(letters))
                        .filter(|_| moving)
                        .unwrap_or_default();
                    paint_letters(
                        ui.painter(),
                        at,
                        (&unit.text, &galley),
                        &font,
                        (base, lit),
                        (wipe, word, shine),
                        (&mut springs, if moving { dt } else { 0.0 }),
                    );
                    ui.data_mut(|data| data.insert_temp(letters, springs));
                    continue;
                }
                let opacity = (pose.glow * WORD_GLOW * shine).min(1.0);
                if opacity > FAINTEST_GLOW {
                    let piece = [(unit.text.as_str(), &*galley)];
                    let halos = lyric_glow::halos(ui.ctx(), &piece, font.size, WORD_GLOW_SPREAD);
                    for halo in halos.iter().flatten() {
                        let colour = lit.gamma_multiply(opacity);
                        lyric_glow::paint(ui.painter(), at, halo, word, colour);
                    }
                }
                let left = word.shift.0;
                let wide = size.x * word.scale;
                let galley = placed(&galley, word);
                if wipe <= 0.0 {
                    ui.painter().galley(at, galley, base);
                } else if wipe >= 1.0 {
                    ui.painter().galley(at, galley, lit);
                } else {
                    let span = (left, wide);
                    let feather = font.size * 0.6;
                    paint_wipe(ui.painter(), at, &galley, (base, lit), wipe, span, feather);
                }
                continue;
            }
            // A line with no word times fills from its top to its bottom
            // in the time it is sung, as in Spicy Lyrics.
            let lit = blend(base, lit, glow);
            let feather = font.size * 0.5;
            let edge = progress * (rect.height() + 2.0 * feather) - feather - place.y;
            let height = galley.size().y;
            if edge <= 0.0 {
                ui.painter().galley(at, galley, base);
            } else if edge - feather >= height {
                ui.painter().galley(at, galley, lit);
            } else {
                paint_drop(ui.painter(), at, &galley, (base, lit), edge, feather);
            }
        }
    }
    response
}

/// A copy of `galley` drawn where `placement` puts it. egui cannot scale one
/// text, so its glyphs are moved. The text itself stays at its resting place,
/// which egui snaps to whole pixels, so that a slow movement stays smooth.
fn placed(
    galley: &std::sync::Arc<egui::Galley>,
    placement: Placement,
) -> std::sync::Arc<egui::Galley> {
    let mut moved = galley.clone();
    if placement == Placement::STILL {
        return moved;
    }
    let whole = std::sync::Arc::make_mut(&mut moved);
    let mut bounds = Rect::NOTHING;
    for line in &mut whole.rows {
        let origin = line.pos.to_vec2();
        let to = |point: egui::Pos2| {
            let (x, y) = placement.apply((point.x + origin.x, point.y + origin.y));
            pos2(x, y) - origin
        };
        let row = std::sync::Arc::make_mut(&mut line.row);
        for vertex in &mut row.visuals.mesh.vertices {
            vertex.pos = to(vertex.pos);
        }
        // The emoji plugin paints its pictures from the glyphs, so they go
        // along, as in `scaled`.
        for glyph in &mut row.glyphs {
            glyph.pos = to(glyph.pos);
            glyph.advance_width *= placement.scale;
            glyph.line_height *= placement.scale;
            glyph.font_ascent *= placement.scale;
            glyph.font_height *= placement.scale;
            glyph.font_face_ascent *= placement.scale;
            glyph.font_face_height *= placement.scale;
            glyph.uv_rect.offset *= placement.scale;
            glyph.uv_rect.size *= placement.scale;
        }
        // A row of spaces has nothing to draw, and no bounds to move.
        if row.visuals.mesh.is_empty() {
            continue;
        }
        let old = row.visuals.mesh_bounds;
        row.visuals.mesh_bounds = Rect::from_min_max(to(old.min), to(old.max));
        bounds = bounds.union(row.visuals.mesh_bounds.translate(origin));
    }
    whole.mesh_bounds = bounds;
    moved
}

/// A galley with its left part in `lit` and the rest in `base`, `progress` of
/// the way across (0 is all `base`, 1 all `lit`), and a soft edge `feather`
/// wide between them: the karaoke fill of a syllable being sung. The text
/// starts `left` of `at` and is `width` wide. The edge is a few clipped copies
/// of the text, each a step of the way between colours.
fn paint_wipe(
    painter: &egui::Painter,
    at: egui::Pos2,
    galley: &std::sync::Arc<egui::Galley>,
    (base, lit): (Color32, Color32),
    progress: f32,
    (left, width): (f32, f32),
    feather: f32,
) {
    const STEPS: usize = 4;
    let height = galley.size().y;
    let edge = left + (width + 2.0 * feather) * progress - feather;
    let step = feather / STEPS as f32;
    let mut bands = vec![(f32::MIN, edge - feather, lit)];
    for i in 0..STEPS {
        let from = edge - feather + step * i as f32;
        let colour = blend(lit, base, (i as f32 + 0.5) / STEPS as f32);
        bands.push((from, from + step, colour));
    }
    bands.push((edge, f32::MAX, base));
    for (from, to, colour) in bands {
        let clip = Rect::from_min_max(
            pos2(at.x + from, at.y - height),
            pos2(at.x + to, at.y + 2.0 * height),
        )
        .intersect(painter.clip_rect());
        if clip.is_positive() {
            painter
                .with_clip_rect(clip)
                .galley(at, galley.clone(), colour);
        }
    }
}

/// A galley with its top part in `lit` and the rest in `base`: the fill runs
/// down, and its soft edge, `feather` tall, ends `edge` below the top of the
/// text.
fn paint_drop(
    painter: &egui::Painter,
    at: egui::Pos2,
    galley: &std::sync::Arc<egui::Galley>,
    (base, lit): (Color32, Color32),
    edge: f32,
    feather: f32,
) {
    const STEPS: usize = 6;
    let width = galley.size().x;
    let step = feather / STEPS as f32;
    let mut bands = vec![(-1.0e6, edge - feather, lit)];
    for i in 0..STEPS {
        let from = edge - feather + step * i as f32;
        let colour = blend(lit, base, (i as f32 + 0.5) / STEPS as f32);
        bands.push((from, from + step, colour));
    }
    bands.push((edge, 1.0e6, base));
    for (from, to, colour) in bands {
        let clip = Rect::from_min_max(
            pos2(at.x - width, at.y + from),
            pos2(at.x + 2.0 * width, at.y + to),
        )
        .intersect(painter.clip_rect());
        if clip.is_positive() {
            painter
                .with_clip_rect(clip)
                .galley(at, galley.clone(), colour);
        }
    }
}

/// A held syllable letter by letter: `sung` of the way through, each letter is
/// filled in its turn and moved by its own springs, within the placement of
/// the whole syllable, and lit as strongly as `shine` lets it.
fn paint_letters(
    painter: &egui::Painter,
    at: egui::Pos2,
    (text, whole): (&str, &egui::Galley),
    font: &egui::FontId,
    (base, lit): (Color32, Color32),
    (sung, word, shine): (f32, Placement, f32),
    (springs, dt): (&mut Vec<Motion>, f32),
) {
    let count = text.chars().count();
    // Each letter sits where the whole syllable has it, kerning included.
    let places: Vec<f32> = whole
        .rows
        .iter()
        .flat_map(|line| line.row.glyphs.iter().map(|glyph| line.pos.x + glyph.pos.x))
        .collect();
    let waiting = Motion::resting(lyric_motion::letter_target(0.0, 0, count));
    springs.resize(count, waiting);
    let mut after = 0.0;
    let letters: Vec<_> = text
        .chars()
        .zip(springs)
        .enumerate()
        .map(|(index, (letter, spring))| {
            let letter = letter.to_string();
            let galley = painter.layout_no_wrap(letter.clone(), font.clone(), Color32::PLACEHOLDER);
            let size = galley.size();
            let x = places.get(index).copied().unwrap_or(after);
            after = x + size.x;
            let pose = spring.follow(lyric_motion::letter_target(sung, index, count), dt);
            let own = Placement::around((x + size.x * 0.5, size.y * 0.5), pose, font.size);
            let placement = own.then(word).of_part_at(x);
            let opacity = (pose.glow * LETTER_GLOW * shine).min(1.0);
            (letter, galley, placement, opacity)
        })
        .collect();
    // All the light goes down first, under every letter.
    if letters.iter().any(|letter| letter.3 > FAINTEST_GLOW) {
        let pieces: Vec<_> = letters
            .iter()
            .map(|(letter, galley, ..)| (letter.as_str(), &**galley))
            .collect();
        let halos = lyric_glow::halos(painter.ctx(), &pieces, font.size, LETTER_GLOW_SPREAD);
        for (halo, (_, _, placement, opacity)) in halos.iter().zip(&letters) {
            if let Some(halo) = halo
                && *opacity > FAINTEST_GLOW
            {
                let colour = lit.gamma_multiply(*opacity);
                lyric_glow::paint(painter, at, halo, *placement, colour);
            }
        }
    }
    for (index, (_, galley, placement, _)) in letters.into_iter().enumerate() {
        let wide = galley.size().x * placement.scale;
        let galley = placed(&galley, placement);
        let filled = (sung * count as f32 - index as f32).clamp(0.0, 1.0);
        if filled <= 0.0 {
            painter.galley(at, galley, base);
        } else if filled >= 1.0 {
            painter.galley(at, galley, lit);
        } else {
            let eased = (filled * std::f32::consts::FRAC_PI_2).sin();
            let span = (placement.shift.0, wide);
            let feather = font.size * LETTER_FEATHER;
            paint_wipe(painter, at, &galley, (base, lit), eased, span, feather);
        }
    }
}

/// Who the lyrics came from, at the end of the lyrics: the provider's terms
/// ask for it there, with its links.
fn credit_row(app: &mut App, ui: &mut egui::Ui, lyrics: &crate::lyrics::Lyrics) {
    if lyrics.credit.is_empty() {
        return;
    }
    let palette = app.palette;
    ui.add_space(LINE_GAP);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for (text, url) in &lyrics.credit {
            match url {
                Some(url) => {
                    let link = theme::link(ui, text.as_str(), theme::regular(13.0), palette.text);
                    if link.clicked() {
                        app.actions.push(Action::OpenUrl(url.clone()));
                    }
                }
                None => {
                    theme::subtle(ui, &palette, text);
                }
            }
        }
    });
}

pub fn side_panel(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    // Without its header the panel shrank to its narrowest and saved that as
    // the width it was given. A width that narrow is taken as that mistake.
    if app.settings.lyrics_width <= theme::SIDE_PANEL_MIN_WIDTH + 1.0 {
        app.settings.lyrics_width = 360.0;
    }
    let fit = super::yielding_panel(
        ui,
        "lyrics-panel",
        theme::SIDE_PANEL_MIN_WIDTH..=640.0,
        app.settings.lyrics_width,
        ui.available_width() - super::topbar::least_width(ui.ctx()),
    );
    let panel = egui::Panel::right("lyrics-panel")
        .resizable(true)
        .default_size(app.settings.lyrics_width)
        .size_range(fit.range.clone())
        .show_separator_line(false)
        .frame(
            Frame::new()
                .fill(super::glass(app, palette.panel))
                .outer_margin(super::gap(app))
                .corner_radius(super::rounding(app))
                .inner_margin(Margin::symmetric(12, 12)),
        );
    let response = panel.show(ui, |ui| {
        // The lyrics have a backdrop of their own under them.
        let plate = ui.max_rect().expand(12.0);
        let radius = super::rounding_points(app);
        let window_controls = super::window_controls_reservation(
            ui.ctx(),
            app.show_queue_panel,
            app.show_lyrics_panel,
            ui.available_width(),
        );
        panel_background(app, ui, plate, radius, window_controls.lyrics_top);
        ui.add_space(window_controls.lyrics_top);
        // Nothing above the lyrics asks for the panel's width now, so the
        // panel takes all it was given rather than shrinking to its content.
        ui.set_min_width(ui.available_width());
        contents(app, ui);
        panel_controls(app, ui, plate, window_controls.lyrics_top);
        if app.settings.holiday_decor {
            super::holiday_lights::string(
                ui,
                plate,
                plate.top() + window_controls.lyrics_top + 3.0,
                radius,
            );
        }
    });
    let current_width = response.response.rect.width();
    if (app.settings.lyrics_width - current_width).abs() > 1.0
        && super::panel_width_chosen(ui, "lyrics-panel", &fit)
    {
        app.settings.lyrics_width = current_width;
        app.actions.push(Action::SettingsChanged);
    }
}

fn contents(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let Some(now) = app.now_playing() else {
        widgets::empty_state(
            ui,
            &palette,
            Icon::Mic,
            &gettext(app.locale, "Nothing playing"),
            &gettext(app.locale, "Play a song to see its lyrics."),
        );
        return;
    };
    let lyrics = match &app.lyrics {
        Loadable::NotLoaded | Loadable::Loading => {
            if !app.network_reachable {
                widgets::empty_state(
                    ui,
                    &palette,
                    Icon::WifiOff,
                    &gettext(app.locale, "You're offline"),
                    &gettext(
                        app.locale,
                        "Spotifast will reconnect automatically when your connection returns.",
                    ),
                );
            } else {
                widgets::loading_row(ui, &palette, app.locale);
            }
            return;
        }
        Loadable::Failed(error) => {
            if !app.network_reachable {
                widgets::empty_state(
                    ui,
                    &palette,
                    Icon::WifiOff,
                    &gettext(app.locale, "You're offline"),
                    &gettext(
                        app.locale,
                        "Spotifast will reconnect automatically when your connection returns.",
                    ),
                );
                return;
            }
            let message = gettext(
                app.locale,
                // Translators: Keep {error} unchanged. It is the original failure detail.
                "Couldn't fetch the lyrics: {error}",
            )
            .replace("{error}", error);
            ui.add_space(8.0);
            theme::text(ui, message, theme::regular(13.0), palette.secondary);
            ui.add_space(8.0);
            if theme::pill_button(ui, &palette, &gettext(app.locale, "Try again"), false).clicked()
            {
                app.request_lyrics();
            }
            return;
        }
        Loadable::Loaded(None) => {
            widgets::empty_state(
                ui,
                &palette,
                Icon::Mic,
                &gettext(app.locale, "No lyrics"),
                &gettext(app.locale, "No lyrics found for this track."),
            );
            return;
        }
        Loadable::Loaded(Some(lyrics)) if lyrics.instrumental => {
            widgets::empty_state(
                ui,
                &palette,
                Icon::Music,
                &gettext(app.locale, "Instrumental"),
                &gettext(app.locale, "No timed lyrics for this track."),
            );
            return;
        }
        Loadable::Loaded(Some(lyrics)) => lyrics.clone(),
    };

    let position = lyric_position(app, now.position_ms);
    // The waits shown as dots, and what the view follows.
    let waits = lyrics.interludes();
    let spot = lyrics.synced.then(|| lyrics.spot(&waits, position));
    let started = lyrics.started_lines(position);
    let reference = (0..lyrics.lines.len())
        .find(|index| lyrics.is_sung(*index, position))
        .unwrap_or(started);
    // Interludes and lines counted in one run: even for the wait before a
    // line, odd for the line itself.
    let followed = spot.and_then(|spot| match spot {
        Spot::Start => None,
        Spot::Interlude(index) => waits.get(index).map(|wait| wait.before * 2),
        Spot::Line(index) => Some(index * 2 + 1),
    });
    let following = app.lyrics_following;
    // The wheel or a drag over the lyrics is a scroll by hand from its first
    // frame, before following has been given up.
    let by_hand = ui.rect_contains_pointer(ui.clip_rect())
        && ui.input(|input| {
            input.smooth_scroll_delta.y != 0.0
                || (input.pointer.primary_down() && input.pointer.delta().y != 0.0)
        });
    // The blur stays off while the lyrics are read by hand, and comes back
    // when following the song does.
    // With the line being sung out of view, nothing would be sharp.
    let sung_seen = ui
        .data(|data| data.get_temp(egui::Id::new("lyrics-sung-seen")))
        .unwrap_or(true);
    let reading = by_hand || !following || !sung_seen;
    let follow = following && app.lyrics_line_shown != Some(followed);
    // At the opening of the song the view sits at the top.
    let opening = match spot {
        Some(Spot::Start) => true,
        Some(Spot::Interlude(index)) => waits.get(index).is_some_and(|wait| wait.from_ms == 0),
        _ => false,
    };
    let duet = lyrics.lines.iter().any(|line| line.opposite);
    // egui fades the lines at the top and bottom of a scrolled area into the
    // panel's colour. The lyrics run to the edges, as in Spicy Lyrics.
    ui.spacing_mut().scroll.fade.strength = 0.0;
    let scroll = crate::autoscroll::show(
        ui,
        "lyrics-scroll",
        egui::ScrollArea::vertical().auto_shrink([false, false]),
        egui::Vec2b::new(false, true),
        |ui| {
            // Room at the sides, so the lines do not touch the panel's edge,
            // and the plate under the pointer has space to show.
            egui::Frame::new()
                .inner_margin(Margin::symmetric(LYRICS_SIDE_PAD, 0))
                .show(ui, |ui| {
                    // Before the first line there is nothing to highlight, so the
                    // panel sits at the top rather than wherever it was left.
                    if follow && opening {
                        let top = ui.cursor().min;
                        ui.scroll_to_rect(
                            egui::Rect::from_min_size(top, egui::vec2(1.0, 1.0)),
                            Some(Align::Min),
                        );
                    }
                    // Room above the first line to sit where a sung line sits.
                    ui.add_space((ui.clip_rect().height() * PANEL_TOP_ROOM).max(12.0));
                    let inset = if duet {
                        ui.available_width() * DUET_INSET
                    } else {
                        0.0
                    };
                    // Height still to be lost above the line the view moves to.
                    let mut closing = 0.0;
                    for (index, line) in lyrics.lines.iter().enumerate() {
                        for (number, wait) in waits.iter().enumerate() {
                            if wait.before != index {
                                continue;
                            }
                            let id = egui::Id::new("lyric-dots").with((&now.uri, number));
                            let Some(row) =
                                interlude_row(ui, &palette, id, *wait, position, line.opposite)
                            else {
                                continue;
                            };
                            if follow && !opening && spot == Some(Spot::Interlude(number)) {
                                let animation =
                                    crate::motion::scroll(ui.ctx(), LINE_SCROLL_SECONDS);
                                let place = row.place.translate(vec2(0.0, -closing));
                                show_sung_line(ui, place, PANEL_SUNG_AT, Some(animation));
                            }
                            if spot == Some(Spot::Interlude(number)) {
                                follow_again(app, ui, row.place);
                            }
                            closing += row.closing;
                        }
                        // The dots stand for a wordless line they cover.
                        if lyrics.is_covered_rest(index, &waits) {
                            continue;
                        }
                        let sung = lyrics.lead_is_sung(index, position);
                        let id = egui::Id::new("lyric-line").with(index);
                        // Every line settles to a place in the fall-off from what is
                        // being sung, and the line being sung lights up word by word.
                        let base = ui.ctx().animate_value_with_time(
                            id.with("base"),
                            line_opacity(index, sung, started, reference, lyrics.synced),
                            crate::motion::seconds(ui.ctx(), FADE_SECONDS),
                        );
                        let glow = ui.ctx().animate_bool_with_time(
                            id.with("glow"),
                            sung,
                            crate::motion::seconds(
                                ui.ctx(),
                                if sung {
                                    LIGHT_UP_SECONDS
                                } else {
                                    LIGHT_DOWN_SECONDS
                                },
                            ),
                        );
                        // Lyrics with a time for each line, not for each word, fill
                        // along the line in the time it is sung. A line with word
                        // times lights up word by word from those times.
                        // The lines to come are blurred less, so they can be read
                        // ahead, and reading by hand takes the blur off all of them.
                        let away = line_distance(index, sung, started, reference, lyrics.synced);
                        let focus = if reading {
                            0.0
                        } else if index >= started {
                            away as f32 * BLUR_AHEAD
                        } else {
                            away as f32
                        };
                        let blur = ui.ctx().animate_value_with_time(
                            id.with("blur"),
                            focus.min(BLUR_LEVELS),
                            // The blur goes at once to be read through, and comes back
                            // slowly.
                            crate::motion::seconds(
                                ui.ctx(),
                                if focus == 0.0 { 0.12 } else { FADE_SECONDS },
                            ),
                        );
                        let progress = if index >= started {
                            0.0
                        } else if lyrics.synced && sung && line.at_ms.is_some() {
                            // The line being sung fills in its own time: to its end
                            // when it has one, otherwise at a guessed pace.
                            match (line.at_ms, line.end_ms) {
                                (Some(at), Some(end)) if end > at => {
                                    (position.saturating_sub(at) as f32 / (end - at) as f32)
                                        .clamp(0.0, 1.0)
                                }
                                _ => line_progress(&lyrics, index, position),
                            }
                        } else {
                            1.0
                        };
                        let base_colour = palette.text.gamma_multiply(base);
                        let font = theme::bold(LINE_SIZE);
                        // A timed line with no words is the band playing on.
                        let text = if line.text.is_empty() && lyrics.synced {
                            "\u{266a}"
                        } else {
                            line.text.as_str()
                        };
                        let sense = if lyrics.synced {
                            Sense::click()
                        } else {
                            Sense::hover()
                        };
                        let side = Side {
                            inset,
                            right: line.opposite,
                        };
                        let response = if crate::bidi::is_rtl(text) {
                            // Right-to-left words are not told apart here: the whole
                            // line takes the colour its words would have on average.
                            let color = blend(base_colour, palette.text, glow);
                            let galley = crate::bidi::layout(
                                ui.painter(),
                                text,
                                font,
                                color,
                                ui.available_width(),
                                usize::MAX,
                                None,
                            );
                            ui.add(egui::Label::new(galley).sense(sense))
                        } else {
                            flow_line(
                                ui,
                                text,
                                font,
                                base_colour,
                                palette.text,
                                glow,
                                progress,
                                blur,
                                (!line.words.is_empty())
                                    .then_some((line.words.as_slice(), position)),
                                side,
                                egui::Id::new("lyric-word").with(index),
                                sense,
                            )
                        };
                        crate::autoscroll::row(ui, &response);
                        let rect = response.rect;
                        if sung {
                            let seen = rect.intersects(ui.clip_rect());
                            let id = egui::Id::new("lyrics-sung-seen");
                            let above = rect.center().y < ui.clip_rect().center().y;
                            ui.data_mut(|data| {
                                data.insert_temp(id, seen);
                                data.insert_temp(id.with("above"), above);
                            });
                        }
                        let mut clicked = response.clicked();
                        // The background voices, smaller, under their line, each
                        // lit by its own times.
                        for (number, voice) in line.background.iter().enumerate() {
                            let Some((from, to)) = crate::lyrics::voice_span(voice) else {
                                continue;
                            };
                            let sung = (from..to).contains(&position);
                            let id = id.with(("background", number));
                            let base = ui.ctx().animate_value_with_time(
                                id.with("base"),
                                line_opacity(index, sung, started, reference, lyrics.synced),
                                crate::motion::seconds(ui.ctx(), FADE_SECONDS),
                            );
                            let glow = ui.ctx().animate_bool_with_time(
                                id.with("glow"),
                                sung,
                                crate::motion::seconds(
                                    ui.ctx(),
                                    if sung {
                                        LIGHT_UP_SECONDS
                                    } else {
                                        LIGHT_DOWN_SECONDS
                                    },
                                ),
                            );
                            // Out of focus with its line, and sharp while it is sung.
                            let aim = if sung { 0.0 } else { focus.min(BLUR_LEVELS) };
                            let blur = ui.ctx().animate_value_with_time(
                                id.with("blur"),
                                aim,
                                crate::motion::seconds(
                                    ui.ctx(),
                                    if aim == 0.0 { 0.12 } else { FADE_SECONDS },
                                ),
                            );
                            let base_colour = palette.text.gamma_multiply(base * BACKGROUND_DIM);
                            let lit = palette.text.gamma_multiply(BACKGROUND_LIT);
                            let font = theme::bold(LINE_SIZE * BACKGROUND_SIZE);
                            let mut text = String::new();
                            for word in voice {
                                text.push_str(&word.text);
                                if !word.joined {
                                    text.push(' ');
                                }
                            }
                            let text = text.trim_end();
                            let response = if crate::bidi::is_rtl(text) {
                                let galley = crate::bidi::layout(
                                    ui.painter(),
                                    text,
                                    font,
                                    blend(base_colour, lit, glow),
                                    ui.available_width(),
                                    usize::MAX,
                                    None,
                                );
                                ui.add(egui::Label::new(galley).sense(sense))
                            } else {
                                flow_line(
                                    ui,
                                    text,
                                    font,
                                    base_colour,
                                    lit,
                                    glow,
                                    0.0,
                                    blur,
                                    Some((voice.as_slice(), position)),
                                    side,
                                    egui::Id::new("lyric-background").with((index, number)),
                                    sense,
                                )
                            };
                            crate::autoscroll::row(ui, &response);
                            clicked |= response.clicked();
                        }
                        if lyrics.synced
                            && clicked
                            && let Some(at_ms) = line.at_ms
                        {
                            app.actions.push(Action::Seek(at_ms));
                            app.lyrics_following = true;
                            app.lyrics_line_shown = None;
                        }
                        if spot == Some(Spot::Line(index)) {
                            follow_again(app, ui, rect);
                        }
                        if follow && !opening && spot == Some(Spot::Line(index)) {
                            let animation = crate::motion::scroll(ui.ctx(), LINE_SCROLL_SECONDS);
                            let place = rect.translate(vec2(0.0, -closing));
                            show_sung_line(ui, place, PANEL_SUNG_AT, Some(animation));
                        }
                        ui.add_space(LINE_GAP);
                    }
                    // Words without timing can only be followed by the clock: sit
                    // at the part of the text the song is probably at.
                    if app.lyrics_following && !lyrics.synced && now.duration_ms > 0 {
                        let fraction = (f64::from(now.position_ms) / f64::from(now.duration_ms))
                            .clamp(0.0, 1.0);
                        let content = ui.min_rect();
                        let y = content.top() + content.height() * fraction as f32;
                        ui.scroll_to_rect(
                            egui::Rect::from_min_max(
                                egui::pos2(content.left(), y),
                                egui::pos2(content.right(), y + 1.0),
                            ),
                            Some(Align::Center),
                        );
                    }
                    credit_row(app, ui, &lyrics);
                    // Room for the last line to rise to where a sung line sits.
                    ui.add_space((ui.clip_rect().height() * (1.0 - PANEL_SUNG_AT)).max(60.0));
                });
        },
    );
    crate::autoscroll::lyrics(ui, scroll.id);
    // Scrolling by hand means the reader wants to look elsewhere. The song is
    // picked back up once they stop with its line in view, or by the Follow
    // button in the header.
    // The wheel, and a drag over the lyrics or on the scroll bar.
    // The scroll area takes the wheel's movement as it is drawn, so the
    // check was made before it.
    if by_hand {
        app.actions.push(Action::PauseLyricsFollow);
    }
    if !following && matches!(&app.lyrics, Loadable::Loaded(Some(_))) {
        follow_button(app, ui, scroll.inner_rect, &palette);
    }
    // While the reader looks elsewhere, remember where the view was left, so
    // following again moves only once the song is somewhere else.
    if following {
        app.lyrics_line_shown = Some(followed);
    }
    // The dots and the words of the line being sung move with the clock, so
    // the panel redraws every frame during an interlude or a line with word
    // times, and about thirty times a second otherwise while it plays.
    if now.playing && lyrics.synced {
        let moving = matches!(spot, Some(Spot::Interlude(_)))
            || lyrics
                .active_line(position)
                .and_then(|index| lyrics.lines.get(index))
                .is_some_and(|line| !line.words.is_empty());
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(if moving {
                16
            } else {
                33
            }));
    }
}

/// A round button with an icon, `fade` of the way shown, for the lyrics.
fn round_icon(
    ui: &egui::Ui,
    id: egui::Id,
    rect: Rect,
    icon: Icon,
    palette: &theme::Palette,
    fade: f32,
) -> egui::Response {
    let response = ui.interact(rect, id, Sense::click());
    let hovered = response.hovered() || response.has_focus();
    let alpha = |value: u8| (f32::from(value) * fade) as u8;
    let radius = rect.width() / 2.0;
    ui.painter().circle_filled(
        rect.center(),
        radius,
        Color32::from_black_alpha(alpha(if hovered { 150 } else { 110 })),
    );
    ui.painter().circle_stroke(
        rect.center(),
        radius,
        egui::Stroke::new(
            1.0,
            Color32::from_white_alpha(alpha(if hovered { 70 } else { 40 })),
        ),
    );
    let tint = if hovered {
        palette.text
    } else {
        palette.secondary
    };
    theme::paint_icon(
        ui,
        icon,
        rect,
        rect.width() * 0.5,
        tint.gamma_multiply(fade),
    );
    response
}

/// The buttons at the top right of the lyrics panel, for the full screen view
/// and for closing it. They show while the pointer is over the panel, so the
/// lyrics run to the top, as in Spicy Lyrics.
fn panel_controls(app: &mut App, ui: &mut egui::Ui, plate: Rect, top_room: f32) {
    const SIZE: f32 = 32.0;
    const MARGIN: f32 = 16.0;
    let palette = app.palette;
    let over = ui.rect_contains_pointer(plate);
    let fade = ui
        .ctx()
        .animate_bool_with_time(egui::Id::new("lyrics-controls"), over, 0.15);
    if fade <= 0.01 {
        return;
    }
    let top = plate.top() + MARGIN + top_room;
    let close = Rect::from_min_size(pos2(plate.right() - MARGIN - SIZE, top), vec2(SIZE, SIZE));
    let expand = close.translate(vec2(-SIZE - 8.0, 0.0));
    let live = fade > 0.5;
    let closing = round_icon(
        ui,
        egui::Id::new("lyrics-close"),
        close,
        Icon::X,
        &palette,
        fade,
    )
    .on_hover_text(gettext(app.locale, "Close").to_string());
    let widening = round_icon(
        ui,
        egui::Id::new("lyrics-expand"),
        expand,
        Icon::Expand,
        &palette,
        fade,
    )
    .on_hover_text(gettext(app.locale, "Full screen lyrics").to_string());
    if live && closing.clicked() {
        app.actions.push(Action::ToggleLyricsPanel);
    }
    if live && widening.clicked() {
        app.actions.push(Action::SetLyricsFullscreen(true));
    }
}

/// The round button at the bottom right of the lyrics that takes the view back
/// to the line being sung, with an arrow toward it, as in Spicy Lyrics.
fn follow_button(app: &mut App, ui: &mut egui::Ui, view: Rect, palette: &theme::Palette) {
    const SIZE: f32 = 40.0;
    const MARGIN: f32 = 16.0;
    let rect = Rect::from_min_size(
        pos2(view.right() - MARGIN - SIZE, view.bottom() - MARGIN - SIZE),
        vec2(SIZE, SIZE),
    );
    let above = ui
        .data(|data| data.get_temp(egui::Id::new("lyrics-sung-seen").with("above")))
        .unwrap_or(false);
    let icon = if above {
        Icon::ChevronUp
    } else {
        Icon::ChevronDown
    };
    let response = round_icon(ui, egui::Id::new("lyrics-follow"), rect, icon, palette, 1.0);
    let label = pgettext(app.locale, "lyrics", "Follow");
    if response.on_hover_text(label).clicked() {
        app.lyrics_following = true;
        app.lyrics_line_shown = None;
    }
}

pub fn fullscreen(app: &mut App, ui: &mut egui::Ui) {
    egui::CentralPanel::default()
        .frame(Frame::new().fill(theme::Palette::dark().window))
        .show(ui, |ui| {
            let rect = ui.max_rect();
            background(app, ui, rect);
            // The empty space is the backdrop's switch, as the player bar's
            // is its visualizer's. Everything drawn after this takes its own
            // clicks, and a drag is no click.
            #[cfg(feature = "milkdrop")]
            if ui
                .interact(rect, ui.scope_id().with("lyrics-backdrop"), Sense::click())
                .clicked()
            {
                app.actions.push(Action::ToggleLyricsMilkdrop);
            }
            let top = theme::titlebar_inset(ui.ctx()) + 24.0;
            if app.now_playing().is_some() && rect.width() >= COVER_BESIDE_MIN_WIDTH {
                with_cover(app, ui, rect, top);
                return;
            }
            let width = fullscreen_content_width(rect.width());
            let region = Rect::from_min_max(
                pos2(rect.center().x - width / 2.0, rect.top() + top),
                pos2(rect.center().x + width / 2.0, rect.bottom()),
            );
            let mut content = ui.new_child(UiBuilder::new().max_rect(region));
            fullscreen_header(app, &mut content);
            content.add_space(20.0);
            track_heading(app, &mut content);
            content.add_space(16.0);
            fullscreen_contents(app, &mut content);
        });
}

/// The widest the lyrics get beside the cover, so lines stay easy to read.
const LYRICS_BESIDE_WIDTH: f32 = 640.0;

/// The narrowest window that shows the cover beside the lyrics; narrower
/// ones keep a single column with a small cover in the heading.
const COVER_BESIDE_MIN_WIDTH: f32 = 900.0;

/// Full screen with the cover large: beside the lyrics when there are
/// words to follow, and alone in the middle when there are none, a calm
/// view of what is playing.
fn with_cover(app: &mut App, ui: &mut egui::Ui, rect: Rect, top: f32) {
    let outer = Rect::from_min_max(
        pos2(rect.left() + 48.0, rect.top() + top),
        pos2(rect.right() - 48.0, rect.bottom() - 40.0),
    );
    let mut header = ui.new_child(UiBuilder::new().max_rect(outer));
    fullscreen_header(app, &mut header);
    let below = Rect::from_min_max(
        pos2(outer.left(), header.min_rect().bottom() + 24.0),
        outer.max,
    );
    // The cover moves aside only for words to read. While they load it
    // stays in the middle, so a song that turns out to have none never
    // moves at all.
    let words = matches!(&app.lyrics, Loadable::Loaded(Some(lyrics)) if !lyrics.instrumental);
    // The queue docks right while its flag is on, in both arrangements.
    // Without it the room below is untouched, preserving the stock layout.
    let gap = 64.0;
    let queue_width = if app.show_queue_panel {
        // Shared with the side panel's persisted width; the column's drag
        // strip below writes the same field.
        app.settings.queue_width.clamp(
            super::queue::FULLSCREEN_COLUMN_MIN,
            super::queue::FULLSCREEN_COLUMN_MAX,
        )
    } else {
        0.0
    };
    let queue_gap = if app.show_queue_panel { gap } else { 0.0 };
    let lyrics_end = below.right() - queue_width - queue_gap;
    if app.show_queue_panel {
        let queue_rect = Rect::from_min_max(
            pos2(below.right() - queue_width, below.top()),
            pos2(below.right(), below.bottom()),
        );
        let mut queue_ui = ui.new_child(UiBuilder::new().max_rect(queue_rect));
        super::queue::fullscreen_column(app, &mut queue_ui);
    }
    if words {
        if app.show_queue_panel {
            // The cover docks left; the lyrics take the middle that remains.
            let room = lyrics_end - below.left();
            let side = (room * 0.42).min(below.height() - 90.0).clamp(160.0, 520.0);
            let column = Rect::from_min_size(
                pos2(below.left(), below.center().y - (side + 90.0) / 2.0),
                vec2(side, side + 90.0),
            );
            big_cover(app, ui, column, Align::Min);
            let lyrics_avail = lyrics_end - column.right() - gap;
            let lyrics_width = lyrics_avail.clamp(80.0, LYRICS_BESIDE_WIDTH);
            // Centre the block between the cover and the queue when there is
            // room to spare; it hugs the cover on narrow windows.
            let lyrics_x = column.right() + gap + (lyrics_avail - lyrics_width).max(0.0) / 2.0;
            let lyrics = Rect::from_min_max(
                pos2(lyrics_x, below.top()),
                pos2(lyrics_x + lyrics_width, below.bottom()),
            );
            let mut content = ui.new_child(UiBuilder::new().max_rect(lyrics));
            fullscreen_contents(app, &mut content);
        } else {
            // The cover and the lyrics are one group, centred in the window.
            let side = (below.width() * 0.38)
                .min(below.height() - 90.0)
                .clamp(200.0, 520.0);
            let lyrics_width = (below.width() - side - gap).min(LYRICS_BESIDE_WIDTH);
            let left = below.center().x - (side + gap + lyrics_width) / 2.0;
            let column = Rect::from_min_size(
                pos2(left, below.center().y - (side + 90.0) / 2.0),
                vec2(side, side + 90.0),
            );
            big_cover(app, ui, column, Align::Min);
            let lyrics = Rect::from_min_max(
                pos2(column.right() + gap, below.top()),
                pos2(column.right() + gap + lyrics_width, below.bottom()),
            );
            let mut content = ui.new_child(UiBuilder::new().max_rect(lyrics));
            fullscreen_contents(app, &mut content);
        }
    } else {
        let span = Rect::from_min_max(
            pos2(below.left(), below.top()),
            pos2(lyrics_end, below.bottom()),
        );
        // Without the queue the span is the whole room, matching the stock
        // centred cover exactly.
        let min_side = if app.show_queue_panel { 160.0 } else { 200.0 };
        let side = (span.height() - 140.0)
            .min(span.width() * 0.5)
            .clamp(min_side, 560.0);
        let column = Rect::from_center_size(span.center(), vec2(side, side + 90.0));
        big_cover(app, ui, column, Align::Center);
        // Why there are no words, quietly, under the song, or that they
        // are still being fetched.
        let (heading, detail) = match &app.lyrics {
            Loadable::Loaded(Some(_)) => (
                gettext(app.locale, "Instrumental"),
                gettext(app.locale, "No timed lyrics for this track."),
            ),
            Loadable::Loaded(None) => (
                gettext(app.locale, "No lyrics"),
                gettext(app.locale, "No lyrics found for this track."),
            ),
            Loadable::Failed(error) => (
                gettext(
                    app.locale,
                    // Translators: Keep {error} unchanged. It is the original failure detail.
                    "Couldn't fetch the lyrics: {error}",
                )
                .replace("{error}", error)
                .into(),
                Default::default(),
            ),
            Loadable::NotLoaded | Loadable::Loading => {
                (gettext(app.locale, "Loading…"), Default::default())
            }
        };
        let heading = ui.painter().text(
            pos2(column.center().x, column.bottom() + 8.0),
            egui::Align2::CENTER_TOP,
            heading,
            theme::semibold(13.0),
            Color32::from_gray(200),
        );
        if matches!(app.lyrics, Loadable::Failed(_)) {
            let retry = Rect::from_center_size(
                pos2(column.center().x, heading.bottom() + 24.0),
                vec2(column.width(), 32.0),
            );
            let mut retry_ui = ui.new_child(
                UiBuilder::new()
                    .max_rect(retry)
                    .layout(Layout::top_down(Align::Center)),
            );
            let label = gettext(app.locale, "Try again");
            if theme::pill_button(&mut retry_ui, &theme::Palette::dark(), &label, false).clicked() {
                app.actions.push(Action::RetryLyrics);
            }
            return;
        }
        ui.painter().text(
            pos2(column.center().x, heading.bottom() + 4.0),
            egui::Align2::CENTER_TOP,
            detail,
            theme::regular(13.0),
            Color32::from_gray(170),
        );
    }
}

/// The playing song's cover filling the top of `column`, with its title and
/// artists beneath, aligned to its left edge or centred.
fn big_cover(app: &mut App, ui: &mut egui::Ui, column: Rect, align: Align) {
    let Some(now) = app.now_playing() else {
        return;
    };
    let side = column.width();
    let cover = Rect::from_min_size(column.min, vec2(side, side));
    let radius = 10.0;
    ui.painter().add(
        egui::epaint::Shadow {
            offset: [0, 18],
            blur: 48,
            spread: 0,
            color: Color32::from_black_alpha(140),
        }
        .as_shape(cover, radius),
    );
    widgets::playing_cover(
        ui,
        &theme::Palette::dark(),
        app.backend.art(),
        "fullscreen-lyrics",
        now.art_url.as_deref().or(now.art_small.as_deref()),
        cover,
        radius,
    );
    let art = now.art_url.is_some() || now.art_small.is_some();
    cover_opens_immersive(app, ui, cover, art);
    let words = Rect::from_min_max(pos2(column.left(), cover.bottom() + 18.0), column.max);
    let mut text = ui.new_child(
        UiBuilder::new()
            .max_rect(words)
            .layout(Layout::top_down(align)),
    );
    text.spacing_mut().item_spacing.y = 4.0;
    text.add(
        egui::Label::new(
            egui::RichText::new(&now.title)
                .font(theme::semibold(22.0))
                .color(Color32::WHITE),
        )
        .truncate(),
    );
    text.add(
        egui::Label::new(
            egui::RichText::new(&now.subtitle)
                .font(theme::regular(14.0))
                .color(Color32::from_gray(225)),
        )
        .truncate(),
    );
}

fn fullscreen_content_width(viewport_width: f32) -> f32 {
    let available = (viewport_width - 48.0).max(0.0);
    (viewport_width * 0.72).clamp(400.0, 960.0).min(available)
}

fn preferred_backdrop_art(small: Option<String>, large: Option<String>) -> Option<String> {
    small.or(large)
}

/// How bright the brightest of the picture may stay behind the words, so a
/// white preset reads like the dimmed art does.
const BACKDROP_GLOW: f32 = 0.2;
/// The dimming's limits: even a dark preset's sparks stay this far under the
/// white of the words, and a bright one is never lost altogether.
const BACKDROP_DIM: std::ops::RangeInclusive<f32> = 0.2..=0.32;

/// How much of the picture's brightness to keep, for one this bright.
fn backdrop_dim(glow: f32) -> f32 {
    (BACKDROP_GLOW / glow.max(0.01)).clamp(*BACKDROP_DIM.start(), *BACKDROP_DIM.end())
}

/// MilkDrop filling `rect`, dimmed so the words stay clear whatever it draws.
/// `false` leaves the art: there is no picture yet, or none to be had.
#[cfg(feature = "milkdrop")]
fn milkdrop_backdrop(app: &mut App, ui: &mut egui::Ui, rect: Rect) -> bool {
    use crate::milkdrop::pane::{Picture, UV};
    if !app.milkdrop_behind_lyrics() {
        return false;
    }
    let ctx = ui.ctx().clone();
    let pixels = rect.size() * ctx.pixels_per_point();
    let picture = app.milkdrop_picture(&ctx, [pixels.x, pixels.y]);
    let Picture::Frame(texture) = picture else {
        if picture == Picture::Waiting {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        } else {
            // No MilkDrop to be had: as if the art was never clicked.
            app.actions.push(Action::LeaveImmersive);
        }
        return false;
    };
    app.immersive_arrived();
    let dim = ctx.animate_value_with_time(
        egui::Id::unique("lyrics-backdrop-dim"),
        backdrop_dim(app.milkdrop_glow()),
        crate::motion::seconds(&ctx, 0.5),
    );
    let tint = Color32::from_gray((dim * 255.0).round() as u8);
    ui.painter()
        .with_clip_rect(rect)
        .image(texture, rect, UV, tint);
    if app.now_playing().is_some_and(|now| now.playing) {
        theme::visualiser_frame(&ctx, Some(app.milkdrop_pane_fps()));
    }
    true
}

/// MilkDrop alone, edge to edge and at full brightness, under the root of the
/// window so that the player bar comes and goes over it without resizing it.
/// Returns whether the controls show.
#[cfg(feature = "milkdrop")]
pub fn immersive(app: &mut App, ui: &mut egui::Ui) -> bool {
    use crate::milkdrop::pane::{Picture, UV};
    let ctx = ui.ctx().clone();
    let rect = ctx.viewport_rect();
    ui.painter().rect_filled(rect, 0.0, Color32::BLACK);
    let pixels = rect.size() * ctx.pixels_per_point();
    match app.milkdrop_picture(&ctx, [pixels.x, pixels.y]) {
        Picture::Frame(texture) => {
            ui.painter().image(texture, rect, UV, Color32::WHITE);
        }
        Picture::Waiting => ctx.request_repaint_after(std::time::Duration::from_millis(100)),
        Picture::None => app.actions.push(Action::LeaveImmersive),
    }
    if app.now_playing().is_some_and(|now| now.playing) {
        theme::visualiser_frame(&ctx, Some(app.milkdrop_pane_fps()));
    }
    let moved = ctx.input(|input| input.pointer.delta() != egui::Vec2::ZERO);
    let now = ctx.input(|input| input.time);
    let left = app.immersive_controls(moved, now);
    match left {
        Some(left) => ctx.request_repaint_after(std::time::Duration::from_secs_f64(left)),
        None => ctx.set_cursor_icon(egui::CursorIcon::None),
    }
    left.is_some()
}

/// Everything in immersive mode that is not a control: any click there brings
/// the view back.
#[cfg(feature = "milkdrop")]
pub fn immersive_click(app: &mut App, ui: &mut egui::Ui) {
    egui::CentralPanel::default()
        .frame(Frame::new())
        .show(ui, |ui| {
            let rect = ui.max_rect();
            if ui
                .interact(rect, ui.scope_id().with("immersive"), Sense::click())
                .clicked()
            {
                app.actions.push(Action::LeaveImmersive);
            }
        });
}

/// The cover is the way into immersive mode, if there is MilkDrop to go to.
fn cover_opens_immersive(app: &mut App, ui: &egui::Ui, cover: Rect, art: bool) {
    #[cfg(feature = "milkdrop")]
    if art
        && ui
            .interact(cover, ui.scope_id().with("lyrics-cover"), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
    {
        app.actions.push(Action::EnterImmersive);
    }
    #[cfg(not(feature = "milkdrop"))]
    let _ = (app, ui, cover, art);
}

fn background(app: &mut App, ui: &mut egui::Ui, rect: Rect) {
    theme::apply_local(ui, &theme::Palette::dark());
    #[cfg(feature = "milkdrop")]
    if milkdrop_backdrop(app, ui, rect) {
        return;
    }
    let art = app
        .now_playing()
        .and_then(|now| preferred_backdrop_art(now.art_small, now.art_url));
    let painter = ui.painter().with_clip_rect(rect);
    let image = app
        .lyrics_backdrop
        .texture(ui.ctx(), app.backend.art(), art.as_deref())
        .map(|texture| (texture.id(), texture.resolution_vec2()));
    // Art that fills its picture is one layer the size of the window, already
    // as dark as it ends up. The art, a veil and a gradient were three, and
    // every frame draws them all again, whatever small thing moved.
    let (tint, veil) = backdrop_layers(image.map(|_| app.lyrics_backdrop.is_opaque()));
    if let (Some((texture, size)), Some(tint)) = (image, tint) {
        let uv = cover_uv(rect.size(), size);
        let tint = tint.map(Color32::from_gray);
        painter.add(shaded_image(texture, rect, uv, tint));
    }
    if let Some(veil) = veil {
        let [top, bottom] = veil.map(Color32::from_black_alpha);
        painter.add(widgets::vertical_gradient(rect, top, bottom));
    }
}

/// How much of its light the backdrop keeps at the top of the view and at
/// the bottom. It darkens downwards, so the words and the player bar read
/// over any cover.
const BACKDROP_LIGHT: [f32; 2] = [135.0 / 255.0, 135.0 / 255.0 * 160.0 / 255.0];

/// The tint of the blurred art before anything darkens it.
const BACKDROP_ART: u8 = 180;

/// What the backdrop paints, each as its shade at the top and at the bottom
/// of the view: the tint of the blurred art, and black over the whole view.
///
/// `art` is whether the art fills its whole picture, `None` while there is
/// no art. Art that does is tinted as dark as the black would make it and
/// needs no black: one layer the size of the window instead of two. A cover
/// with see-through parts shows the window through them, which only the
/// black darkens, so it keeps its own tint and the black over it. Without
/// art the black lies over the bare window.
fn backdrop_layers(art: Option<bool>) -> (Option<[u8; 2]>, Option<[u8; 2]>) {
    let black = BACKDROP_LIGHT.map(|light| (255.0 * (1.0 - light)).round() as u8);
    match art {
        Some(true) => {
            let tint = |light: f32| (f32::from(BACKDROP_ART) * light).round() as u8;
            (Some(BACKDROP_LIGHT.map(tint)), None)
        }
        Some(false) => (Some([BACKDROP_ART; 2]), Some(black)),
        None => (None, Some(black)),
    }
}

/// `texture` over `rect`, cut to `uv` and tinted from `top` down to `bottom`.
fn shaded_image(
    texture: egui::TextureId,
    rect: Rect,
    uv: Rect,
    [top, bottom]: [Color32; 2],
) -> egui::Shape {
    let mut mesh = egui::Mesh::with_texture(texture);
    for (pos, uv, color) in [
        (rect.left_top(), uv.left_top(), top),
        (rect.right_top(), uv.right_top(), top),
        (rect.right_bottom(), uv.right_bottom(), bottom),
        (rect.left_bottom(), uv.left_bottom(), bottom),
    ] {
        mesh.vertices.push(egui::epaint::Vertex { pos, uv, color });
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    egui::Shape::mesh(mesh)
}

pub(super) fn cover_uv(view: egui::Vec2, image: egui::Vec2) -> Rect {
    let ratio = (view.x / view.y.max(1.0)) / (image.x / image.y.max(1.0));
    let size = if ratio > 1.0 {
        vec2(1.0, 1.0 / ratio)
    } else {
        vec2(ratio, 1.0)
    };
    Rect::from_center_size(pos2(0.5, 0.5), size)
}

fn fullscreen_header(app: &mut App, ui: &mut egui::Ui) {
    let palette = theme::Palette::dark();
    ui.horizontal(|ui| {
        theme::text(
            ui,
            gettext(app.locale, "Lyrics"),
            theme::bold(18.0),
            palette.text,
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if theme::icon_button(
                ui,
                Icon::Shrink,
                18.0,
                palette.text,
                palette.text,
                &gettext(app.locale, "Leave full screen (Esc)"),
            )
            .clicked()
            {
                app.actions.push(Action::SetLyricsFullscreen(false));
            }
            let loaded = matches!(&app.lyrics, Loadable::Loaded(Some(_)));
            if loaded
                && !app.lyrics_following
                && theme::pill_button(
                    ui,
                    &palette,
                    &pgettext(app.locale, "lyrics", "Follow"),
                    false,
                )
                .clicked()
            {
                app.actions.push(Action::FollowLyrics);
            }
        });
    });
}

fn track_heading(app: &mut App, ui: &mut egui::Ui) {
    if let Some(now) = app.now_playing() {
        ui.horizontal(|ui| {
            let size = 52.0;
            let (rect, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
            widgets::playing_cover(
                ui,
                &theme::Palette::dark(),
                app.backend.art(),
                "lyrics-heading",
                app.small_art(&now, size),
                rect,
                4.0,
            );
            let art = now.art_url.is_some() || now.art_small.is_some();
            cover_opens_immersive(app, ui, rect, art);
            ui.vertical(|ui| {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(&now.title)
                            .font(theme::semibold(22.0))
                            .color(Color32::WHITE),
                    )
                    .truncate(),
                );
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(&now.subtitle)
                            .font(theme::regular(13.0))
                            .color(Color32::from_gray(235)),
                    )
                    .truncate(),
                );
            });
        });
    }
}

fn fullscreen_contents(app: &mut App, ui: &mut egui::Ui) {
    let palette = theme::Palette::dark();
    let Some(now) = app.now_playing() else {
        widgets::empty_state(
            ui,
            &palette,
            Icon::Mic,
            &gettext(app.locale, "Nothing playing"),
            &gettext(app.locale, "Play a song to see its lyrics."),
        );
        return;
    };
    let lyrics = match &app.lyrics {
        Loadable::NotLoaded | Loadable::Loading => {
            widgets::loading_row(ui, &palette, app.locale);
            return;
        }
        Loadable::Failed(error) => {
            let message = gettext(
                app.locale,
                // Translators: Keep {error} unchanged. It is the original failure detail.
                "Couldn't fetch the lyrics: {error}",
            )
            .replace("{error}", error);
            ui.add_space(8.0);
            theme::text(ui, message, theme::regular(13.0), palette.text);
            ui.add_space(8.0);
            if theme::pill_button(ui, &palette, &gettext(app.locale, "Try again"), false).clicked()
            {
                app.actions.push(Action::RetryLyrics);
            }
            return;
        }
        Loadable::Loaded(None) => {
            widgets::empty_state(
                ui,
                &palette,
                Icon::Mic,
                &gettext(app.locale, "No lyrics"),
                &gettext(app.locale, "No lyrics found for this track."),
            );
            return;
        }
        Loadable::Loaded(Some(lyrics)) if lyrics.instrumental => {
            widgets::empty_state(
                ui,
                &palette,
                Icon::Music,
                &gettext(app.locale, "Instrumental"),
                &gettext(app.locale, "No timed lyrics for this track."),
            );
            return;
        }
        Loadable::Loaded(Some(lyrics)) => lyrics.clone(),
    };

    let position = lyric_position(app, now.position_ms);
    let active = lyrics.active_line(position);
    // A Follow click resets the remembered line after drawing. Other frames
    // that follow the song record the shown line before any line-click action
    // restores following.
    if app.lyrics_following
        && !app
            .actions
            .iter()
            .any(|action| matches!(action, Action::FollowLyrics))
    {
        app.actions.push(Action::LyricsLineShown(active));
    }
    let viewport = ui.available_rect_before_wrap();
    let manual_scroll = ui.rect_contains_pointer(viewport)
        && ui.input(|input| {
            input.smooth_scroll_delta.y != 0.0
                || (input.pointer.primary_down() && input.pointer.delta().y != 0.0)
        });
    let following = app.lyrics_following && !manual_scroll;
    let follow = following && app.lyrics_line_shown != Some(active);
    let animation = crate::motion::scroll(ui.ctx(), 0.45);
    let size = (ui.available_width() * 0.046).clamp(28.0, 42.0);
    // The line being sung takes the theme's accent, though the view is
    // always dark, and grows; each line wraps
    // for its full size all along, so growing can't rewrap its words.
    // A line takes 300 ms to light up or fade.
    // A moving picture asks more of the quiet lines than a still one.
    let quiet = palette
        .text
        .gamma_multiply(if app.milkdrop_behind_lyrics() {
            0.62
        } else {
            0.42
        });
    ui.spacing_mut().scroll.fade.strength = 0.0;
    egui::ScrollArea::vertical()
        .id_salt(("fullscreen-lyrics-scroll", &now.uri))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // Before the first line there is nothing to highlight, so the
            // panel sits at the top rather than wherever it was left.
            if follow && lyrics.synced && active.is_none() {
                let top = ui.cursor().min;
                ui.scroll_to_rect_animation(
                    egui::Rect::from_min_size(top, egui::vec2(1.0, 1.0)),
                    Some(Align::Min),
                    animation,
                );
            }
            // Room for the first line to sit where a sung line sits.
            let padding = if lyrics.synced {
                (viewport.height() * SUNG_LINE_AT - size).max(12.0)
            } else {
                12.0
            };
            ui.add_space(padding);
            // Where the line being sung and the last line end, for the room
            // the last line needs below it.
            let mut sung_center = None;
            let mut sung_height = 0.0;
            let mut last_bottom = 0.0;
            for (index, line) in lyrics.lines.iter().enumerate() {
                let is_active = active == Some(index);
                let lit = ui.ctx().animate_bool_with_time(
                    egui::Id::unique("lyric-line").with(("fullscreen", &now.uri, index)),
                    is_active,
                    crate::motion::seconds(ui.ctx(), 0.3),
                );
                let color = if lyrics.synced {
                    blend(quiet, app.palette.accent, lit)
                } else {
                    palette.text
                };
                let grown = if lyrics.synced {
                    1.0 + (SUNG_LINE_GROWTH - 1.0) * lit
                } else {
                    1.0
                };
                // On its way between quiet and sung, a line is the nearer
                // size's letters scaled, never a size of its own.
                let (drawn, scale) = drawn_from(grown);
                let wrap = ui.available_width() / SUNG_LINE_GROWTH * drawn;
                let font = theme::bold(size * drawn);
                // A timed line with no words is the band playing on.
                let text = if line.text.is_empty() && lyrics.synced {
                    "\u{266a}"
                } else {
                    line.text.as_str()
                };
                // Untimed words have nowhere to jump to, but a click on them
                // is still on a line, so it must not reach the backdrop.
                let sense = Sense::click();
                let galley =
                    crate::bidi::layout(ui.painter(), text, font, color, wrap, usize::MAX, None);
                let galley = scaled(galley, scale);
                let center = ui.cursor().top() + galley.size().y * 0.5;
                let edge = ((center - viewport.top()).min(viewport.bottom() - center)
                    / (size * 2.0))
                    .clamp(0.0, 1.0);
                let response = ui
                    .scope(|ui| {
                        ui.multiply_opacity(edge * edge * (3.0 - 2.0 * edge));
                        ui.add(egui::Label::new(galley).sense(sense))
                    })
                    .inner;
                let rect = response.rect;
                if is_active {
                    sung_center = Some(rect.center().y);
                    sung_height = rect.height();
                }
                last_bottom = rect.bottom();
                if lyrics.synced
                    && response.clicked()
                    && let Some(at_ms) = line.at_ms
                {
                    app.actions.push(Action::Seek(at_ms));
                    app.actions.push(Action::FollowLyrics);
                }
                if is_active && follow {
                    show_sung_line(ui, rect, SUNG_LINE_AT, Some(animation));
                }
                if is_active {
                    follow_again(app, ui, rect);
                }
                ui.add_space(FULLSCREEN_LINE_GAP);
            }
            // Words without timing can only be followed by the clock: sit
            // at the part of the text the song is probably at.
            if following && !lyrics.synced && now.duration_ms > 0 {
                let fraction =
                    (f64::from(now.position_ms) / f64::from(now.duration_ms)).clamp(0.0, 1.0);
                let content = ui.min_rect();
                let y = content.top() + content.height() * fraction as f32;
                ui.scroll_to_rect_animation(
                    egui::Rect::from_min_max(
                        egui::pos2(content.left(), y),
                        egui::pos2(content.right(), y + 1.0),
                    ),
                    Some(Align::Center),
                    animation,
                );
            }
            credit_row(app, ui, &lyrics);
            // Room for the last line to rise to where a sung line sits, only
            // as far as the line being sung still has to rise.
            ui.add_space(end_room(
                viewport.height(),
                lyrics.synced,
                sung_height,
                content_below_sung_line(sung_center, last_bottom, FULLSCREEN_LINE_GAP),
            ));
        });
    // Scrolling by hand means the reader wants to look elsewhere. The song is
    // picked back up once they stop with its line in view, or by the Follow
    // button. A click that lands during the glide still follows.
    if manual_scroll
        && !app
            .actions
            .iter()
            .any(|action| matches!(action, Action::FollowLyrics))
    {
        app.actions.push(Action::PauseLyricsFollow);
    }
    if now.playing
        && lyrics.synced
        && let Some(next) = lyrics
            .lines
            .iter()
            .filter_map(|line| line.at_ms)
            .find(|at| *at > position)
    {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(u64::from(next - position)));
    }
}

#[cfg(test)]
mod tests {
    use super::{fullscreen_content_width, preferred_backdrop_art};

    /// The room past the last line is only what the centre of the line being
    /// sung still needs to reach its place: none when the lines below already
    /// fill the view, and more as they run out.
    #[test]
    fn room_after_the_sung_line_is_only_what_it_still_needs() {
        let h = 1000.0;
        assert_eq!(super::room_after_sung_line(h, 100.0, None), 0.0);
        assert_eq!(super::room_after_sung_line(h, 100.0, Some(5000.0)), 0.0);
        // From a centre 400 to a last bottom 900, plus the 27 gap, the
        // room left under a 100-tall row is 273.
        let below = super::content_below_sung_line(Some(400.0), 900.0, 27.0);
        assert_eq!(below, Some(527.0));
        assert_eq!(super::room_after_sung_line(h, 100.0, below), 273.0);
    }

    /// A row too tall for the follow position to let it rise is clamped to
    /// the top, so its room is measured from there rather than 20% down.
    #[test]
    fn a_tall_sung_row_does_not_need_room_above_its_clamped_follow() {
        let h = 1000.0;
        // A 600-tall final row: above clamps to zero, so only the 300 below
        // its centre and the 27 gap need room.
        let below = super::content_below_sung_line(Some(300.0), 600.0, 27.0);
        assert_eq!(super::above_sung_line(h, 600.0), 0.0);
        assert_eq!(below, Some(327.0));
        assert_eq!(super::room_after_sung_line(h, 600.0, below), 373.0);
        // A short row still rises to SUNG_LINE_AT.
        assert_eq!(super::above_sung_line(h, 100.0), 150.0);
    }

    /// Words without timing have no sung line to raise, so both views keep a
    /// small floor at the end instead of 80% of the view.
    #[test]
    fn untimed_lyrics_leave_only_the_small_end_floor() {
        let h = 1000.0;
        assert_eq!(super::end_room(h, false, 0.0, None), 60.0);
        assert_eq!(super::end_room(h, false, 0.0, Some(900.0)), 60.0);
        assert_ne!(
            super::end_room(h, false, 0.0, None),
            h * (1.0 - super::SUNG_LINE_AT)
        );
        // The timed path still returns what the sung line needs.
        assert_eq!(super::end_room(h, true, 100.0, Some(527.0)), 273.0);
    }

    /// A line growing into the sung line is laid out at one of two sizes all
    /// the way, and scaled to the rest, so the font atlas is asked for two
    /// sizes however long the songs go on.
    #[test]
    fn a_growing_line_is_drawn_from_the_quiet_or_the_sung_letters() {
        let sung = super::SUNG_LINE_GROWTH;
        for step in 0..=300 {
            let grown = 1.0 + (sung - 1.0) * step as f32 / 300.0;
            let (drawn, scale) = super::drawn_from(grown);
            assert!(drawn == 1.0 || drawn == sung, "step {step}");
            assert!((drawn * scale - grown).abs() < 1e-6, "step {step}");
        }
        // At rest a line is its letters as they were drawn.
        assert_eq!(super::drawn_from(1.0), (1.0, 1.0));
        assert_eq!(super::drawn_from(sung), (sung, 1.0));
    }

    /// A lyric line laid out at `size` points.
    fn line(ui: &egui::Ui, size: f32) -> std::sync::Arc<egui::Galley> {
        line_of(ui, "Words of a song", size)
    }

    /// `text` as a lyric line laid out at `size` points.
    fn line_of(ui: &egui::Ui, text: &str, size: f32) -> std::sync::Arc<egui::Galley> {
        crate::bidi::layout(
            ui.painter(),
            text,
            crate::theme::bold(size),
            egui::Color32::WHITE,
            f32::INFINITY,
            usize::MAX,
            None,
        )
    }

    /// What the font atlas holds after a pass that draws `pass`.
    fn atlas_after(ctx: &egui::Context, pass: impl Fn(&egui::Ui)) -> egui::ColorImage {
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| pass(ui));
        output.textures_delta.clear();
        ctx.fonts(|fonts| fonts.image())
    }

    /// A scaled line takes the room of its size and is made of the letters
    /// already in the font atlas, where a line laid out at a size of its own
    /// adds its letters to it.
    #[test]
    fn a_scaled_line_adds_no_letters_to_the_font_atlas() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        // Fonts set on a context take effect from its next pass.
        ctx.run_ui(egui::RawInput::default(), |_| {})
            .textures_delta
            .clear();
        let before = atlas_after(&ctx, |ui| {
            let _galley = line(ui, 30.0);
        });
        let after = atlas_after(&ctx, |ui| {
            let size = line(ui, 30.0).size();
            for step in 1..=20 {
                let scale = 1.0 + 0.15 * step as f32 / 20.0;
                let grown = super::scaled(line(ui, 30.0), scale).size();
                assert!((grown.x - size.x * scale).abs() < 0.01, "step {step}");
                assert!((grown.y - size.y * scale).abs() < 0.01, "step {step}");
            }
        });
        assert!(before == after, "a scaled line added letters");
        let resized = atlas_after(&ctx, |ui| {
            let _galley = line(ui, 31.5);
        });
        assert!(after != resized, "a size of its own adds its letters");
    }

    /// Whether every letter `galley` draws has its middle inside the span
    /// its glyph says it takes.
    fn letters_in_place(galley: &egui::Galley) -> bool {
        galley.rows.iter().all(|placed| {
            let row = &placed.row;
            row.glyphs.iter().all(|glyph| {
                if glyph.uv_rect.is_nothing() {
                    return true;
                }
                let first = glyph.first_vertex as usize;
                let quad = &row.visuals.mesh.vertices[first..first + 4];
                let middle = quad.iter().map(|vertex| vertex.pos.x).sum::<f32>() / 4.0;
                (glyph.pos.x..=glyph.max_x()).contains(&middle)
            })
        })
    }

    /// A scaled line's glyphs say where its letters now are. An emoji's
    /// picture is painted from its glyph, so on a growing line it would
    /// otherwise stay where the emoji was laid out, off its place by more
    /// the further along the line it is.
    #[test]
    fn a_scaled_line_keeps_each_glyph_under_its_letter() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        // Fonts set on a context take effect from its next pass.
        ctx.run_ui(egui::RawInput::default(), |_| {})
            .textures_delta
            .clear();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let text = "Words of a song that goes on \u{1F600} and on";
            let laid_out = line_of(ui, text, 30.0);
            assert!(letters_in_place(&laid_out), "as laid out");
            for scale in [0.935, 1.05, 1.075] {
                let scaled = super::scaled(laid_out.clone(), scale);
                assert!(letters_in_place(&scaled), "scaled by {scale}");
            }
        });
        output.textures_delta.clear();
    }

    /// The backdrop is one layer as dark as the three it was: the art at 180
    /// of 255, under black at 120, under a gradient to black that reached 95
    /// at the bottom. Without art the same black lies over the bare window.
    #[test]
    fn the_backdrop_is_one_layer_as_dark_as_the_three_it_was() {
        let veiled = 1.0 - 120.0 / 255.0;
        let shaded = veiled * (1.0 - 95.0 / 255.0);
        let (tint, veil) = super::backdrop_layers(Some(true));
        let art = |light: f32| (180.0 * light).round() as u8;
        assert_eq!(tint, Some([art(veiled), art(shaded)]));
        assert_eq!(tint, Some([95, 60]));
        assert_eq!(veil, None, "art that fills its picture needs no black");
        assert_eq!(super::backdrop_layers(None), (None, Some([120, 170])));
    }

    /// A cover with see-through parts shows the window through them, and
    /// only black over the whole view darkens that. So it is the art at 180
    /// under the two blacks as one, which leaves the art as dark as before.
    #[test]
    fn a_see_through_cover_keeps_the_black_over_it() {
        let (tint, veil) = super::backdrop_layers(Some(false));
        assert_eq!(tint, Some([180, 180]));
        assert_eq!(veil, Some([120, 170]));
        let under = |veil: u8| (180.0 * (1.0 - f32::from(veil) / 255.0)).round() as u8;
        let (whole, _) = super::backdrop_layers(Some(true));
        assert_eq!(whole, Some([under(120), under(170)]));
    }

    #[test]
    fn fullscreen_backdrop_prefers_small_art_with_large_art_as_fallback() {
        let small = "small".to_string();
        let large = "large".to_string();
        assert_eq!(
            preferred_backdrop_art(Some(small.clone()), Some(large.clone())),
            Some(small)
        );
        assert_eq!(
            preferred_backdrop_art(None, Some(large.clone())),
            Some(large)
        );
        assert_eq!(preferred_backdrop_art(None, None), None);
    }

    #[test]
    fn fullscreen_content_width_never_inverts_a_narrow_viewport() {
        for viewport_width in [0.0, 24.0, 47.0, 48.0, 64.0, 760.0, 2_000.0] {
            let width = fullscreen_content_width(viewport_width);
            assert!(width >= 0.0);
            assert!(width <= (viewport_width - 48.0).max(0.0));
        }
        assert_eq!(fullscreen_content_width(47.0), 0.0);
        assert_eq!(fullscreen_content_width(2_000.0), 960.0);
    }

    /// A white picture ends up as dark as the dimmed art, and full white
    /// words on it above WCAG's 7:1.
    #[test]
    fn white_is_dimmed_until_the_words_read_on_it() {
        let dim = super::backdrop_dim(1.0);
        let linear = |value: f32| ((value + 0.055) / 1.055).powf(2.4);
        let contrast = 1.05 / (linear(dim) + 0.05);
        assert!(contrast >= 7.0, "{contrast}");
    }

    #[test]
    fn a_dark_picture_is_dimmed_less_but_never_left_alone() {
        assert!(super::backdrop_dim(0.1) > super::backdrop_dim(1.0));
        assert!(super::backdrop_dim(0.0) <= 0.32);
    }
}
