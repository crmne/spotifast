//! Right-to-left text support for egui.
//!
//! The shared egui fork (crmne/egui apps-0.37, emilk/egui#8577) splits font
//! runs where the Unicode bidi level changes and shapes each in its resolved
//! direction, but places the shaped runs left to right in logical order.
//! [`reorder`] hands the laid-out galley to fastframe-ui's reordering, which
//! moves them into visual order.
//!
//! [`layout`] handles wrapped and truncated text one row at a time and
//! places ellipses at the left reading edge.

use std::sync::Arc;

use egui::text::LayoutJob;
use egui::{Align, Align2, Color32, FontId, Galley, Painter, Pos2, Rect, pos2};
use unicode_bidi::{BidiClass, bidi_class};

/// The character that marks a cut.
pub const ELLIPSIS: char = '\u{2026}';

/// Whether the text reads right to left: decided by its first strong
/// character, the way the bidi algorithm decides a paragraph's direction.
/// ASCII never does, and most text is ASCII, so that check comes first and
/// costs nothing per frame.
pub fn is_rtl(text: &str) -> bool {
    !text.is_ascii() && fastframe_ui::bidi::message_rtl(text)
}

/// The edge the text should hug.
pub fn halign_for(text: &str) -> Align {
    if is_rtl(text) {
        Align::RIGHT
    } else {
        Align::LEFT
    }
}

/// One line of `text`, unwrapped, in visual order.
pub fn layout_line(
    painter: &Painter,
    text: impl Into<String>,
    font: FontId,
    color: Color32,
) -> Arc<Galley> {
    let mut galley = painter.layout_no_wrap(text.into(), font, color);
    reorder(&mut galley);
    galley
}

/// Lays `text` out within `wrap_width`, on at most `max_rows` rows, with
/// `overflow` marking a cut, in reading order for either direction. The
/// galley's `halign` says which edge to anchor it at; [`galley_pos`] does
/// that for a painter, and `egui::Label` does it on its own.
pub fn layout(
    painter: &Painter,
    text: &str,
    font: FontId,
    color: Color32,
    wrap_width: f32,
    max_rows: usize,
    overflow: Option<char>,
) -> Arc<Galley> {
    if !fastframe_ui::bidi::has_rtl(text) {
        let mut job = LayoutJob::simple(text.to_owned(), font, color, wrap_width);
        job.wrap.max_rows = max_rows;
        job.wrap.break_anywhere = false;
        job.wrap.overflow_character = overflow;
        return painter.layout_job(job);
    }
    // The rows are found here, whole words at a time, and each becomes a
    // paragraph of its own, so a paragraph's first row still holds its first
    // words and the cut lands where it is read last. Measuring words is the
    // dependable way to know what fits: epaint shapes them itself.
    let width = |piece: &str| {
        painter
            .layout_no_wrap(piece.to_owned(), font.clone(), color)
            .size()
            .x
    };
    let rows = break_rows(text, wrap_width, max_rows, overflow, width);
    let mut job = LayoutJob::simple(rows.join("\n"), font, color, f32::INFINITY);
    if text.split('\n').any(is_rtl) {
        job.halign = Align::RIGHT;
    }
    let mut galley = painter.layout_job(job);
    reorder(&mut galley);
    galley
}

/// `text` with a line break wherever it wraps within `wrap_width` in
/// `wrap_font`, less the space it wraps at. A line laid out on these rows
/// keeps every word on the same row at any size up to `wrap_font`. Scaling a
/// font does not scale its widths exactly, so a column scaled with the font
/// would still move a word now and then.
pub fn rows_of(painter: &Painter, text: &str, wrap_font: FontId, wrap_width: f32) -> String {
    let sized = layout(
        painter,
        text,
        wrap_font,
        Color32::PLACEHOLDER,
        wrap_width,
        usize::MAX,
        None,
    );
    // Each row is cut from the text its glyphs came from. A glyph carries
    // only the first character of its cluster, so a mark the shaper draws
    // as a glyph of its own would come back as the letter it sits on.
    let source = sized.job.text.as_str();
    let starts: Vec<Option<usize>> = sized
        .rows
        .iter()
        .map(|placed| row_start(&placed.row))
        .collect();
    let mut rows = String::new();
    let mut wrapped = false;
    for (index, placed) in sized.rows.iter().enumerate() {
        if index > 0 {
            rows.push('\n');
        }
        // A row runs to where the next one holding anything begins, less
        // the line breaks between them.
        let end = starts[index + 1..]
            .iter()
            .flatten()
            .next()
            .copied()
            .unwrap_or(source.len());
        let piece = starts[index]
            .and_then(|start| source.get(start..end))
            .unwrap_or_default()
            .trim_end_matches('\n');
        // A row that wraps ends at its space; the space has nowhere to go.
        let piece = if wrapped { piece.trim_start() } else { piece };
        wrapped = !placed.ends_with_newline;
        rows.push_str(if wrapped { piece.trim_end() } else { piece });
    }
    rows
}

