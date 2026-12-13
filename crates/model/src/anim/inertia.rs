//! Inertialization (Bollo, *Inertialization: High-Performance Animation Transitions in Gears of
//! War*, GDC 2016): a transition switches to its new pose at once, and the difference between
//! where the old motion was heading and the new pose is decayed to nothing over the blend time by
//! a fifth-order polynomial that starts with the old motion's velocity and ends at rest. Unlike a
//! crossfade, nothing is evaluated twice (the old state is dropped the moment it is left), and a
//! limb moving when the switch comes carries on moving the way it went before it settles, so no
//! transition starts with a jolt to a standstill.
//!
//! [`Inertia`] does this as Bollo does, per bone over the solved [`Pose`] (each bone's local
//! rotation, the root's offset) and over how the figure lies ([`Posture::lying`]): offsets of
//! rotations, which turn a bone, never an IK target a limb could flip over. Each bone keeps its own
//! blend, so a layer switching over a tail blends only the tail's bones. Per figure:
//! [`Inertia::start`] as a state is left (with the new state's first pose), [`Inertia::apply`] to
//! every pose after. Nothing allocates once its buffers are sized to the skeleton.
//!
//! [`Posture::lying`]: super::posture::Posture::lying

use crate::math::{Quat, Rigid, V3};
use crate::pose::Pose;

/// One decaying offset: its polynomial's coefficients.
#[derive(Clone, Copy, Debug, Default)]
struct Decay {
    x0: f32,
    v0: f32,
    a0: f32,
    a: f32,
    b: f32,
    c: f32,
    t1: f32,
}

impl Decay {
    /// Decaying `x0` (a distance, an angle; never negative) changing at `v0` to rest over `t1`
    /// seconds; a motion towards rest that would overshoot it is cut short, one away from it is
    /// dropped (Bollo).
    fn new(x0: f32, v0: f32, t1: f32) -> Decay {
        if x0 < 1e-6 || t1 < 1e-4 {
            return Decay::default();
        }
        let v0 = v0.min(0.0);
        let t1 = if v0 < 0.0 { t1.min(-5.0 * x0 / v0) } else { t1 }.max(1e-4);
        let a0 = (-8.0 * v0 * t1 - 20.0 * x0) / (t1 * t1);
        let (t2, t3, t4, t5) = (t1 * t1, t1 * t1 * t1, t1.powi(4), t1.powi(5));
        Decay {
            x0,
            v0,
            a0,
            a: -(a0 * t2 + 6.0 * v0 * t1 + 12.0 * x0) / (2.0 * t5),
            b: (3.0 * a0 * t2 + 16.0 * v0 * t1 + 30.0 * x0) / (2.0 * t4),
            c: -(3.0 * a0 * t2 + 12.0 * v0 * t1 + 20.0 * x0) / (2.0 * t3),
            t1,
        }
    }

    /// What is left of the offset `t` seconds in, as a share of `x0` (1 at the start).
    fn share(&self, t: f32) -> f32 {
        if self.x0 <= 0.0 || t >= self.t1 {
            return 0.0;
        }
        let t = t.max(0.0);
        let x = (((self.a * t + self.b) * t + self.c) * t + self.a0 * 0.5) * t * t + self.v0 * t + self.x0;
        (x / self.x0).clamp(0.0, 1.0)
    }
}

/// An offset under way: what it is, and how far its decay has run.
#[derive(Clone, Copy, Debug, Default)]
struct Blend<T> {
    offset: T,
    decay: Decay,
    elapsed: f32,
}

impl<T> Blend<T> {
    /// Its share left now, and on by `dt`.
    fn step(&mut self, dt: f32) -> f32 {
        let share = self.decay.share(self.elapsed);
        self.elapsed += dt;
        share
    }

    fn live(&self) -> bool {
        self.decay.x0 > 0.0 && self.elapsed < self.decay.t1
    }
}

/// See the module docs.
#[derive(Clone, Debug, Default)]
pub struct Inertia {
    /// The last two poses applied (what the old motion was and how it moved), how it lay in each,
    /// how many of them there are, and the time between them.
    last: Vec<Quat>,
    before: Vec<Quat>,
    root: [V3; 2],
    lying: [Rigid; 2],
    known: usize,
    dt: f32,
    /// Per bone, its blend; the root's and the lie's.
    bones: Vec<Blend<Quat>>,
    root_blend: Blend<V3>,
    lie_blend: Blend<Rigid>,
}

