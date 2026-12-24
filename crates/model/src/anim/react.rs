//! Hit reactions: a procedural jolt laid over whatever pose a figure is in.
//!
//! A blow kicks a set of damped springs, one per joint group of the upper body (hips, spine,
//! chest, neck, head, the shoulders, the upper arms), and their angles are added on top of the
//! finished pose as rotations about each joint. The body bends along the push (away from where
//! the blow came from), the upper body more than the hips, the arms lagging; a push from the side
//! also twists the torso, as a blow landing off its centre line does. Repeated blows add up, held
//! within [`ReactSpec::max_angle`]. The hips turn but never move, and the legs keep the direction
//! they had, so planted feet stay planted.
//!
//! Per figure: [`Reaction::hit`] when a blow lands, [`Reaction::update`] every frame, and
//! [`Reaction::apply`] after the pose is made (after [`Gait::pose_actions_into`]), before
//! skinning. Nothing allocates. The tuning ([`ReactSpec`]) is data a game keeps in JSON.
//!
//! **Model space** is the rig's: +Y up, the figure facing +Z, its left side at +X (see
//! [`humanoid`](super::humanoid)).
//!
//! [`Gait::pose_actions_into`]: super::Gait::pose_actions_into

use serde::{Deserialize, Serialize};

use super::humanoid::{Rig, bone};
use super::rig::MAX_TURNS;
use crate::math::{Quat, V3};
use crate::pose::Pose;

/// Joint groups, each with its own spring.
const HIPS: usize = 0;
const SPINE: usize = 1;
const CHEST: usize = 2;
const NECK: usize = 3;
const HEAD: usize = 4;
const SHOULDERS: usize = 5;
const UPPER_ARMS: usize = 6;
const GROUPS: usize = 7;

/// The torso's canonical bones, hips to head, and their groups.
const TORSO: [(usize, usize); 5] =
    [(bone::HIPS, HIPS), (bone::SPINE, SPINE), (bone::CHEST, CHEST), (bone::NECK, NECK), (bone::HEAD, HEAD)];

/// The most bones a reaction turns, besides the thighs: the torso's and both arms' clavicle and
/// upper arm.
const TURNED: usize = TORSO.len() + 4;

/// Where each group sits on a standing humanoid, in body heights (0 feet .. 1 the top of the head):
/// what a blow's height is measured against.
const HEIGHTS: [f32; GROUPS] = [0.53, 0.62, 0.72, 0.84, 0.93, 0.82, 0.8];

/// The longest a frame may be stepped by, seconds (a stalled frame is not a long one).
const LONGEST_STEP: f32 = 0.25;
/// Each update is integrated in substeps no longer than this, seconds.
const SUBSTEP: f32 = 1.0 / 240.0;
/// At rest: every spring's angle below this (radians) and its rate below [`SETTLED_RATE`].
const SETTLED_ANGLE: f32 = 2e-3;
/// Radians per second.
const SETTLED_RATE: f32 = 0.1;
/// [`ReactSpec::settle_time`] is when a jolt's swing has died down to this share of where it began.
const SETTLE_SHARE: f32 = 0.01;

/// How a body takes a blow: its springs, how far it may bend and how the bend is shared out along
/// the body. Every field has a default (`#[serde(default)]`), so data names only what it tunes.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct ReactSpec {
    /// How fast the body springs back: the springs' natural frequency, oscillations per second.
    pub frequency: f32,
    /// The springs' damping ratio: 1 comes back without overshooting, below 1 swings past rest
    /// and back (a jolt), above 1 creeps back.
    pub damping: f32,
    /// The angular speed a solid blow (a push of length 1) gives a joint group of weight 1,
    /// radians per second.
    pub kick: f32,
    /// The most the torso bends, hips to head together, radians; each joint takes its weight's
    /// share of it (the arms included, by the torso's total weight).
    pub max_angle: f32,
    /// Per joint group, how much of the bend it takes (the bend at the head is the torso's
    /// weights added up). A negative weight turns against the push: arms lagging behind it.
    pub hips: f32,
    pub spine: f32,
    pub chest: f32,
    pub neck: f32,
    pub head: f32,
    /// Both clavicles (`shoulder.l`, `shoulder.r`).
    pub shoulders: f32,
    /// Both upper arms.
    pub upper_arms: f32,
    /// How much of a push from the side twists the body about the vertical (turning its front
    /// along the push, away from the blow), against how much it bends it.
    pub twist: f32,
    /// How fast a group's share of a blow falls off with its height from where the blow landed,
    /// per body height (0: every group takes its full weight, wherever the blow lands).
    pub height_falloff: f32,
}

