//! Procedural nodes over chains of joints, for any rig: chain IK ([`fabrik`], [`ccd`]; two-bone
//! limbs have [`ik`](super::ik)), weighted look-at down a chain ([`look`]), spring-damped
//! secondary motion ([`Springs`]: tails, ears, a jaw swinging with how the body moves), and a
//! chain laid along a path at its true lengths ([`lay`]), each bone turned along its segment
//! with its up carried down the chain by parallel transport ([`frames`]). Plain `f32`; nothing
//! allocates beyond the caller's buffers.

use crate::math::{Quat, V3};

/// FABRIK (Aristidou & Lasenby, 2011): `joints` (root first) moved so the last reaches `target`,
/// every segment kept its length (`lengths[i]` from joint `i` to `i + 1`), the root kept where it
/// is; `iterations` back-and-forth passes at most, stopping within `tolerance`. A target out of
/// reach is reached towards along a straight chain. How far from the target the end is left.
pub fn fabrik(joints: &mut [V3], lengths: &[f32], target: V3, iterations: usize, tolerance: f32) -> f32 {
    let n = joints.len();
    if n < 2 {
        return 0.0;
    }
    let root = joints[0];
    let total: f32 = lengths.iter().take(n - 1).sum();
    if (target - root).length() >= total {
        let dir = (target - root).normalize_or(V3::Y);
        for i in 1..n {
            joints[i] = joints[i - 1] + dir * lengths[i - 1];
        }
        return (joints[n - 1] - target).length();
    }
    for _ in 0..iterations {
        if (joints[n - 1] - target).length() <= tolerance {
            break;
        }
        joints[n - 1] = target;
        for i in (0..n - 1).rev() {
            let dir = (joints[i] - joints[i + 1]).normalize_or(V3::Y);
            joints[i] = joints[i + 1] + dir * lengths[i];
        }
        joints[0] = root;
        for i in 1..n {
            let dir = (joints[i] - joints[i - 1]).normalize_or(V3::Y);
            joints[i] = joints[i - 1] + dir * lengths[i - 1];
        }
    }
    (joints[n - 1] - target).length()
}

/// Cyclic coordinate descent: `joints` (root first) turned joint by joint, end inwards, each by at
/// most `limit` radians a pass, so the last reaches `target`; `iterations` passes at most. Each
/// joint's turn (model space, to pre-multiply onto the bone it moves) is added into `turns`
/// (`turns[i]`: the bone from joint `i`). How far from the target the end is left.
pub fn ccd(joints: &mut [V3], turns: &mut [Quat], target: V3, iterations: usize, limit: f32, tolerance: f32) -> f32 {
    let n = joints.len();
    if n < 2 {
        return 0.0;
    }
    for _ in 0..iterations {
        if (joints[n - 1] - target).length() <= tolerance {
            break;
        }
        for i in (0..n - 1).rev() {
            let to_end = joints[n - 1] - joints[i];
            let to_target = target - joints[i];
            if to_end.length() < 1e-6 || to_target.length() < 1e-6 {
                continue;
            }
            let turn = Quat::from_rotation_arc(to_end.normalize(), to_target.normalize());
            let turn = if turn.angle() > limit { turn.scale(limit / turn.angle()) } else { turn };
            let pivot = joints[i];
            for j in joints.iter_mut().skip(i + 1) {
                *j = pivot + turn.rotate(*j - pivot);
            }
            for t in turns.iter_mut().skip(i) {
                *t = (turn * *t).normalize();
            }
        }
    }
    (joints[n - 1] - target).length()
}

