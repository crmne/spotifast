//! Where a song is among its timed lines: which of them are being sung, where
//! the band plays alone, and which one the view follows.

use super::{Line, Lyrics, Word};

/// A wait at least this long before a line is shown as an interlude, as in
/// Spicy Lyrics.
pub const INTERLUDE_MS: u32 = 3_000;
/// How long the row of dots takes to open, and to close after the wait.
const ROW_MS: u32 = 250;

/// A wait with nobody singing the lead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Interlude {
    /// The line that ends the wait.
    pub before: usize,
    pub from_ms: u32,
    pub to_ms: u32,
}

impl Interlude {
    pub fn contains(&self, position_ms: u32) -> bool {
        (self.from_ms..self.to_ms).contains(&position_ms)
    }

    /// How open the row of dots is, from 0 to 1, or `None` when the wait is
    /// neither on nor just over. A song that opens with a wait shows the row
    /// from the first moment.
    pub fn openness(&self, position_ms: u32) -> Option<f32> {
        let smooth = |ms: u32| {
            let t = (ms as f32 / ROW_MS as f32).min(1.0);
            t * t * (3.0 - 2.0 * t)
        };
        if position_ms < self.from_ms {
            None
        } else if position_ms < self.to_ms {
            Some(if self.from_ms == 0 {
                1.0
            } else {
                smooth(position_ms - self.from_ms)
            })
        } else {
            let after = position_ms - self.to_ms;
            (after < ROW_MS).then(|| 1.0 - smooth(after))
        }
    }
}

/// What the view follows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spot {
    /// Nothing has started yet.
    Start,
    /// The interlude with this place in the list.
    Interlude(usize),
    /// The line with this place in the lyrics.
    Line(usize),
}

/// When a background voice starts and stops.
pub fn voice_span(voice: &[Word]) -> Option<(u32, u32)> {
    let from = voice.iter().map(|word| word.from_ms).min()?;
    let to = voice.iter().map(|word| word.to_ms).max()?;
    Some((from, to))
}

/// Whether a timed line has no words: the band playing on.
fn is_rest(line: &Line) -> bool {
    line.words.is_empty()
        && line.background.is_empty()
        && matches!(line.text.trim(), "" | "\u{266a}")
}

impl Lyrics {
    /// Whether the lead voice of line `index` is being sung. A line whose
    /// source gives no end lasts until the next one starts.
    pub fn lead_is_sung(&self, index: usize, position_ms: u32) -> bool {
        let Some(line) = self.lines.get(index).filter(|_| self.synced) else {
            return false;
        };
        let Some(from) = line.at_ms else {
            return false;
        };
        let to = line.end_ms.unwrap_or_else(|| {
            self.lines
                .get(index + 1)
                .and_then(|next| next.at_ms)
                .unwrap_or(u32::MAX)
        });
        (from..to).contains(&position_ms)
    }

    /// Whether any voice of line `index` is being sung.
    pub fn is_sung(&self, index: usize, position_ms: u32) -> bool {
        self.lead_is_sung(index, position_ms)
            || (self.synced
                && self.lines.get(index).is_some_and(|line| {
                    line.background.iter().any(|voice| {
                        voice_span(voice)
                            .is_some_and(|(from, to)| (from..to).contains(&position_ms))
                    })
                }))
    }

    /// How many lines have started by `position_ms`.
    pub fn started_lines(&self, position_ms: u32) -> usize {
        self.active_line(position_ms).map_or(0, |index| index + 1)
    }

    /// The waits of [`INTERLUDE_MS`] or more: before the first line, between
    /// a line's end and the next one, and across timed lines with no words.
    pub fn interludes(&self) -> Vec<Interlude> {
        let mut found = Vec::new();
        if !self.synced {
            return found;
        }
        // Since when nobody sings, where the source lets us know.
        let mut quiet_from = Some(0);
        let mut latest_end = 0;
        for (index, line) in self.lines.iter().enumerate() {
            let Some(at) = line.at_ms else {
                continue;
            };
            if is_rest(line) {
                quiet_from = quiet_from.or(Some(at));
                continue;
            }
            if let Some(from_ms) = quiet_from
                && at.saturating_sub(from_ms) >= INTERLUDE_MS
            {
                found.push(Interlude {
                    before: index,
                    from_ms,
                    to_ms: at,
                });
            }
            // A long line may still be sung after the ones that follow it.
            quiet_from = line.end_ms.map(|end| {
                latest_end = latest_end.max(end);
                latest_end
            });
        }
        found
    }

    /// Whether line `index` has no words and an interlude stands for it.
    pub fn is_covered_rest(&self, index: usize, interludes: &[Interlude]) -> bool {
        self.lines.get(index).is_some_and(|line| {
            is_rest(line)
                && line
                    .at_ms
                    .is_some_and(|at| interludes.iter().any(|wait| wait.contains(at)))
        })
    }

