//! How the three dots of an interlude move, after Spicy Lyrics: they fill one
//! after another across the wait, each swelling and hopping on springs, and
//! the group pops in, then swells and shrinks away just before the voice is
//! back.

/// The group is gone this long before the wait ends...
const LEAVE_EARLY_MS: f32 = 500.0;
/// ...and the last dot is full a little before that.
const FULL_EARLY_MS: f32 = LEAVE_EARLY_MS + 50.0;
/// How long the group takes to pop in.
const ENTER_MS: f32 = 300.0;
/// How long the group takes to leave.
const LEAVE_MS: f32 = 400.0;
/// How long the dots take to fade in.
const FADE_MS: f32 = 140.0;

/// A value that chases a target like a spring: it overshoots and settles.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Spring {
    pub value: f32,
    speed: f32,
}

impl Spring {
    /// A spring at rest on `value`.
    pub fn resting(value: f32) -> Self {
        Self { value, speed: 0.0 }
    }

    /// Moves `dt` seconds toward `target`, with the natural `frequency`, in
    /// hertz, and the `damping` ratio (below 1 it overshoots).
    pub fn follow(&mut self, target: f32, dt: f32, frequency: f32, damping: f32) {
        let omega = std::f32::consts::TAU * frequency;
        let mut left = dt.clamp(0.0, 0.05);
        while left > 0.0 {
            let step = left.min(1.0 / 240.0);
            let accel = omega * omega * (target - self.value) - 2.0 * damping * omega * self.speed;
            self.speed += accel * step;
            self.value += self.speed * step;
            left -= step;
        }
    }
}

/// How one dot looks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Pose {
    /// Size, as a share of a full dot.
    pub scale: f32,
    /// How far it is moved down, as a share of the lyrics' font size:
    /// negative is up.
    pub lift: f32,
    pub opacity: f32,
}

/// A smooth curve through the points, with no bend at its ends (a natural
/// cubic spline). The points go from left to right.
pub(super) fn curve<const N: usize>(points: [(f32, f32); N], x: f32) -> f32 {
    // How much the curve bends at each point, none at the ends: one equation
    // for each point between, solved in a sweep forward and one back.
    let mut bend = [0.0f32; N];
    let mut carried = [0.0f32; N];
    for i in 1..N - 1 {
        let before = points[i].0 - points[i - 1].0;
        let after = points[i + 1].0 - points[i].0;
        let turn =
            (points[i + 1].1 - points[i].1) / after - (points[i].1 - points[i - 1].1) / before;
        let pivot = 2.0 * (before + after) - before * carried[i - 1];
        carried[i] = after / pivot;
        bend[i] = (6.0 * turn - before * bend[i - 1]) / pivot;
    }
    for i in (1..N - 1).rev() {
        bend[i] -= carried[i] * bend[i + 1];
    }
    let end = (1..N - 1).find(|i| x <= points[*i].0).unwrap_or(N - 1);
    let ((from, from_y), (to, to_y)) = (points[end - 1], points[end]);
    let (from_bend, to_bend) = (bend[end - 1], bend[end]);
    let width = to - from;
    let (left, right) = (to - x, x - from);
    (from_bend * left.powi(3) + to_bend * right.powi(3)) / (6.0 * width)
        + (from_y / width - from_bend * width / 6.0) * left
        + (to_y / width - to_bend * width / 6.0) * right
}

/// Where a dot is headed `sung` of the way through its turn, from 0 to 1.
fn target(sung: f32) -> Pose {
    let sung = sung.clamp(0.0, 1.0);
    Pose {
        scale: curve([(0.0, 0.75), (0.7, 1.05), (1.0, 1.0)], sung),
        lift: curve([(0.0, 0.0), (0.9, -0.12), (1.0, 0.0)], sung),
        opacity: curve([(0.0, 0.35), (0.6, 1.0), (1.0, 1.0)], sung).clamp(0.0, 1.0),
    }
}

/// When each dot's turn starts and ends, in a wait from `from_ms` to `to_ms`.
fn turns(from_ms: u32, to_ms: u32) -> [(f32, f32); 3] {
    let (from, to) = (from_ms as f32, to_ms as f32);
    let each = ((to - from - FULL_EARLY_MS) / 3.0).max(0.0);
    [0.0, 1.0, 2.0].map(|index| (from + each * index, from + each * (index + 1.0)))
}

/// Where each dot is headed at `position_ms`.
pub(super) fn targets(position_ms: u32, from_ms: u32, to_ms: u32) -> [Pose; 3] {
    turns(from_ms, to_ms)
        .map(|(start, end)| target((position_ms as f32 - start) / (end - start).max(1.0)))
}

/// The springs of the three dots, which carry each toward its target.
#[derive(Clone, Copy, Debug)]
pub(super) struct Dots([[Spring; 3]; 3]);

impl Dots {
    /// Dots waiting for their turn.
    pub fn waiting() -> Self {
        let rest = target(0.0);
        Self([[rest.scale, rest.lift, rest.opacity].map(Spring::resting); 3])
    }

