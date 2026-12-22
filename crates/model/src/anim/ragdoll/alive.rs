//! A living ragdoll: a body that is struck and stays on its feet, a ragdoll for as long as the blow
//! has it.
//!
//! It **follows** the pose its animation goes on making ([`Ragdoll::aim`], every frame) with its
//! muscles: each body is turned towards where the pose has it and carried to its place in the whole, as
//! hard as that body's **tone** (1: as good as posed; 0: limp), and the whole back over where it stood,
//! as hard as its anchors' (its hips', its feet's). A blow takes tone from where it lands and, less,
//! from all of it ([`Ragdoll::loosen`]), and [`Ragdoll::push`] throws it; the tone comes back
//! ([`Ragdoll::brace`]), the anchors first, and with it the body: it finds its feet, then its stance,
//! then its arms. A foot may be told to stand off its pose's place ([`Ragdoll::stand`]: a step to catch
//! itself, [`Feet`](crate::anim::bend::Feet)). What it holds up of its own weight is what its anchors' tone
//! says, so its knees give as it is hit. A joint its animation bends past its limits is let as far (the
//! limits are for what the blow does), and [`Ragdoll::blend_into`] draws each body between its pose and
//! the simulation by its tone, so it is taken up and let go of without a step; the bones between two
//! bodies (a spine, a neck) share the turn between them.

use serde::{Deserialize, Serialize};

use super::{Aim, Body, Limit, Ragdoll, angle_about, turn, twist_of};
use crate::math::{Quat, Rigid, V3};
use crate::pose::Pose;

/// A body whole again is drawn as the simulation has it while it is still further than these off its
/// pose (metres, radians: none of it, all of it)...
const FAR: ([f32; 2], [f32; 2]) = ([0.008, 0.05], [0.04, 0.2]);
/// ...for no longer than this (seconds: from when that begins to go, to when it has).
const LATE: [f32; 2] = [0.35, 0.8];

/// How a body follows its animation (see the module docs). Every field has a default.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct FollowSpec {
    /// How fast full muscles bring a body to its turn and its place in the whole, and the whole back
    /// to where it stood: swings a second.
    pub turn: f32,
    pub place: f32,
    /// How that is damped (1: without passing it).
    pub damping: f32,
    /// The tone at which the pose is all there is to draw, and at which the simulation is.
    pub shown: [f32; 2],
    /// How far the whole may go from where it stands across the ground, and from where it flies while
    /// it is aloft (metres): further, it is carried back at once.
    pub leash: f32,
    pub aloft: f32,
}

impl Default for FollowSpec {
    fn default() -> FollowSpec {
        FollowSpec { turn: 5.0, place: 2.6, damping: 0.9, shown: [0.98, 0.7], leash: 0.8, aloft: 0.2 }
    }
}

impl Ragdoll {
    /// Begun ([`Ragdoll::begin`]), it stays alive (see the module docs): it follows its animation as
    /// `spec` says, whole, held in its place by `anchors` (bones that are bodies, each with how much:
    /// 1 as hard as `spec.place`).
    pub fn follow(&mut self, spec: &FollowSpec, anchors: &[(usize, f32)]) {
        self.follow = Some(*spec);
        self.into = 0.0;
        self.whole = 0.0;
        for b in &mut self.bodies {
            b.tone = 1.0;
            b.shown = 0.0;
            b.anchor = anchors.iter().find(|(bone, _)| *bone == b.bone).map_or(0.0, |a| a.1);
            b.aim = Aim { x: b.x, q: b.q, v: V3::ZERO, w: V3::ZERO };
            b.off = V3::ZERO;
        }
    }

    /// Bone `bone` (an anchor's) stands `off` its pose's place (world) from now on.
    pub fn stand(&mut self, bone: usize, off: V3) {
        if let Some(b) = self.body_of.get(bone).copied().flatten() {
            self.bodies[b].off = off;
        }
    }

    /// Whether its pose flies (thrown into the air, falling): the whole goes with it, however limp it
    /// hangs there, instead of being left behind on the ground it was struck from.
    pub fn aloft(&mut self, flies: bool) {
        self.flies = flies;
    }

