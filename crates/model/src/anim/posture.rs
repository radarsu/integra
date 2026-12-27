//! Postures: a body's pose said as intent over a [`Rig`], and solved into bone rotations.
//!
//! A [`Posture`] is where the rig's root joint is, how each chain bone turns, where each limb's end
//! should be (and which way its middle joint points, how its end lies, its girdle's share of the
//! swing), and whether the whole figure lies over about its root. Postures blend channel by
//! channel (positions linearly, turns by slerp), so any two of them mix into a third that is still
//! a posture: what the [animation graph](super::graph)'s transitions and blend nodes rely on.
//! Solving ([`Solver::solve`]) turns one into a [`Pose`]: the chains as given, every limb reaching
//! by two-bone IK (a girdle swung with it, a three-bone leg's last bone along the posture's line),
//! the bones nobody turns keeping their parent's turn. Fixed-size channels and a solver's kept
//! buffers: nothing allocates per frame.
//!
//! **Model space** is the rig's: +Y up, the figure facing +Z, its left at +X, its feet at y 0.
//! Positions are in the postures' units (metres on a rig of scale 1; see [`Rig::scale`]).
//!
//! **Key poses** are postures as data ([`KeyPose`], gathered into [`Poses`]): a pose may build on
//! another (`base`), names chain turns as Euler degrees (`[x, y, z]`, turned about X, then Y, then
//! Z), limb reaches by limb name, and a right limb may be its left one mirrored:
//!
//! ```json
//! { "stance": { "root": [0, 0.84, -0.36],
//!               "turns": { "trunk": [[26, 0, 0], [46, 0, 0], [56, 0, 0]] },
//!               "reach": { "arm.l": { "at": [0.64, 0.31, 0.46], "pole": [0.45, 0, -1], "aim": [0, -1, 0], "plant": 1 },
//!                          "arm.r": "mirror" } },
//!   "watch": { "base": "stance", "root": [0, 0.9, -0.3] } }
//! ```

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::rig::{MAX_LIMBS, MAX_TURNS, Rig};
use crate::math::{Quat, Rigid, V3};
use crate::pose::Pose;

/// Where one limb reaches and how (see the module docs).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reach {
    /// Where its end joint goes (model space, postures' units).
    pub at: V3,
    /// Which way its middle joint points: model space, or in the frame of the rig's `pole` bone.
    pub pole: V3,
    /// Its end's rotation (model space), where the end is not aimed.
    pub end: Quat,
    /// Its digits' turn from the end.
    pub digits: Quat,
    /// Where an aimed end points, and how much (0: along the bone before it).
    pub aim: V3,
    pub plant: f32,
    /// A three-bone limb's last bone: which way it runs from its joint to the end (unit).
    pub meta: V3,
    /// The girdle's share of its declared swing (1: as declared).
    pub swing: f32,
}

impl Reach {
    pub const REST: Reach = Reach {
        at: V3::ZERO,
        pole: V3::ZERO,
        end: Quat::IDENTITY,
        digits: Quat::IDENTITY,
        aim: V3::new(0.0, -1.0, 0.0),
        plant: 0.0,
        meta: V3::new(0.0, -1.0, 0.0),
        swing: 1.0,
    };

    pub fn blend(&self, o: &Reach, t: f32) -> Reach {
        Reach {
            at: self.at.lerp(o.at, t),
            pole: self.pole.lerp(o.pole, t),
            end: self.end.slerp(o.end, t),
            digits: self.digits.slerp(o.digits, t),
            aim: self.aim.lerp(o.aim, t),
            plant: self.plant + (o.plant - self.plant) * t,
            meta: self.meta.lerp(o.meta, t).normalize_or(self.meta),
            swing: self.swing + (o.swing - self.swing) * t,
        }
    }

    /// This reach on the other side of the body (mirrored across X = 0).
    pub fn mirrored(&self) -> Reach {
        Reach {
            at: self.at.mirror_x(),
            pole: self.pole.mirror_x(),
            end: mirror(self.end),
            digits: mirror(self.digits),
            aim: self.aim.mirror_x(),
            meta: self.meta.mirror_x(),
            ..*self
        }
    }
}

/// A rotation mirrored across the X = 0 plane (a left limb's turn as the right's).
pub fn mirror(q: Quat) -> Quat {
    Quat { x: q.x, y: -q.y, z: -q.z, w: q.w }
}

/// A posture (see the module docs). `turns` and `reaches` are indexed as the rig lays them out
/// ([`Rig::turn`], [`Rig::limb`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Posture {
    /// Where the root joint is.
    pub root: V3,
    pub turns: [Quat; MAX_TURNS],
    pub reaches: [Reach; MAX_LIMBS],
    /// Lying: the whole figure turned about its root by `over`, its root brought `lie` of the way
    /// to `settle` (postures' units).
    pub over: Quat,
    pub settle: V3,
    pub lie: f32,
    /// How many of `turns` and `reaches` its rig uses: what blending works on.
    pub used: (usize, usize),
}

