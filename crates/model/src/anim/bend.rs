//! A figure bent off its pose by what strikes it, its feet staying where they stand.
//!
//! Whatever moves a struck body (springs, [`whip`](super::whip); authored poses,
//! [`accent`](super::accent)) comes to the same thing: how far each part of it is turned from where
//! its animation has it, and how far the whole is carried off its place ([`Bend`]). This lays that
//! over any finished pose, of any skeleton: [`Parts`] names the bones that turn (a turned bone
//! carries those below it), and the legs, which are solved again so each planted foot stays where it
//! stands while the body is thrown about over it, the knees taking up what they must. Carried
//! further than a stride, a foot **steps** ([`Feet`]): it is picked up and put down under the body
//! again, one foot at a time (half of them, on four legs), so a body knocked back catches itself
//! and walks back to its place instead of sliding there.
//!
//! **Model space** is the skeleton's: +Y up, the figure facing +Z. Every turn is a rotation vector
//! in it (axis × angle, radians), about the bone's own joint; a turn of a part is its whole turn
//! from its animated one, not from its parent's. Lengths in a [`PartsSpec`] and a [`StepSpec`] are
//! metres of a body whose `scale` joint stands at its `height`.
//!
//! Per figure and frame: [`Feet::update`] with where the body is carried, then [`Parts::lay`].
//! Nothing allocates once a figure's buffers ([`Bent`]) are as long as its skeleton.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::ik::two_bone;
use super::rig::ScaleSpec;
use crate::math::{Quat, Rigid, V3};
use crate::pose::Pose;
use crate::recipe::Skeleton;

/// The most legs a figure stands on.
pub const MAX_LEGS: usize = 6;
/// Of a leg's length, how far it may reach before the body comes down to it.
const REACH: f32 = 0.985;
/// Seconds a foot takes to become planted, or free, as the pose puts it down or lifts it.
const PLANT_SECONDS: f32 = 0.05;

/// Which bones of a skeleton turn when it is struck, and which it stands on, as data.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct PartsSpec {
    /// Its lengths are for a body whose `joint` is `height` high at rest (none: as written).
    pub scale: Option<ScaleSpec>,
    /// Its parts by bone name (one ending in `?`: only if the skeleton has it; a `.l` one stands
    /// for its `.r` too unless that is named).
    pub bones: BTreeMap<String, PartSpec>,
    /// Its legs, each from the hip's bone to the foot's (three bones, or four with a hock), a `.l`
    /// one standing for its `.r` too.
    pub legs: Vec<Vec<String>>,
}

/// One part. Every field has a default.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct PartSpec {
    /// How fast its muscles bring it back: swings a second.
    pub frequency: f32,
    /// How much of its swing is damped (1: none past where it rests).
    pub damping: f32,
    /// How far it turns from what it hangs from, degrees.
    pub reach: f32,
    /// How much of a blow it takes (1: all of its share).
    pub weight: f32,
    /// How heavy it is against its neighbours: a heavy part swings a light one, not the other way.
    pub mass: f32,
    /// How much of its weight it leaves behind as its joint is jerked, against the whip's own
    /// `lash`: less for each of a long chain (a tail, a serpent), where every link adds to the next.
    pub lash: f32,
    /// A hinge (an elbow): the axis it folds about (at rest, model space, positive folding it) and
    /// how far, degrees least and most. It hardly turns any other way.
    pub hinge: Option<HingeSpec>,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct HingeSpec {
    /// The way it folds, at rest (model space).
    pub toward: [f32; 3],
    pub range: [f32; 2],
}

impl Default for PartSpec {
    fn default() -> PartSpec {
        PartSpec { frequency: 3.0, damping: 0.45, reach: 40.0, weight: 1.0, mass: 1.0, lash: 1.0, hinge: None }
    }
}

