//! Authored key poses compiled to the same quantised clips as motion capture.
//!
//! Coordinates are canonical: +Y up, +Z forward, +X left. `rotations` are local
//! [pitch X, yaw Y, roll Z] in degrees, applied X then Y then Z. `directions` aim
//! limbs in model space (independent of torso bend), with optional axial `twist` in degrees.
//! A key is a complete pose: omitted rotations are identity, not inherited from the last key.
//! Root offsets are in leg lengths. Loop endpoints must match.
//!
//! A key may also say what it means instead of every angle ([`KeyPose::reach`],
//! [`KeyPose::weight`], [`KeyPose::look`]): `"reach": { "hand.r": { "at": [-0.15, 1.5, 0.55] },
//! "foot.l": { "at": [0.2, 0.093, 0.25] }, "foot.r": { "at": [-0.2, 0.093, -0.3] } }` puts a wrist
//! and both ankles at points and solves the limbs, `"weight": 0.2` carries the hips until the
//! body's weight is a fifth of the way from the left foot to the right, `"look": [0, 1.6, 3]`
//! turns the head and neck to a point. Points are in leg lengths from the ground under the hips
//! at rest, on the reference [`Body`].
//!
//! A key says what its fingers do by the shape of the hand ([`KeyPose::hands`]): `"hands": { "r":
//! "seal", "l": "relaxed" }`, one of [`super::hands::SHAPES`] or of the file's own `shapes`
//! ([`Shape`]: each finger's bends). A key that says nothing leaves them to how far its `fingers` are
//! curled ([`super::hands`]).
//!
//! A file whose motion carries a weapon says how it sits in the fist once ([`Blade`]: `"blade":
//! { "grip": [-0.076, -0.03, 0], "point": [-0.34, 0, 0.94], "edge": [-1, 0, 0] }`, the game's own
//! seat for it), and a key then says where the blade is, not how two hands are turned
//! ([`KeyPose::hold`]): `"hold": { "at": [-0.2, 1.2, 0.4], "point": [0.3, 0.9, 0.3], "edge": [0, 0,
//! 1] }` puts the right fist's grip at a point with the blade pointing one way and its edge facing
//! another, closes the left fist on the hilt behind it and solves both arms. Between such keys the
//! left hand is put back on the hilt in every frame, wherever the right carries it.
//!
//! The keys are a motion's extremes and passing poses; how a body gets from one to the next is
//! the compiler's work, not the author's ([`KeyframeFile::track`]):
//!
//! 0. **Grip** ([`KeyframeFile::regrip`]): between keys that `hold` a blade in both hands, the
//!    left fist is closed on the hilt again in every frame, where the right hand has it.
//! 1. **Anatomy** ([`anatomy::hinges`]): in every frame, once the passes below have moved the
//!    bones, every upper arm and thigh is rolled about its own length until its elbow or knee
//!    bends about its hinge. Forearms, shins, hands and feet keep their model-space rotations, so
//!    nothing an author aimed moves: an upper arm's or thigh's `twist` simply no longer matters.
//! 2. **Flow** ([`flow::Curve`]): each joint takes its own curve through its keys, passing at
//!    speed where it carries on and resting only where it turns back; a pose is held only by
//!    repeating it or by `hold`. A key's `easing` shapes its segment (`smooth`: from rest and to
//!    rest at the motion's ends; `in`: gathering speed, landing a blow at speed; `out`: shedding
//!    speed, snapping into a recoil; `linear`: an even pace; `hold`: a jump).
//! 3. **Order** ([`flow::Overlap`]): the hips lead, the hands follow, and all meet again at the
//!    motion's ends and at its `key`, `charged` and `release` events, whose poses are exact.
//! 4. **Mass** ([`dynamics::inertia`]): the upper body drags, carries on past a stop and settles.
//! 5. **Balance** ([`dynamics::balance`]): held nearly still, the weight is brought back over
//!    what the body stands on (the hips move, the feet stay).
//! 6. **Ground** ([`dynamics::plant`]): a foot in contact at two keys running stays put between.
//! 7. **Air** ([`dynamics::fly`]): off the ground the centre of mass keeps its path and the body
//!    its angular momentum.
//!
//! `"motion": { "anatomy": 1, "overlap": 1, "inertia": 1, "balance": 1, "plant": 1, "flight": 1 }`
//! ([`Tuning`]) scales each pass for one file (0: off); left out, each is 1.
use super::{
    Clip, ClipFile, Sample, Track,
    anatomy,
    body::Body,
    dynamics::{self, Plant},
    flow::{self, Curve, Key, Overlap},
    hands::Shape,
    humanoid::{self, BONE_COUNT, BONES, CHAIN, PARENTS, bone},
};
use crate::{Quat, V3};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// How much of each of the compiler's passes a file's motion gets: 1 as tuned, 0 none.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Tuning {
    /// Upper arms and thighs rolled so that elbows and knees bend about their hinges
    /// ([`anatomy::hinges`], in every frame).
    pub anatomy: f32,
    /// The hips leading and the hands following ([`flow::Overlap`]).
    pub overlap: f32,
    /// Dragging, carrying on past a stop and settling ([`dynamics::inertia`]).
    pub inertia: f32,
    /// A held pose's weight brought back over what it stands on ([`dynamics::balance`]).
    pub balance: f32,
    /// Planted feet held in place ([`dynamics::plant`]).
    pub plant: f32,
    /// In the air: the centre of mass on its path, the angular momentum kept ([`dynamics::fly`]).
    pub flight: f32,
}

impl Default for Tuning {
    fn default() -> Tuning {
        Tuning { anatomy: 1.0, overlap: 1.0, inertia: 1.0, balance: 1.0, plant: 1.0, flight: 1.0 }
    }
}

impl Tuning {
    /// No pass at all: the keys as authored, joined by [`flow::Curve`] and nothing more.
    pub const NONE: Tuning =
        Tuning { anatomy: 0.0, overlap: 0.0, inertia: 0.0, balance: 0.0, plant: 0.0, flight: 0.0 };
}

