//! Procedural locomotion for any number of legs (after Rune Skovbo Johansen's *Automated
//! Semi-Procedural Animation* and David Rosen's procedural gaits): a gait is a pattern of when
//! each foot strikes in a stride (per-leg phase offsets) and how long it stays down (its duty
//! factor); a stride's phase advances by the ground covered, so planted feet never slide; each
//! foot sweeps back under the body while down and swings forward along an arc while up; the
//! body bobs, pitches and rolls by where its feet are; and feet plant on the ground under them
//! ([`plant`]). A body without legs undulates along a [`Trail`] instead: every point of it lies on
//! the path its head took, so the wave is fixed to the ground.
//!
//! - [`Pattern`]s: walk, trot, pace, transverse and rotary gallop, bound for four legs; the
//!   alternating tripod and the wave for six. [`Pattern::mix`] blends two by speed.
//! - [`Stride`]: a figure's stride phase, advanced by distance over the stride's length, and the
//!   feet whose strike it passed (footfalls, for dust and sound).
//! - [`step`] and [`swing`]: where a foot is in its stride (ahead of its home, up, planted).
//! - [`plant`] and [`Lean`]: feet set on the ground under them and the body tilted to fit them.
//!
//! All presentation: plain `f32`, allocation-free.

use std::collections::VecDeque;
use std::f32::consts::PI;

use crate::math::V3;

/// The most legs a pattern holds.
pub const MAX_LEGS: usize = 8;

/// When each foot strikes in a stride (a share of it, from 0) and how long each stays down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pattern {
    pub legs: usize,
    pub strikes: [f32; MAX_LEGS],
    pub duty: f32,
}

impl Pattern {
    /// A pattern of `strikes` (fore left, fore right, hind left, hind right for four legs; front
    /// to back, left then right, for six), each foot down `duty` of the stride.
    pub const fn new<const N: usize>(strikes: [f32; N], duty: f32) -> Pattern {
        let mut all = [0.0; MAX_LEGS];
        let mut i = 0;
        while i < N {
            all[i] = strikes[i];
            i += 1;
        }
        Pattern { legs: N, strikes: all, duty }
    }

    /// A lateral walk: each hind foot, then the forefoot on its side.
    pub const WALK: Pattern = Pattern::new([0.25, 0.75, 0.0, 0.5], 0.7);
    /// The diagonals together.
    pub const TROT: Pattern = Pattern::new([0.0, 0.5, 0.5, 0.0], 0.5);
    /// Each side's feet together.
    pub const PACE: Pattern = Pattern::new([0.0, 0.5, 0.0, 0.5], 0.5);
    /// The hind feet, then the forefeet, one just after the other (a horse's, a wolf's).
    pub const GALLOP: Pattern = Pattern::new([0.48, 0.6, 0.0, 0.1], 0.36);
    /// The feet round the body in turn (a dog's at speed, a cheetah's).
    pub const ROTARY: Pattern = Pattern::new([0.4, 0.5, 0.08, 0.0], 0.3);
    /// The forefeet together, then the hind feet together, landing ahead of them (a hare's).
    pub const BOUND: Pattern = Pattern::new([0.0, 0.08, 0.36, 0.39], 0.3);
    /// Six legs: front and back on one side with the middle on the other, then the rest.
    pub const TRIPOD: Pattern = Pattern::new([0.0, 0.5, 0.5, 0.0, 0.0, 0.5], 0.5);
    /// Six legs: a wave running from the back forward, one side half a stride after the other.
    pub const WAVE: Pattern = Pattern::new([0.66, 0.16, 0.33, 0.83, 0.0, 0.5], 0.75);

    /// Towards `o` by `t`, strike by strike (and duty).
    pub fn mix(&self, o: &Pattern, t: f32) -> Pattern {
        let mut out = *self;
        for i in 0..self.legs.min(o.legs) {
            out.strikes[i] = self.strikes[i] + (o.strikes[i] - self.strikes[i]) * t;
        }
        out.duty = self.duty + (o.duty - self.duty) * t;
        out
    }
}

/// A figure's stride: its phase, advanced by the ground it covers.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stride {
    /// 0..1 through the stride.
    pub phase: f32,
    /// The phase before the last advance.
    pub before: f32,
}

impl Stride {
    /// On by `distance` (metres) over strides `length` long.
    pub fn advance(&mut self, distance: f32, length: f32) {
        self.before = self.phase;
        if length > 1e-5 {
            self.phase = (self.phase + distance / length).rem_euclid(1.0);
        }
    }

    /// Whether the last advance passed `strike` (a share of the stride).
    pub fn passed(&self, strike: f32) -> bool {
        let moved = (self.phase - self.before).rem_euclid(1.0);
        let to = (strike - self.before).rem_euclid(1.0);
        to > 0.0 && to <= moved
    }