    /// How far bone `bone` (a body's) is from where its pose has it, and how fast it goes from there
    /// (world).
    pub fn astray(&self, bone: usize) -> (V3, V3) {
        let Some(b) = self.body_of.get(bone).copied().flatten().map(|b| &self.bodies[b]) else {
            return (V3::ZERO, V3::ZERO);
        };
        (b.x - b.aim.x - b.aim.v * self.into, b.v - b.aim.v)
    }

    /// The pose it follows, as this frame of `dt` seconds ends: `joints` (model space) stood at
    /// `placement` (model → world). Before [`Ragdoll::step`].
    pub fn aim(&mut self, joints: &[Rigid], placement: &Rigid, dt: f32) {
        let n = self.rest.len();
        for i in 0..n {
            self.world[i] = placement.then(&joints.get(i).copied().unwrap_or(Rigid::IDENTITY));
        }
        for i in 0..n {
            self.locals[i] = match self.parents[i] {
                Some(p) => (self.world[p].rotation.conjugate() * self.world[i].rotation).normalize(),
                None => self.world[i].rotation.normalize(),
            };
            if self.parents[i].is_none() {
                self.rooted = self.world[i].translation;
            }
        }
        let rate = if dt > 1e-4 { 1.0 / dt } else { 0.0 };
        for b in &mut self.bodies {
            let now = self.world[b.bone];
            let q = now.rotation.normalize();
            let x = now.translation + q.rotate(b.com);
            // From where the last frame's pose had it.
            let (from, turned) = (b.aim.x + b.aim.v * self.into, turn(b.aim.q, b.aim.w * self.into));
            let v = (x - from) * rate;
            // A teleport, or an animation's cut: nothing to carry it on.
            let leapt = v.length() > self.solver.max_speed;
            let mut d = q * turned.conjugate();
            if d.w < 0.0 {
                d = Quat { x: -d.x, y: -d.y, z: -d.z, w: -d.w };
            }
            let w = d.to_scaled_axis() * rate;
            let w = if w.length() > self.solver.max_spin { V3::ZERO } else { w };
            b.aim = if leapt { Aim { x, q, v: V3::ZERO, w: V3::ZERO } } else { Aim { x: from, q: turned, v, w } };
            if leapt {
                b.x = b.x + (x - from);
                b.px = b.px + (x - from);
            }
        }
        self.into = 0.0;
        for j in &mut self.joints {
            let (pb, cb) = (self.bodies[j.parent].bone, self.bodies[j.child].bone);
            let p = self.world[pb];
            let pq = p.rotation.normalize();
            let px = p.translation + pq.rotate(self.bodies[j.parent].com);
            let up = self.parents[cb].expect("a joint's child has a parent");
            j.anchor = pq.conjugate().rotate(self.world[cb].translation - px);
            j.between = (pq.conjugate() * self.world[up].rotation).normalize();
            j.posed = self.locals[cb];
            // As far past its limits as its pose goes.
            let t = j.posed;
            match j.limit {
                Limit::Ball { cone, centre, twist } => {
                    let open = centre.dot(t.rotate(j.along)).clamp(-1.0, 1.0).acos();
                    let a = twist_of(t, j.along);
                    j.past = (
                        (open - cone + 0.03).max(0.0),
                        [(a - 0.03 - twist[0]).min(0.0), (a + 0.03 - twist[1]).max(0.0)],
                    );
                }
                Limit::Hinge { axis, perp, range } => {
                    let b = t.rotate(perp);
                    let b = (b - axis * b.dot(axis)).normalize_or(perp);
                    let phi = angle_about(perp, b, axis);
                    let back = t.conjugate();
                    j.own = Some((back.rotate(axis), back.rotate(Quat::from_axis_angle(axis, phi).rotate(perp))));
                    j.past = (0.0, [(phi - 0.02 - range[0]).min(0.0), (phi + 0.02 - range[1]).max(0.0)]);
                }
            }
        }
    }