/// A weighted look-at down a chain: `turns` (model-space rotations, root first) turned so the
/// chain's end faces `toward` from its `forward` (the end's facing at rest, in its own frame),
/// each bone taking `weights[i]` of what is left to turn (a neck a little, the head the rest),
/// turns at most `limit` radians in all and `amount` of the way there (0: not at all). The bones
/// after each turned bone turn with it.
pub fn look(turns: &mut [Quat], weights: &[f32], forward: V3, toward: V3, limit: f32, amount: f32) {
    let Some(&end) = turns.last() else { return };
    if toward.length() < 1e-6 {
        return;
    }
    let facing = end.rotate(forward).normalize_or(V3::Z);
    let mut whole = Quat::from_rotation_arc(facing, toward.normalize());
    let most = limit.min(whole.angle() * amount.clamp(0.0, 1.0));
    if whole.angle() > most {
        whole = whole.scale(most / whole.angle().max(1e-6));
    }
    let mut done = Quat::IDENTITY;
    let total: f32 = weights.iter().sum::<f32>().max(1e-6);
    let mut share = 0.0;
    for (i, w) in weights.iter().enumerate().take(turns.len()) {
        share += w / total;
        let want = whole.scale(share.min(1.0));
        let step = want * done.conjugate();
        for t in turns.iter_mut().skip(i) {
            *t = (step * *t).normalize();
        }
        done = want;
    }
}

/// Spring-damped secondary motion over a chain: each bone's own angular lag (a scaled axis,
/// model space) driven by how its root moves and turns, pulling it back with a damped spring;
/// each bone further down the chain lagging more. Kicked by impulses too (a blow on a tail).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Springs<const N: usize> {
    /// Each bone's lag (radians about an axis) and how fast it changes.
    pub angle: [V3; N],
    pub rate: [V3; N],
}

impl<const N: usize> Default for Springs<N> {
    fn default() -> Self {
        Springs { angle: [V3::ZERO; N], rate: [V3::ZERO; N] }
    }
}

/// How a chain's springs swing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpringSpec {
    /// Oscillations a second, and the damping ratio (1: back without overshooting).
    pub frequency: f32,
    pub damping: f32,
    /// How much each bone further down lags more than the one before (1: as much).
    pub falloff: f32,
    /// The most any bone lags, radians.
    pub limit: f32,
    /// Which way the chain runs at rest (model space, unit): a hanging one's down, a tail's back.
    pub along: V3,
    /// How long it is (m): an acceleration across a longer chain swings it less.
    pub length: f32,
}

impl<const N: usize> Springs<N> {
    /// On by `dt`, the root accelerating `accel` (model space, m/s²: the springs lag the other way)
    /// and turning at `turn_rate` about `axis` changing by `turn_accel` (rad/s²).
    pub fn update(&mut self, dt: f32, accel: V3, turn_accel: V3, spec: &SpringSpec) {
        let dt = dt.clamp(0.0, 0.1);
        let steps = (dt / (1.0 / 240.0)).ceil().max(1.0) as usize;
        let h = dt / steps as f32;
        let w = std::f32::consts::TAU * spec.frequency;
        // A rod pivoting at its root, the root accelerating `a`, feels `-a` along it: it turns about
        // `a × along` by `|a| / length` rad/s² (an acceleration along it leaves it be); the root
        // turning faster leaves it behind as fast.
        let drive = accel.cross(spec.along) * (1.0 / spec.length.max(0.05)) - turn_accel;
        for _ in 0..steps {
            let mut gain = 1.0;
            for i in 0..N {
                let a = drive * gain - self.angle[i] * (w * w) - self.rate[i] * (2.0 * spec.damping * w);
                self.rate[i] = self.rate[i] + a * h;
                self.angle[i] = self.angle[i] + self.rate[i] * h;
                let len = self.angle[i].length();
                if len > spec.limit {
                    self.angle[i] = self.angle[i] * (spec.limit / len);
                }
                gain *= spec.falloff;
            }
        }
    }

    /// Kick bone `i` and those after it into turning at `rate` (scaled axis, rad/s).
    pub fn kick(&mut self, i: usize, rate: V3) {
        for r in self.rate.iter_mut().skip(i) {
            *r = *r + rate;
        }
    }