/// Lays out the `rows` that [`rows_of`] broke `text` into.
pub fn layout_rows(
    painter: &Painter,
    text: &str,
    rows: String,
    font: FontId,
    color: Color32,
) -> Arc<Galley> {
    let mut job = LayoutJob::simple(rows, font, color, f32::INFINITY);
    if text.split('\n').any(is_rtl) {
        job.halign = Align::RIGHT;
    }
    let mut galley = painter.layout_job(job);
    if fastframe_ui::bidi::has_rtl(text) {
        reorder(&mut galley);
    }
    galley
}

/// Where in its galley's text a row begins, if it holds anything.
fn row_start(row: &egui::epaint::text::Row) -> Option<usize> {
    row.glyphs.iter().map(|glyph| glyph.cluster as usize).min()
}

/// Fills rows with whole words up to `wrap_width`, at most `max_rows` of
/// them, and ends a cut with `overflow`. The rows come back in logical
/// order, one string each.
fn break_rows(
    text: &str,
    wrap_width: f32,
    max_rows: usize,
    overflow: Option<char>,
    width: impl Fn(&str) -> f32,
) -> Vec<String> {
    let max_rows = max_rows.max(1);
    let space = width(" ");
    let mut rows: Vec<(String, f32)> = Vec::new();
    let mut row = (String::new(), 0.0_f32);
    let mut cut = false;
    'paragraphs: for (index, paragraph) in text.split('\n').enumerate() {
        if index > 0 {
            if rows.len() + 1 >= max_rows {
                cut = true;
                break;
            }
            rows.push(std::mem::take(&mut row));
        }
        for word in paragraph.split_whitespace() {
            let word_width = width(word);
            if !row.0.is_empty() && row.1 + space + word_width > wrap_width {
                if rows.len() + 1 >= max_rows {
                    cut = true;
                    break 'paragraphs;
                }
                rows.push(std::mem::take(&mut row));
            }
            if !row.0.is_empty() {
                row.0.push(' ');
                row.1 += space;
            }
            row.0.push_str(word);
            row.1 += word_width;
        }
    }
    rows.push(row);
    // The last row can be wider than the column even when nothing was cut:
    // the first word of a row is taken whatever it measures, because a row
    // has to hold something, and a word longer than the column has nowhere
    // to break. `layout` hands the finished rows to epaint with no wrap
    // width of its own -- the fitting is meant to have happened here -- so a
    // row left too wide is drawn straight past the edge it was given.
    if let Some(mark) = overflow {
        let last = rows.last_mut().expect("one row at least");
        if cut || last.1 > wrap_width {
            // Each candidate is measured as `layout` will draw it: shaped
            // whole, mark included. Letters join and ligate, so what is left
            // of a word cannot be worked out from the widths of the letters
            // taken away. Reordering moves shaped runs without changing their
            // widths, so logical order measures the same.
            let drawn = |row: &str| width(&format!("{row}{mark}"));
            while drawn(&last.0) > wrap_width
                && let Some(at) = last.0.rfind(' ')
            {
                last.0.truncate(at);
            }
            // A single word with no space left to give up: letters go
            // instead, which is the only way the ellipsis can mean anything.
            // A piece is kept only once it has been measured to fit, so what
            // is drawn fits even where a shorter piece joins into a wider
            // form.
            if !last.0.is_empty() && drawn(&last.0) > wrap_width {
                let cuts = cuts(&last.0);
                let (mut fits, mut over) = (0, cuts.len());
                while over - fits > 1 {
                    let middle = (fits + over) / 2;
                    if drawn(&last.0[..cuts[middle]]) <= wrap_width {
                        fits = middle;
                    } else {
                        over = middle;
                    }
                }
                last.0.truncate(cuts[fits]);
            }
            last.0.push(mark);
        }
    }
    rows.into_iter().map(|(text, _)| text).collect()
}