/// Two wrists nearer than this hold one thing; further than [`GRIP_FAR`] they do not (metres on
/// the reference body, whose shoulders are narrower than most characters').
const GRIP_NEAR: f32 = 0.16;
const GRIP_FAR: f32 = 0.26;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyframeFile {
    pub name: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub looping: bool,
    #[serde(default = "fps")]
    pub fps: f32,
    #[serde(default)]
    pub events: BTreeMap<String, f32>,
    #[serde(default)]
    pub motion: Tuning,
    /// The weapon its keys `hold`, as it sits in the right fist.
    #[serde(default)]
    pub blade: Option<Blade>,
    /// Shapes of a hand of its own, by the names its keys call them (over the ones every file has).
    #[serde(default)]
    pub shapes: BTreeMap<String, Shape>,
    pub keys: Vec<KeyPose>,
}
fn fps() -> f32 {
    60.0
}

/// A weapon in the fist: how it sits in the canonical right hand (in the T-pose the palm faces
/// down, the thumb forward, the fingers out along −X), as the game that draws it seats it. A
/// second hand closes on the hilt behind the first, mirrored: palms facing each other across it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Blade {
    /// The middle of the right fist, from the hand's joint (metres, the hand's own frame).
    pub grip: [f32; 3],
    /// Which way the blade points out of the fist, and which way its edge faces (the hand's frame).
    pub point: [f32; 3],
    pub edge: [f32; 3],
    /// How far behind the right fist, along the hilt, the left fist closes on it (metres).
    #[serde(default = "apart")]
    pub apart: f32,
}
fn apart() -> f32 {
    0.09
}

/// Where a key holds the file's [`Blade`]: the middle of the right fist `at` a point (model
/// space, leg lengths), the blade pointing along `point` with its edge facing `edge` (model
/// space; left out, the fist is rolled round the hilt to where its wrist bends least). Both hands
/// hold it unless `hands` is 1 (the left arm is then the key's own). `bend` and `off_bend` say
/// which way the right and the left elbow point, as a [`Reach`]'s does.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hold {
    pub at: [f32; 3],
    pub point: [f32; 3],
    #[serde(default)]
    pub edge: Option<[f32; 3]>,
    #[serde(default = "both")]
    pub hands: u8,
    #[serde(default)]
    pub bend: Option<[f32; 3]>,
    #[serde(default)]
    pub off_bend: Option<[f32; 3]>,
}
fn both() -> u8 {
    2
}

/// How far either way a fist is rolled round the hilt in search of an easy wrist (radians), and
/// in how many steps.
const ROLL: f32 = 2.2;
const ROLLS: i32 = 36;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyPose {
    pub time: f32,
    #[serde(default)]
    pub easing: Easing,
    #[serde(default)]
    pub rotations: BTreeMap<String, [f32; 3]>,
    #[serde(default)]
    pub directions: BTreeMap<String, Direction>,
    #[serde(default)]
    pub root: [f32; 3],
    #[serde(default = "contacts")]
    pub contact: [bool; 2],
    /// Hands and feet put at points instead of aimed bone by bone: per `hand.l`, `hand.r`,
    /// `foot.l`, `foot.r`, where its wrist or ankle goes ([`Reach`]). The limb's two bones are
    /// solved to get it there; the hand or foot itself keeps the turn its own entry gives it.
    #[serde(default)]
    pub reach: BTreeMap<String, Reach>,
    /// Where the body's weight is between two feet placed with `reach`: 0 over the left ankle,
    /// 1 over the right, 0.5 midway. The hips are moved over the ground (the `root`'s x and z
    /// are then theirs to find, and must be left 0) until the centre of mass is there.
    #[serde(default)]
    pub weight: Option<f32>,
    /// A point the head looks at (model space, leg lengths), the neck sharing the turn.
    #[serde(default)]
    pub look: Option<[f32; 3]>,
    /// Where the file's [`Blade`] is held ([`Hold`]): the arms that hold it are solved.
    #[serde(default)]
    pub hold: Option<Hold>,
    /// What each hand's fingers and thumb do (`l`, `r`): a shape by name, in place of `rotations` of
    /// its `thumb` and `fingers`.
    #[serde(default)]
    pub hands: BTreeMap<String, String>,
}

/// Where a hand or a foot goes: its wrist or ankle `at` a point in model space (leg lengths; the
/// origin is the ground under the hips at rest, so a standing body's ankles are at y = 0.09, its
/// hips at 1.15, its shoulders at 1.68 and its eyes near 1.9), and optionally the direction its
/// elbow or knee points (`bend`, model space). Solved on the reference [`Body`]; a point out of
/// reach is reached towards.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reach {
    pub at: [f32; 3],
    #[serde(default)]
    pub bend: Option<[f32; 3]>,
}