    /// `weight` of each bone's lag added onto `turns` (model space, root first); bones after a
    /// lagging one turn with it.
    pub fn apply(&self, turns: &mut [Quat], weight: f32) {
        let mut carried = Quat::IDENTITY;
        for (i, t) in turns.iter_mut().enumerate().take(N) {
            carried = Quat::from_scaled_axis(self.angle[i] * weight) * carried;
            *t = (carried * *t).normalize();
        }
    }

    /// `weight` of each bone's lag added onto `turns`, each relative to the bone before (a chain
    /// bending from a bone: the bones after a lagging one turn with it of themselves).
    pub fn apply_relative(&self, turns: &mut [Quat], weight: f32) {
        for (i, t) in turns.iter_mut().enumerate().take(N) {
            *t = (Quat::from_scaled_axis(self.angle[i] * weight) * *t).normalize();
        }
    }

    pub fn settled(&self) -> bool {
        self.angle.iter().chain(&self.rate).all(|v| v.length() < 1e-3)
    }
}

/// `points` (a path, first to last) laid as a chain of `lengths` from its first: each joint the
/// segment's length on along the path's way from the joint before, into `out`.
pub fn lay(points: &[V3], lengths: &[f32], out: &mut Vec<V3>) {
    out.clear();
    let Some(&first) = points.first() else { return };
    out.push(first);
    for i in 1..points.len().min(lengths.len() + 1) {
        let prev = out[i - 1];
        let before = if i >= 2 { out[i - 2] } else { prev + V3::Z };
        let dir = (points[i] - prev).normalize_or((prev - before).normalize_or(-V3::Z));
        out.push(prev + dir * lengths[i - 1]);
    }
}

/// For a chain of `joints`, each segment's frame: its way (to the next joint) and its up, the up
/// carried down from the first segment (where it is `up`) by parallel transport, eased by `pull`
/// each segment back towards `up` (so a chain standing upright never flips), into `out`.
pub fn frames(joints: &[V3], up: V3, pull: f32, out: &mut Vec<(V3, V3)>) {
    out.clear();
    let across = |up: V3, t: V3| (up - t * up.dot(t)).normalize_or(V3::ZERO);
    let wanted = |t: V3| {
        let u = across(up, t);
        if u.length() > 0.5 { u } else { across(V3::Z, t).normalize_or(V3::X) }
    };
    let mut carried = V3::ZERO;
    for w in joints.windows(2) {
        let t = (w[1] - w[0]).normalize_or(-V3::Z);
        let u = if out.is_empty() { wanted(t) } else { across(carried, t).normalize_or(wanted(t)) };
        carried = u.lerp(wanted(t), pull).normalize_or(wanted(t));
        out.push((t, carried));
    }
}