impl Default for ReactSpec {
    fn default() -> ReactSpec {
        ReactSpec {
            frequency: 4.0,
            damping: 0.55,
            kick: 9.0,
            max_angle: 0.6,
            hips: 0.12,
            spine: 0.3,
            chest: 0.45,
            neck: 0.25,
            head: 0.4,
            shoulders: 0.25,
            upper_arms: -0.5,
            twist: 0.5,
            height_falloff: 0.8,
        }
    }
}

impl ReactSpec {
    fn weights(&self) -> [f32; GROUPS] {
        [self.hips, self.spine, self.chest, self.neck, self.head, self.shoulders, self.upper_arms]
    }

    /// The springs' angular frequency (radians per second) and damping coefficient (per second).
    fn spring(&self) -> (f32, f32) {
        let omega = std::f32::consts::TAU * self.frequency.max(0.01);
        (omega, 2.0 * self.damping.max(0.0) * omega)
    }

    /// The most any group's spring may swing, radians: the torso's bend shared out by weight.
    fn reach(&self) -> f32 {
        let torso: f32 = self.weights()[..=HEAD].iter().map(|w| w.abs()).sum();
        self.max_angle.max(0.0) / torso.max(1e-4)
    }

    /// Seconds for a jolt to die down to rest: the slowest-decaying part of the springs' motion
    /// falls to a small share of where it began.
    pub fn settle_time(&self) -> f32 {
        let (omega, _) = self.spring();
        let zeta = self.damping.max(1e-3);
        let decay = if zeta < 1.0 { zeta * omega } else { omega * (zeta - (zeta * zeta - 1.0).sqrt()) };
        (1.0 / SETTLE_SHARE).ln() / decay
    }
}

/// Damped springs kicked by blows, one per joint group: what every reaction is made of. Each
/// group's swing is a rotation vector (model space, radians); [`Jolt::default`] is at rest.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Jolt<const G: usize> {
    pub angles: [V3; G],
    /// Radians per second.
    pub rates: [V3; G],
}

impl<const G: usize> Default for Jolt<G> {
    fn default() -> Self {
        Jolt { angles: [V3::ZERO; G], rates: [V3::ZERO; G] }
    }
}

impl<const G: usize> Jolt<G> {
    /// Kick every group into turning at `kick` (a rotation vector, rad/s) times its `share`.
    pub fn hit(&mut self, kick: V3, share: impl Fn(usize) -> f32) {
        for (g, rate) in self.rates.iter_mut().enumerate() {
            *rate += kick * share(g);
        }
    }

    /// Advance `dt` seconds: springs of angular frequency `omega` and damping coefficient
    /// `damping` (per second), no group swinging further than `reach` radians.
    pub fn update(&mut self, dt: f32, omega: f32, damping: f32, reach: f32) {
        let dt = if dt.is_finite() { dt.clamp(0.0, LONGEST_STEP) } else { 0.0 };
        if dt == 0.0 || self.settled() {
            return;
        }
        let stiffness = omega * omega;
        let steps = (dt / SUBSTEP).ceil().max(1.0);
        let h = dt / steps;
        for _ in 0..steps as usize {
            for (angle, rate) in self.angles.iter_mut().zip(self.rates.iter_mut()) {
                // Semi-implicit Euler: rate first, then the angle with the new rate.
                *rate = *rate - (*angle * stiffness + *rate * damping) * h;
                *angle += *rate * h;
                let length = angle.length();
                if length > reach {
                    let out = *angle * (1.0 / length);
                    *angle = out * reach;
                    *rate = *rate - out * rate.dot(out).max(0.0);
                }
            }
        }
        if self.settled() {
            *self = Jolt::default();
        }
    }