/// `q` as the shortest rotation (w ≥ 0).
fn shortest(q: Quat) -> Quat {
    if q.w < 0.0 { Quat { x: -q.x, y: -q.y, z: -q.z, w: -q.w } } else { q }
}

/// `last` carried on from `before` by `t` of the step between them.
fn carry(before: Quat, last: Quat, t: f32) -> Quat {
    (shortest(last * before.conjugate()).scale(t) * last).normalize()
}

/// The offset taking `target` to `source`, its angle, and how fast it grows (radians a second) by
/// how the old motion moved over `dt` (from `before` to `last`).
fn rotation_offset(source: Quat, target: Quat, before: Quat, last: Quat, dt: f32) -> (Quat, f32, f32) {
    let offset = shortest(source * target.conjugate());
    let angle = offset.angle();
    let axis = offset.to_scaled_axis().normalize_or(V3::ZERO);
    let moved = shortest(last * before.conjugate()).to_scaled_axis();
    let rate = if dt > 1e-5 { moved.dot(axis) / dt } else { 0.0 };
    (offset, angle, rate)
}

impl Inertia {
    /// Forget everything: the next pose is drawn as it is (a teleport, a new figure).
    pub fn reset(&mut self) {
        self.known = 0;
        for b in &mut self.bones {
            b.decay = Decay::default();
        }
        self.root_blend.decay = Decay::default();
        self.lie_blend.decay = Decay::default();
    }

    /// Whether any blend is under way.
    pub fn blending(&self) -> bool {
        self.bones.iter().any(Blend::live) || self.root_blend.live() || self.lie_blend.live()
    }

    /// A transition into `target` (the new state's first pose, this frame, lying as `lying`), over
    /// `seconds`, for the bones `bones` marks (all of them, and the root and the lie, when none):
    /// the old motion's place this frame (the last pose carried on at its velocity) less the new
    /// one becomes each offset, decayed from there.
    pub fn start(&mut self, target: &Pose, lying: &Rigid, seconds: f32, bones: Option<&[bool]>, dt: f32) {
        let n = target.rotations.len();
        if self.known == 0 || self.last.len() != n {
            return;
        }
        self.bones.resize(n, Blend { offset: Quat::IDENTITY, ..Blend::default() });
        let moving = self.known >= 2 && self.dt > 1e-5;
        let t = if moving { dt / self.dt } else { 0.0 };
        for i in 0..n {
            if bones.is_some_and(|b| !b.get(i).copied().unwrap_or(false)) {
                continue;
            }
            let last = self.last[i];
            let before = if moving { self.before[i] } else { last };
            let (offset, angle, rate) =
                rotation_offset(carry(before, last, t), target.rotations[i], before, last, self.dt);
            self.bones[i] = Blend { offset, decay: Decay::new(angle, rate, seconds), elapsed: 0.0 };
        }
        if bones.is_some() {
            return;
        }
        let [root_before, root_last] = if moving { self.root } else { [self.root[1]; 2] };
        let offset = root_last + (root_last - root_before) * t - target.root_offset;
        let rate =
            if self.dt > 1e-5 { (root_last - root_before).dot(offset.normalize_or(V3::ZERO)) / self.dt } else { 0.0 };
        self.root_blend = Blend { offset, decay: Decay::new(offset.length(), rate, seconds), elapsed: 0.0 };
        let [lie_before, lie_last] = if moving { self.lying } else { [self.lying[1]; 2] };
        let turn = carry(lie_before.rotation, lie_last.rotation, t);
        let at = lie_last.translation + (lie_last.translation - lie_before.translation) * t;
        let (rotation, angle, _) =
            rotation_offset(turn, lying.rotation, lie_before.rotation, lie_last.rotation, self.dt);
        let translation = at - lying.translation;
        // Its turn and its place decay together, as far as the larger goes.
        let far = (angle * 0.5).max(translation.length());
        self.lie_blend =
            Blend { offset: Rigid::new(rotation, translation), decay: Decay::new(far, 0.0, seconds), elapsed: 0.0 };
    }