impl Posture {
    /// The rig as it rests: every limb reaching where its end rests, bending as it bends at rest.
    pub fn rest(rig: &Rig) -> Posture {
        let mut reaches = [Reach::REST; MAX_LIMBS];
        for (reach, limb) in reaches.iter_mut().zip(&rig.limbs) {
            let root = rig.rest[limb.bones[0]];
            let end = rig.rest[limb.end];
            let mid = rig.rest[limb.bones[1]];
            let line = (end - root).normalize_or(V3::new(0.0, -1.0, 0.0));
            let off = (mid - root) - line * (mid - root).dot(line);
            reach.at = rig.rest_at(limb.end);
            // In the frame of the bone it is given in, as that is turned at rest.
            let frame = limb.pole.map_or(Quat::IDENTITY, |b| rig.stands[b]);
            reach.pole = frame.conjugate().rotate(off.normalize_or(V3::Z));
            let last = *limb.bones.last().expect("a limb has bones");
            reach.meta = (end - rig.rest[last]).normalize_or(V3::new(0.0, -1.0, 0.0));
            reach.aim = reach.meta;
        }
        let root = rig.rest_at(rig.root);
        let mut turns = [Quat::IDENTITY; MAX_TURNS];
        for chain in &rig.chains {
            turns[chain.first..chain.first + chain.rest.len()].copy_from_slice(&chain.rest);
        }
        Posture {
            root,
            turns,
            reaches,
            over: Quat::IDENTITY,
            settle: root,
            lie: 0.0,
            used: (rig.turns(), rig.limbs.len()),
        }
    }

    /// Towards `o` by `t` (0: self, 1: `o`), channel by channel.
    pub fn blend(&self, o: &Posture, t: f32) -> Posture {
        let t = t.clamp(0.0, 1.0);
        let used = (self.used.0.max(o.used.0), self.used.1.max(o.used.1));
        let mut turns = self.turns;
        for (a, b) in turns.iter_mut().zip(&o.turns).take(used.0) {
            *a = a.slerp(*b, t);
        }
        let mut reaches = self.reaches;
        for (a, b) in reaches.iter_mut().zip(&o.reaches).take(used.1) {
            *a = a.blend(b, t);
        }
        Posture {
            root: self.root.lerp(o.root, t),
            turns,
            reaches,
            used,
            over: self.over.slerp(o.over, t),
            // Where it settles is the lying one's: weighted by how far each lies.
            settle: {
                let (a, b) = (self.lie.abs() * (1.0 - t), o.lie.abs() * t);
                if a + b > 1e-6 {
                    self.settle * (a / (a + b)) + o.settle * (b / (a + b))
                } else {
                    self.settle.lerp(o.settle, t)
                }
            },
            lie: self.lie + (o.lie - self.lie) * t,
        }
    }

    /// How it lies (model space → its standing frame): turned over about its root, its root
    /// brought `lie` of the way to where it settles; the identity standing.
    pub fn lying(&self, rig: &Rig) -> Rigid {
        let pivot = self.root * rig.scale;
        let to = pivot.lerp(self.settle * rig.scale, self.lie);
        Rigid::new(self.over, to - self.over.rotate(pivot))
    }

    /// Where it stands in the world (model space → world): lying as it lies, its feet at `feet`,
    /// turned `yaw` about +Y.
    pub fn placement(&self, rig: &Rig, feet: V3, yaw: f32) -> Rigid {
        Rigid::new(Quat::from_axis_angle(V3::Y, yaw), feet).then(&self.lying(rig))
    }
}

/// The rotation turning `rotation`'s image of `rest` onto `to`, after `rotation`: a bone along
/// `to`, twisted as little as possible from its parent.
pub fn aim(rotation: Quat, rest: V3, to: V3) -> Quat {
    if to.length() < 1e-6 || rest.length() < 1e-6 {
        return rotation;
    }
    (Quat::from_rotation_arc(rotation.rotate(rest), to) * rotation).normalize()
}

/// Turns by Euler degrees: about X, then Y, then Z.
pub fn euler(degrees: [f32; 3]) -> Quat {
    let [x, y, z] = degrees.map(f32::to_radians);
    Quat::from_rotation_x(x) * Quat::from_rotation_y(y) * Quat::from_rotation_z(z)
}

/// `q` as Euler degrees about X, then Y, then Z (what [`euler`] turns back into `q`).
pub fn to_euler(q: Quat) -> [f32; 3] {
    let q = q.normalize();
    let (x, y, z, w) = (q.x, q.y, q.z, q.w);
    // The rotation matrix's first row and last column.
    let m00 = 1.0 - 2.0 * (y * y + z * z);
    let m01 = 2.0 * (x * y - z * w);
    let m02 = 2.0 * (x * z + y * w);
    let m12 = 2.0 * (y * z - x * w);
    let m22 = 1.0 - 2.0 * (x * x + y * y);
    let b = m02.clamp(-1.0, 1.0).asin();
    let a = (-m12).atan2(m22);
    let c = (-m01).atan2(m00);
    [a.to_degrees(), b.to_degrees(), c.to_degrees()]
}