    /// At rest: applying it changes nothing that shows.
    pub fn settled(&self) -> bool {
        self.angles.iter().all(|a| a.length() < SETTLED_ANGLE) && self.rates.iter().all(|r| r.length() < SETTLED_RATE)
    }
}

/// The axis a push tips a body about: up × the push's horizontal part, and a twist about the
/// vertical for its sideways part (a blow landing off the centre line), scaled by `kick`.
fn tip(push: [f32; 3], twist: f32, kick: f32) -> Option<V3> {
    let [x, _, z] = push;
    (x.is_finite() && z.is_finite()).then(|| V3::new(z, twist * x, -x) * kick)
}

/// One figure's hit reaction: the springs' state. [`Reaction::default`] is at rest.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reaction {
    jolt: Jolt<GROUPS>,
}

impl Reaction {
    /// A blow lands. `push` is the way it pushes the body, in the model's space (+X the figure's
    /// left, +Y up, +Z forward: a blow from in front pushes along −Z), its length the blow's
    /// strength (about 1 a solid blow). `height` is where it lands, 0 the feet .. 1 the top of the
    /// head. The body bends along the push's horizontal part; its sideways part also twists it.
    pub fn hit(&mut self, push: [f32; 3], height: f32, spec: &ReactSpec) {
        let Some(kick) = tip(push, spec.twist, spec.kick).filter(|_| height.is_finite()) else { return };
        let height = height.clamp(0.0, 1.0);
        self.jolt.hit(kick, |g| (1.0 - spec.height_falloff.max(0.0) * (height - HEIGHTS[g]).abs()).max(0.0));
    }

    /// Advance `dt` seconds.
    pub fn update(&mut self, dt: f32, spec: &ReactSpec) {
        let (omega, damping) = spec.spring();
        self.jolt.update(dt, omega, damping, spec.reach());
    }

    /// At rest: applying it changes nothing that shows.
    pub fn settled(&self) -> bool {
        self.jolt.settled()
    }

    /// Add the reaction to `pose` (a skeleton bound as `rig`), on top of what it holds. A torso
    /// bone the rig lacks passes its bend on to the next one up (a missing head's goes to the
    /// highest torso bone there is), missing clavicles theirs to the upper arms.
    pub fn apply(&self, rig: &Rig, pose: &mut Pose, spec: &ReactSpec) {
        if *self == Reaction::default() {
            return;
        }
        let weights = spec.weights();
        let turn = |g: usize| self.jolt.angles[g] * weights[g];
        // (skeleton bone, model-space rotation added about its joint).
        let mut turns: [Option<(usize, V3)>; TURNED] = [None; TURNED];
        let mut count = 0;
        let mut carry = V3::ZERO;
        for (canonical, g) in TORSO {
            carry += turn(g);
            if let Some(b) = rig.bones[canonical] {
                turns[count] = Some((b, carry));
                count += 1;
                carry = V3::ZERO;
            }
        }
        if count > 0
            && let Some((b, last)) = turns[count - 1]
        {
            turns[count - 1] = Some((b, last + carry));
        }
        // The torso's first, with what they carry of the bones above them the rig lacks.
        let hips = rig.bones[bone::HIPS].and(turns[0]).map(|(_, turn)| turn);
        for (shoulder, arm) in [(bone::SHOULDER_L, bone::UPPER_ARM_L), (bone::SHOULDER_R, bone::UPPER_ARM_R)] {
            let mut carry = turn(SHOULDERS);
            if let Some(b) = rig.bones[shoulder] {
                turns[count] = Some((b, carry));
                count += 1;
                carry = V3::ZERO;
            }
            if let Some(b) = rig.bones[arm] {
                turns[count] = Some((b, carry + turn(UPPER_ARMS)));
                count += 1;
            }
        }
        // The legs keep their direction under the turning hips: planted feet stay put.
        let mut legs: [Option<(usize, V3)>; 2] = [None; 2];
        if let Some(h) = hips {
            for (slot, thigh) in legs.iter_mut().zip([bone::THIGH_L, bone::THIGH_R]) {
                *slot = rig.bones[thigh].map(|b| (b, -h));
            }
        }
        // Every bone's model-space rotation as posed, before any of them is turned.
        let mut worlds = [Quat::IDENTITY; TURNED + 2];
        let all = turns.iter().chain(&legs);
        for (world, (b, _)) in worlds.iter_mut().zip(all.clone().flatten()) {
            *world = model_rotation(rig, pose, *b);
        }
        // Turning a bone by R about its joint in model space, under parents already turned by
        // theirs: its local rotation takes W⁻¹ R W on its own side.
        for (world, (b, axis)) in worlds.iter().zip(all.flatten()) {
            if let Some(local) = pose.rotations.get_mut(*b) {
                let r = Quat::from_scaled_axis(*axis);
                *local = (*local * (world.conjugate() * r * *world)).normalize();
            }
        }
    }
}