/// A part bound to a skeleton.
#[derive(Clone, Debug)]
pub struct Part {
    pub name: String,
    pub bone: usize,
    /// The part it hangs from (none: the root's).
    pub parent: Option<usize>,
    /// Its middle from its joint at rest, and its end.
    pub middle: V3,
    pub end: V3,
    pub spec: PartSpec,
    /// Its hinge's axis and a direction across it (at rest), its range in radians.
    pub hinge: Option<(V3, V3, [f32; 2])>,
    /// It is one of a leg's bones.
    pub leg: Option<usize>,
}

/// A leg bound: its bones from the hip to the foot, and its lengths.
#[derive(Clone, Copy, Debug)]
pub struct Leg {
    pub bones: [usize; 4],
    /// Three bones, or four.
    pub count: usize,
    pub length: f32,
    /// What hangs from its end (toes, a hand's knuckles): how near the ground it is is theirs to say.
    pub digits: usize,
}

/// A [`PartsSpec`] bound to a skeleton.
#[derive(Clone, Debug)]
pub struct Parts {
    pub parts: Vec<Part>,
    pub legs: Vec<Leg>,
    /// Its lengths as written, times this, are this body's.
    pub scale: f32,
    parents: Vec<Option<usize>>,
    rest: Vec<V3>,
    /// Per bone, its part.
    part_of: Vec<Option<usize>>,
}

/// How far a figure is off its pose: each part's turn ([`Parts::parts`]'s order) and how far its
/// root is carried (model space).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bend {
    pub turns: Vec<V3>,
    pub shift: V3,
}

impl Bend {
    pub fn straight(parts: usize) -> Bend {
        Bend { turns: vec![V3::ZERO; parts], shift: V3::ZERO }
    }

    /// Nothing off its pose.
    pub fn clear(&mut self) {
        self.turns.iter_mut().for_each(|t| *t = V3::ZERO);
        self.shift = V3::ZERO;
    }
}

/// A figure's buffers for [`Parts::lay`].
#[derive(Clone, Debug, Default)]
pub struct Bent {
    /// Every joint as its animation has it, and as bent (model space).
    pub animated: Vec<Rigid>,
    pub joints: Vec<Rigid>,
}

/// How its feet follow a body thrown off its place. Every field has a default.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct StepSpec {
    /// How far the body goes from over a foot before that foot steps, and how far once the body is
    /// still again (metres).
    pub stride: f32,
    pub settle: f32,
    /// Seconds a step takes, how high it is lifted (metres), and how far ahead of the body it is put
    /// (seconds of its speed).
    pub seconds: f32,
    pub lift: f32,
    pub lead: f32,
    /// Higher than this over its lowest foot (metres), a foot is in the air: it stands on nothing.
    pub raised: f32,
}

impl Default for StepSpec {
    fn default() -> StepSpec {
        StepSpec { stride: 0.17, settle: 0.035, seconds: 0.15, lift: 0.09, lead: 0.06, raised: 0.14 }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Foot {
    /// Where it stands from where its animation puts it (across the ground), and how high a step has
    /// it.
    off: V3,
    lift: f32,
    /// A step running: from where, to where, how far through (0..1; none: standing).
    step: Option<(V3, V3, f32)>,
    /// How planted it is (0: in the air).
    planted: f32,
}

/// A figure's feet (see the module docs).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Feet {
    feet: [Foot; MAX_LEGS],
    /// The foot that stepped last: the next is another.
    last: Option<usize>,
    /// The leg whose step came down last, since asked ([`Feet::landed`]).
    landed: Option<usize>,
}

impl Feet {
    /// Every foot back where its animation has it.
    pub fn settled(&self) -> bool {
        self.feet.iter().all(|f| f.step.is_none() && f.off.length() < 1e-3)
    }

    /// The leg whose step came down since last asked.
    pub fn landed(&mut self) -> Option<usize> {
        self.landed.take()
    }

    /// Where leg `leg`'s foot stands from where its animation has it, its step's lift in it (model
    /// space).
    pub fn off(&self, leg: usize) -> V3 {
        let f = &self.feet[leg];
        f.off + V3::new(0.0, f.lift, 0.0)
    }

    /// Put every foot back.
    pub fn reset(&mut self) {
        *self = Feet::default();
    }