/// Solves postures into poses, keeping its buffers from frame to frame.
#[derive(Clone, Debug, Default)]
pub struct Solver {
    model: Vec<Option<Quat>>,
    world: Vec<Quat>,
    at: Vec<V3>,
    scratch: Vec<Quat>,
    pending: Vec<usize>,
}

impl Solver {
    /// `posture` on `rig`, into `pose` (its rotations sized to the rig's skeleton).
    pub fn solve(&mut self, rig: &Rig, posture: &Posture, pose: &mut Pose) {
        let n = rig.rest.len();
        let s = rig.scale;
        self.model.clear();
        self.model.resize(n, None);
        // Chains in model space, then those bending from a bone once that bone is turned (by a
        // chain of its own, or as its parent is).
        let mut pending = std::mem::take(&mut self.pending);
        pending.clear();
        for (c, chain) in rig.chains.iter().enumerate() {
            match chain.from {
                None => {
                    for (k, bone) in chain.bones.iter().enumerate() {
                        if let Some(b) = bone {
                            let turn = posture.turns[chain.first + k] * rig.stands[*b].conjugate();
                            self.model[*b] = Some(turn.normalize());
                        }
                    }
                }
                Some(_) => pending.push(c),
            }
        }
        while !pending.is_empty() {
            let waiting =
                |bone: usize, pending: &[usize]| pending.iter().any(|&c| rig.chains[c].bones.contains(&Some(bone)));
            let ready = pending
                .iter()
                .position(|&c| !waiting(rig.chains[c].from.expect("pending chains bend from a bone"), &pending))
                .unwrap_or(0);
            let chain = &rig.chains[pending.remove(ready)];
            let from = chain.from.expect("pending chains bend from a bone");
            let mut turn = self.inherited(rig, from) * rig.stands[from];
            for (k, bone) in chain.bones.iter().enumerate() {
                turn = turn * posture.turns[chain.first + k];
                if let Some(b) = bone {
                    self.model[*b] = Some((turn * rig.stands[*b].conjugate()).normalize());
                }
            }
        }
        self.pending = pending;
        // Every bone's turn and joint so far (forward kinematics from the root's place).
        let offset = posture.root * s - rig.rest[rig.root];
        self.forward(rig, offset);
        for (l, limb) in rig.limbs.iter().enumerate() {
            let reach = &posture.reaches[l];
            let target = reach.at * s;
            let upper = limb.bones[0];
            let (base, root) = match limb.girdle {
                Some(girdle) => {
                    // Its parent's own frame, however that was turned at rest.
                    let stood = rig.stands[girdle];
                    let parent = rig.parents[girdle].map_or(Quat::IDENTITY, |p| self.world[p]) * stood;
                    let from = self.at[girdle];
                    let rel = parent.conjugate().rotate(target - from);
                    let rest = stood.conjugate().rotate(rig.rest[limb.end] - rig.rest[girdle]);
                    let angle = |follow: &Option<super::rig::Follow>| match follow {
                        Some(f) => {
                            let along = f.from.of(rel) - if f.rest { f.from.of(rest) } else { 0.0 };
                            let side = if f.mirror { limb.side } else { 1.0 };
                            (along / (f.per * s)).clamp(f.range[0], f.range[1]) * f.degrees * side * reach.swing
                        }
                        None => 0.0,
                    };
                    let (pitch, yaw, roll) =
                        (angle(&limb.swing.pitch), angle(&limb.swing.yaw), angle(&limb.swing.roll));
                    let collar = parent
                        * Quat::from_rotation_y(yaw.to_radians())
                        * Quat::from_rotation_z(roll.to_radians())
                        * Quat::from_rotation_x(pitch.to_radians())
                        * stood.conjugate();
                    self.model[girdle] = Some(collar.normalize());
                    (collar, from + collar.rotate(rig.rest[upper] - rig.rest[girdle]))
                }
                None => (rig.parents[upper].map_or(Quat::IDENTITY, |p| self.world[p]), self.at[upper]),
            };
            let pole = match limb.pole {
                Some(frame) => (self.world[frame] * rig.stands[frame]).rotate(reach.pole),
                None => reach.pole,
            };
            let three = limb.bones.len() == 3;
            let reach_to = if three { target - reach.meta * limb.lengths[2] } else { target };
            let (mid, joint) = super::ik::two_bone_joints(root, reach_to, limb.lengths[0], limb.lengths[1], pole);
            let lower_bone = limb.bones[1];
            let next = if three { limb.bones[2] } else { limb.end };
            let upper_turn = aim(base, rig.rest[lower_bone] - rig.rest[upper], mid - root);
            let lower_turn = aim(upper_turn, rig.rest[next] - rig.rest[lower_bone], joint - mid);
            self.model[upper] = Some(upper_turn);
            self.model[lower_bone] = Some(lower_turn);
            let last = if three {
                let turn = aim(lower_turn, rig.rest[limb.end] - rig.rest[next], target - joint);
                self.model[next] = Some(turn);
                turn
            } else {
                lower_turn
            };
            let end = if limb.aim {
                let before = *limb.bones.last().expect("a limb has bones");
                let rest =
                    limb.digits.map_or(rig.rest[limb.end] - rig.rest[before], |d| rig.rest[d] - rig.rest[limb.end]);
                let along = last.rotate(rest).normalize();
                let dir = along.lerp(reach.aim, reach.plant.clamp(0.0, 1.0));
                aim(last, rest, if dir.length() > 1e-3 { dir } else { along })
            } else {
                reach.end
            };
            self.model[limb.end] = Some(end.normalize());
            if let Some(d) = limb.digits {
                self.model[d] = Some((end * reach.digits).normalize());
            }
        }
        if pose.rotations.len() != n {
            pose.rotations.resize(n, Quat::IDENTITY);
        }
        pose.set_model_space(&rig.parents, &self.model, &mut self.scratch);
        pose.root_offset = offset;
    }