/// Skeleton bone `b`'s rotation in model space, as `pose` holds it.
fn model_rotation(rig: &Rig, pose: &Pose, b: usize) -> Quat {
    let local = |i: usize| pose.rotations.get(i).copied().unwrap_or(Quat::IDENTITY);
    let mut q = local(b);
    let mut parent = rig.parents.get(b).copied().flatten();
    while let Some(p) = parent {
        q = local(p) * q;
        parent = rig.parents.get(p).copied().flatten();
    }
    q
}

/// A hit reaction over any rig's chains, as data: one spring per chain bone it names, each taking
/// its `weight` of the bend, sharing a blow by how far its `height` (0 the ground .. 1 the top of
/// the body) is from where the blow lands. Every field but `groups` has a default.
///
/// ```json
/// { "frequency": 3.2, "damping": 0.45, "kick": 7, "max_angle": 0.7,
///   "groups": [ { "chain": "trunk", "bone": 1, "weight": 0.3, "height": 0.55 },
///               { "chain": "neck", "bone": 1, "weight": 0.5, "height": 0.9 },
///               { "chain": "tail", "bone": 0, "weight": -0.4, "height": 0.5 } ] }
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct ChainReactSpec {
    pub frequency: f32,
    pub damping: f32,
    pub kick: f32,
    pub max_angle: f32,
    pub twist: f32,
    pub height_falloff: f32,
    pub groups: Vec<GroupSpec>,
}

