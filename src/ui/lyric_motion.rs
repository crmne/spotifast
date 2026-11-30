//! How a timed syllable moves as it is sung, after Spicy Lyrics: it waits a
//! little small and low, swells past its full size and hops on springs, lights
//! up meanwhile, and stays at full size once sung. A held one does the same
//! letter by letter, the letters near the one being sung following it.

use super::lyric_dots::{Spring, curve};

/// A syllable sung at least this long moves letter by letter.
pub(super) const HELD_MS: u32 = 1_000;

/// The size of a syllable still to come, as a share of its full size...
const WAITING_SCALE: f32 = 0.95;
/// ...and how far below its place it waits, as a share of the font size.
const WAITING_LIFT: f32 = 0.01;

/// How one syllable, or one letter of it, looks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Pose {
    /// Size, as a share of the full size.
    pub scale: f32,
    /// How far it is moved down, as a share of the lyrics' font size:
    /// negative is up.
    pub lift: f32,
    /// How brightly it shines: 0 not at all, about 1 at its brightest.
    pub glow: f32,
}

/// How a glow comes and goes over a turn: it comes up quickly, holds, and
/// fades toward the end.
fn shine(sung: f32) -> f32 {
    curve([(0.0, 0.0), (0.15, 1.0), (0.6, 1.0), (1.0, 0.0)], sung)
}

/// Where a syllable is headed `sung` of the way through, from 0 to 1.
pub(super) fn word_target(sung: f32) -> Pose {
    if sung >= 1.0 {
        return Pose {
            scale: 1.0,
            lift: 0.0,
            glow: 0.0,
        };
    }
    let sung = sung.max(0.0);
    Pose {
        scale: curve([(0.0, WAITING_SCALE), (0.7, 1.0505), (1.0, 1.0)], sung),
        lift: curve([(0.0, WAITING_LIFT), (0.9, -1.0 / 60.0), (1.0, 0.0)], sung),
        glow: shine(sung),
    }
}

/// Where letter `index` of a held syllable of `count` letters is headed,
/// `sung` of the way through the syllable. The letters share its time equally.
/// The one being sung swells the most, the ones sung just before it follow, and
/// the ones to come wait.
pub(super) fn letter_target(sung: f32, index: usize, count: usize) -> Pose {
    // A letter moves twice as far as its place on the curve says.
    let moved = |scale: f32, lift: f32, glow: f32| Pose {
        scale,
        lift: 2.0 * lift,
        glow,
    };
    let waiting = moved(WAITING_SCALE, WAITING_LIFT, 0.0);
    if sung <= 0.0 {
        return waiting;
    }
    if sung >= 1.0 {
        return moved(1.0, 0.0, 0.0);
    }
    let along = sung * count as f32;
    let singing = (along as usize).min(count.saturating_sub(1));
    if index > singing {
        return waiting;
    }
    let part = (along - singing as f32).clamp(0.0, 1.0);
    let peak = moved(
        curve([(0.0, WAITING_SCALE), (0.7, 1.175), (1.0, 1.0)], part),
        curve([(0.0, WAITING_LIFT), (0.9, -1.0 / 56.0), (1.0, 0.0)], part),
        shine(part),
    );
    let away = (singing - index) as f32;
    let share = 1.0 / (1.0 + away.powf(2.8));
    Pose {
        scale: waiting.scale + (peak.scale - waiting.scale) * share,
        lift: waiting.lift + (peak.lift - waiting.lift) * share,
        // The light reaches further along the word than the movement does.
        glow: peak.glow / (1.0 + away * 0.9),
    }
}

/// The springs that carry a syllable or a letter toward its target.
#[derive(Clone, Copy, Debug)]
pub(super) struct Motion {
    scale: Spring,
    lift: Spring,
    glow: Spring,
}

impl Motion {
    /// Springs at rest on `pose`.
    pub fn resting(pose: Pose) -> Self {
        Self {
            scale: Spring::resting(pose.scale),
            lift: Spring::resting(pose.lift),
            glow: Spring::resting(pose.glow),
        }
    }

    /// Moves `dt` seconds toward `target` and says how it looks.
    pub fn follow(&mut self, target: Pose, dt: f32) -> Pose {
        self.scale.follow(target.scale, dt, 0.88, 0.64);
        self.lift.follow(target.lift, dt, 1.45, 0.4);
        self.glow.follow(target.glow, dt, 1.18, 0.56);
        Pose {
            scale: self.scale.value.max(0.0),
            lift: self.lift.value,
            glow: self.glow.value.max(0.0),
        }
    }
}

/// Which point of a syllable's width stays put while it grows, from 0 (its left
/// edge) to 1 (its right one). The syllables of one word grow toward each
/// other, so the word does not come apart.
pub(super) fn anchor(joined_before: bool, joined_after: bool) -> f32 {
    match (joined_before, joined_after) {
        (false, true) => 1.0,
        (true, false) => 0.0,
        _ => 0.5,
    }
}

/// Where a piece of text is drawn: each point of it, measured from the top left
/// corner it has at rest, goes to `point * scale + shift`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Placement {
    pub scale: f32,
    pub shift: (f32, f32),
}