    /// Moves the dots `dt` seconds toward `targets` and says how they look.
    pub fn follow(&mut self, targets: [Pose; 3], dt: f32) -> [Pose; 3] {
        let mut poses = targets;
        for (springs, pose) in self.0.iter_mut().zip(&mut poses) {
            let [scale, lift, opacity] = springs;
            scale.follow(pose.scale, dt, 0.7, 0.6);
            lift.follow(pose.lift, dt, 1.25, 0.4);
            opacity.follow(pose.opacity, dt, 1.0, 0.5);
            *pose = Pose {
                scale: scale.value.max(0.0),
                lift: lift.value,
                opacity: opacity.value.clamp(0.0, 1.0),
            };
        }
        poses
    }
}

/// The curve of the pop-in, the "ease" of web pages: a soft start, most of
/// the way quickly, and a soft landing.
fn ease(t: f32) -> f32 {
    if t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    // A cubic Bezier from 0 to 1 along each axis, with these two handles.
    let bezier = |first: f32, second: f32, s: f32| {
        let left = 1.0 - s;
        3.0 * left * left * s * first + 3.0 * left * s * s * second + s * s * s
    };
    let (mut low, mut high) = (0.0f32, 1.0f32);
    for _ in 0..20 {
        let middle = (low + high) / 2.0;
        if bezier(0.25, 0.25, middle) < t {
            low = middle;
        } else {
            high = middle;
        }
    }
    bezier(0.1, 1.0, low)
}

/// The size of the whole group on its way out, `t` from 0 to 1: it swells by
/// about a fifth, then shrinks to nothing.
fn leaving(t: f32) -> f32 {
    const TURN: f32 = 0.56;
    const SWELL: f32 = 0.19;
    let t = t.clamp(0.0, 1.0);
    if t < TURN {
        1.0 + SWELL * (t / TURN * std::f32::consts::FRAC_PI_2).sin().powi(2)
    } else {
        (1.0 + SWELL) * (1.0 - ((t - TURN) / (1.0 - TURN)).powf(2.5))
    }
}

/// How the group as a whole looks: its size and its opacity.
pub(super) fn group(position_ms: u32, from_ms: u32, to_ms: u32) -> (f32, f32) {
    let position = position_ms as f32;
    let elapsed = position - from_ms as f32;
    // A song that opens with a wait shows its dots from the first moment.
    let (enter, fade) = if from_ms == 0 {
        (1.0, 1.0)
    } else {
        (
            ease(elapsed / ENTER_MS),
            (elapsed / FADE_MS).clamp(0.0, 1.0),
        )
    };
    let gone_for = position - (to_ms as f32 - LEAVE_EARLY_MS);
    (enter * leaving(gone_for / LEAVE_MS).max(0.0), fade)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.001
    }

    #[test]
    fn the_curve_passes_through_its_points() {
        let points = [(0.0, 0.75), (0.7, 1.05), (1.0, 1.0)];
        for (x, y) in points {
            assert!(near(curve(points, x), y), "{x}");
        }
    }

    #[test]
    fn the_dots_take_turns_and_are_full_before_the_wait_ends() {
        let turns = turns(1_000, 10_550);
        assert_eq!(
            turns,
            [(1_000.0, 4_000.0), (4_000.0, 7_000.0), (7_000.0, 10_000.0)]
        );
        let [first, second, third] = targets(4_000, 1_000, 10_550);
        assert!(near(first.opacity, 1.0));
        assert!(near(second.opacity, 0.35));
        assert!(near(third.scale, 0.75));
    }

    #[test]
    fn the_group_pops_in_swells_and_is_gone_before_the_voice_returns() {
        assert_eq!(group(1_000, 1_000, 9_000), (0.0, 0.0));
        assert_eq!(group(5_000, 1_000, 9_000), (1.0, 1.0));
        assert!(group(8_720, 1_000, 9_000).0 > 1.15);
        assert!(near(group(8_950, 1_000, 9_000).0, 0.0));
        assert_eq!(group(0, 0, 9_000), (1.0, 1.0));
    }

    #[test]
    fn the_pop_in_is_quick_in_the_middle_and_lands_softly() {
        assert_eq!(ease(0.0), 0.0);
        assert!((ease(0.5) - 0.802).abs() < 0.01);
        assert_eq!(ease(1.0), 1.0);
    }

    #[test]
    fn springs_start_at_rest_and_reach_their_targets() {
        let mut dots = Dots::waiting();
        let waiting = targets(0, 0, 10_000);
        assert_eq!(dots.follow(waiting, 0.0), waiting);
        let sung = targets(10_000, 0, 10_000);
        let mut poses = waiting;
        for _ in 0..600 {
            poses = dots.follow(sung, 1.0 / 60.0);
        }
        assert!(near(poses[2].scale, 1.0));
        assert!(near(poses[2].opacity, 1.0));
    }
}