    /// `dt` seconds on, the body carried `shift` off its place (model space), moving at `velocity`,
    /// over `parts`' legs as `animated` has them, a figure `standing` on the ground (not: its feet go
    /// with it).
    pub fn update(
        &mut self,
        dt: f32,
        shift: V3,
        velocity: V3,
        standing: bool,
        parts: &Parts,
        animated: &[Rigid],
        spec: &StepSpec,
    ) {
        let n = parts.legs.len();
        let s = parts.scale;
        let flat = |v: V3| V3::new(v.x, 0.0, v.z);
        let (shift, velocity) = (flat(shift), flat(velocity));
        let height = |l: &Leg| animated[l.bones[l.count - 1]].translation.y.min(animated[l.digits].translation.y);
        let lowest = parts.legs.iter().map(height).fold(f32::MAX, f32::min);
        let mut stepping = 0;
        for (i, (f, l)) in self.feet.iter_mut().zip(&parts.legs).enumerate() {
            let down = standing && height(l) - lowest < spec.raised * s;
            f.planted = (f.planted + if down { dt } else { -dt } / PLANT_SECONDS).clamp(0.0, 1.0);
            if let Some((from, to, t)) = &mut f.step {
                *t += dt / spec.seconds.max(1e-3);
                let u = integra_math::ease::smoothstep(0.0, 1.0, *t);
                f.off = from.lerp(*to, u);
                f.lift = (std::f32::consts::PI * t.clamp(0.0, 1.0)).sin() * spec.lift * s;
                if *t >= 1.0 {
                    f.step = None;
                    f.lift = 0.0;
                    self.landed = Some(i);
                } else {
                    stepping += 1;
                }
            } else if f.planted < 0.5 {
                // In the air: carried with the body.
                f.off = f.off.lerp(shift, integra_math::ease::approach(dt, 0.04));
            } else if shift.length() < 0.01 * s && f.off.length() <= spec.settle * s {
                // Too near its place to step to it: it eases the last of the way.
                f.off = f.off * (-dt / 0.08).exp();
            }
        }
        // The foot the body has gone furthest from steps, another than the last if one is as due.
        let calm = velocity.length() < 0.25 * s;
        let due = if calm { spec.settle } else { spec.stride } * s;
        let most = (n / 2).max(1);
        while stepping < most {
            let far = |i: usize| {
                let f = &self.feet[i];
                let gone = (shift - f.off).length();
                if f.step.is_some() || f.planted < 0.5 || gone < due {
                    0.0
                } else {
                    gone * if self.last == Some(i) { 0.5 } else { 1.0 }
                }
            };
            let Some(i) = (0..n).max_by(|a, b| far(*a).total_cmp(&far(*b))).filter(|i| far(*i) > 0.0) else { break };
            let to = shift + velocity * spec.lead;
            self.feet[i].step = Some((self.feet[i].off, to, 0.0));
            self.last = Some(i);
            stepping += 1;
        }
    }
}

/// The three-axis mirror (across X = 0) of a part's spec.
fn mirrored(spec: &PartSpec) -> PartSpec {
    PartSpec {
        hinge: spec.hinge.map(|h| HingeSpec { toward: [-h.toward[0], h.toward[1], h.toward[2]], ..h }),
        ..spec.clone()
    }
}

impl Parts {
    /// `spec` bound to `skeleton`: an error names every bone it declares and the skeleton lacks.
    pub fn bind(spec: &PartsSpec, skeleton: &Skeleton) -> Result<Parts, String> {
        let n = skeleton.bones.len();
        let rest: Vec<V3> = skeleton.bones.iter().map(|b| b.at).collect();
        let parents: Vec<Option<usize>> = skeleton.bones.iter().map(|b| b.parent).collect();
        if parents.iter().enumerate().any(|(i, p)| p.is_some_and(|p| p >= i)) {
            return Err("the skeleton lists a bone before its parent".into());
        }
        let scale = match &spec.scale {
            Some(s) => match skeleton.find(&s.joint) {
                Some(j) => (rest[j].y / s.height).max(0.05),
                None => return Err(format!("the skeleton has no {}", s.joint)),
            },
            None => 1.0,
        };
        let mut missing = Vec::new();
        let mut specs: Vec<Option<PartSpec>> = vec![None; n];
        for (name, part) in &spec.bones {
            let (name, optional) = match name.strip_suffix('?') {
                Some(name) => (name, true),
                None => (name.as_str(), false),
            };
            match skeleton.find(name) {
                Some(b) => specs[b] = Some(part.clone()),
                None if optional => {}
                None => missing.push(name.to_string()),
            }
            if let Some(stem) = name.strip_suffix(".l") {
                let right = format!("{stem}.r");
                let named = spec.bones.contains_key(&right) || spec.bones.contains_key(&format!("{right}?"));
                if let (false, Some(r)) = (named, skeleton.find(&right)) {
                    specs[r] = Some(mirrored(part));
                }
            }
        }
        let mut legs = Vec::new();
        for leg in &spec.legs {
            let sides: Vec<Vec<String>> = if leg.iter().any(|b| b.ends_with(".l")) {
                vec![leg.clone(), leg.iter().map(|b| b.replace(".l", ".r")).collect()]
            } else {
                vec![leg.clone()]
            };
            for side in sides {
                if !(3..=4).contains(&side.len()) {
                    return Err(format!("a leg of {} bones: {side:?} (three, or four with a hock)", side.len()));
                }
                let mut bones = [0; 4];
                for (slot, name) in bones.iter_mut().zip(&side) {
                    match skeleton.find(name) {
                        Some(b) => *slot = b,
                        None => missing.push(name.clone()),
                    }
                }
                let count = side.len();
                let length = (1..count).map(|k| (rest[bones[k]] - rest[bones[k - 1]]).length()).sum();
                let end = bones[count - 1];
                let digits = parents.iter().position(|p| *p == Some(end)).unwrap_or(end);
                legs.push(Leg { bones, count, length, digits });
            }
        }
        if !missing.is_empty() {
            return Err(format!("the skeleton has no {}", missing.join(", ")));
        }
        if legs.len() > MAX_LEGS {
            return Err(format!("{} legs, more than {MAX_LEGS}", legs.len()));
        }
        let mut part_of: Vec<Option<usize>> = vec![None; n];
        let mut parts: Vec<Part> = Vec::new();
        for b in 0..n {
            let Some(spec) = specs[b].take() else { continue };
            let mut up = parents[b];
            while let Some(p) = up.filter(|p| part_of[*p].is_none()) {
                up = parents[p];
            }
            let parent = up.and_then(|p| part_of[p]);
            // Its end: the furthest of the joints below it on the nearest of them that is a part's,
            // else its first child's, else along from its parent's.
            let child = |c: usize| parents[c] == Some(b);
            let end = (0..n)
                .find(|&c| child(c) && specs[c].is_some())
                .or_else(|| (0..n).find(|&c| child(c)))
                .map(|c| rest[c] - rest[b])
                .filter(|e| e.length() > 0.02)
                .unwrap_or_else(|| {
                    let along = parents[b].map_or(V3::Y, |p| (rest[b] - rest[p]).normalize_or(V3::Y));
                    along * (0.18 * scale)
                });
            let name = skeleton.bones[b].name.clone();
            let hinge = match spec.hinge {
                Some(h) => {
                    let along = end.normalize_or(V3::Y);
                    let axis = along.cross(V3::from(h.toward));
                    if axis.length() < 1e-3 {
                        return Err(format!("{name}: it cannot fold towards {:?}, along itself", h.toward));
                    }
                    let axis = axis.normalize();
                    let across = (along - axis * along.dot(axis)).normalize_or(along);
                    Some((axis, across, [h.range[0].to_radians(), h.range[1].to_radians()]))
                }
                None => None,
            };
            part_of[b] = Some(parts.len());
            let leg = legs.iter().position(|l| l.bones[..l.count].contains(&b));
            parts.push(Part { name, bone: b, parent, middle: end * 0.5, end, spec, hinge, leg });
        }
        Ok(Parts { parts, legs, scale, parents, rest, part_of })
    }