impl Placement {
    /// As laid out.
    pub const STILL: Self = Self {
        scale: 1.0,
        shift: (0.0, 0.0),
    };

    /// `pose` taken around `pivot`, for lyrics of `font_size`.
    pub fn around(pivot: (f32, f32), pose: Pose, font_size: f32) -> Self {
        let kept = 1.0 - pose.scale;
        Self {
            scale: pose.scale,
            shift: (pivot.0 * kept, pivot.1 * kept + pose.lift * font_size),
        }
    }

    /// This placement, then `outer` on the result: a letter's, then its
    /// syllable's.
    pub fn then(self, outer: Self) -> Self {
        Self {
            scale: self.scale * outer.scale,
            shift: (
                self.shift.0 * outer.scale + outer.shift.0,
                self.shift.1 * outer.scale + outer.shift.1,
            ),
        }
    }

    /// The same placement for a piece that starts `x` to the right, taking its
    /// points from its own corner to places measured from the whole's corner.
    /// The piece is then painted where the whole is, so that egui's snapping to
    /// whole pixels cannot move it apart from its neighbours.
    pub fn of_part_at(self, x: f32) -> Self {
        Self {
            scale: self.scale,
            shift: (x * self.scale + self.shift.0, self.shift.1),
        }
    }

    pub fn apply(self, (x, y): (f32, f32)) -> (f32, f32) {
        (x * self.scale + self.shift.0, y * self.scale + self.shift.1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.001
    }

    #[test]
    fn a_syllable_waits_small_and_low_swells_and_ends_at_full_size() {
        let waiting = word_target(0.0);
        assert!(near(waiting.scale, 0.95));
        assert!(near(waiting.lift, 0.01));
        assert!(near(word_target(0.7).scale, 1.0505));
        assert!(word_target(0.5).lift < -0.02);
        // Exactly as laid out, so a sung syllable is drawn untouched.
        let sung = word_target(1.0);
        assert_eq!(Placement::around((7.0, 3.0), sung, 27.0), Placement::STILL);
    }

    #[test]
    fn the_letter_being_sung_leads_and_the_ones_to_come_wait() {
        // Halfway through the third of four letters, and then some.
        let sung = (2.0 + 0.7) / 4.0;
        let [first, second, third, fourth] =
            [0, 1, 2, 3].map(|index| letter_target(sung, index, 4));
        assert!(near(third.scale, 1.175));
        assert!(third.scale > second.scale && second.scale > first.scale);
        assert!(near(fourth.scale, 0.95));
        assert!(near(fourth.lift, 0.02));
        assert!(near(letter_target(1.0, 0, 4).scale, 1.0));
        assert!(near(letter_target(0.0, 0, 4).scale, 0.95));
    }

    #[test]
    fn only_what_is_being_sung_shines() {
        assert!(near(word_target(0.0).glow, 0.0));
        assert!(near(word_target(0.15).glow, 1.0));
        // The curve swells past 1 between the points where it is 1.
        assert!(word_target(0.375).glow > 1.3);
        assert!(near(word_target(1.0).glow, 0.0));
        // The third of four letters is being sung.
        let sung = (2.0 + 0.375) / 4.0;
        let [first, second, third, fourth] =
            [0, 1, 2, 3].map(|index| letter_target(sung, index, 4).glow);
        assert!(third > second && second > first && first > 0.0);
        assert_eq!(fourth, 0.0);
    }

    #[test]
    fn springs_start_at_rest_and_reach_their_targets() {
        let mut motion = Motion::resting(word_target(0.0));
        assert_eq!(motion.follow(word_target(0.0), 0.0), word_target(0.0));
        let mut pose = word_target(0.0);
        for _ in 0..300 {
            pose = motion.follow(word_target(1.0), 1.0 / 60.0);
        }
        assert!(near(pose.scale, 1.0));
        assert!(near(pose.lift, 0.0));
    }

    #[test]
    fn the_syllables_of_a_word_grow_toward_each_other() {
        assert_eq!(anchor(false, false), 0.5);
        assert_eq!(anchor(false, true), 1.0);
        assert_eq!(anchor(true, true), 0.5);
        assert_eq!(anchor(true, false), 0.0);
    }

    #[test]
    fn a_placement_keeps_its_pivot_and_composes() {
        let grown = Pose {
            scale: 2.0,
            lift: 0.0,
            glow: 0.0,
        };
        let word = Placement::around((10.0, 5.0), grown, 20.0);
        assert_eq!(word.apply((10.0, 5.0)), (10.0, 5.0));
        assert_eq!(word.apply((11.0, 5.0)), (12.0, 5.0));
        let letter = Placement::around((14.0, 5.0), grown, 20.0);
        let both = letter.then(word);
        assert_eq!(
            both.apply((15.0, 5.0)),
            word.apply(letter.apply((15.0, 5.0)))
        );
        // Seen from a letter that starts 12 to the right.
        assert_eq!(
            both.of_part_at(12.0).apply((3.0, 5.0)),
            both.apply((15.0, 5.0))
        );
    }
}