/// The rotation whose +Z is `forward` and whose +Y is as near `up` as it can be.
pub fn frame(forward: V3, up: V3) -> Quat {
    let z = forward.normalize_or(V3::Z);
    let x = up.cross(z).normalize_or(V3::X);
    let y = z.cross(x);
    // Columns x, y, z.
    let (m00, m11, m22) = (x.x, y.y, z.z);
    let trace = m00 + m11 + m22;
    let q = if trace > 0.0 {
        let s = (trace + 1.0).sqrt() * 2.0;
        Quat { w: 0.25 * s, x: (y.z - z.y) / s, y: (z.x - x.z) / s, z: (x.y - y.x) / s }
    } else if m00 > m11 && m00 > m22 {
        let s = (1.0 + m00 - m11 - m22).sqrt() * 2.0;
        Quat { w: (y.z - z.y) / s, x: 0.25 * s, y: (y.x + x.y) / s, z: (z.x + x.z) / s }
    } else if m11 > m22 {
        let s = (1.0 + m11 - m00 - m22).sqrt() * 2.0;
        Quat { w: (z.x - x.z) / s, x: (y.x + x.y) / s, y: 0.25 * s, z: (z.y + y.z) / s }
    } else {
        let s = (1.0 + m22 - m00 - m11).sqrt() * 2.0;
        Quat { w: (x.y - y.x) / s, x: (z.x + x.z) / s, y: (z.y + y.z) / s, z: 0.25 * s }
    };
    q.normalize()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chain() -> (Vec<V3>, Vec<f32>) {
        ((0..5).map(|i| V3::new(0.0, i as f32 * 0.3, 0.0)).collect(), vec![0.3; 4])
    }

    #[test]
    fn fabrik_reaches_a_target_in_reach_keeping_its_lengths() {
        let (mut joints, lengths) = chain();
        let left = fabrik(&mut joints, &lengths, V3::new(0.6, 0.6, 0.2), 20, 1e-4);
        assert!(left < 1e-3, "{left}");
        for (w, l) in joints.windows(2).zip(&lengths) {
            assert!(((w[1] - w[0]).length() - l).abs() < 1e-4);
        }
        assert_eq!(joints[0], V3::ZERO);
    }

    #[test]
    fn fabrik_reaches_towards_a_target_out_of_reach() {
        let (mut joints, lengths) = chain();
        let left = fabrik(&mut joints, &lengths, V3::new(3.0, 0.0, 0.0), 20, 1e-4);
        assert!((left - 1.8).abs() < 1e-4 && (joints[4] - V3::new(1.2, 0.0, 0.0)).length() < 1e-4);
    }

    #[test]
    fn ccd_reaches_and_reports_the_turns() {
        let (mut joints, _) = chain();
        let rest = joints.clone();
        let mut turns = vec![Quat::IDENTITY; 4];
        let left = ccd(&mut joints, &mut turns, V3::new(0.5, 0.8, 0.0), 30, 0.5, 1e-3);
        assert!(left < 2e-3, "{left}");
        // The first bone's turn takes its rest segment onto its posed one.
        let posed = turns[0].rotate(rest[1] - rest[0]);
        assert!((posed - (joints[1] - joints[0])).length() < 1e-3);
    }

    #[test]
    fn a_look_turns_the_end_onto_its_target_shared_down_the_chain() {
        let mut turns = [Quat::IDENTITY; 2];
        look(&mut turns, &[0.4, 0.6], V3::Z, V3::X, 3.0, 1.0);
        assert!((turns[1].rotate(V3::Z) - V3::X).length() < 1e-4);
        assert!((turns[0].angle() - 0.4 * std::f32::consts::FRAC_PI_2).abs() < 1e-4, "the neck takes its share");
    }

    #[test]
    fn springs_swing_back_to_rest() {
        let mut springs = Springs::<3>::default();
        let spec = SpringSpec {
            frequency: 2.0,
            damping: 0.5,
            falloff: 1.2,
            limit: 1.0,
            along: V3::new(0.0, -1.0, 0.0),
            length: 0.5,
        };
        springs.kick(0, V3::new(0.0, 2.0, 0.0));
        springs.update(0.05, V3::ZERO, V3::ZERO, &spec);
        assert!(springs.angle[2].length() > 0.0);
        for _ in 0..300 {
            springs.update(1.0 / 60.0, V3::ZERO, V3::ZERO, &spec);
        }
        assert!(springs.settled());
    }

    #[test]
    fn a_chain_is_laid_along_a_path_at_its_lengths_and_framed_without_flipping() {
        let path: Vec<V3> = (0..6).map(|i| V3::new((i as f32 * 0.7).sin() * 0.2, 0.0, -(i as f32) * 0.25)).collect();
        let mut joints = Vec::new();
        lay(&path, &[0.2; 5], &mut joints);
        for w in joints.windows(2) {
            assert!(((w[1] - w[0]).length() - 0.2).abs() < 1e-5);
        }
        let mut out = Vec::new();
        frames(&joints, V3::Y, 0.25, &mut out);
        assert!(out.iter().all(|(t, u)| t.dot(*u).abs() < 1e-4 && u.y > 0.9));
        let q = frame(V3::X, V3::Y);
        assert!((q.rotate(V3::Z) - V3::X).length() < 1e-5 && (q.rotate(V3::Y) - V3::Y).length() < 1e-5);
    }
}