/// Where `word` can be cut, as byte offsets from its start up to but not
/// including its end: never before a mark that rides on the letter ahead of
/// it, and never after a joiner.
fn cuts(word: &str) -> Vec<usize> {
    let mut previous = None;
    word.char_indices()
        .filter(|&(at, character)| {
            let joined = previous == Some('\u{200d}');
            previous = Some(character);
            let rides = matches!(bidi_class(character), BidiClass::NSM | BidiClass::BN);
            at == 0 || !(rides || joined)
        })
        .map(|(at, _)| at)
        .collect()
}

/// Where to paint a galley from [`layout`] so that it sits inside `rect`:
/// its left edge, or its right edge for right-to-left text.
pub fn galley_pos(rect: Rect, galley: &Galley) -> Pos2 {
    match galley.job.halign {
        Align::RIGHT => rect.right_top(),
        Align::Center => rect.center_top(),
        _ => rect.left_top(),
    }
}

/// Paints one line of text centred on `y`, starting at `left`, or ending at
/// `right` when it reads right to left. Returns the painted rect.
pub fn paint_line(
    painter: &Painter,
    left: f32,
    right: f32,
    y: f32,
    text: &str,
    font: FontId,
    color: Color32,
) -> Rect {
    if !fastframe_ui::bidi::has_rtl(text) {
        return painter.text(pos2(left, y), Align2::LEFT_CENTER, text, font, color);
    }
    let galley = layout_line(painter, text, font, color);
    let rect = if is_rtl(text) {
        Align2::RIGHT_CENTER.anchor_size(pos2(right, y), galley.size())
    } else {
        Align2::LEFT_CENTER.anchor_size(pos2(left, y), galley.size())
    };
    painter.galley(rect.min, galley, color);
    rect
}