    /// Each foot of `pattern` whose strike the last advance passed.
    pub fn footfalls<'a>(&'a self, pattern: &'a Pattern) -> impl Iterator<Item = usize> + 'a {
        (0..pattern.legs).filter(move |&i| self.passed(pattern.strikes[i]))
    }
}

/// Where a foot is `s` into its stride (0..1 since it struck), `duty` of it down, sweeping
/// `length` back under the body and lifting `lift`: how far ahead of its home, how high, and how
/// planted (1: down).
pub fn step(s: f32, duty: f32, length: f32, lift: f32) -> (f32, f32, f32) {
    let s = s.rem_euclid(1.0);
    if s < duty {
        let u = s / duty;
        (length * (0.5 - u), 0.0, 1.0)
    } else {
        let u = (s - duty) / (1.0 - duty);
        let smooth = u * u * (3.0 - 2.0 * u);
        (length * (-0.5 + smooth), lift * (PI * u).sin().powf(0.7), 1.0 - (PI * u).sin())
    }
}

/// [`step`], swung as a running foot swings: it leaves the ground and meets it moving back under
/// the body as a planted foot does (so it neither scuffs as it lifts nor skids as it strikes),
/// following through `kick` behind as it lifts off and reaching `reach` beyond its strike before
/// it comes down. Also how folded its leg is (most early in the swing, as it is snatched up).
pub fn swing(s: f32, duty: f32, length: f32, lift: f32, kick: f32, reach: f32) -> (f32, f32, f32, f32) {
    let s = s.rem_euclid(1.0);
    let s = if s < 1.0 { s } else { 0.0 };
    let (ahead, up, planted) = step(s, duty, length, lift);
    if planted >= 1.0 {
        return (ahead, up, planted, 0.0);
    }
    let u = (s - duty) / (1.0 - duty);
    let arc = (PI * u).sin();
    let pace = -length * ((1.0 - duty) / duty.max(1e-3)).min(2.0);
    let (u2, u3) = (u * u, u * u * u);
    let ahead = length * (-0.5 * (2.0 * u3 - 3.0 * u2 + 1.0) + 0.5 * (-2.0 * u3 + 3.0 * u2))
        + pace * ((u3 - 2.0 * u2 + u) + (u3 - u2));
    let folded = (PI * u.powf(0.6)).sin();
    (ahead + 2.6 * arc * (reach * u * u - kick * (1.0 - u) * (1.0 - u)), up, planted, folded)
}

/// How a body tilts to stand on its feet: up (metres), pitch (radians, its front down) and roll
/// (radians, its right side down), from where its feet are (model space) and the ground's height
/// under each (relative to its own ground).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Lean {
    pub up: f32,
    pub pitch: f32,
    pub roll: f32,
}

/// The ground under `feet` (model space, the figure's own ground at y 0): each foot raised by the
/// ground under it (`ground(x, z)`, relative heights; a planted foot on it, a lifted one carried
/// over it as much as it is planted), and the [`Lean`] that fits the body to them: its height the
/// mean of the ground under its feet, pitched by the slope from its hind feet to its forefeet and
/// rolled by the slope across, each the least squares fit of a plane through them.
pub fn plant(feet: &mut [V3], planted: &[f32], ground: impl Fn(f32, f32) -> f32) -> Lean {
    let n = feet.len();
    if n == 0 {
        return Lean::default();
    }
    let mut heights = [0.0f32; MAX_LEGS];
    for (i, foot) in feet.iter_mut().enumerate().take(MAX_LEGS) {
        let h = ground(foot.x, foot.z);
        heights[i] = h;
        foot.y += h * planted.get(i).copied().unwrap_or(1.0).max(0.6);
    }
    let count = n.min(MAX_LEGS) as f32;
    let (mx, mz, mh) = feet.iter().zip(&heights).fold((0.0, 0.0, 0.0), |(x, z, h), (f, g)| (x + f.x, z + f.z, h + g));
    let (mx, mz, mh) = (mx / count, mz / count, mh / count);
    // The plane h = mh + a (x - mx) + b (z - mz) through them.
    let (mut sxx, mut szz, mut sxz, mut sxh, mut szh) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for (f, h) in feet.iter().zip(&heights) {
        let (x, z, h) = (f.x - mx, f.z - mz, h - mh);
        sxx += x * x;
        szz += z * z;
        sxz += x * z;
        sxh += x * h;
        szh += z * h;
    }
    let det = sxx * szz - sxz * sxz;
    let (a, b) = if det.abs() > 1e-6 {
        ((sxh * szz - szh * sxz) / det, (szh * sxx - sxh * sxz) / det)
    } else if szz > 1e-6 {
        (0.0, szh / szz)
    } else {
        (0.0, 0.0)
    };
    // Its front (+Z) higher than its back pitches it nose up (negative); its left (+X) higher
    // rolls it onto its right.
    Lean { up: mh, pitch: -b.atan(), roll: a.atan() }
}