impl Default for ChainReactSpec {
    fn default() -> ChainReactSpec {
        ChainReactSpec {
            frequency: 3.0,
            damping: 0.45,
            kick: 8.0,
            max_angle: 0.7,
            twist: 0.5,
            height_falloff: 0.6,
            groups: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct GroupSpec {
    pub chain: String,
    pub bone: usize,
    pub weight: f32,
    #[serde(default = "middle")]
    pub height: f32,
}

fn middle() -> f32 {
    0.5
}

/// A [`ChainReactSpec`] bound to a rig: each group's turn in a posture.
#[derive(Clone, Debug, Default)]
pub struct ChainReact {
    spec: ChainReactSpec,
    /// Per group: its turn's index, whether its chain is in model space (so it carries the bends
    /// of the groups before it), its weight and height.
    groups: Vec<(usize, bool, f32, f32)>,
}

impl ChainReact {
    pub fn bind(spec: &ChainReactSpec, rig: &super::rig::Rig) -> Result<ChainReact, String> {
        if spec.groups.len() > MAX_TURNS {
            return Err(format!("{} reaction groups, more than {MAX_TURNS}", spec.groups.len()));
        }
        let groups = spec
            .groups
            .iter()
            .map(|g| {
                let chain = rig.chain(&g.chain).ok_or_else(|| format!("reaction: no chain `{}`", g.chain))?;
                let turn = rig.turn(&g.chain, g.bone).ok_or_else(|| format!("reaction: chain `{}` has no bone {}", g.chain, g.bone))?;
                Ok((turn, chain.from.is_none(), g.weight, g.height))
            })
            .collect::<Result<_, String>>()?;
        Ok(ChainReact { spec: spec.clone(), groups })
    }

    fn spring(&self) -> (f32, f32, f32) {
        let omega = std::f32::consts::TAU * self.spec.frequency.max(0.01);
        let total: f32 = self.groups.iter().map(|g| g.2.abs()).sum();
        (omega, 2.0 * self.spec.damping.max(0.0) * omega, self.spec.max_angle.max(0.0) / total.max(1e-4))
    }
}

/// One figure's reaction over its chains (see [`ChainReactSpec`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ChainReaction {
    jolt: Jolt<MAX_TURNS>,
}

impl ChainReaction {
    /// A blow lands, pushing along `push` (model space, its length the blow's strength), at
    /// `height` (0 the ground .. 1 the top of the body).
    pub fn hit(&mut self, push: [f32; 3], height: f32, react: &ChainReact) {
        let Some(kick) = tip(push, react.spec.twist, react.spec.kick).filter(|_| height.is_finite()) else { return };
        let falloff = react.spec.height_falloff.max(0.0);
        self.jolt.hit(kick, |g| react.groups.get(g).map_or(0.0, |(_, _, _, h)| (1.0 - falloff * (height - h).abs()).max(0.0)));
    }

    pub fn update(&mut self, dt: f32, react: &ChainReact) {
        let (omega, damping, reach) = react.spring();
        self.jolt.update(dt, omega, damping, reach);
    }

    pub fn settled(&self) -> bool {
        self.jolt.settled()
    }

    /// Its bends added onto `posture`'s turns: a model-space chain bone carries the bends of the
    /// groups before it (as a bone carries its parents'), a chain bending from a bone gets them
    /// from that bone already.
    pub fn apply(&self, posture: &mut super::posture::Posture, react: &ChainReact) {
        if self.jolt == Jolt::default() {
            return;
        }
        let mut carried = Quat::IDENTITY;
        for (g, (turn, model, weight, _)) in react.groups.iter().enumerate() {
            let own = Quat::from_scaled_axis(self.jolt.angles[g] * *weight);
            let bend = if *model {
                carried = own * carried;
                carried
            } else {
                own
            };
            posture.turns[*turn] = (bend * posture.turns[*turn]).normalize();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anim::humanoid::{BONES, PARENTS};
    use crate::math::Rigid;
    use crate::recipe::{Bone, Skeleton};

    /// A canonical humanoid in its T-pose, symmetric about x = 0, without the bones `missing`.
    fn skeleton(missing: &[usize]) -> Skeleton {
        let at = |i: usize| -> [f32; 3] {
            let side = |x: f32| if BONES[i].ends_with(".r") { -x } else { x };
            match BONES[i].trim_end_matches(".l").trim_end_matches(".r") {
                "hips" => [0.0, 1.0, 0.0],
                "spine" => [0.0, 1.12, 0.0],
                "chest" => [0.0, 1.3, 0.0],
                "neck" => [0.0, 1.5, 0.0],
                "head" => [0.0, 1.6, 0.0],
                "shoulder" => [side(0.04), 1.45, 0.0],
                "upper_arm" => [side(0.18), 1.45, 0.0],
                "forearm" => [side(0.46), 1.45, 0.0],
                "hand" => [side(0.72), 1.45, 0.0],
                "thumb" => [side(0.76), 1.44, 0.04],
                "fingers" => [side(0.8), 1.45, 0.0],
                "thigh" => [side(0.1), 0.95, 0.0],
                "shin" => [side(0.1), 0.52, 0.0],
                "foot" => [side(0.1), 0.08, 0.0],
                _ => [side(0.1), 0.02, 0.12],
            }
        };
        let kept: Vec<usize> = (0..BONES.len()).filter(|i| !missing.contains(i)).collect();
        let bones = kept
            .iter()
            .map(|&i| {
                // The nearest kept ancestor.
                let mut parent = PARENTS[i];
                while let Some(p) = parent.filter(|p| missing.contains(p)) {
                    parent = PARENTS[p];
                }
                Bone {
                    name: BONES[i].to_string(),
                    parent: parent.map(|p| kept.iter().position(|k| *k == p).unwrap()),
                    at: at(i).into(),
                }
            })
            .collect();
        Skeleton { bones }
    }

    fn posed(reaction: &Reaction, skeleton: &Skeleton, spec: &ReactSpec) -> Vec<Rigid> {
        let rig = Rig::bind(skeleton);
        let mut pose = Pose::rest(skeleton);
        reaction.apply(&rig, &mut pose, spec);
        pose.bone_transforms(skeleton)
    }

    fn of<'a>(transforms: &'a [Rigid], skeleton: &Skeleton, name: &str) -> &'a Rigid {
        &transforms[skeleton.find(name).unwrap()]
    }

    /// The reaction a quarter of its settling time after `push` lands at chest height.
    fn struck(push: [f32; 3], spec: &ReactSpec) -> Reaction {
        let mut reaction = Reaction::default();
        reaction.hit(push, 0.72, spec);
        for _ in 0..5 {
            reaction.update(1.0 / 60.0, spec);
        }
        reaction
    }

    #[test]
    fn a_blow_from_in_front_bends_the_chest_back_then_it_settles() {
        let spec = ReactSpec::default();
        let skeleton = skeleton(&[]);
        let mut reaction = struck([0.0, 0.0, -1.0], &spec);
        let bones = posed(&reaction, &skeleton, &spec);
        let chest = of(&bones, &skeleton, "chest").rotation.rotate(V3::Y);
        let head = of(&bones, &skeleton, "head").rotation.rotate(V3::Y);
        assert!(chest.z < -0.05, "the chest tips back, along the push: {chest:?}");
        assert!(head.z < chest.z, "the head further than the chest: {head:?} {chest:?}");
        assert!(chest.x.abs() < 1e-5 && head.x.abs() < 1e-5, "no sideways lean: {head:?}");
        let hips = of(&bones, &skeleton, "hips");
        assert!(hips.rotation.rotate(V3::Y).z > chest.z, "the hips move less than the chest");
        assert!((hips.translation - V3::new(0.0, 1.0, 0.0)).length() < 1e-6, "the hips do not move");
        for foot in ["foot.l", "foot.r", "toe.l"] {
            let at = of(&bones, &skeleton, foot).translation;
            let rest = skeleton.bones[skeleton.find(foot).unwrap()].at;
            assert!((at - rest).length() < 0.02, "{foot} stays planted: {at:?} against {rest:?}");
        }
        let mut elapsed = 5.0 / 60.0;
        while !reaction.settled() {
            reaction.update(1.0 / 60.0, &spec);
            elapsed += 1.0 / 60.0;
            assert!(elapsed < 2.0, "never settles");
        }
        assert!(elapsed <= spec.settle_time() + 1.0 / 60.0, "settled after {elapsed} s, not in {}", spec.settle_time());
        assert_eq!(reaction, Reaction::default(), "at rest");
        let rest = Pose::rest(&skeleton).bone_transforms(&skeleton);
        assert_eq!(posed(&reaction, &skeleton, &spec), rest, "at rest it changes nothing");
    }

    #[test]
    fn the_default_settles_in_a_snappy_jolt_that_overshoots_a_little() {
        let spec = ReactSpec::default();
        let settle = spec.settle_time();
        assert!((0.25..=0.4).contains(&settle), "settles in {settle} s");
        let mut reaction = Reaction::default();
        reaction.hit([0.0, 0.0, -1.0], 0.72, &spec);
        let (mut most, mut least) = (0.0f32, 0.0f32);
        for _ in 0..60 {
            reaction.update(1.0 / 120.0, &spec);
            most = most.max(reaction.jolt.angles[CHEST].x);
            least = least.min(reaction.jolt.angles[CHEST].x);
        }
        assert!(least < 0.0 && most > 0.0, "it swings past rest and back: {least} .. {most}");
        assert!(most < -least * 0.4, "only a little past: {least} .. {most}");
    }

    #[test]
    fn a_blow_from_the_side_rolls_and_twists_the_body_along_it() {
        let spec = ReactSpec::default();
        let skeleton = skeleton(&[]);
        // Pushed towards its left (+X): struck on its right.
        let bones = posed(&struck([1.0, 0.0, 0.0], &spec), &skeleton, &spec);
        let chest = of(&bones, &skeleton, "chest").rotation;
        assert!(chest.rotate(V3::Y).x > 0.05, "the chest rolls along the push: {:?}", chest.rotate(V3::Y));
        assert!(chest.rotate(V3::Z).x > 0.02, "its front turns along the push: {:?}", chest.rotate(V3::Z));
        let up = chest.rotate(V3::Y);
        // Rolling and turning together tip the chest a little (second order), never as much.
        assert!(up.z.abs() < 0.2 * up.x, "hardly any pitch: {up:?}");
    }

    #[test]
    fn mirrored_blows_give_mirrored_poses() {
        let spec = ReactSpec::default();
        let skeleton = skeleton(&[]);
        for push in [[0.7, 0.0, -0.4], [1.0, 0.3, 0.0], [-0.2, 0.0, 0.9]] {
            let a = posed(&struck(push, &spec), &skeleton, &spec);
            let b = posed(&struck([-push[0], push[1], push[2]], &spec), &skeleton, &spec);
            for (i, bone) in skeleton.bones.iter().enumerate() {
                let other = skeleton
                    .find(BONES[crate::anim::humanoid::mirror(crate::anim::humanoid::index(&bone.name).unwrap())])
                    .unwrap();
                let p = a[i].translation;
                let q = b[other].translation;
                assert!((p - V3::new(-q.x, q.y, q.z)).length() < 1e-4, "{}: {p:?} against {q:?} mirrored", bone.name);
            }
        }
    }

    #[test]
    fn no_time_changes_nothing() {
        let spec = ReactSpec::default();
        let mut reaction = Reaction::default();
        reaction.hit([0.3, 0.0, -0.8], 0.5, &spec);
        let before = reaction.clone();
        reaction.update(0.0, &spec);
        reaction.update(f32::NAN, &spec);
        assert_eq!(reaction, before);
        let mut rest = Reaction::default();
        rest.hit([f32::NAN, 0.0, 1.0], 0.5, &spec);
        assert_eq!(rest, Reaction::default(), "a blow that is not a number does nothing");
    }

    #[test]
    fn blows_add_up_but_never_bend_past_the_most() {
        let spec = ReactSpec::default();
        let skeleton = skeleton(&[]);
        let rig = Rig::bind(&skeleton);
        let one = posed(&struck([0.0, 0.0, -1.0], &spec), &skeleton, &spec);
        let mut reaction = Reaction::default();
        reaction.hit([0.0, 0.0, -1.0], 0.72, &spec);
        reaction.hit([0.0, 0.0, -1.0], 0.72, &spec);
        for _ in 0..5 {
            reaction.update(1.0 / 60.0, &spec);
        }
        let two = posed(&reaction, &skeleton, &spec);
        let head = |b: &[Rigid]| of(b, &skeleton, "head").rotation.rotate(V3::Y).z;
        assert!(head(&two) < head(&one), "two blows bend further than one");
        let mut reaction = Reaction::default();
        for frame in 0..240 {
            if frame % 3 == 0 {
                reaction.hit([0.6, 0.0, -2.0], 0.9, &spec);
            }
            reaction.update(1.0 / 60.0, &spec);
            let mut pose = Pose::rest(&skeleton);
            reaction.apply(&rig, &mut pose, &spec);
            let bones = pose.bone_transforms(&skeleton);
            let head = of(&bones, &skeleton, "head").rotation.angle();
            assert!(head <= spec.max_angle + 1e-3, "frame {frame}: the head turned {head} rad");
        }
    }

    #[test]
    fn a_rig_missing_torso_bones_still_bends_as_far() {
        let spec = ReactSpec::default();
        let reaction = struck([0.0, 0.0, -1.0], &spec);
        let whole = skeleton(&[]);
        let sparse = skeleton(&[bone::CHEST, bone::NECK, bone::SHOULDER_L, bone::SHOULDER_R]);
        let tilt = |s: &Skeleton| of(&posed(&reaction, s, &spec), s, "head").rotation.rotate(V3::Y);
        let (a, b) = (tilt(&whole), tilt(&sparse));
        assert!((a - b).length() < 1e-3, "the head ends up the same: {a:?} against {b:?}");
        let arm = |s: &Skeleton| of(&posed(&reaction, s, &spec), s, "upper_arm.l").rotation.rotate(V3::X);
        assert!((arm(&whole) - arm(&sparse)).length() < 1e-3, "the arms too");
    }

    /// Hips that are all the torso a rig has take the whole of its bend, and the legs keep their
    /// direction under that too: its feet stay planted.
    #[test]
    fn a_rig_whose_torso_is_its_hips_keeps_its_feet_planted() {
        let spec = ReactSpec::default();
        let reaction = struck([0.0, 0.0, -1.0], &spec);
        let missing = [bone::SPINE, bone::CHEST, bone::NECK, bone::HEAD, bone::SHOULDER_L, bone::SHOULDER_R];
        let (whole, sparse) = (skeleton(&[]), skeleton(&missing));
        let bones = posed(&reaction, &sparse, &spec);
        let bend = |bones: &[Rigid], s: &Skeleton, name: &str| of(bones, s, name).rotation.rotate(V3::Y);
        let head = bend(&posed(&reaction, &whole, &spec), &whole, "head");
        assert!((bend(&bones, &sparse, "hips") - head).length() < 1e-3, "the hips bend as far as a head would");
        for foot in ["foot.l", "foot.r", "toe.l"] {
            let at = of(&bones, &sparse, foot).translation;
            let rest = sparse.bones[sparse.find(foot).unwrap()].at;
            assert!((at - rest).length() < 0.02, "{foot} stays planted: {at:?} against {rest:?}");
        }
    }

    #[test]
    fn a_spec_reads_from_partial_data() {
        let spec: ReactSpec = serde_json::from_str(r#"{ "frequency": 5, "upper_arms": -0.2 }"#).unwrap();
        assert_eq!(spec, ReactSpec { frequency: 5.0, upper_arms: -0.2, ..ReactSpec::default() });
        assert!(serde_json::from_str::<ReactSpec>(r#"{ "stiffness": 1 }"#).is_err());
    }

    #[test]
    fn a_chain_reaction_bends_a_rigs_chains_along_the_push_then_settles() {
        use crate::anim::posture::Posture;
        use crate::anim::rig::tests::{BEAST, beast};
        let rig = crate::anim::rig::Rig::parse(BEAST, &beast()).unwrap();
        let spec: ChainReactSpec = serde_json::from_str(
            r#"{ "groups": [ { "chain": "trunk", "bone": 1, "weight": 0.4 }, { "chain": "neck", "bone": 1, "weight": 0.6, "height": 0.9 } ] }"#,
        )
        .unwrap();
        let react = ChainReact::bind(&spec, &rig).unwrap();
        let mut reaction = ChainReaction::default();
        reaction.hit([0.0, 0.0, -1.0], 0.7, &react);
        reaction.update(0.08, &react);
        let mut p = Posture::rest(&rig);
        reaction.apply(&mut p, &react);
        let head = p.turns[rig.turn("neck", 1).unwrap()];
        assert!(head.rotate(V3::Z).y > 0.05, "a push from in front tips the head back: {:?}", head.rotate(V3::Z));
        for _ in 0..600 {
            reaction.update(1.0 / 60.0, &react);
        }
        assert!(reaction.settled());
        assert!(ChainReact::bind(&ChainReactSpec { groups: vec![GroupSpec { chain: "wing".into(), bone: 0, weight: 1.0, height: 0.5 }], ..Default::default() }, &rig).is_err());
    }
}