    /// `pose` (and `lying`) with what is left of every blend under way added, `dt` after the last.
    pub fn apply(&mut self, pose: &mut Pose, lying: &mut Rigid, dt: f32) {
        for (rotation, blend) in pose.rotations.iter_mut().zip(&mut self.bones) {
            if blend.live() {
                let share = blend.step(dt);
                *rotation = (blend.offset.scale(share) * *rotation).normalize();
            }
        }
        if self.root_blend.live() {
            let share = self.root_blend.step(dt);
            pose.root_offset = pose.root_offset + self.root_blend.offset * share;
        }
        if self.lie_blend.live() {
            let share = self.lie_blend.step(dt);
            let o = self.lie_blend.offset;
            *lying = Rigid::new(
                (o.rotation.scale(share) * lying.rotation).normalize(),
                lying.translation + o.translation * share,
            );
        }
        std::mem::swap(&mut self.before, &mut self.last);
        self.last.clear();
        self.last.extend_from_slice(&pose.rotations);
        self.root = [self.root[1], pose.root_offset];
        self.lying = [self.lying[1], *lying];
        self.known = (self.known + 1).min(2);
        self.dt = dt;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pose(pitch: f32, y: f32) -> Pose {
        Pose { rotations: vec![Quat::from_rotation_x(pitch.to_radians()); 3], root_offset: V3::new(0.0, y, 0.0) }
    }

    #[test]
    fn a_decay_starts_at_its_offset_and_ends_at_rest_smoothly() {
        let d = Decay::new(1.0, 0.0, 0.3);
        assert!((d.share(0.0) - 1.0).abs() < 1e-6);
        assert!(d.share(0.3).abs() < 1e-6);
        let samples: Vec<f32> = (0..=30).map(|i| d.share(i as f32 * 0.01)).collect();
        assert!(samples.windows(2).all(|w| w[1] <= w[0] + 1e-6), "falls without bouncing back: {samples:?}");
        assert!(samples[29] < 0.01, "{samples:?}");
    }

    #[test]
    fn a_transition_starts_where_the_old_motion_was_and_ends_on_the_new() {
        let mut inertia = Inertia::default();
        let dt = 1.0 / 60.0;
        let mut lying = Rigid::IDENTITY;
        // The old state: its bones turning steadily, the root rising.
        for i in 0..5 {
            let mut p = pose(30.0 + i as f32, 1.0 + 0.01 * i as f32);
            inertia.apply(&mut p, &mut lying, dt);
        }
        let target = pose(-10.0, 0.5);
        inertia.start(&target, &Rigid::IDENTITY, 0.25, None, dt);
        let mut first = target.clone();
        inertia.apply(&mut first, &mut lying, dt);
        assert!(
            (first.root_offset.y - 1.05).abs() < 0.003,
            "carried on from where it was going: {}",
            first.root_offset.y
        );
        assert!(
            (first.rotations[0].angle() - 35f32.to_radians()).abs() < 0.01,
            "{}",
            first.rotations[0].angle().to_degrees()
        );
        let mut last = target.clone();
        for _ in 0..20 {
            last = target.clone();
            inertia.apply(&mut last, &mut lying, dt);
        }
        assert!((last.root_offset.y - 0.5).abs() < 1e-4 && !inertia.blending(), "{}", last.root_offset.y);
    }

    #[test]
    fn a_layer_blends_only_its_bones() {
        let mut inertia = Inertia::default();
        let dt = 1.0 / 60.0;
        let mut lying = Rigid::IDENTITY;
        let mut p = pose(30.0, 1.0);
        inertia.apply(&mut p, &mut lying, dt);
        let target = pose(-10.0, 0.5);
        inertia.start(&target, &Rigid::IDENTITY, 0.25, Some(&[false, true, false]), dt);
        let mut now = target.clone();
        inertia.apply(&mut now, &mut lying, dt);
        assert_eq!(now.root_offset.y, 0.5, "the root is not the layer's");
        assert_eq!(now.rotations[0], target.rotations[0]);
        assert!(now.rotations[1].angle() > 20f32.to_radians());
    }

    #[test]
    fn lying_down_is_blended_too() {
        let mut inertia = Inertia::default();
        let dt = 1.0 / 60.0;
        let mut lying = Rigid::IDENTITY;
        let mut p = pose(0.0, 0.0);
        inertia.apply(&mut p, &mut lying, dt);
        let down = Rigid::new(Quat::from_rotation_z(1.5), V3::new(0.0, -0.5, 0.0));
        inertia.start(&p, &down, 0.5, None, dt);
        let mut l = down;
        inertia.apply(&mut p, &mut l, dt);
        assert!(l.rotation.angle() < 0.1, "it starts upright: {}", l.rotation.angle());
    }
}
