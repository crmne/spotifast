//! One line of single-line pieces, text, links and badges, drawn into a
//! `Ui` without a child `Ui`: the song table's title and album cells,
//! where a child per line cost more than the text it held. A [`Line`]
//! lays its pieces out exactly as a left-to-right, vertically centred
//! child `Ui` over the same rectangle would (egui's `Placer` for that
//! layout, step for step), so the pixels are the ones the child drew.

use std::sync::Arc;

use egui::emath::GuiRounding as _;
use egui::{Align, Align2, Color32, FontId, Id, Rect, Response, Sense, Stroke, Ui, Vec2, vec2};

use crate::theme;

/// Where a piece sits in its frame: left, and centred across.
const ALIGN: Align2 = Align2::LEFT_CENTER;

/// Places the pieces of one line, left to right, in `ui`.
pub(crate) struct Line<'u> {
    ui: &'u mut Ui,
    id: Id,
    count: u64,
    max_rect: Rect,
    min_rect: Rect,
    cursor: Rect,
    spacing_x: f32,
}

impl<'u> Line<'u> {
    /// A line over `max_rect`, as `ui.new_child` with that rectangle and a
    /// left-to-right, centred layout would start one. Its pieces take
    /// their ids from `id`.
    pub(crate) fn new(ui: &'u mut Ui, id: Id, max_rect: Rect, spacing_x: f32) -> Self {
        let mut cursor = max_rect;
        cursor.max.x = f32::INFINITY;
        let mut line = Self {
            ui,
            id,
            count: 0,
            max_rect,
            min_rect: Rect::NOTHING,
            cursor,
            spacing_x,
        };
        let seed = line.widget_space(Vec2::ZERO).center();
        line.min_rect = Rect::from_center_size(seed, Vec2::ZERO);
        line
    }

    /// The width left for the next piece, as `Ui::available_width`.
    pub(crate) fn available_width(&self) -> f32 {
        self.available().width()
    }

    /// The bottom of what the line has used, as the child's `min_rect`.
    pub(crate) fn bottom(&self) -> f32 {
        self.min_rect.bottom()
    }

    /// As `Ui::set_max_width`.
    pub(crate) fn set_max_width(&mut self, width: f32) {
        let rect = self.widget_space(vec2(width, 0.0));
        self.max_rect.min.x = rect.min.x;
        self.max_rect.max.x = rect.max.x;
        self.max_rect |= self.min_rect;
        self.cursor.min.x = self.max_rect.min.x;
        self.cursor.max.x = self.max_rect.max.x;
    }

    fn available(&self) -> Rect {
        let mut avail = self.max_rect;
        avail.min.x = self.cursor.min.x;
        avail.max.x = avail.max.x.max(self.cursor.min.x);
        avail.max.x = avail.max.x.max(avail.min.x);
        avail.max.y = avail.max.y.max(avail.min.y);
        avail
    }

    /// The frame the next piece of `size` takes: the line's height, or the
    /// piece's when taller, growing down.
    fn frame(&self, size: Vec2) -> Rect {
        let avail = self.available();
        let frame_size = vec2(size.x, size.y.max(avail.height()));
        let mut frame = ALIGN.align_size_within_rect(frame_size, avail);
        if frame.top() < self.cursor.top() {
            frame = frame.translate(Vec2::Y * (self.cursor.top() - frame.top()));
        }
        frame.round_ui()
    }

    fn widget_space(&self, size: Vec2) -> Rect {
        ALIGN
            .align_size_within_rect(size, self.frame(size))
            .round_ui()
    }

    /// As `Ui::allocate_exact_size`: the piece's rectangle, and the
    /// response over the room it was given.
    fn allocate(&mut self, size: Vec2, sense: Sense) -> (Rect, Response) {
        let frame = self.frame(size);
        let widget = ALIGN.align_size_within_rect(size, frame).round_ui();
        self.cursor.min.y = self.cursor.min.y.min(frame.min.y);
        self.cursor.max.y = self.cursor.max.y.max(frame.max.y);
        self.cursor.min.x = widget.max.x + self.spacing_x;
        self.min_rect |= frame;
        self.max_rect |= frame;
        let id = self.id.with(self.count);
        self.count += 1;
        let response = self.ui.interact(widget, id, sense);
        let rect = ALIGN.align_size_within_rect(size, response.rect).round_ui();
        (rect, response)
    }

    /// Truncated single-line text, as [`theme::text`] draws it.
    pub(crate) fn text(&mut self, text: &str, font: FontId, color: Color32) -> Response {
        self.label(text, font, color, None)
    }

    /// Single-line text that acts like a link, as [`theme::link`] draws it.
    pub(crate) fn link(&mut self, text: &str, font: FontId, color: Color32) -> Response {
        self.link_with_sense(text, font, color, Sense::click())
    }

    pub(crate) fn draggable_link(&mut self, text: &str, font: FontId, color: Color32) -> Response {
        self.link_with_sense(text, font, color, Sense::click_and_drag())
    }