    pub fn find(&self, name: &str) -> Option<usize> {
        self.parts.iter().position(|p| p.name == name)
    }

    /// How planted leg `leg` is (0..1), as `feet` have it.
    pub fn planted(feet: &Feet, leg: usize) -> f32 {
        feet.feet[leg].planted
    }

    /// Every joint of `pose` (model space) into `joints`.
    pub fn joints(&self, pose: &Pose, joints: &mut Vec<Rigid>) {
        joints.clear();
        for (i, parent) in self.parents.iter().enumerate() {
            let rotation = pose.rotations.get(i).copied().unwrap_or(Quat::IDENTITY);
            joints.push(match parent {
                Some(p) => {
                    let above: Rigid = joints[*p];
                    above.then(&Rigid::new(rotation, self.rest[i] - self.rest[*p]))
                }
                None => Rigid::new(rotation, self.rest[i] + pose.root_offset),
            });
        }
    }

    /// Lay `bend` over `pose`: each part turned, the whole carried, and each planted leg solved
    /// again so its foot stands where `feet` have it. `bent.animated` must hold the pose's joints
    /// ([`Parts::joints`]); its `joints` are left holding what was posed.
    pub fn lay(&self, bend: &Bend, feet: &Feet, pose: &mut Pose, bent: &mut Bent) {
        let Bent { animated, joints } = bent;
        joints.clear();
        for (i, parent) in self.parents.iter().enumerate() {
            let turned = match self.part_of[i] {
                Some(p) => {
                    let part = &self.parts[p];
                    let own = part.leg.map_or(1.0, |l| 1.0 - feet.feet[l].planted);
                    let turn = bend.turns[p] * own;
                    Some((Quat::from_scaled_axis(turn) * animated[i].rotation).normalize())
                }
                None => None,
            };
            let local = pose.rotations[i];
            let joint = match parent {
                Some(p) => {
                    let above: Rigid = joints[*p];
                    // A planted leg's bones keep the way their animation has them until solved.
                    let rotation = turned.unwrap_or_else(|| (above.rotation * local).normalize());
                    Rigid::new(rotation, above.apply(self.rest[i] - self.rest[*p]))
                }
                None => Rigid::new(turned.unwrap_or(local), self.rest[i] + pose.root_offset + bend.shift),
            };
            joints.push(joint);
        }
        // The body comes down to a foot it has gone too far from for the leg to reach.
        let mut drop = 0.0f32;
        for (l, foot) in self.legs.iter().zip(&feet.feet) {
            if foot.planted <= 0.0 {
                continue;
            }
            let end = l.bones[l.count - 1];
            let hip = joints[l.bones[0]].translation;
            let to = animated[end].translation + foot.off - hip;
            // Never shorter than its animation stretched it.
            let was = (animated[end].translation - animated[l.bones[0]].translation).length();
            let most = (l.length * REACH).max(was);
            let across = (to.x * to.x + to.z * to.z).min(most * most * 0.98);
            let deep = (most * most - across).sqrt();
            drop = drop.max((-to.y - deep).max(0.0) * foot.planted);
        }
        let drop = drop.min(0.16 * self.scale);
        if drop > 0.0 {
            for j in joints.iter_mut() {
                j.translation.y -= drop;
            }
        }
        for (l, foot) in self.legs.iter().zip(&feet.feet) {
            if foot.planted > 0.0 {
                self.stand(l, foot, animated, joints);
            }
        }
        // The pose they come to.
        for i in 0..self.parents.len() {
            match self.parents[i] {
                Some(p) => pose.rotations[i] = (joints[p].rotation.conjugate() * joints[i].rotation).normalize(),
                None => {
                    pose.rotations[i] = joints[i].rotation;
                    pose.root_offset = joints[i].translation - self.rest[i];
                }
            }
        }
        // Whole again from the pose (a leg's solving moved what hangs from it).
        self.joints(pose, joints);
    }