    /// What the view follows at `position_ms`: an interlude, else the first
    /// line being sung while it ends before the second line after it starts,
    /// else the last line that started.
    pub fn spot(&self, interludes: &[Interlude], position_ms: u32) -> Spot {
        if let Some(index) = interludes
            .iter()
            .position(|wait| wait.contains(position_ms))
        {
            return Spot::Interlude(index);
        }
        let mut sung = (0..self.lines.len()).filter(|index| self.is_sung(*index, position_ms));
        let Some(first) = sung.next() else {
            // Between lines the view stays on the one just sung.
            return self
                .active_line(position_ms)
                .map_or(Spot::Start, Spot::Line);
        };
        let last = sung.last().unwrap_or(first);
        let line = &self.lines[first];
        let ends = line
            .background
            .iter()
            .filter_map(|voice| voice_span(voice).map(|(_, to)| to))
            .chain(line.end_ms)
            .max();
        let later = self.lines.get(first + 2).and_then(|line| line.at_ms);
        let holds = match (ends, later) {
            (_, None) => true,
            (Some(ends), Some(later)) => ends <= later,
            (None, Some(_)) => false,
        };
        Spot::Line(if holds || last - first <= 1 {
            first
        } else {
            last
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(at: u32, end: u32, text: &str) -> Line {
        Line {
            at_ms: Some(at),
            end_ms: Some(end),
            text: text.to_string(),
            ..Default::default()
        }
    }

    fn untimed_end(at: u32, text: &str) -> Line {
        Line {
            at_ms: Some(at),
            text: text.to_string(),
            ..Default::default()
        }
    }

    fn synced(lines: Vec<Line>) -> Lyrics {
        Lyrics {
            lines,
            synced: true,
            ..Default::default()
        }
    }

    fn wait(before: usize, from_ms: u32, to_ms: u32) -> Interlude {
        Interlude {
            before,
            from_ms,
            to_ms,
        }
    }

    #[test]
    fn long_waits_become_interludes() {
        let lyrics = synced(vec![
            line(5_000, 7_000, "a"),
            line(8_000, 9_000, "b"),
            line(12_000, 13_000, "c"),
        ]);
        assert_eq!(
            lyrics.interludes(),
            vec![wait(0, 0, 5_000), wait(2, 9_000, 12_000)]
        );
    }

    #[test]
    fn a_long_line_keeps_a_short_one_inside_it_from_making_a_wait() {
        let lyrics = synced(vec![
            line(1_000, 10_000, "a"),
            line(2_000, 3_000, "b"),
            line(11_000, 12_000, "c"),
        ]);
        assert!(lyrics.interludes().is_empty());
    }

    #[test]
    fn a_wordless_line_stands_for_a_wait_when_no_end_is_known() {
        let lyrics = synced(vec![
            untimed_end(1_000, "a"),
            untimed_end(4_000, ""),
            untimed_end(9_000, "b"),
            untimed_end(20_000, "c"),
            untimed_end(30_000, ""),
        ]);
        let waits = lyrics.interludes();
        assert_eq!(waits, vec![wait(2, 4_000, 9_000)]);
        assert!(lyrics.is_covered_rest(1, &waits));
        // The one that closes the song has no line to wait for.
        assert!(!lyrics.is_covered_rest(4, &waits));
    }

    #[test]
    fn a_line_stops_being_sung_at_its_end() {
        let lyrics = synced(vec![line(0, 2_000, "a"), line(3_000, 4_000, "b")]);
        assert!(lyrics.lead_is_sung(0, 1_999));
        assert!(!lyrics.lead_is_sung(0, 2_000));
        assert_eq!(lyrics.spot(&[], 2_500), Spot::Line(0));
        assert_eq!(lyrics.spot(&[], 3_000), Spot::Line(1));
    }

    #[test]
    fn a_background_voice_outlives_its_line() {
        let mut first = line(0, 2_000, "a");
        first.background = vec![vec![Word {
            text: "oh".to_string(),
            from_ms: 1_500,
            to_ms: 2_600,
            joined: false,
        }]];
        let lyrics = synced(vec![first, line(3_000, 4_000, "b")]);
        assert!(!lyrics.lead_is_sung(0, 2_500));
        assert!(lyrics.is_sung(0, 2_500));
    }

    #[test]
    fn the_row_of_dots_opens_for_the_wait_and_closes_after_it() {
        let middle = wait(1, 1_000, 9_000);
        assert_eq!(middle.openness(999), None);
        assert_eq!(middle.openness(1_000), Some(0.0));
        assert_eq!(middle.openness(5_000), Some(1.0));
        assert_eq!(middle.openness(9_000), Some(1.0));
        assert_eq!(middle.openness(9_250), None);
        assert_eq!(wait(0, 0, 9_000).openness(0), Some(1.0));
    }

    #[test]
    fn the_view_follows_interludes_and_overlapping_lines() {
        let lyrics = synced(vec![
            line(5_000, 9_000, "a"),
            line(6_000, 7_000, "b"),
            line(9_500, 10_000, "c"),
        ]);
        let waits = lyrics.interludes();
        assert_eq!(lyrics.spot(&waits, 0), Spot::Interlude(0));
        assert_eq!(lyrics.spot(&waits, 6_500), Spot::Line(0));
        assert_eq!(lyrics.spot(&waits, 8_000), Spot::Line(0));
    }
}