/// The limbs `reach` solves: the name, its two bones and its end, and where its middle joint
/// points when nothing says (elbows down and back, knees ahead).
const LIMBS: [(&str, [usize; 3], [f32; 3]); 4] = [
    ("hand.l", [bone::UPPER_ARM_L, bone::FOREARM_L, bone::HAND_L], [0.3, -1.0, -0.5]),
    ("hand.r", [bone::UPPER_ARM_R, bone::FOREARM_R, bone::HAND_R], [-0.3, -1.0, -0.5]),
    ("foot.l", [bone::THIGH_L, bone::SHIN_L, bone::FOOT_L], [0.0, 0.0, 1.0]),
    ("foot.r", [bone::THIGH_R, bone::SHIN_R, bone::FOOT_R], [0.0, 0.0, 1.0]),
];
/// Of the turn towards what it looks at, the neck's share.
const NECK_SHARE: f32 = 0.4;
fn contacts() -> [bool; 2] {
    [true; 2]
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Direction {
    pub toward: [f32; 3],
    #[serde(default)]
    pub twist: f32,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Easing {
    Linear,
    #[default]
    Smooth,
    In,
    Out,
    Hold,
}
impl Easing {
    /// The eased share of a segment `t` (0..1) of the way through it, taken by itself.
    pub fn at(self, t: f32) -> f32 {
        match self {
            Self::Linear => t,
            Self::Smooth => t * t * (3.0 - 2.0 * t),
            Self::In => t * t,
            Self::Out => 1.0 - (1.0 - t) * (1.0 - t),
            Self::Hold => {
                if t >= 1.0 {
                    1.0
                } else {
                    0.0
                }
            }
        }
    }
}
impl KeyframeFile {
    pub fn parse(text: &str) -> Result<Self, String> {
        serde_json::from_str(text).map_err(|e| e.to_string())
    }
    pub fn compile(&self) -> Result<ClipFile, String> {
        Ok(self.track()?.file(&self.name, &self.note))
    }

    /// The motion, compiled as the file's own [`Tuning`] says.
    pub fn track(&self) -> Result<Track, String> {
        self.track_as(&self.motion)
    }

    /// The motion with the compiler's passes scaled by `tuning` instead of the file's own.
    pub fn track_as(&self, tuning: &Tuning) -> Result<Track, String> {
        let fail = |why| format!("keyframes `{}`: {why}", self.name);
        if !self.fps.is_finite() || !(1.0..=240.0).contains(&self.fps) {
            return Err(fail("fps must be 1..240"));
        }
        if self.keys.len() < 2
            || self.keys[0].time != 0.0
            || self.keys.iter().any(|k| !k.time.is_finite())
            || self.keys.windows(2).any(|w| w[1].time <= w[0].time)
        {
            return Err(fail("need increasing key times starting at zero"));
        }
        let duration = self.keys.last().unwrap().time;
        if duration > 60.0 {
            return Err(fail("duration exceeds 60 seconds"));
        }
        if self.events.values().any(|t| !t.is_finite() || *t < 0.0 || *t > duration) {
            return Err(fail("event outside clip"));
        }
        let tuned = [tuning.anatomy, tuning.overlap, tuning.inertia, tuning.balance, tuning.plant, tuning.flight];
        if tuned.iter().any(|v| !v.is_finite() || !(0.0..=2.0).contains(v)) {
            return Err(fail("`motion` values must be 0..2"));
        }
        let body = Body::standard();
        if let Some((name, _)) = self.shapes.iter().find(|(_, shape)| !shape.valid()) {
            return Err(fail(format!("shape `{name}`: non-finite number").as_str()));
        }
        let pose = |k: &KeyPose| {
            let mut pose = k.sample(&body, self.blade.as_ref())?;
            k.shape_hands(&self.shapes, &mut pose)?;
            Ok(pose)
        };
        let poses = self.keys.iter().map(pose).collect::<Result<Vec<_>, String>>()?;
        if self.looping {
            let (a, b) = (&poses[0], poses.last().unwrap());
            if (a.root - b.root).length() > 1e-4
                || a.contact != b.contact
                || a.rotations.iter().zip(&b.rotations).any(|(a, b)| a.dot(*b).abs() < 0.9999)
            {
                return Err(fail("loop endpoints must match"));
            }
        }
        let keys = self.keys.iter().zip(poses).map(|(k, pose)| Key { time: k.time, easing: k.easing, pose }).collect();
        let curve = Curve::through(keys, self.looping);
        let intervals = (duration * self.fps).ceil().max(1.0) as usize;
        let fps = intervals as f32 / duration;
        let count = intervals + usize::from(!self.looping);
        let time = |f: usize| f as f32 / fps;
        // The motion as authored, on time: what the passes are measured against.
        let plain = Track {
            fps,
            looping: self.looping,
            frames: (0..count).map(|f| curve.at(time(f))).collect(),
            events: self.events.clone(),
        };
        let posed: Vec<_> = plain.frames.iter().map(|s| body.pose(s)).collect();
        let grip: Vec<f32> = posed
            .iter()
            .map(|p| {
                let apart = (p.joints[bone::HAND_L] - p.joints[bone::HAND_R]).length() * body.leg;
                1.0 - integra_math::ease::smoothstep(GRIP_NEAR, GRIP_FAR, apart)
            })
            .collect();
        let anchors = if self.looping {
            Vec::new()
        } else {
            flow::anchors(duration, self.events.iter().map(|(name, t)| (name.as_str(), *t)))
        };
        let overlap = Overlap { curve: &curve, anchors: &anchors, strength: tuning.overlap };
        let mut frames: Vec<Sample> = (0..count).map(|f| overlap.at(time(f), grip[f])).collect();
        let met: Vec<f32> = anchors.iter().map(|a| a.0).collect();
        dynamics::inertia(&mut frames, fps, self.looping, &met, &grip, tuning.inertia);
        self.regrip(&body, &curve, &mut frames, fps);
        // Bones that each took their own curve, lagged and overshot no longer bend on their hinges.
        anatomy::hinges(&body, &mut frames, self.looping, tuning.anatomy);
        let air = body.airborne(&plain, &posed);
        dynamics::balance(&mut frames, &body, &plain.frames, &air, fps, self.looping, tuning.balance);
        if tuning.plant > 0.0 {
            dynamics::plant(&mut frames, &body, &plants(&curve, &body, &posed, fps, tuning.plant));
        }
        let hops = !self.events.contains_key("takeoff");
        dynamics::fly(&mut frames, &body, &air, fps, self.looping, hops, tuning.flight);
        Ok(Track { frames, ..plain })
    }
    pub fn clip(&self) -> Result<Clip, String> {
        Clip::from_file(&self.compile()?)
    }

    /// Between keys that hold the file's blade in both hands, close the left fist on the hilt
    /// again in every frame: each arm took its own curve from key to key (and lagged, and carried
    /// on), so the hilt the right hand carries is no longer where the left hand went. The right
    /// hand, and with it the blade, stays as it is; the left elbow keeps pointing where it did.
    fn regrip(&self, body: &Body, curve: &Curve, frames: &mut [Sample], fps: f32) {
        let Some(blade) = &self.blade else { return };
        let both = |k: usize| self.keys[k].hold.as_ref().is_some_and(|h| h.hands == 2);
        for (f, s) in frames.iter_mut().enumerate() {
            let (k, u) = curve.segment(f as f32 / fps);
            let weight = match (both(k), both(k + 1)) {
                (true, true) => 1.0,
                (true, false) => 1.0 - integra_math::ease::smoothstep(0.0, 1.0, u),
                (false, true) => integra_math::ease::smoothstep(0.0, 1.0, u),
                (false, false) => continue,
            };
            let posed = body.pose(s);
            let bend = posed.joints[bone::FOREARM_L] - posed.joints[bone::UPPER_ARM_L];
            let (fist, point, edge) = blade.hilt(body, s);
            let mut held = s.clone();
            grasp(body, &mut held, true, blade, fist - point * (blade.apart / body.leg), point, edge, bend, ROLL);
            for b in [bone::UPPER_ARM_L, bone::FOREARM_L, bone::HAND_L] {
                s.rotations[b] = s.rotations[b].nlerp(held.rotations[b], weight);
            }
        }
    }
}

impl Blade {
    /// The blade as the right hand of `s` holds it: the middle of the fist (leg lengths), where
    /// the blade points and where its edge faces, square to that.
    pub fn hilt(&self, body: &Body, s: &Sample) -> (V3, V3, V3) {
        let posed = body.pose(s);
        let turn = posed.globals[bone::HAND_R];
        let point = turn.rotate(V3::from(self.point)).normalize();
        let edge = turn.rotate(V3::from(self.edge));
        let fist = posed.joints[bone::HAND_R] + turn.rotate(V3::from(self.grip)) * (1.0 / body.leg);
        (fist, point, (edge - point * edge.dot(point)).normalize())
    }
}

/// Where each frame's planted feet are held: between two keys that both mark a foot in contact,
/// its ankle on the straight line from the one key's place to the other's (the same place: it
/// does not move), turned as the on-time motion (`posed`, at `fps`) turns it.
fn plants(curve: &Curve, body: &Body, posed: &[super::body::Posed], fps: f32, strength: f32) -> Vec<[Option<Plant>; 2]> {
    let feet = [bone::FOOT_L, bone::FOOT_R];
    let keyed: Vec<[V3; 2]> = curve.keys().iter().map(|k| feet.map(|foot| body.pose(&k.pose).joints[foot])).collect();
    let n = posed.len();
    let mut held: Vec<[Option<Plant>; 2]> = (0..n)
        .map(|f| {
            let (k, s) = curve.segment(f as f32 / fps);
            let (a, b) = (&curve.keys()[k], &curve.keys()[k + 1]);
            std::array::from_fn(|foot| {
                let planted = a.pose.contact[foot] >= 0.5 && b.pose.contact[foot] >= 0.5 && b.easing != Easing::Hold;
                let u = integra_math::ease::smoothstep(0.0, 1.0, s);
                let ankle = if planted { keyed[k][foot].lerp(keyed[k + 1][foot], u) } else { posed[f].joints[feet[foot]] };
                let weight = if planted { 1.0 } else { 0.0 };
                Some(Plant { ankle, rotation: posed[f].globals[feet[foot]], weight })
            })
        })
        .collect();
    // Take hold and let go over a frame either side, so a foot is never snatched.
    let raw: Vec<[f32; 2]> = held.iter().map(|h| h.map(|p| p.map_or(0.0, |p| p.weight))).collect();
    let at = |f: isize| {
        let f = if curve.looping() { f.rem_euclid(n as isize) } else { f.clamp(0, n as isize - 1) };
        raw[f as usize]
    };
    for (f, feet) in held.iter_mut().enumerate() {
        for (foot, hold) in feet.iter_mut().enumerate() {
            let f = f as isize;
            let weight = (at(f - 1)[foot] + 2.0 * at(f)[foot] + at(f + 1)[foot]) * 0.25 * strength.min(1.0);
            *hold = hold.filter(|_| weight > 0.0).map(|p| Plant { weight, ..p });
        }
    }
    held
}

impl KeyPose {
    /// The key as a pose on `body`, holding `blade` if it holds one.
    fn sample(&self, body: &Body, blade: Option<&Blade>) -> Result<Sample, String> {
        let mut s = Sample {
            root: self.root.into(),
            contact: self.contact.map(|v| if v { 1.0 } else { 0.0 }),
            ..Sample::default()
        };
        if self.root.iter().any(|v| !v.is_finite()) {
            return Err("non-finite root".into());
        }
        for (name, angles) in &self.rotations {
            let i = humanoid::index(name).ok_or_else(|| format!("unknown bone `{name}`"))?;
            if angles.iter().any(|v| !v.is_finite()) {
                return Err(format!("{name}: non-finite angle"));
            }
            s.rotations[i] = euler(*angles);
        }
        for name in self.directions.keys() {
            if humanoid::index(name).is_none() {
                return Err(format!("unknown bone `{name}`"));
            }
            if self.rotations.contains_key(name) {
                return Err(format!("{name}: both rotation and direction"));
            }
        }
        let mut globals = [Quat::IDENTITY; BONE_COUNT];
        for i in 0..BONE_COUNT {
            let parent = PARENTS[i].map_or(Quat::IDENTITY, |p| globals[p]);
            if let Some(d) = self.directions.get(BONES[i]) {
                let toward = V3::from(d.toward);
                if d.toward.iter().any(|v| !v.is_finite()) || toward.length() < 1e-4 || !d.twist.is_finite() {
                    return Err(format!("{}: invalid direction", BONES[i]));
                }
                let axis = CHAIN[i]
                    .map(|(_, d)| V3::from(d).normalize())
                    .ok_or_else(|| format!("{}: no aim axis", BONES[i]))?;
                globals[i] = Quat::from_rotation_arc(axis, toward) * Quat::from_axis_angle(axis, d.twist.to_radians());
                s.rotations[i] = parent.conjugate() * globals[i];
            } else {
                globals[i] = parent * s.rotations[i];
            }
        }
        self.intend(body, blade, &mut s)?;
        Ok(s)
    }

    /// The shapes its hands take ([`KeyPose::hands`]), of the file's `own` or every file's, onto `s`.
    fn shape_hands(&self, own: &BTreeMap<String, Shape>, s: &mut Sample) -> Result<(), String> {
        for (side, name) in &self.hands {
            let (hand, [thumb, fingers], mirrored) = match side.as_str() {
                "l" => (0, [bone::THUMB_L, bone::FINGERS_L], 1.0),
                "r" => (1, [bone::THUMB_R, bone::FINGERS_R], -1.0),
                _ => return Err(format!("hands: `{side}` is neither `l` nor `r`")),
            };
            let shape = own.get(name).or_else(|| Shape::named(name));
            let shape = shape.ok_or_else(|| format!("hands: no shape `{name}`"))?;
            s.hands[hand] = shape.hand();
            if [thumb, fingers].iter().any(|b| self.rotations.contains_key(BONES[*b])) {
                return Err(format!("hands: `{side}` both shaped (`{name}`) and turned by `rotations`"));
            }
            let turn = shape.thumb_turn();
            s.rotations[thumb] = Quat { y: turn.y * mirrored, z: turn.z * mirrored, ..turn };
            s.rotations[fingers] = Quat::from_axis_angle(V3::Z, -mirrored * shape.curl());
        }
        Ok(())
    }

    /// What the key says by intent (`reach`, `hold`, `weight`, `look`), solved onto `s`.
    fn intend(&self, body: &Body, blade: Option<&Blade>, s: &mut Sample) -> Result<(), String> {
        let held = match (&self.hold, blade) {
            (None, _) => None,
            (Some(_), None) => return Err("`hold` needs the file's `blade`".into()),
            (Some(hold), Some(blade)) => {
                let given = hold.at.iter().chain(&hold.point).chain(hold.edge.iter().flatten());
                let given = given.chain(hold.bend.iter().flatten()).chain(hold.off_bend.iter().flatten());
                let short = |v: Option<[f32; 3]>| v.is_some_and(|v| V3::from(v).length() < 1e-4);
                if given.clone().any(|v| !v.is_finite())
                    || short(Some(hold.point))
                    || short(hold.edge)
                    || short(hold.bend)
                    || short(hold.off_bend)
                    || !(1..=2).contains(&hold.hands)
                {
                    return Err("`hold`: invalid point, direction or hands".into());
                }
                let arms: &[&str] = if hold.hands == 2 { &["hand.r", "hand.l"] } else { &["hand.r"] };
                for hand in arms {
                    let (_, bones, _) = LIMBS.iter().find(|l| l.0 == *hand).unwrap();
                    let said = |b: &usize| self.rotations.contains_key(BONES[*b]) || self.directions.contains_key(BONES[*b]);
                    if self.reach.contains_key(*hand) || bones.iter().any(said) {
                        return Err(format!("{hand}: both holding the blade and posed"));
                    }
                }
                Some((hold, blade))
            }
        };
        let mut limbs = Vec::new();
        for (name, reach) in &self.reach {
            let (_, bones, bend) = LIMBS.iter().find(|l| l.0 == name).ok_or_else(|| format!("reach `{name}`: not a hand or a foot"))?;
            let given = reach.at.iter().chain(reach.bend.iter().flatten());
            if given.clone().any(|v| !v.is_finite()) || reach.bend.is_some_and(|b| V3::from(b).length() < 1e-4) {
                return Err(format!("reach `{name}`: invalid point"));
            }
            if let Some(b) = bones[..2].iter().find(|b| self.rotations.contains_key(BONES[**b]) || self.directions.contains_key(BONES[**b])) {
                return Err(format!("{}: both reached for and aimed", BONES[*b]));
            }
            limbs.push((*bones, V3::from(reach.at), V3::from(reach.bend.unwrap_or(*bend))));
        }
        let solve = |s: &mut Sample| {
            for (bones, at, bend) in &limbs {
                reach(body, s, *bones, *at, *bend);
            }
            if let Some((hold, blade)) = held {
                let (point, bend) = (V3::from(hold.point).normalize(), V3::from(hold.bend.unwrap_or(LIMBS[1].2)));
                let off_bend = V3::from(hold.off_bend.unwrap_or(LIMBS[0].2));
                // Both fists closed on it with its edge facing `edge`: how far the wrists bend.
                let close = |s: &mut Sample, edge: V3| {
                    let right = grasp(body, s, false, blade, V3::from(hold.at), point, edge, bend, 0.0);
                    if hold.hands < 2 {
                        return right;
                    }
                    let (fist, point, edge) = blade.hilt(body, s);
                    right + grasp(body, s, true, blade, fist - point * (blade.apart / body.leg), point, edge, off_bend, ROLL)
                };
                let edge = hold.edge.map(V3::from).unwrap_or_else(|| {
                    // No edge said: the blade rolled to where the wrists that hold it bend least.
                    let across = point.cross(if point.y.abs() < 0.9 { V3::Y } else { V3::Z }).normalize();
                    let rolled = |by: f32| Quat::from_axis_angle(point, by).rotate(across);
                    rolled(easiest(std::f32::consts::PI, 0.0, |by| close(&mut s.clone(), rolled(by))))
                });
                close(s, edge);
            }
        };
        solve(s);
        if let Some(weight) = self.weight {
            let feet = ["foot.l", "foot.r"].map(|foot| self.reach.get(foot).map(|r| V3::from(r.at)));
            let [Some(left), Some(right)] = feet else { return Err("`weight` needs both feet placed with `reach`".into()) };
            if !(0.0..=1.0).contains(&weight) || self.root[0] != 0.0 || self.root[2] != 0.0 {
                return Err("`weight` is 0..1 and finds the root's x and z itself: leave them 0".into());
            }
            let over = left.lerp(right, weight);
            for _ in 0..6 {
                let com = body.pose(s).com;
                s.root += V3::new(over.x - com.x, 0.0, over.z - com.z);
                solve(s);
            }
        }
        if let Some(at) = self.look {
            let at = V3::from(at);
            if !(at.x.is_finite() && at.y.is_finite() && at.z.is_finite()) {
                return Err("`look`: invalid point".into());
            }
            for (b, share) in [(bone::NECK, NECK_SHARE), (bone::HEAD, 1.0)] {
                let posed = body.pose(s);
                // The eyes sit above and ahead of the head's joint; aim from there.
                let eyes = posed.joints[bone::HEAD] + posed.globals[bone::HEAD].rotate(body.centre[bone::HEAD]);
                let turn = Quat::from_rotation_arc(posed.globals[bone::HEAD].rotate(V3::Z), (at - eyes).normalize_or(V3::Z));
                let parent = PARENTS[b].map_or(Quat::IDENTITY, |p| posed.globals[p]);
                s.rotations[b] = (parent.conjugate() * turn.scale(share) * posed.globals[b]).normalize();
            }
        }
        Ok(())
    }
}

/// Local [pitch X, yaw Y, roll Z] in degrees, applied X then Y then Z.
fn euler(degrees: [f32; 3]) -> Quat {
    let [x, y, z] = degrees.map(f32::to_radians);
    Quat::from_axis_angle(V3::Z, z) * Quat::from_axis_angle(V3::Y, y) * Quat::from_axis_angle(V3::X, x)
}

/// Solve a limb of `s` (its upper bone, lower bone and end) so its end's joint is `at`, its
/// middle joint pointing along `bend`; the end keeps its model-space rotation.
fn reach(body: &Body, s: &mut Sample, [upper, lower, end]: [usize; 3], at: V3, bend: V3) {
    let posed = body.pose(s);
    let (a, b, c) = (posed.joints[upper], posed.joints[lower], posed.joints[end]);
    let (turn_upper, turn_lower) = super::ik::two_bone(a, b, c, at, bend);
    let (mut up, mut low) = (turn_upper * posed.globals[upper], turn_lower * posed.globals[lower]);
    // Swing the middle joint round the line from the limb's root to its end until it points
    // along `bend`.
    let knee = a + up.rotate(body.offsets[lower]);
    let tip = knee + low.rotate(body.offsets[end]);
    let line = (tip - a).normalize();
    let across = |v: V3| v - line * v.dot(line);
    let (now, want) = (across(knee - a), across(bend));
    if line.length() > 0.5 && now.length() > 1e-4 && want.length() > 1e-4 {
        let swing = Quat::from_axis_angle(line, now.cross(want).dot(line).atan2(now.dot(want)));
        (up, low) = (swing * up, swing * low);
    }
    let parent = PARENTS[upper].map_or(Quat::IDENTITY, |p| posed.globals[p]);
    s.rotations[upper] = (parent.conjugate() * up).normalize();
    s.rotations[lower] = (up.conjugate() * low).normalize();
    s.rotations[end] = (low.conjugate() * posed.globals[end]).normalize();
}

/// Close a hand of `s` (the right, or the `left`, whose seat is the right's mirrored) on `blade`:
/// the middle of its fist at `fist`, the blade pointing along `point` (unit) with its edge facing
/// `edge`, the elbow pointing along `bend`. The fist is rolled round the hilt, up to `roll`
/// radians either way from where `edge` puts it, to where its wrist bends least (a second hand's
/// roll is its own, the edge being the first's). Returns how far the wrist then bends, radians.
#[allow(clippy::too_many_arguments)]
fn grasp(body: &Body, s: &mut Sample, left: bool, blade: &Blade, fist: V3, point: V3, edge: V3, bend: V3, roll: f32) -> f32 {
    let side = |v: [f32; 3]| if left { V3::from(v).mirror_x() } else { V3::from(v) };
    let (grip, seat_point, seat_edge) = (side(blade.grip) * (1.0 / body.leg), side(blade.point).normalize(), side(blade.edge));
    let square = |v: V3, to: V3| (v - to * v.dot(to)).normalize_or(V3::Y);
    // The hand's turn with the blade along `point`, then rolled about it until the edge faces `edge`.
    let aimed = Quat::from_rotation_arc(seat_point, point);
    let (from, to) = (square(aimed.rotate(seat_edge), point), square(edge, point));
    let turned = Quat::from_axis_angle(point, from.cross(to).dot(point).atan2(from.dot(to))) * aimed;
    let (limb, along) = if left { (LIMBS[0].1, V3::X) } else { (LIMBS[1].1, V3::new(-1.0, 0.0, 0.0)) };
    let [_, lower, hand] = limb;
    // The hand turned so, its wrist where that puts it, the arm solved to it: how far the wrist bends.
    let place = |s: &mut Sample, by: f32| {
        let turn = Quat::from_axis_angle(point, by) * turned;
        let parent = body.pose(s).globals[lower];
        s.rotations[hand] = (parent.conjugate() * turn).normalize();
        reach(body, s, limb, fist - turn.rotate(grip), bend);
        let posed = body.pose(s);
        let forearm = (posed.joints[hand] - posed.joints[lower]).normalize();
        forearm.dot(posed.globals[hand].rotate(along)).clamp(-1.0, 1.0).acos()
    };
    let by = if roll > 0.0 { easiest(roll, 0.02, |by| place(&mut s.clone(), by)) } else { 0.0 };
    place(s, by)
}

/// The roll within `span` radians either way that `cost` likes best, a roll of `by` costing
/// `near` times `by` more (of two as good, the smaller): the best of [`ROLLS`] steps each way,
/// then the bottom of that dip, so that it moves smoothly from frame to frame.
fn easiest(span: f32, near: f32, cost: impl Fn(f32) -> f32) -> f32 {
    let cost = |by: f32| cost(by) + near * by.abs();
    let step = span / ROLLS as f32;
    let coarse = (-ROLLS..=ROLLS).map(|i| step * i as f32).map(|by| (by, cost(by)));
    let best = coarse.min_by(|a, b| a.1.total_cmp(&b.1)).unwrap().0;
    let (mut low, mut high) = ((best - step).max(-span), (best + step).min(span));
    for _ in 0..12 {
        let (a, b) = (low + (high - low) / 3.0, high - (high - low) / 3.0);
        if cost(a) < cost(b) { high = b } else { low = a }
    }
    0.5 * (low + high)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anim::hands::Hand;

    fn file(json: &str) -> KeyframeFile {
        KeyframeFile::parse(json).unwrap()
    }

    #[test]
    fn a_pose_said_by_intent_puts_hands_feet_weight_and_gaze_where_it_says() {
        let body = Body::standard();
        let pose = r#"{ "time": 0, "root": [0, -0.2, 0], "weight": 0.2, "look": [0.9, 1.5, 2.0],
            "reach": { "foot.l": { "at": [0.22, 0.093, 0.25] }, "foot.r": { "at": [-0.2, 0.093, -0.3] },
                       "hand.r": { "at": [-0.15, 1.5, 0.55], "bend": [-1, -0.3, 0] }, "hand.l": { "at": [0.3, 1.3, 0.3] } } }"#;
        let key: KeyPose = serde_json::from_str(pose).unwrap();
        let s = key.sample(&body, None).unwrap();
        let p = body.pose(&s);
        for (joint, at) in [(bone::FOOT_L, [0.22, 0.093, 0.25]), (bone::FOOT_R, [-0.2, 0.093, -0.3]), (bone::HAND_R, [-0.15, 1.5, 0.55]), (bone::HAND_L, [0.3, 1.3, 0.3])] {
            assert!((p.joints[joint] - V3::from(at)).length() < 5e-3, "{}: {:?}", BONES[joint], p.joints[joint]);
        }
        // A fifth of the way from the left ankle to the right, and the hips still at their height.
        assert!((p.com.x - 0.136).abs() < 5e-3 && (p.com.z - 0.14).abs() < 5e-3, "{:?}", p.com);
        assert!((s.root.y + 0.2).abs() < 1e-6);
        // The right elbow points out to the right, the knees ahead of the line from hip to ankle.
        assert!(p.joints[bone::FOREARM_R].x < p.joints[bone::UPPER_ARM_R].x.min(p.joints[bone::HAND_R].x) - 0.05);
        assert!(p.joints[bone::SHIN_L].z > 0.5 * (p.joints[bone::THIGH_L].z + p.joints[bone::FOOT_L].z));
        let eyes = p.joints[bone::HEAD] + p.globals[bone::HEAD].rotate(body.centre[bone::HEAD]);
        let gaze = p.globals[bone::HEAD].rotate(V3::Z);
        assert!(gaze.dot((V3::new(0.9, 1.5, 2.0) - eyes).normalize()) > 0.999, "{gaze:?}");
        assert!(s.rotations[bone::NECK].angle() > 0.05, "the neck shares the turn");
        // What cannot be meant is refused.
        let refused = |json: &str| serde_json::from_str::<KeyPose>(json).unwrap().sample(&body, None).unwrap_err();
        assert!(refused(r#"{ "time": 0, "reach": { "knee.l": { "at": [0, 0, 0] } } }"#).contains("not a hand or a foot"));
        assert!(refused(r#"{ "time": 0, "weight": 0.5 }"#).contains("both feet"));
        let both = r#"{ "time": 0, "reach": { "hand.l": { "at": [0.3, 1.3, 0.3] } }, "directions": { "forearm.l": { "toward": [0, 1, 0] } } }"#;
        assert!(refused(both).contains("both reached for and aimed"));
    }

    #[test]
    fn a_key_shapes_its_hands_by_name_and_the_clip_keeps_their_fingers() {
        let json = r#"{ "name": "seal", "events": { "key": 0.2 },
            "shapes": { "pinch": { "knuckles": [40, 20, 20, 20], "curls": [50, 30, 30, 30], "thumb": [30, 5, -20, 10, 20] } },
            "keys": [
            { "time": 0 },
            { "time": 0.2, "hands": { "r": "seal", "l": "pinch" } },
            { "time": 0.4, "hands": { "r": "seal" } } ] }"#;
        let compiled = file(json).compile().unwrap();
        let read = Clip::parse(&compiled.to_json()).unwrap();
        for clip in [Clip::from_file(&compiled).unwrap(), read] {
            let at = |time: f32| {
                let mut s = Sample::default();
                clip.sample(time, &mut s);
                s
            };
            assert_eq!(at(0.0).hands, [Hand::default(); 2], "a key that says nothing leaves them to the curl");
            let (said, seal) = (at(0.2), Shape::named("seal").unwrap());
            assert!((said.hands[1].curls[3] - seal.hand().curls[3]).abs() < 1e-3 && said.hands[1].said > 0.999);
            let own = said.hands[0].knuckles[0];
            assert!((own - 40f32.to_radians()).abs() < 1e-3, "its own shape: {own}");
            // A body with one bone for a thumb has it turned as the shapes say, mirrored.
            let z = |s: &Sample, thumb: usize| s.rotations[thumb].to_scaled_axis().z.signum();
            assert_eq!((z(&said, bone::THUMB_L), z(&said, bone::THUMB_R)), (-1.0, 1.0));
            // On the way there no finger passes the shape it closes to.
            for frame in 0..=12 {
                let hand = at(frame as f32 / 60.0).hands[1];
                assert!((-1e-3..=seal.hand().curls[3] + 1e-3).contains(&hand.curls[3]), "{hand:?}");
            }
        }
        let refused = |hands: &str| file(&json.replace(r#""r": "seal", "l": "pinch""#, hands)).track().unwrap_err();
        assert!(refused(r#""r": "claw""#).contains("no shape `claw`"));
        assert!(refused(r#""right": "seal""#).contains("neither `l` nor `r`"));
        let twice = json.replace(r#""l": "pinch" }"#, r#""l": "pinch" }, "rotations": { "thumb.r": [10, 0, 0] }"#);
        assert!(file(&twice).track().unwrap_err().contains("both shaped"));
    }

    #[test]
    fn a_blade_held_by_intent_is_where_its_keys_say_with_both_fists_on_its_hilt() {
        let body = Body::standard();
        let json = r#"{ "name": "cut", "events": { "key": 0.2 },
            "blade": { "grip": [-0.076, -0.03, 0], "point": [-0.34, 0, 0.94], "edge": [-1, 0, 0] },
            "keys": [
            { "time": 0, "rotations": { "hips": [0, -40, 0] }, "hold": { "at": [-0.45, 1.25, 0.1], "point": [-0.6, 0.1, -0.8] } },
            { "time": 0.2, "easing": "in", "rotations": { "hips": [0, 30, 0] },
              "hold": { "at": [0.15, 1.35, 0.7], "point": [0.2, 0, 1], "edge": [1, 0, 0] } },
            { "time": 0.5, "rotations": { "hips": [0, 45, 0] }, "hold": { "at": [0.4, 1.5, 0.3], "point": [0.4, 0.6, -0.7] } } ] }"#;
        let file = file(json);
        let blade = file.blade.clone().unwrap();
        let track = file.track().unwrap();
        // Where the first key says, exactly; at the contact too, but for the trunk turning through.
        let (fist, point, _) = blade.hilt(&body, &track.frames[0]);
        assert!((fist - V3::new(-0.45, 1.25, 0.1)).length() < 5e-3, "{fist:?}");
        assert!(point.dot(V3::new(-0.6, 0.1, -0.8).normalize()) > 0.9999, "{point:?}");
        let (fist, point, edge) = blade.hilt(&body, &track.frames[12]);
        assert!((fist - V3::new(0.15, 1.35, 0.7)).length() < 0.1, "{fist:?}");
        assert!(point.dot(V3::new(0.2, 0.0, 1.0).normalize()) > 0.99 && edge.x > 0.98, "{point:?} {edge:?}");
        // In every frame the left fist is on the hilt behind the right, though each arm took its
        // own curve from key to key; simply joined, the keys tear the hold apart between them.
        let off = |s: &Sample| {
            let p = body.pose(s);
            let (fist, point, _) = blade.hilt(&body, s);
            let seat = V3::from(blade.grip).mirror_x() * (1.0 / body.leg);
            let left = p.joints[bone::HAND_L] + p.globals[bone::HAND_L].rotate(seat);
            (left - (fist - point * (blade.apart / body.leg))).length() * body.leg
        };
        let worst = |frames: &[Sample]| frames.iter().map(off).fold(0.0, f32::max);
        assert!(worst(&track.frames) < 0.01, "{} m off the hilt", worst(&track.frames));
        let key = |k: &KeyPose| Key { time: k.time, easing: k.easing, pose: k.sample(&body, file.blade.as_ref()).unwrap() };
        let keys = file.keys.iter().map(key).collect();
        let curve = Curve::through(keys, false);
        let joined: Vec<Sample> = (0..=30).map(|f| curve.at(f as f32 / 60.0)).collect();
        assert!(worst(&joined) > 0.03, "only {} m", worst(&joined));
        // No edge said: the blade is rolled to where the wrists bend least, and they bend little.
        let wrist = |s: &Sample, hand: usize, forearm: usize, along: V3| {
            let p = body.pose(s);
            (p.joints[hand] - p.joints[forearm]).normalize().dot(p.globals[hand].rotate(along)).clamp(-1.0, 1.0).acos()
        };
        let first = &track.frames[0];
        assert!(wrist(first, bone::HAND_R, bone::FOREARM_R, V3::new(-1.0, 0.0, 0.0)) < 1.0);
        assert!(wrist(first, bone::HAND_L, bone::FOREARM_L, V3::X) < 1.0);
        // What cannot be meant is refused.
        let refused = |json: &str, blade: Option<&Blade>| serde_json::from_str::<KeyPose>(json).unwrap().sample(&body, blade).unwrap_err();
        let held = r#"{ "time": 0, "hold": { "at": [0, 1.3, 0.5], "point": [0, 1, 0] } }"#;
        assert!(refused(held, None).contains("needs the file's `blade`"));
        let twice = r#"{ "time": 0, "hold": { "at": [0, 1.3, 0.5], "point": [0, 1, 0] }, "reach": { "hand.l": { "at": [0.3, 1.3, 0.3] } } }"#;
        assert!(refused(twice, Some(&blade)).contains("both holding the blade and posed"));
        let one = twice.replace(r#""point": [0, 1, 0]"#, r#""point": [0, 1, 0], "hands": 1"#);
        assert!(serde_json::from_str::<KeyPose>(&one).unwrap().sample(&body, Some(&blade)).is_ok());
    }

    #[test]
    fn a_compiled_motion_meets_its_keys_where_it_must_and_no_longer_moves_as_one() {
        let json = r#"{ "name": "swat", "events": { "key": 0.2 }, "keys": [
            { "time": 0 },
            { "time": 0.2, "easing": "in", "rotations": { "hips": [0, -50, 0], "chest": [0, -30, 0], "upper_arm.r": [0, 70, 0], "forearm.r": [0, 40, 0] } },
            { "time": 0.5, "rotations": { "hips": [0, -20, 0], "chest": [0, -10, 0], "upper_arm.r": [0, 20, 0] } },
            { "time": 0.8 } ] }"#;
        let file = file(json);
        // The keys as posed (their limbs on their hinges) and simply joined, against all of it.
        let posed = Tuning { anatomy: 1.0, ..Tuning::NONE };
        let (plain, moved) = (file.track_as(&posed).unwrap(), file.track().unwrap());
        assert_eq!(plain.frames.len(), 49);
        // The ends are the authored poses exactly; at the contact the arm is on its pose and the
        // hips have already turned through it.
        assert_eq!(moved.frames[0], plain.frames[0]);
        assert_eq!(moved.frames[48].rotations, plain.frames[48].rotations);
        let aim = |s: &Sample, b: usize| s.globals()[b].rotate(V3::X);
        let (at_contact, authored) = (&moved.frames[12], &plain.frames[12]);
        assert!(aim(at_contact, bone::FOREARM_R).dot(aim(authored, bone::FOREARM_R)) > 0.9999);
        let turned = |s: &Sample| s.rotations[bone::HIPS].to_scaled_axis().y;
        assert!(turned(at_contact) > turned(authored) + 1e-3, "{} against {}", turned(at_contact), turned(authored));
        // Half way into the blow the hips are ahead of the authored time and the forearm behind.
        let (mid, on_time) = (&moved.frames[8], &plain.frames[8]);
        assert!(turned(mid) < turned(on_time) - 0.01, "the hips lead: {} against {}", turned(mid), turned(on_time));
        let swung = |s: &Sample| aim(s, bone::FOREARM_R).z;
        assert!(swung(mid) > swung(on_time) + 0.01, "the forearm lags: {} against {}", swung(mid), swung(on_time));
        // The critic hears the difference.
        let body = Body::standard();
        let unison = |t: &Track| super::super::critic::critique(t, &body).measures.unison.unwrap();
        assert!(unison(&moved) < unison(&plain) - 0.05, "{} against {}", unison(&moved), unison(&plain));
        // A file may turn a pass off, and a value out of range is refused.
        let off = json.replace(r#""events""#, r#""motion": { "anatomy": 0, "overlap": 0, "inertia": 0, "balance": 0, "plant": 0, "flight": 0 }, "events""#);
        let untouched = file.track_as(&Tuning::NONE).unwrap();
        assert_eq!(KeyframeFile::parse(&off).unwrap().track().unwrap().frames[8].rotations, untouched.frames[8].rotations);
        assert_eq!(untouched.frames[0], Sample::default(), "with every pass off a key is as written");
        assert!(KeyframeFile::parse(&json.replace(r#""events""#, r#""motion": { "flight": 3 }, "events""#)).unwrap().track().is_err());
    }
}