    /// A blow at `at` (world) takes `loss` of its tone (1: all of it) where it lands, and `floor` of
    /// that from all of it, falling off over `spread` metres.
    pub fn loosen(&mut self, at: V3, loss: f32, floor: f32, spread: f32) {
        let spread = spread.max(0.05);
        let gap = |b: &Body| (b.x + b.nearest(at) - at).length();
        let nearest = self.bodies.iter().map(gap).fold(f32::MAX, f32::min);
        for b in &mut self.bodies {
            let d = (b.x + b.nearest(at) - at).length() - nearest;
            let near = floor + (1.0 - floor) * (-d * d / (2.0 * spread * spread)).exp();
            b.tone = b.tone.min(1.0 - (loss * near).clamp(0.0, 1.0));
        }
    }

    /// Its tone coming back, `dt` seconds on: whole in `seconds` from none, its anchors `sooner`
    /// times as fast, no body's past `most` (a body in the air, or lying down, holds itself no
    /// harder; less than it has, it lets go of the rest as fast).
    pub fn brace(&mut self, dt: f32, seconds: f32, sooner: f32, most: impl Fn(usize) -> f32) {
        for b in &mut self.bodies {
            let rate = dt / seconds.max(1e-3) * if b.anchor > 0.0 { sooner } else { 1.0 };
            let most = most(b.bone).clamp(0.0, 1.0);
            b.tone = if b.tone > most { (b.tone - dt / 0.06).max(most) } else { (b.tone + rate).min(most) };
        }
    }

    /// The least tone of any of its bodies, and how far any of them is drawn from its pose (0..1).
    pub fn tone(&self) -> f32 {
        self.bodies.iter().map(|b| b.tone).fold(1.0, f32::min)
    }

    pub fn shown(&self) -> f32 {
        self.bodies.iter().map(|b| b.shown).fold(0.0, f32::max)
    }

    /// Its muscles carrying it after its pose for a substep of `h` seconds. The whole of it is
    /// carried back over its place together (as hard as its first anchor's tone), and each body to
    /// its place in the whole and its own turn, as hard as its own: every body bears its own weight
    /// on the way, so a heavy trunk comes back as surely as a hand does.
    pub(super) fn muscles(&mut self, h: f32, spec: &FollowSpec) {
        const TAU: f32 = std::f32::consts::TAU;
        let into = self.into;
        // Implicit: as hard as it likes, never past it.
        let pull = |off: V3, v: V3, w: f32| {
            let damp = 2.0 * spec.damping * w;
            ((off - v * h) * (w * w) - v * damp) * (h / (1.0 + damp * h + w * w * h * h))
        };
        let (mut astray, mut drifting) = (V3::ZERO, V3::ZERO);
        for b in &self.bodies {
            astray += (b.x - b.aim.x - b.aim.v * into) * b.mass;
            drifting += (b.v - b.aim.v) * b.mass;
        }
        let (mut astray, mut drifting) = (astray * (1.0 / self.mass), drifting * (1.0 / self.mass));
        // At the end of its leash it goes no further, and is carried back within it.
        let (off, leash) =
            if self.flies { (astray, spec.aloft) } else { (V3::new(astray.x, 0.0, astray.z), spec.leash) };
        let far = off.length();
        if far > leash {
            let out = off * (1.0 / far);
            let carried = out * ((far - leash) * integra_math::ease::approach(h, 0.04));
            let stopped = out * drifting.dot(out).max(0.0);
            for b in &mut self.bodies {
                b.x = b.x - carried;
                b.v = b.v - stopped;
            }
            (astray, drifting) = (astray - carried, drifting - stopped);
        }
        let held = self.bodies.iter().find(|b| b.anchor > 0.0).map_or(0.0, |b| b.tone * b.anchor);
        let back = pull(-astray, drifting, TAU * spec.place * held);
        for b in &mut self.bodies {
            b.v += back;
            if b.tone <= 0.0 {
                continue;
            }
            let q = turn(b.aim.q, b.aim.w * into);
            let mut d = q * b.q.conjugate();
            if d.w < 0.0 {
                d = Quat { x: -d.x, y: -d.y, z: -d.z, w: -d.w };
            }
            let w = TAU * spec.turn * b.tone;
            b.w += pull(d.to_scaled_axis(), b.w - b.aim.w, w);
            // Its place in the whole; a foot's, where it stands, whatever the rest does.
            let stands = b.anchor > 0.0 && b.anchor < 1.0;
            let (whole, going) = if stands { (b.off, V3::ZERO) } else { (astray, drifting) };
            let off = b.aim.x + b.aim.v * into + whole - b.x;
            b.v += pull(off, b.v - b.aim.v - going, w * if stands { b.anchor } else { 1.0 });
        }
    }