    /// Bone `bone`'s turn as posed so far: its own, or the nearest turned ancestor's.
    fn inherited(&self, rig: &Rig, bone: usize) -> Quat {
        let mut at = Some(bone);
        while let Some(b) = at {
            if let Some(q) = self.model[b] {
                return q;
            }
            at = rig.parents[b];
        }
        Quat::IDENTITY
    }

    /// Every bone's model-space turn (its own, else its parent's) and joint, the skeleton's roots
    /// moved by `offset`.
    fn forward(&mut self, rig: &Rig, offset: V3) {
        self.world.clear();
        self.at.clear();
        for (i, parent) in rig.parents.iter().enumerate() {
            match parent {
                Some(p) => {
                    let turn = self.world[*p];
                    self.world.push(self.model[i].unwrap_or(turn));
                    self.at.push(self.at[*p] + turn.rotate(rig.rest[i] - rig.rest[*p]));
                }
                None => {
                    self.world.push(self.model[i].unwrap_or(Quat::IDENTITY));
                    self.at.push(rig.rest[i] + offset);
                }
            }
        }
    }

    /// Joint `bone` where the last [`Solver::solve`] put it before its limbs reached (model space,
    /// metres): a chain bone's or a girdle's parent's.
    pub fn joint(&self, bone: usize) -> V3 {
        self.at[bone]
    }
}