/// A body's path over the ground, newest first, kept as long as the body it carries: what a
/// legless body lies along so its wave stays where it was laid.
#[derive(Clone, Debug, Default)]
pub struct Trail {
    pub points: VecDeque<V3>,
}

impl Trail {
    /// The head's newest point laid on, if it is `step` from the last; as much kept as `keep`
    /// metres of path.
    pub fn lay(&mut self, at: V3, step: f32, keep: f32) {
        match self.points.front() {
            Some(&head) if (head - at).length() < step => {}
            _ => self.points.push_front(at),
        }
        let mut total = 0.0;
        let mut cut = self.points.len();
        for i in 1..self.points.len() {
            total += (self.points[i] - self.points[i - 1]).length();
            if total > keep {
                cut = i + 1;
                break;
            }
        }
        self.points.truncate(cut);
    }

    pub fn clear(&mut self) {
        self.points.clear();
    }

    /// The point `distance` along the path from its head (the last point past its end).
    pub fn at(&self, distance: f32) -> Option<V3> {
        let mut left = distance.max(0.0);
        let mut points = self.points.iter();
        let mut a = *points.next()?;
        for &b in points {
            let d = (b - a).length();
            if d >= left && d > 1e-6 {
                return Some(a.lerp(b, left / d));
            }
            left -= d;
            a = b;
        }
        Some(a)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_planted_foot_sweeps_back_as_far_as_the_body_goes() {
        let (duty, length) = (0.5, 1.0);
        let (a, _, pa) = step(0.0, duty, length, 0.2);
        let (b, _, pb) = step(0.25, duty, length, 0.2);
        assert_eq!((pa, pb), (1.0, 1.0));
        // A quarter of a stride over a stance of half one: half the sweep.
        assert!(((a - b) - 0.5).abs() < 1e-6);
        let (_, up, planted) = step(0.75, duty, length, 0.2);
        assert!(planted < 0.01 && (up - 0.2).abs() < 1e-5, "mid-swing it is up and off the ground");
    }

    #[test]
    fn a_swung_foot_meets_the_ground_moving_with_it() {
        let (duty, length) = (0.4, 1.0);
        let at = |s: f32| swing(s, duty, length, 0.2, 0.0, 0.0).0;
        let planted_pace = (at(0.1) - at(0.0)) / 0.1;
        let landing_pace = (at(0.9999) - at(0.999)) / 0.0009;
        assert!(landing_pace < 0.0 && (landing_pace - planted_pace).abs() < 0.3, "{landing_pace} {planted_pace}");
    }

    #[test]
    fn footfalls_are_the_strikes_a_stride_passed() {
        let mut stride = Stride::default();
        stride.advance(0.3, 1.0);
        let fell: Vec<usize> = stride.footfalls(&Pattern::TROT).collect();
        assert!(fell.is_empty(), "the trot's strikes at 0 and a half are not between 0 and 0.3");
        stride.advance(0.3, 1.0);
        assert_eq!(stride.footfalls(&Pattern::TROT).collect::<Vec<_>>(), vec![1, 2]);
    }

    #[test]
    fn patterns_mix_by_speed() {
        let m = Pattern::TROT.mix(&Pattern::GALLOP, 0.5);
        assert!((m.strikes[0] - 0.24).abs() < 1e-6 && (m.duty - 0.43).abs() < 1e-6);
    }

    #[test]
    fn feet_plant_on_a_slope_and_the_body_pitches_with_it() {
        let mut feet =
            [V3::new(0.2, 0.0, 0.5), V3::new(-0.2, 0.0, 0.5), V3::new(0.2, 0.0, -0.5), V3::new(-0.2, 0.0, -0.5)];
        // Rising 0.3 m a metre ahead.
        let lean = plant(&mut feet, &[1.0; 4], |_, z| 0.3 * z);
        assert!((feet[0].y - 0.15).abs() < 1e-5 && (feet[2].y + 0.15).abs() < 1e-5);
        assert!((lean.pitch + 0.3f32.atan()).abs() < 1e-4, "nose up the slope: {}", lean.pitch);
        assert!(lean.roll.abs() < 1e-5 && lean.up.abs() < 1e-5);
    }

    #[test]
    fn a_trail_keeps_as_much_path_as_the_body_and_is_sampled_along_it() {
        let mut trail = Trail::default();
        for i in 0..100 {
            trail.lay(V3::new(0.0, 0.0, i as f32 * 0.1), 0.05, 2.0);
        }
        let head = trail.at(0.0).unwrap();
        assert!((head.z - 9.9).abs() < 1e-5);
        assert!((trail.at(1.0).unwrap().z - 8.9).abs() < 1e-4);
        assert!(trail.points.len() <= 23, "{}", trail.points.len());
    }
}