    /// How much of its own weight it holds up: its anchors' tone.
    pub(super) fn held_up(&self) -> f32 {
        let (sum, n) = self
            .bodies
            .iter()
            .filter(|b| b.anchor > 0.0)
            .fold((0.0, 0.0), |(s, n), b| (s + b.tone * b.anchor, n + b.anchor));
        if n > 0.0 { sum / n } else { 0.0 }
    }

    /// Following, its pose as drawn (see the module docs), placed in `frame` (model → world), `dt`
    /// seconds on from the last: each body between its animation and the simulation, by its tone.
    pub fn blend_into(&mut self, frame: &Rigid, dt: f32, pose: &mut Pose) {
        let Some(spec) = self.follow else { return self.pose_into(frame, pose) };
        let [whole, none] = spec.shown;
        self.whole = if self.tone() >= 0.999 { self.whole + dt } else { 0.0 };
        let late = 1.0 - integra_math::ease::smoothstep(LATE[0], LATE[1], self.whole);
        let into = self.into;
        for b in &mut self.bodies {
            // As loose as its tone says; and whole, until it is back where its pose has it.
            let place = if b.anchor > 0.0 { (b.aim.x + b.aim.v * into - b.x).length() } else { 0.0 };
            let turned = (turn(b.aim.q, b.aim.w * into) * b.q.conjugate()).angle();
            let off = |[from, to]: [f32; 2], by: f32| integra_math::ease::smoothstep(from, to, by);
            let far = off(FAR.0, place).max(off(FAR.1, turned)) * late;
            let want = integra_math::ease::smoothstep(whole, none.min(whole - 1e-3), b.tone);
            let want = want.max(far.min(b.shown));
            // Taken up within a couple of frames; let go as its tone says.
            b.shown = if want > b.shown { (b.shown + dt / 0.03).min(want) } else { want };
        }
        let n = self.rest.len();
        for b in &self.bodies {
            self.world[b.bone] = b.transform();
        }
        let first = self.bodies[0].transform();
        for i in 0..n {
            if self.body_of[i].is_some() {
                continue;
            }
            self.world[i] = match self.parents[i] {
                Some(p) => self.world[p].then(&Rigid::new(self.locals[i], self.rest[i] - self.rest[p])),
                None => first.then(&self.carried[i]),
            };
        }
        // The bones between two bodies share the turn between them.
        for j in &self.joints {
            if j.chain.is_empty() {
                continue;
            }
            let (p, c) = (&self.bodies[j.parent], &self.bodies[j.child]);
            let straight = (p.q * j.between * j.posed).normalize();
            let off = (c.q * straight.conjugate()).normalize();
            let off = if off.w < 0.0 { Quat { x: -off.x, y: -off.y, z: -off.z, w: -off.w } } else { off };
            let share = 1.0 / (j.chain.len() + 1) as f32;
            for (k, &bone) in j.chain.iter().enumerate() {
                self.world[bone].rotation = (off.scale(share * (k + 1) as f32) * self.world[bone].rotation).normalize();
            }
        }
        if pose.rotations.len() != n {
            pose.rotations.resize(n, Quat::IDENTITY);
        }
        let inverse = frame.inverse();
        // A bone that is no body is drawn as far from its pose as the body it carries, or hangs from.
        let mut near = 0.0;
        for i in 0..n {
            let shown = match self.body_of[i] {
                Some(b) => self.bodies[b].shown,
                None => self.joints.iter().find(|j| j.chain.contains(&i)).map_or(near, |j| self.bodies[j.child].shown),
            };
            near = shown;
            pose.rotations[i] = match self.parents[i] {
                Some(p) => {
                    let local = (self.world[p].rotation.conjugate() * self.world[i].rotation).normalize();
                    self.locals[i].slerp(local, shown)
                }
                None => {
                    let root = self.rooted.lerp(self.world[i].translation, shown);
                    pose.root_offset = inverse.apply(root) - self.rest[i];
                    (inverse.rotation * self.locals[i].slerp(self.world[i].rotation, shown)).normalize()
                }
            };
        }
    }
}