    fn link_with_sense(
        &mut self,
        text: &str,
        font: FontId,
        color: Color32,
        sense: Sense,
    ) -> Response {
        let response = self.label(text, font, color, Some(sense));
        let ui = &*self.ui;
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Link, ui.is_enabled(), text));
        theme::focus_ring(ui, &response);
        if response.hovered() {
            let rect = response.rect;
            ui.painter()
                .hline(rect.x_range(), rect.bottom() - 1.0, Stroke::new(1.0, color));
        }
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    }

    /// A box `size` points square that senses hover, for the caller to
    /// paint in.
    pub(crate) fn square(&mut self, size: f32) -> Rect {
        self.allocate(Vec2::splat(size), Sense::hover()).0
    }

    pub(crate) fn ui(&self) -> &Ui {
        self.ui
    }

    /// What `egui::Label` does with `selectable(false)` and `truncate()`
    /// (or with a galley already laid out, for right-to-left text), in a
    /// left-to-right, centred `Ui`.
    fn label(
        &mut self,
        text: &str,
        font: FontId,
        color: Color32,
        sense: Option<Sense>,
    ) -> Response {
        let width = self.available_width();
        let galley = if crate::bidi::is_rtl(text) {
            crate::bidi::layout(
                self.ui.painter(),
                text,
                font,
                color,
                width,
                1,
                Some(crate::bidi::ELLIPSIS),
            )
        } else {
            let valign = self
                .ui
                .style()
                .override_text_valign
                .unwrap_or(Align::Center);
            let mut job = Arc::unwrap_or_clone(
                egui::WidgetText::from(egui::RichText::new(text).font(font).color(color))
                    .into_layout_job(self.ui.style(), egui::FontSelection::Default, valign),
            );
            job.wrap.max_width = width;
            job.wrap.max_rows = 1;
            job.wrap.break_anywhere = true;
            job.halign = Align::LEFT;
            job.justify = false;
            self.ui.fonts_mut(|fonts| fonts.layout_job(job))
        };
        let interactive = sense.is_some_and(|sense| sense != Sense::hover());
        let sense = sense.unwrap_or_else(|| {
            if self.ui.memory(|memory| memory.options.screen_reader) {
                Sense::focusable_noninteractive()
            } else {
                Sense::hover()
            }
        });
        let (rect, mut response) = self.allocate(galley.size(), sense);
        let pos = match galley.job.halign {
            Align::LEFT => rect.left_top(),
            Align::Center => rect.center_top(),
            Align::RIGHT => rect.right_top(),
        };
        let ui = &*self.ui;
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Label, ui.is_enabled(), galley.text())
        });
        if ui.is_rect_visible(response.rect) {
            if galley.elided {
                let job = egui::text::LayoutJob {
                    sections: galley.job.sections.clone(),
                    text: galley.job.text.clone(),
                    ..egui::text::LayoutJob::default()
                };
                response = response.on_hover_text(job);
            }
            let response_color = if interactive {
                ui.style().interact(&response).text_color()
            } else {
                ui.style().visuals.text_color()
            };
            let underline = if response.has_focus() || response.highlighted() {
                Stroke::new(1.0, response_color)
            } else {
                Stroke::NONE
            };
            ui.painter().add(
                egui::epaint::TextShape::new(pos, galley, response_color).with_underline(underline),
            );
        }
        response
    }
}

/// Where a run of text, links and badges goes: a `Ui`'s own layout, or a
/// [`Line`] drawn into one.
pub(crate) trait Flow {
    fn text(&mut self, text: &str, font: FontId, color: Color32) -> Response;
    fn link(&mut self, text: &str, font: FontId, color: Color32) -> Response;
    fn draggable_link(&mut self, text: &str, font: FontId, color: Color32) -> Response;
    fn spacing_x(&self) -> f32;
    fn set_spacing_x(&mut self, spacing: f32);
}

impl Flow for Ui {
    fn text(&mut self, text: &str, font: FontId, color: Color32) -> Response {
        theme::text(self, text, font, color)
    }

    fn link(&mut self, text: &str, font: FontId, color: Color32) -> Response {
        theme::link(self, text, font, color)
    }

    fn draggable_link(&mut self, text: &str, font: FontId, color: Color32) -> Response {
        theme::draggable_link(self, text, font, color)
    }

    fn spacing_x(&self) -> f32 {
        self.spacing().item_spacing.x
    }

    fn set_spacing_x(&mut self, spacing: f32) {
        self.spacing_mut().item_spacing.x = spacing;
    }
}

impl Flow for Line<'_> {
    fn text(&mut self, text: &str, font: FontId, color: Color32) -> Response {
        Line::text(self, text, font, color)
    }

    fn link(&mut self, text: &str, font: FontId, color: Color32) -> Response {
        Line::link(self, text, font, color)
    }

    fn draggable_link(&mut self, text: &str, font: FontId, color: Color32) -> Response {
        Line::draggable_link(self, text, font, color)
    }

    fn spacing_x(&self) -> f32 {
        self.spacing_x
    }

    fn set_spacing_x(&mut self, spacing: f32) {
        self.spacing_x = spacing;
    }
}