    /// Leg `l` solved so its foot stands where `foot` has it.
    fn stand(&self, l: &Leg, foot: &Foot, animated: &[Rigid], joints: &mut [Rigid]) {
        let bones = &l.bones[..l.count];
        let end = bones[l.count - 1];
        // As the animation bends it, from where its hip is now.
        let root = joints[bones[0]].translation;
        let from = animated[bones[0]].translation;
        for &b in bones {
            joints[b] = Rigid::new(animated[b].rotation, animated[b].translation - from + root);
        }
        let place = animated[end].translation + foot.off + V3::new(0.0, foot.lift, 0.0);
        let target = joints[end].translation.lerp(place, foot.planted);
        reach(l, target, joints);
    }

    /// Keep the feet of `pose` from going under where its animation (`bent.animated`) stands them: a
    /// leg whose foot does is bent again (a ragdoll's, its hips come down on it).
    pub fn over_ground(&self, pose: &mut Pose, bent: &mut Bent) {
        self.joints(pose, &mut bent.joints);
        let mut any = false;
        for l in &self.legs {
            let end = l.bones[l.count - 1];
            let (at, least) = (bent.joints[end].translation, bent.animated[end].translation.y - 0.005 * self.scale);
            if at.y < least {
                reach(l, V3::new(at.x, least, at.z), &mut bent.joints);
                for &b in &l.bones[..l.count] {
                    let p = self.parents[b].map_or(Quat::IDENTITY, |p| bent.joints[p].rotation);
                    pose.rotations[b] = (p.conjugate() * bent.joints[b].rotation).normalize();
                }
                any = true;
            }
        }
        if any {
            self.joints(pose, &mut bent.joints);
        }
    }
}

/// Leg `l` of `joints` (model space) bent so its foot is at `target`, its foot (and a hock above it)
/// turned as they are.
fn reach(l: &Leg, target: V3, joints: &mut [Rigid]) {
    let bones = &l.bones[..l.count];
    let end = bones[l.count - 1];
    let (a, b, c) = (bones[0], bones[1], bones[2]);
    let below = joints[end].translation - joints[c].translation;
    let goal = target - below;
    let pole = joints[b].translation - (joints[a].translation + joints[c].translation) * 0.5;
    let (upper, lower) = two_bone(joints[a].translation, joints[b].translation, joints[c].translation, goal, pole);
    let (ja, jb, jc) = (joints[a], joints[b], joints[c]);
    let knee = ja.translation + upper.rotate(jb.translation - ja.translation);
    let ankle = knee + lower.rotate(jc.translation - jb.translation);
    joints[a].rotation = (upper * ja.rotation).normalize();
    joints[b] = Rigid::new((lower * jb.rotation).normalize(), knee);
    joints[c].translation = ankle;
    if l.count == 4 {
        joints[end].translation = ankle + below;
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::anim::rig::tests::beast;

    pub(crate) const BEAST: &str = r#"{
        "scale": { "joint": "chest", "height": 0.78 },
        "bones": {
            "hips": { "mass": 3 }, "spine": { "mass": 3 }, "chest": { "mass": 3 },
            "neck": { }, "head": { }, "tail?": { "frequency": 1.6 },
            "upper_arm.l": { }, "forearm.l": { }, "thigh.l": { }, "shin.l": { }, "hock.l": { } },
        "legs": [ ["upper_arm.l", "forearm.l", "fore_paw.l"], ["thigh.l", "shin.l", "hock.l", "hind_paw.l"] ] }"#;

    pub(crate) fn parts() -> (Skeleton, Parts) {
        let skeleton = beast();
        let spec: PartsSpec = serde_json::from_str(BEAST).unwrap();
        let parts = Parts::bind(&spec, &skeleton).unwrap();
        (skeleton, parts)
    }

    #[test]
    fn a_bone_it_names_and_the_skeleton_lacks_is_an_error() {
        let spec: PartsSpec = serde_json::from_str(&BEAST.replace("\"neck\"", "\"mane\"")).unwrap();
        assert!(Parts::bind(&spec, &beast()).unwrap_err().contains("mane"));
    }

    #[test]
    fn a_left_part_stands_for_the_right_one_and_a_leg_for_both() {
        let (_, parts) = parts();
        assert_eq!(parts.legs.len(), 4);
        assert!(parts.find("thigh.r").is_some() && parts.find("forearm.r").is_some());
        assert_eq!(parts.parts[parts.find("head").unwrap()].parent, parts.find("neck"));
    }

    /// Bent by nothing, a pose is what it was.
    #[test]
    fn no_bend_changes_nothing() {
        let (skeleton, parts) = parts();
        let mut pose = Pose::rest(&skeleton);
        let was = pose.clone();
        let mut bent = Bent::default();
        parts.joints(&pose, &mut bent.animated);
        let mut feet = Feet::default();
        for _ in 0..10 {
            feet.update(1.0 / 60.0, V3::ZERO, V3::ZERO, true, &parts, &bent.animated, &StepSpec::default());
        }
        parts.lay(&Bend::straight(parts.parts.len()), &feet, &mut pose, &mut bent);
        for (a, b) in pose.rotations.iter().zip(&was.rotations) {
            assert!(a.dot(*b).abs() > 0.99999, "{a:?} {b:?}");
        }
        assert!((pose.root_offset - was.root_offset).length() < 1e-4);
    }

    #[test]
    fn a_step_that_comes_down_says_which_leg_took_it_whichever_stepped_last() {
        let (skeleton, parts) = parts();
        let mut bent = Bent::default();
        parts.joints(&Pose::rest(&skeleton), &mut bent.animated);
        let mut feet = Feet { last: Some(3), ..Feet::default() };
        feet.feet[1].step = Some((V3::ZERO, V3::ZERO, 0.99));
        feet.update(1.0 / 60.0, V3::ZERO, V3::ZERO, true, &parts, &bent.animated, &StepSpec::default());
        assert_eq!((feet.landed(), feet.landed()), (Some(1), None));
    }

    /// The body shoved and tipped over its feet, its feet stay where they stand; shoved further than
    /// a stride they step after it, no more than half of them at once, and once it is back they are
    /// back under it.
    #[test]
    fn its_feet_stay_planted_and_step_after_it() {
        let (skeleton, parts) = parts();
        let spec = StepSpec::default();
        let dt = 1.0 / 60.0;
        let mut bent = Bent::default();
        let rest = Pose::rest(&skeleton);
        parts.joints(&rest, &mut bent.animated);
        let mut feet = Feet::default();
        for _ in 0..10 {
            feet.update(dt, V3::ZERO, V3::ZERO, true, &parts, &bent.animated, &spec);
        }
        let paw = skeleton.find("hind_paw.l").unwrap();
        let mut bend = Bend::straight(parts.parts.len());
        bend.shift = V3::new(0.0, -0.03, -0.1);
        bend.turns[parts.find("chest").unwrap()] = V3::new(-0.3, 0.0, 0.0);
        feet.update(dt, bend.shift, V3::new(0.0, 0.0, -1.0), true, &parts, &bent.animated, &spec);
        let mut pose = rest.clone();
        parts.lay(&bend, &feet, &mut pose, &mut bent);
        let off = (bent.joints[paw].translation - bent.animated[paw].translation).length();
        assert!(off < 0.02, "a paw moved {off} under a shove of a tenth of a metre");
        // Further than a stride: they step.
        let mut most = 0;
        for i in 0..60 {
            let shift = V3::new(0.0, 0.0, -0.4);
            let speed = if i < 10 { -2.0 } else { 0.0 };
            feet.update(dt, shift, V3::new(0.0, 0.0, speed), true, &parts, &bent.animated, &spec);
            most = most.max(feet.feet.iter().filter(|f| f.step.is_some()).count());
        }
        assert_eq!(most, 2, "half of its feet at once");
        assert!(feet.feet[..4].iter().all(|f| (f.off.z + 0.4).abs() < 0.05), "{feet:?}");
        for _ in 0..90 {
            feet.update(dt, V3::ZERO, V3::ZERO, true, &parts, &bent.animated, &spec);
        }
        assert!(feet.settled(), "{feet:?}");
    }
}