/// Puts each row of a galley laid out in logical order into visual order,
/// with fastframe-ui's reordering (`fastframe_ui::bidi::reorder`), the
/// same hook its components' labels go through. Galleys with no
/// right-to-left letter are left untouched and never copied.
///
/// Only for galleys without decorations and without an epaint overflow
/// character: [`layout`] cuts rows itself, so neither happens here.
pub fn reorder(galley: &mut Arc<Galley>) {
    *galley = fastframe_ui::bidi::reorder(Arc::clone(galley));
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::epaint::text::Glyph;
    use unicode_bidi::{BidiInfo, Level};

    /// `text` in `font` on the rows it takes in `wrap_font`.
    fn layout_on_rows_of(
        painter: &Painter,
        text: &str,
        font: FontId,
        wrap_font: FontId,
        color: Color32,
        wrap_width: f32,
    ) -> Arc<Galley> {
        let rows = rows_of(painter, text, wrap_font, wrap_width);
        layout_rows(painter, text, rows, font, color)
    }

    /// One unit of width per character, so a row's width is its length.
    fn by_character(piece: &str) -> f32 {
        piece.chars().count() as f32
    }

    #[test]
    fn a_word_longer_than_the_column_still_fits_the_column() {
        // A row has to hold something, so the first word of a row is taken
        // whatever it measures. `layout` then gives epaint no wrap width of
        // its own, so a row wider than the column is drawn past its edge.
        let one = break_rows("abcdefghij", 5.0, 1, Some(ELLIPSIS), by_character);
        assert_eq!(one, ["abcd\u{2026}"]);
        assert!(by_character(&one[0]) <= 5.0);

        // The same word with room for more rows: the last row is the one the
        // mark belongs to, and it is the one that has to fit.
        let two = break_rows("kl abcdefghij", 5.0, 2, Some(ELLIPSIS), by_character);
        assert!(by_character(two.last().unwrap()) <= 5.0);
        assert!(two.last().unwrap().ends_with(ELLIPSIS));

        // A column narrower than the mark itself still terminates.
        assert_eq!(
            break_rows("abc", 0.5, 1, Some(ELLIPSIS), by_character),
            ["\u{2026}"]
        );
    }

    #[test]
    fn rows_that_already_fit_are_left_alone() {
        // No mark where nothing was cut, which is what says a title is whole.
        assert_eq!(
            break_rows("ab cd ef gh", 5.0, 2, Some(ELLIPSIS), by_character),
            ["ab cd", "ef gh"]
        );
        // And the existing cut, which breaks at a space, is unchanged.
        assert_eq!(
            break_rows("ab cd ef gh", 5.0, 1, Some(ELLIPSIS), by_character),
            ["ab\u{2026}"]
        );
        // Without an overflow character nothing is added or removed.
        assert_eq!(
            break_rows("abcdefghij", 5.0, 1, None, by_character),
            ["abcdefghij"]
        );
    }

    /// The row `layout` draws for a right-to-left word longer than its
    /// column fits the column as epaint shapes it, in the fonts the app
    /// installs. Letters join and ligate, so no sum of letters measured on
    /// their own says how wide a piece of a word is; laying it out does.
    #[test]
    fn a_shaped_word_longer_than_the_column_is_drawn_inside_it() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        // Fonts set on a context take effect from its next pass.
        ctx.run_ui(egui::RawInput::default(), |_| {})
            .textures_delta
            .clear();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let painter = ui.painter();
            let font = FontId::proportional(18.0);
            let measure = |piece: &str| {
                painter
                    .layout_no_wrap(piece.to_owned(), font.clone(), Color32::WHITE)
                    .size()
                    .x
            };
            let mark = measure(&ELLIPSIS.to_string());
            for word in ["لالالالالالا", "והתקשרויותיהם"] {
                // Which Arabic and Hebrew faces a system has decides how wide
                // the word is, so the columns are taken from the word itself.
                let whole = measure(word);
                for share in [0.4, 0.6, 0.85] {
                    let wrap_width = (whole * share).max(mark + 1.0);
                    for max_rows in [1, 2] {
                        let galley = layout(
                            painter,
                            word,
                            font.clone(),
                            Color32::WHITE,
                            wrap_width,
                            max_rows,
                            Some(ELLIPSIS),
                        );
                        let text = galley.text();
                        assert_eq!(galley.rows.len(), 1, "{text:?}");
                        assert!(text.ends_with(ELLIPSIS), "{text:?}");
                        assert_mark_drawn_leftmost(&galley);
                        let drawn = galley.rows[0].size.x;
                        assert!(
                            drawn <= wrap_width,
                            "{word} in a {wrap_width} px column is drawn as {text}, {drawn} px wide"
                        );
                    }
                }
                // Given the room, the word stays whole and unmarked.
                let galley = layout(
                    painter,
                    word,
                    font.clone(),
                    Color32::WHITE,
                    whole + 1.0,
                    1,
                    Some(ELLIPSIS),
                );
                assert_eq!(galley.text(), word);
            }
        });
        output.textures_delta.clear();
    }

    /// The rows are cut from the line itself, so a mark the shaper draws as
    /// a glyph of its own keeps its character: Arabic vowels and shadda,
    /// Hebrew points and Devanagari conjuncts come back as they went in.
    #[test]
    fn a_line_on_its_rows_keeps_its_marks() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        ctx.run_ui(egui::RawInput::default(), |_| {})
            .textures_delta
            .clear();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let painter = ui.painter();
            let full = FontId::proportional(44.0 * 1.15);
            for line in [
                "مُحَمَّدٌ رَسُولُ السَّلَامِ فِي الْبَحْرِ",
                "בְּרֵאשִׁית בָּרָא אֱלֹהִים אֵת הַשָּׁמַיִם",
                "नमस्ते दुनिया क्षत्रिय श्रीमान् प्रार्थना",
            ] {
                let whole = painter
                    .layout_no_wrap(line.to_owned(), full.clone(), Color32::WHITE)
                    .size()
                    .x;
                for share in [0.35, 0.5, 1.5] {
                    let galley = layout_on_rows_of(
                        painter,
                        line,
                        FontId::proportional(44.0),
                        full.clone(),
                        Color32::WHITE,
                        whole * share,
                    );
                    assert_eq!(galley.job.text.replace('\n', " "), line, "{share}");
                }
            }
        });
        output.textures_delta.clear();
    }

    /// A line keeps the rows it takes at its full size while it grows to
    /// it, in either direction, whatever width each size gives its words.
    #[test]
    fn a_growing_line_keeps_its_words_on_their_rows() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        ctx.run_ui(egui::RawInput::default(), |_| {})
            .textures_delta
            .clear();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let painter = ui.painter();
            let full = FontId::proportional(44.0 * 1.15);
            let rows = |galley: &Galley| -> Vec<String> {
                galley.rows.iter().map(|row| row.text()).collect()
            };
            for line in [
                "We were dancing in the kitchen while the radio played on",
                "غيوم في السماء الزرقاء فوق البحر الواسع عند الغروب",
            ] {
                let whole = painter
                    .layout_no_wrap(line.to_owned(), full.clone(), Color32::WHITE)
                    .size()
                    .x;
                for share in [0.35, 0.5, 0.7] {
                    let column = whole * share;
                    let at_full = rows(&layout_on_rows_of(
                        painter,
                        line,
                        full.clone(),
                        full.clone(),
                        Color32::WHITE,
                        column,
                    ));
                    assert!(at_full.len() > 1, "{line} wraps in {column} px");
                    // At its full size the line has the rows `layout` gives it.
                    let wrapped = rows(&layout(
                        painter,
                        line,
                        full.clone(),
                        Color32::WHITE,
                        column,
                        usize::MAX,
                        None,
                    ));
                    assert_eq!(wrapped.len(), at_full.len(), "{line} in {column} px");
                    for (row, kept) in wrapped.iter().zip(&at_full) {
                        assert_eq!(row.trim(), kept.trim(), "{line} in {column} px");
                    }
                    for step in 0..=30 {
                        let size = 44.0 * (1.0 + 0.15 * step as f32 / 30.0);
                        let galley = layout_on_rows_of(
                            painter,
                            line,
                            FontId::proportional(size),
                            full.clone(),
                            Color32::WHITE,
                            column,
                        );
                        assert_eq!(rows(&galley), at_full, "{line} at {size} pt");
                        assert!(galley.size().x <= column + 1.0, "{line} at {size} pt");
                    }
                }
            }
        });
        output.textures_delta.clear();
    }

    #[test]
    fn detects_rtl() {
        assert!(is_rtl("غيوم في السماء"));
        assert!(is_rtl("מה נשמע"));
        assert!(is_rtl("السماء"));
        assert!(!is_rtl("Hello world"));
        assert!(!is_rtl("Hello غيوم")); // base LTR
        assert!(is_rtl("غيوم Hello")); // base RTL
        assert!(is_rtl("2024 غيوم")); // digits are weak
        assert!(!is_rtl(""));
        assert!(!is_rtl("   "));
        assert!(!is_rtl("123"));
        assert!(!is_rtl("Ça va"));
    }

    #[test]
    fn halign() {
        assert_eq!(halign_for("غيوم"), Align::RIGHT);
        assert_eq!(halign_for("Hello"), Align::LEFT);
    }

    /// Words fill rows up to the width, and a cut ends the last row.
    #[test]
    fn rows_fill_with_whole_words() {
        let width = |piece: &str| piece.chars().count() as f32 * 10.0;
        let text = "واحد اثنان ثلاثة";
        assert_eq!(
            break_rows(text, 110.0, usize::MAX, Some(ELLIPSIS), width),
            vec!["واحد اثنان".to_string(), "ثلاثة".to_string()]
        );
        assert_eq!(
            break_rows(text, 110.0, 1, Some(ELLIPSIS), width),
            vec!["واحد اثنان\u{2026}".to_string()]
        );
        // The mark has to fit too, so a word gives way to it.
        assert_eq!(
            break_rows(text, 100.0, 1, Some(ELLIPSIS), width),
            vec!["واحد\u{2026}".to_string()]
        );
        assert_eq!(
            break_rows("واحد\nاثنان", 200.0, usize::MAX, None, width),
            vec!["واحد".to_string(), "اثنان".to_string()]
        );
        assert_eq!(
            break_rows("واحد\nاثنان", 200.0, 1, Some(ELLIPSIS), width),
            vec!["واحد\u{2026}".to_string()]
        );
    }

    /// Wrapped text keeps its first words on the first row, and a cut
    /// sits at the left end of the last row.
    #[test]
    fn wrapped_rows_keep_reading_order() {
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let painter = ui.painter();
            let font = FontId::proportional(14.0);
            let text = "واحد اثنان ثلاثة أربعة خمسة ستة سبعة ثمانية";
            let galley = layout(
                painter,
                text,
                font.clone(),
                Color32::WHITE,
                90.0,
                2,
                Some(ELLIPSIS),
            );
            assert_eq!(galley.job.halign, Align::RIGHT);
            let lines: Vec<&str> = galley.text().split('\n').collect();
            assert_eq!(lines.len(), 2, "{lines:?}");
            assert!(
                lines[0].starts_with("واحد"),
                "first row holds the first word: {lines:?}"
            );
            assert!(
                lines[1].ends_with(ELLIPSIS),
                "the cut ends the text: {lines:?}"
            );
            assert_mark_drawn_leftmost(&galley);
            let first = &galley.rows[0].row.glyphs;
            let rightmost = first
                .iter()
                .max_by(|a, b| a.pos.x.total_cmp(&b.pos.x))
                .expect("glyphs");
            assert_eq!(
                galley.text()[rightmost.cluster as usize..].chars().next(),
                Some('و'),
                "the first word is read first, on the right"
            );
            let plain = layout(
                painter,
                "Hello world",
                font,
                Color32::WHITE,
                200.0,
                1,
                Some(ELLIPSIS),
            );
            assert_eq!(plain.job.halign, Align::LEFT);
            assert_eq!(plain.text(), "Hello world");
        });
        output.textures_delta.clear();
    }
    /// The last row's ellipsis is its leftmost glyph: where a right-to-left
    /// reader reaches the cut.
    fn assert_mark_drawn_leftmost(galley: &Galley) {
        let last = &galley.rows.last().expect("rows").row.glyphs;
        let leftmost = last
            .iter()
            .filter(|glyph| glyph.advance_width > 0.01)
            .min_by(|a, b| a.pos.x.total_cmp(&b.pos.x))
            .expect("glyphs");
        assert_eq!(leftmost.chr, ELLIPSIS, "{:?}", galley.text());
    }

    /// Checks every row against `unicode-bidi`'s reordered line for its
    /// paragraph: the drawn glyphs, left to right, spell the reordered line,
    /// less the characters that draw nothing of their own. ASCII paired
    /// brackets must also face their resolved direction: the glyph's ink in
    /// the font atlas leans the way a mirrored or unmirrored bracket would.
    fn assert_rows_follow_uba(galley: &Galley, atlas: &egui::ColorImage) {
        use unicode_bidi::BidiDataSource as _;
        let text = galley.text();
        let char_end = |byte: usize| byte + text[byte..].chars().next().map_or(0, char::len_utf8);
        for (index, placed) in galley.rows.iter().enumerate() {
            let glyphs = &placed.row.glyphs;
            if glyphs.is_empty() {
                continue;
            }
            // Shaping can give a character more than one glyph, so a row's
            // text follows from the source byte each glyph records.
            let byte = |glyph: &Glyph| glyph.cluster as usize;
            let start = glyphs.iter().map(byte).min().expect("row has glyphs");
            let end = glyphs
                .iter()
                .map(|glyph| char_end(byte(glyph)))
                .max()
                .expect("row has glyphs");
            let paragraph_start = text[..start].rfind('\n').map_or(0, |at| at + 1);
            let paragraph_end = text[start..].find('\n').map_or(text.len(), |at| start + at);
            let paragraph = &text[paragraph_start..paragraph_end];
            let info = BidiInfo::new(paragraph, None);
            let line = start - paragraph_start..end.min(paragraph_end) - paragraph_start;
            let resolved = info
                .paragraphs
                .iter()
                .find(|candidate| candidate.range.contains(&line.start))
                .expect("bidi paragraph for the row");
            let levels = info.reordered_levels(resolved, line);
            let row_text: Vec<(usize, char)> = text[start..end]
                .char_indices()
                .map(|(offset, chr)| (start + offset, chr))
                .collect();
            let row_levels: Vec<Level> = row_text
                .iter()
                .map(|&(at, _)| levels[at - paragraph_start])
                .collect();
            // Marks, joiners, and the letters a ligature absorbs draw no
            // glyph of their own, so only glyphs that advance are compared.
            let advances = |at: usize| {
                glyphs
                    .iter()
                    .any(|glyph| byte(glyph) == at && glyph.advance_width > 0.01)
            };
            let expected: String = BidiInfo::reorder_visual(&row_levels)
                .into_iter()
                .map(|offset| row_text[offset])
                .filter(|&(at, _)| advances(at))
                .map(|(_, chr)| chr)
                .collect();
            let mut drawn: Vec<&Glyph> = glyphs
                .iter()
                .filter(|glyph| glyph.advance_width > 0.01)
                .collect();
            drawn.sort_by(|a, b| a.pos.x.total_cmp(&b.pos.x));
            let visual: String = drawn.iter().map(|glyph| glyph.chr).collect();
            assert_eq!(visual, expected, "row {index} of {paragraph:?}");
            for glyph in glyphs {
                let Some(bracket) =
                    unicode_bidi::HardcodedBidiData.bidi_matched_opening_bracket(glyph.chr)
                else {
                    continue;
                };
                if !glyph.chr.is_ascii() || glyph.uv_rect.is_nothing() {
                    continue;
                }
                let rtl = levels[byte(glyph) - paragraph_start].is_rtl();
                // An opening bracket's ink sits left of centre; mirrored, right.
                assert_eq!(
                    ink_leans_right(atlas, glyph),
                    bracket.is_open == rtl,
                    "{:?} faces the wrong way in row {index} of {paragraph:?}",
                    glyph.chr
                );
            }
        }
    }

    /// Whether the glyph's middle bulges right of its tips, as `)`, `]`, and
    /// `}` do.
    fn ink_leans_right(atlas: &egui::ColorImage, glyph: &Glyph) -> bool {
        let [left, top] = glyph.uv_rect.min;
        let [right, bottom] = glyph.uv_rect.max;
        let height = bottom - top;
        assert!(height >= 4, "{:?} is too small to inspect", glyph.chr);
        let centre_of = |rows: &mut dyn Iterator<Item = u16>| {
            let mut mass = 0.0f32;
            let mut moment = 0.0f32;
            for y in rows {
                for x in left..right {
                    let alpha = f32::from(
                        atlas.pixels()[y as usize * atlas.resolution()[0] + x as usize].a(),
                    );
                    mass += alpha;
                    moment += alpha * f32::from(x);
                }
            }
            assert!(mass > 0.0, "{:?} has no ink in the atlas", glyph.chr);
            moment / mass
        };
        let quarter = height / 4;
        let tips = centre_of(&mut (top..top + quarter).chain(bottom - quarter..bottom));
        let middle = centre_of(&mut (top + quarter..bottom - quarter));
        middle > tips
    }

    /// Lays out each sample with the app's fonts through `lay`, and checks
    /// what is drawn against the Unicode bidi algorithm.
    fn check_drawn_order(samples: &[&str], lay: impl Fn(&Painter, &str) -> Arc<Galley>) {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        // Fonts set on a context take effect from its next pass.
        ctx.run_ui(egui::RawInput::default(), |_| {})
            .textures_delta
            .clear();
        let galleys = std::cell::RefCell::new(Vec::new());
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            for text in samples {
                galleys.borrow_mut().push(lay(ui.painter(), text));
            }
        });
        output.textures_delta.clear();
        let atlas = ctx.fonts(|fonts| fonts.image());
        for galley in galleys.into_inner() {
            assert_rows_follow_uba(&galley, &atlas);
        }
    }

    /// Words, punctuation, digits, Latin runs, and brackets land where the
    /// bidi algorithm puts them. Spotifast once reordered words itself for
    /// stock egui; with the fork shaping each run in its own direction, that
    /// reversed punctuation next to a space a second time.
    #[test]
    fn lines_are_drawn_in_bidi_order() {
        let samples = [
            "غيوم في السماء",
            "מה נשמע",
            "الحلقة الأولى: كيف",
            "وإدارة شركتك. يقدمه",
            "الكلمة1 الكلمة2",
            "شركة 37signals كل",
            "שיר 2024, גרסה",
            "(שלום) עולם",
            "אבג - דהו",
            "Hello (עולם) there",
            "Hello غيوم في",
            "غيوم Hello world",
            "لا بأس",
            "إلى السطر التالي",
        ];
        check_drawn_order(&samples, |painter, text| {
            layout_line(painter, text, FontId::proportional(18.0), Color32::WHITE)
        });
        check_drawn_order(&samples, |painter, text| {
            layout(
                painter,
                text,
                FontId::proportional(18.0),
                Color32::WHITE,
                1000.0,
                1,
                Some(ELLIPSIS),
            )
        });
    }

    /// Wrapped and cut rows keep bidi order row by row.
    #[test]
    fn wrapped_and_cut_rows_are_drawn_in_bidi_order() {
        check_drawn_order(
            &[
                "הכלב הגדול (קפץ) מעל החתול, והמשיך לרוץ לאורך הרחוב",
                "هذا نص عربي طويل: يختبر ترتيب الأسطر عندما تلتف الكلمات",
            ],
            |painter, text| {
                layout(
                    painter,
                    text,
                    FontId::proportional(14.0),
                    Color32::WHITE,
                    120.0,
                    3,
                    Some(ELLIPSIS),
                )
            },
        );
    }

    /// Runs moved into visual order stay on whole physical pixels at
    /// fractional scales, where epaint rasterized them, instead of landing
    /// between pixels and blurring.
    #[test]
    fn reordered_runs_stay_on_whole_pixels() {
        for pixels_per_point in [4.0 / 3.0, 1.6] {
            let ctx = egui::Context::default();
            crate::theme::install(&ctx);
            let mut input = egui::RawInput::default();
            input
                .viewports
                .entry(egui::ViewportId::ROOT)
                .or_default()
                .native_pixels_per_point = Some(pixels_per_point);
            ctx.run_ui(input.clone(), |_| {}).textures_delta.clear();
            let mut output = ctx.run_ui(input, |ui| {
                for text in ["Song 12 שיר ישן, part 3", "غيوم في السماء (Live) 2024"]
                {
                    let galley = layout_line(
                        ui.painter(),
                        text,
                        FontId::proportional(13.0),
                        Color32::WHITE,
                    );
                    assert_eq!(galley.pixels_per_point, pixels_per_point);
                    let on_grid = |x: f32| {
                        let pixels = x * pixels_per_point;
                        (pixels - pixels.round()).abs() < 1e-3
                    };
                    let row = &galley.rows[0].row;
                    assert!(row.glyphs.iter().any(|glyph| glyph.rtl), "{text}");
                    for glyph in &row.glyphs {
                        assert!(on_grid(glyph.pos.x), "{text}: {glyph:?}");
                    }
                    for vertex in &row.visuals.mesh.vertices[row.visuals.glyph_vertex_range.clone()]
                    {
                        assert!(on_grid(vertex.pos.x), "{text} at {pixels_per_point}");
                    }
                }
            });
            output.textures_delta.clear();
        }
    }

    /// Moving runs into visual order keeps the width epaint shaped, at any
    /// scale: [`layout`] measures its cuts in logical order, so a reordered
    /// row that grew would be drawn past the column it was cut for. The
    /// zero-width stand-ins after a ligature such as لا sit on whole pixels
    /// beyond its advance, and neither they nor the pixel grid are part of a
    /// run's width.
    #[test]
    fn reordering_keeps_the_shaped_width() {
        for pixels_per_point in [1.0, 4.0 / 3.0, 1.5, 1.6, 2.0] {
            let ctx = egui::Context::default();
            crate::theme::install(&ctx);
            let mut input = egui::RawInput::default();
            input
                .viewports
                .entry(egui::ViewportId::ROOT)
                .or_default()
                .native_pixels_per_point = Some(pixels_per_point);
            ctx.run_ui(input.clone(), |_| {}).textures_delta.clear();
            let mut output = ctx.run_ui(input, |ui| {
                for text in [
                    "لالا\u{2026}",
                    "لالالالالالا",
                    "והתקשרו\u{2026}",
                    "Song 12 שיר ישן, part 3",
                    "غيوم في السماء (Live) 2024",
                ] {
                    for size in [13.0, 18.0] {
                        let font = FontId::proportional(size);
                        let logical =
                            ui.painter()
                                .layout_no_wrap(text.to_owned(), font, Color32::WHITE);
                        let mut visual = logical.clone();
                        reorder(&mut visual);
                        assert_eq!(
                            visual.rows[0].size.x, logical.rows[0].size.x,
                            "{text} at {size} pt, {pixels_per_point}x"
                        );
                        assert_eq!(visual.size(), logical.size(), "{text}");
                    }
                }
            });
            output.textures_delta.clear();
        }
    }

    /// Text without right-to-left letters is never copied or moved.
    #[test]
    fn left_to_right_galleys_are_left_alone() {
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let original = ui.painter().layout_no_wrap(
                "Hello (world)".into(),
                FontId::default(),
                Color32::WHITE,
            );
            let mut galley = original.clone();
            reorder(&mut galley);
            assert!(Arc::ptr_eq(&original, &galley));
        });
        output.textures_delta.clear();
    }

    /// A second pass over a reordered galley changes nothing.
    #[test]
    fn reordering_twice_is_harmless() {
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let mut galley = layout_line(
                ui.painter(),
                "שיר 2024, גרסה",
                FontId::default(),
                Color32::WHITE,
            );
            let once: Vec<f32> = galley.rows[0].row.glyphs.iter().map(|g| g.pos.x).collect();
            let before = galley.clone();
            reorder(&mut galley);
            assert!(Arc::ptr_eq(&before, &galley));
            let twice: Vec<f32> = galley.rows[0].row.glyphs.iter().map(|g| g.pos.x).collect();
            assert_eq!(once, twice);
        });
        output.textures_delta.clear();
    }
}