/// A key pose as data (see the module docs).
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct KeyPose {
    /// The pose it builds on (none: the rig at rest).
    #[serde(default)]
    pub base: Option<String>,
    #[serde(default)]
    pub root: Option<[f32; 3]>,
    /// Per chain, each bone's Euler degrees (`[x, y, z]`; a chain may name fewer than it has).
    #[serde(default)]
    pub turns: BTreeMap<String, Vec<[f32; 3]>>,
    /// Per limb, how it reaches, or `"mirror"`: its other side's (`.l` for `.r`) mirrored.
    #[serde(default)]
    pub reach: BTreeMap<String, ReachSpec>,
    #[serde(default)]
    pub lie: Option<LieSpec>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum ReachSpec {
    Mirror(MirrorWord),
    Reach(ReachKey),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum MirrorWord {
    Mirror,
}

/// A limb's reach as data: what it names replaces its base's.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReachKey {
    #[serde(default)]
    pub at: Option<[f32; 3]>,
    #[serde(default)]
    pub pole: Option<[f32; 3]>,
    /// Euler degrees.
    #[serde(default)]
    pub end: Option<[f32; 3]>,
    #[serde(default)]
    pub digits: Option<[f32; 3]>,
    #[serde(default)]
    pub aim: Option<[f32; 3]>,
    #[serde(default)]
    pub plant: Option<f32>,
    /// A three-bone limb's last bone, degrees from straight down (positive: its end ahead of its
    /// joint), or a direction.
    #[serde(default)]
    pub meta: Option<Meta>,
    #[serde(default)]
    pub swing: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum Meta {
    Degrees(f32),
    Direction([f32; 3]),
}

impl Meta {
    pub fn direction(self) -> V3 {
        match self {
            Meta::Degrees(d) => {
                let r = d.to_radians();
                V3::new(0.0, -r.cos(), r.sin())
            }
            Meta::Direction(v) => V3::from(v).normalize(),
        }
    }
}

/// Lying over (see [`Posture::over`]).
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LieSpec {
    /// Euler degrees.
    pub over: [f32; 3],
    pub settle: [f32; 3],
    #[serde(default = "full")]
    pub amount: f32,
}

fn full() -> f32 {
    1.0
}

impl KeyPose {
    /// `posture` on `rig` as a key pose building on `base` (none: the rig at rest), naming only
    /// what differs from it (a right limb that is its left one mirrored as `"mirror"`), rounded to
    /// a tenth of a millimetre and a thousandth of a degree: how a posture made in code becomes data.
    pub fn capture(rig: &Rig, posture: &Posture, base: Option<(&str, &Posture)>) -> KeyPose {
        let rest = Posture::rest(rig);
        let under = base.map_or(&rest, |(_, p)| p);
        let r = |v: f32, k: f32| (v * k).round() / k;
        let at = |v: V3| [r(v.x, 1e4), r(v.y, 1e4), r(v.z, 1e4)];
        let deg = |q: Quat| to_euler(q).map(|d| r(d, 1e3) + 0.0);
        let same_v = |a: V3, b: V3| (a - b).length() < 5e-5;
        let same_q = |a: Quat, b: Quat| 1.0 - a.dot(b).abs() < 2e-7;
        let mut key = KeyPose { base: base.map(|(n, _)| n.to_string()), ..KeyPose::default() };
        if !same_v(posture.root, under.root) {
            key.root = Some(at(posture.root));
        }
        for chain in &rig.chains {
            let n = chain.bones.len();
            let last = (0..n).rev().find(|&k| !same_q(posture.turns[chain.first + k], under.turns[chain.first + k]));
            if let Some(last) = last {
                key.turns.insert(chain.name.clone(), (0..=last).map(|k| deg(posture.turns[chain.first + k])).collect());
            }
        }
        for (l, limb) in rig.limbs.iter().enumerate() {
            let (p, b) = (&posture.reaches[l], &under.reaches[l]);
            if let Some(other) = other_side(&limb.name).and_then(|o| rig.limb(&o)).filter(|_| limb.name.ends_with(".r"))
            {
                let m = posture.reaches[other].mirrored();
                let alike = same_v(m.at, p.at)
                    && same_v(m.pole, p.pole)
                    && same_q(m.end, p.end)
                    && same_q(m.digits, p.digits)
                    && same_v(m.aim, p.aim)
                    && same_v(m.meta, p.meta)
                    && (m.plant - p.plant).abs() < 1e-5
                    && (m.swing - p.swing).abs() < 1e-5;
                let base_alike = *p == *b;
                if alike && !base_alike {
                    key.reach.insert(limb.name.clone(), ReachSpec::Mirror(MirrorWord::Mirror));
                    continue;
                }
            }
            let spec = ReachKey {
                at: (!same_v(p.at, b.at)).then(|| at(p.at)),
                pole: (!same_v(p.pole, b.pole)).then(|| at(p.pole)),
                end: (!same_q(p.end, b.end)).then(|| deg(p.end)),
                digits: (!same_q(p.digits, b.digits)).then(|| deg(p.digits)),
                aim: (!same_v(p.aim, b.aim)).then(|| at(p.aim)),
                plant: ((p.plant - b.plant).abs() > 1e-5).then(|| r(p.plant, 1e4)),
                meta: (!same_v(p.meta, b.meta)).then(|| Meta::Direction(at(p.meta))),
                swing: ((p.swing - b.swing).abs() > 1e-5).then(|| r(p.swing, 1e4)),
            };
            if spec != ReachKey::default() {
                key.reach.insert(limb.name.clone(), ReachSpec::Reach(spec));
            }
        }
        let lying = posture.lie > 1e-5 && !same_v(posture.settle, under.settle);
        if !same_q(posture.over, under.over) || lying || (posture.lie - under.lie).abs() > 1e-5 {
            key.lie =
                Some(LieSpec { over: deg(posture.over), settle: at(posture.settle), amount: r(posture.lie, 1e4) });
        }
        key
    }
}

/// A library of key poses, each resolved on a rig (see the module docs).
#[derive(Clone, Debug, Default)]
pub struct Poses {
    pub names: Vec<String>,
    pub postures: Vec<Posture>,
}

impl Poses {
    /// `poses` resolved on `rig`: a pose naming a base, a chain or a limb it does not have is an
    /// error, as is a base that leads back to itself.
    pub fn resolve(poses: &BTreeMap<String, KeyPose>, rig: &Rig) -> Result<Poses, String> {
        let mut out = Poses::default();
        let mut busy = Vec::new();
        for name in poses.keys() {
            out.get_or_resolve(name, poses, rig, &mut busy)?;
        }
        Ok(out)
    }

    fn get_or_resolve(
        &mut self,
        name: &str,
        poses: &BTreeMap<String, KeyPose>,
        rig: &Rig,
        busy: &mut Vec<String>,
    ) -> Result<Posture, String> {
        if let Some(i) = self.index(name) {
            return Ok(self.postures[i]);
        }
        let key = poses.get(name).ok_or_else(|| format!("no pose `{name}`"))?;
        if busy.iter().any(|b| b == name) {
            return Err(format!("pose `{name}` builds on itself"));
        }
        busy.push(name.to_string());
        let mut p = match &key.base {
            Some(base) => self.get_or_resolve(base, poses, rig, busy)?,
            None => Posture::rest(rig),
        };
        busy.pop();
        let named = |what: &str| format!("pose `{name}`: {what}");
        if let Some(root) = key.root {
            p.root = V3::from(root);
            if p.lie == 0.0 {
                p.settle = p.root;
            }
        }
        for (chain, turns) in &key.turns {
            let c = rig.chain(chain).ok_or_else(|| named(&format!("no chain `{chain}`")))?;
            if turns.len() > c.bones.len() {
                return Err(named(&format!("{} turns for chain `{chain}` of {}", turns.len(), c.bones.len())));
            }
            for (k, t) in turns.iter().enumerate() {
                p.turns[c.first + k] = euler(*t);
            }
        }
        let mut mirrored = Vec::new();
        for (limb, spec) in &key.reach {
            let l = rig.limb(limb).ok_or_else(|| named(&format!("no limb `{limb}`")))?;
            match spec {
                ReachSpec::Mirror(_) => mirrored.push((l, limb.clone())),
                ReachSpec::Reach(r) => {
                    let reach = &mut p.reaches[l];
                    if let Some(v) = r.at {
                        reach.at = V3::from(v);
                    }
                    if let Some(v) = r.pole {
                        reach.pole = V3::from(v);
                    }
                    if let Some(v) = r.end {
                        reach.end = euler(v);
                    }
                    if let Some(v) = r.digits {
                        reach.digits = euler(v);
                    }
                    if let Some(v) = r.aim {
                        reach.aim = V3::from(v);
                    }
                    if let Some(v) = r.plant {
                        reach.plant = v;
                    }
                    if let Some(v) = r.meta {
                        reach.meta = v.direction();
                    }
                    if let Some(v) = r.swing {
                        reach.swing = v;
                    }
                }
            }
        }
        for (l, limb) in mirrored {
            let other = other_side(&limb).ok_or_else(|| named(&format!("`{limb}` has no other side to mirror")))?;
            let o = rig.limb(&other).ok_or_else(|| named(&format!("no limb `{other}` to mirror")))?;
            p.reaches[l] = p.reaches[o].mirrored();
        }
        if let Some(lie) = &key.lie {
            p.over = euler(lie.over);
            p.settle = V3::from(lie.settle);
            p.lie = lie.amount;
        }
        self.names.push(name.to_string());
        self.postures.push(p);
        Ok(p)
    }

    pub fn index(&self, name: &str) -> Option<usize> {
        self.names.iter().position(|n| n == name)
    }

    pub fn get(&self, name: &str) -> Option<&Posture> {
        self.index(name).map(|i| &self.postures[i])
    }
}

/// `name`'s other side: `.l` for `.r` and back.
pub fn other_side(name: &str) -> Option<String> {
    if let Some(stem) = name.strip_suffix(".l") {
        Some(format!("{stem}.r"))
    } else {
        name.strip_suffix(".r").map(|stem| format!("{stem}.l"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anim::rig::tests::{BEAST, beast};

    fn rig() -> Rig {
        Rig::parse(BEAST, &beast()).unwrap()
    }

    #[test]
    fn the_rest_posture_solves_to_the_rest_pose() {
        let rig = rig();
        let skeleton = beast();
        let mut pose = Pose::rest(&skeleton);
        Solver::default().solve(&rig, &Posture::rest(&rig), &mut pose);
        for (i, joint) in pose.bone_transforms(&skeleton).iter().enumerate() {
            assert!(
                (joint.translation - skeleton.bones[i].at).length() < 2e-3,
                "{}: {:?}",
                skeleton.bones[i].name,
                joint.translation
            );
        }
    }

    /// The beast modelled as another posture bends it (its trunk pitched, its neck up, its tail out)
    /// is posed like the one modelled straight: `rest` says how it was modelled, and every joint
    /// lands where the straight one's does, its girdles swung as far.
    #[test]
    fn a_body_modelled_bent_is_posed_as_one_modelled_straight() {
        // (Girdles swung by where a limb reaches, not by how far that is from where it rests, which differs.)
        let spec =
            BEAST.replace(r#""rest": true, "#, "").replace(r#""scale": { "joint": "chest", "height": 0.78 },"#, "");
        let straight = Rig::parse(&spec, &beast()).unwrap();
        let skeleton = beast();
        let bend = |p: &mut Posture, trunk: [f32; 3], neck: [f32; 2], tail: f32| {
            for (k, x) in trunk.iter().enumerate() {
                p.turns[straight.turn("trunk", k).unwrap()] = euler([*x, 0.0, 0.0]);
            }
            for (k, x) in neck.iter().enumerate() {
                p.turns[straight.turn("neck", k).unwrap()] = euler([*x, 0.0, 0.0]);
            }
            p.turns[straight.turn("tail", 0).unwrap()] = euler([tail, 0.0, 0.0]);
        };
        // Bent, its limbs hanging as they do at rest; its joints as they then are, a skeleton of its own.
        let mut modelled = Posture::rest(&straight);
        bend(&mut modelled, [30.0, 42.0, 50.0], [20.0, -10.0], 15.0);
        modelled.reaches.iter_mut().for_each(|r| r.swing = 0.0);
        let mut pose = Pose::rest(&skeleton);
        Solver::default().solve(&straight, &modelled, &mut pose);
        let mut bent = skeleton.clone();
        for (bone, joint) in bent.bones.iter_mut().zip(pose.bone_transforms(&skeleton)) {
            bone.at = joint.translation;
        }
        let json = spec
            .replace(
                r#""bones": ["hips", "spine", "chest"]"#,
                r#""bones": ["hips", "spine", "chest"], "rest": [[30, 0, 0], [42, 0, 0], [50, 0, 0]]"#,
            )
            .replace(r#""bones": ["neck", "head"]"#, r#""bones": ["neck", "head"], "rest": [[20, 0, 0], [-10, 0, 0]]"#)
            .replace(r#""from": "hips""#, r#""from": "hips", "rest": [[15, 0, 0]]"#);
        let rig = Rig::parse(&json, &bent).unwrap();
        let joints = |rig: &Rig, skeleton: &crate::recipe::Skeleton, p: &Posture| -> Vec<V3> {
            let mut pose = Pose::rest(skeleton);
            Solver::default().solve(rig, p, &mut pose);
            pose.bone_transforms(skeleton).iter().map(|j| j.translation).collect()
        };
        let mut resting = Posture::rest(&rig);
        resting.reaches.iter_mut().for_each(|r| r.swing = 0.0);
        for (i, at) in joints(&rig, &bent, &resting).iter().enumerate() {
            assert!((*at - bent.bones[i].at).length() < 2e-3, "at rest, {}: {at:?}", bent.bones[i].name);
        }
        // Reared, its forelegs reaching: the same body, however it was modelled.
        let mut reared = Posture::rest(&straight);
        bend(&mut reared, [-35.0, -28.0, -20.0], [5.0, 12.0], -25.0);
        reared.root = V3::new(0.0, 0.6, -0.3);
        for (limb, at) in [("fore.l", V3::new(0.2, 0.9, 0.5)), ("fore.r", V3::new(-0.2, 0.7, 0.4))] {
            let reach = &mut reared.reaches[straight.limb(limb).unwrap()];
            (reach.at, reach.pole) = (at, V3::new(0.0, -0.4, -1.0));
        }
        for (i, (a, b)) in joints(&straight, &skeleton, &reared).iter().zip(joints(&rig, &bent, &reared)).enumerate() {
            assert!((*a - b).length() < 3e-3, "reared, {}: {a:?} against {b:?}", skeleton.bones[i].name);
        }
    }

    #[test]
    fn limbs_reach_their_targets() {
        let rig = rig();
        let skeleton = beast();
        let mut p = Posture::rest(&rig);
        p.root = V3::new(0.0, 0.6, -0.35);
        p.turns[rig.turn("trunk", 2).unwrap()] = euler([15.0, 0.0, 0.0]);
        let fore = rig.limb("fore.l").unwrap();
        let hind = rig.limb("hind.r").unwrap();
        p.reaches[fore].at = V3::new(0.16, 0.12, 0.5);
        p.reaches[hind].at = V3::new(-0.15, 0.04, -0.6);
        let mut pose = Pose::rest(&skeleton);
        Solver::default().solve(&rig, &p, &mut pose);
        let joints = pose.bone_transforms(&skeleton);
        let at = |name: &str| joints[skeleton.find(name).unwrap()].translation;
        assert!((at("fore_paw.l") - V3::new(0.16, 0.12, 0.5)).length() < 0.01, "{:?}", at("fore_paw.l"));
        assert!((at("hind_paw.r") - V3::new(-0.15, 0.04, -0.6)).length() < 0.01, "{:?}", at("hind_paw.r"));
        assert!((at("hips") - V3::new(0.0, 0.6, -0.35)).length() < 1e-4);
    }

    #[test]
    fn a_tail_bends_from_the_hips_whatever_order_its_chains_are_named_in() {
        let rig = rig();
        let skeleton = beast();
        let mut p = Posture::rest(&rig);
        p.turns[rig.turn("trunk", 0).unwrap()] = euler([20.0, 0.0, 0.0]);
        p.turns[rig.turn("tail", 0).unwrap()] = euler([10.0, 0.0, 0.0]);
        let mut pose = Pose::rest(&skeleton);
        Solver::default().solve(&rig, &p, &mut pose);
        let tail = skeleton.find("tail").unwrap();
        assert!(
            (pose.rotations[tail].angle() - 10f32.to_radians()).abs() < 1e-4,
            "the tail's own turn, from the hips'"
        );
    }

    #[test]
    fn key_poses_build_on_each_other_and_mirror_limbs() {
        let rig = rig();
        let json = r#"{
            "low": { "root": [0, 0.5, -0.4], "reach": { "fore.l": { "at": [0.2, 0.1, 0.4], "pole": [0, 0, -1] }, "fore.r": "mirror" } },
            "lower": { "base": "low", "turns": { "trunk": [[0, 0, 0], [5, 0, 0]] } } }"#;
        let poses: BTreeMap<String, KeyPose> = serde_json::from_str(json).unwrap();
        let poses = Poses::resolve(&poses, &rig).unwrap();
        let lower = poses.get("lower").unwrap();
        assert_eq!(lower.root, V3::new(0.0, 0.5, -0.4));
        assert_eq!(lower.reaches[rig.limb("fore.r").unwrap()].at, V3::new(-0.2, 0.1, 0.4));
        assert!((lower.turns[rig.turn("trunk", 1).unwrap()].angle() - 5f32.to_radians()).abs() < 1e-5);
        let bad: BTreeMap<String, KeyPose> =
            serde_json::from_str(r#"{ "a": { "base": "b" }, "b": { "base": "a" } }"#).unwrap();
        assert!(Poses::resolve(&bad, &rig).unwrap_err().contains("builds on itself"));
    }

    #[test]
    fn euler_degrees_turn_back_into_the_rotation() {
        for d in [[30.0, -20.0, 10.0], [-80.0, 45.0, 170.0], [0.0, 0.0, 0.0], [5.0, 89.0, -3.0]] {
            let q = euler(d);
            let back = euler(to_euler(q));
            assert!(q.dot(back).abs() > 0.99999, "{d:?}: {:?}", to_euler(q));
        }
    }

    #[test]
    fn a_captured_posture_resolves_back_to_itself() {
        let rig = rig();
        let mut p = Posture::rest(&rig);
        p.root = V3::new(0.0, 0.55, -0.38);
        p.turns[rig.turn("trunk", 2).unwrap()] = euler([12.0, -5.0, 3.0]);
        let fore = rig.limb("fore.l").unwrap();
        p.reaches[fore].at = V3::new(0.2, 0.1, 0.45);
        p.reaches[rig.limb("fore.r").unwrap()] = p.reaches[fore].mirrored();
        let key = KeyPose::capture(&rig, &p, None);
        assert!(
            matches!(key.reach.get("fore.r"), Some(ReachSpec::Mirror(_))),
            "{}",
            serde_json::to_string(&key).unwrap()
        );
        let poses = Poses::resolve(&BTreeMap::from([("p".to_string(), key)]), &rig).unwrap();
        let back = poses.get("p").unwrap();
        assert!((back.root - p.root).length() < 1e-4);
        assert!(back.turns[rig.turn("trunk", 2).unwrap()].dot(p.turns[rig.turn("trunk", 2).unwrap()]).abs() > 0.99999);
        assert!((back.reaches[rig.limb("fore.r").unwrap()].at - V3::new(-0.2, 0.1, 0.45)).length() < 1e-4);
    }

    #[test]
    fn the_humanoid_is_a_rig_on_the_core() {
        use crate::anim::humanoid::{BONE_COUNT, BONES, PARENTS, profile};
        use crate::recipe::{Bone, Skeleton};
        let skeleton = Skeleton {
            bones: (0..BONE_COUNT)
                .map(|i| {
                    let side = if BONES[i].ends_with(".r") { -1.0 } else { 1.0 };
                    let at = match BONES[i].trim_end_matches(".l").trim_end_matches(".r") {
                        "hips" => [0.0, 1.0, 0.0],
                        "spine" => [0.0, 1.12, 0.0],
                        "chest" => [0.0, 1.3, 0.0],
                        "neck" => [0.0, 1.5, 0.0],
                        "head" => [0.0, 1.6, 0.0],
                        "shoulder" => [side * 0.04, 1.45, 0.0],
                        "upper_arm" => [side * 0.18, 1.45, 0.0],
                        "forearm" => [side * 0.46, 1.4, -0.02],
                        "hand" => [side * 0.72, 1.45, 0.0],
                        "thumb" => [side * 0.76, 1.44, 0.04],
                        "fingers" => [side * 0.8, 1.45, 0.0],
                        "thigh" => [side * 0.1, 0.95, 0.0],
                        "shin" => [side * 0.1, 0.52, 0.02],
                        "foot" => [side * 0.1, 0.08, 0.0],
                        _ => [side * 0.1, 0.02, 0.12],
                    };
                    Bone { name: BONES[i].to_string(), parent: PARENTS[i], at: at.into() }
                })
                .collect(),
        };
        let rig = Rig::bind(&profile(), &skeleton).unwrap();
        assert_eq!((rig.limbs.len(), rig.turns()), (4, 5));
        let mut pose = Pose::rest(&skeleton);
        Solver::default().solve(&rig, &Posture::rest(&rig), &mut pose);
        for (i, joint) in pose.bone_transforms(&skeleton).iter().enumerate() {
            assert!((joint.translation - skeleton.bones[i].at).length() < 2e-3, "{}", skeleton.bones[i].name);
        }
    }

    #[test]
    fn postures_blend_channel_by_channel() {
        let rig = rig();
        let a = Posture::rest(&rig);
        let mut b = a;
        b.root.y += 0.2;
        b.turns[0] = euler([40.0, 0.0, 0.0]);
        let m = a.blend(&b, 0.5);
        assert!((m.root.y - (a.root.y + 0.1)).abs() < 1e-6);
        assert!((m.turns[0].angle() - 20f32.to_radians()).abs() < 1e-5);
    }
}
