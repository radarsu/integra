//! Ragdolls: a body gone limp over any skeleton, falling, tumbling and settling on the ground.
//!
//! A body felled for good (no getting up, nothing after it but its going) is the one place a full
//! simulation is worth it: thrown by the blow that felled it, it flies limp, its limbs trailing,
//! lands, tumbles and comes to rest over the ground the way a heavy thing does, and none of that
//! can be authored for every way it might go down. Any rig the engine poses can be one: a
//! [`RagdollSpec`] (data) names the bones that are bodies, how big each is and how its joint
//! bends, and [`Ragdoll::bind`] binds it to a skeleton once.
//!
//! **Bodies.** Each bone named is a rigid body: a capsule from its joint to its end (the joint of
//! the bone it names as its `end`, or of its first child, or a `tip` point; none: a ball) of its
//! `radius`, weighing what a capsule of water that size weighs unless its `mass` says otherwise.
//! A bone that is no body (a shoulder blade, a twist bone, a jaw, the fingers) keeps the turn it had
//! from its parent as the ragdoll began, carried along by the nearest body above it. The bodies
//! form one tree: each but the first hangs from the nearest body above it, by its joint.
//!
//! **Joints**, from the turn of a body's bone from its parent's (its local rotation in the
//! skeleton: identity in the rest pose, so every limit is measured from the rest pose):
//!
//! - **a ball** (the default): its bone's direction within `cone` degrees of where it points at
//!   rest (or of `centre`, a direction at rest: a thigh swings further forward than back), and its
//!   twist about its own length within `twist` degrees;
//! - **a hinge** (a knee, an elbow, a hock): it turns about one axis only, between `hinge` degrees
//!   (positive folding it further; 0 as it rests). The axis is `axis`, or the one that folds the
//!   bone `toward` a direction, or, by default, the one it is already bent about at rest (from its
//!   parent bone's direction across to its own).
//!
//! A `.l` bone stands for its `.r` mirror too, unless the `.r` one is named (directions mirrored
//! across X = 0, a twist turned the other way). `stiffness` pulls a joint back towards how it rests
//! (per second; 0, the default: limp).
//!
//! **Solved** as rigid bodies by extended position-based dynamics (Müller, Macklin et al., *Detailed
//! Rigid Body Simulation with Extended Position Based Dynamics*, 2020): each fixed substep moves
//! every body by its velocity under gravity, then, a few times over, keeps each body's ends out of
//! the ground (both ends of its capsule, with friction: Coulomb's, from how deep it went), holds
//! each joint within its limits (with, as it begins, the pull towards the pose it was in: `power`,
//! dying away over its `seconds`, muscles giving out, not a puppet's strings cut) and brings each
//! joint's two ends together, down the tree and back up it; the limits go last, since the pose is
//! built from the bodies' turns alone (a joint a centimetre open never shows, one bent past its
//! limit does). It takes each body's velocity from how far it moved, then holds what would carry a
//! joint through its limit next substep: a hinge turns about its axis only, and a joint at the edge
//! of its cone stops turning further out. Joints are damped (`joint.damping`) and bodies on the
//! ground roll to a stop (`ground.rolling`). The substeps are fixed
//! ([`SolverSpec::substep`]) and owed time is carried from frame to frame; a frame owing more than
//! [`SolverSpec::max_substeps`] drops the rest (a long frame plays slow, never explodes), and
//! speeds are held within limits.
//!
//! **Ground.** As [`procedural::Surround::ground`](super::procedural::Surround) asks it: the height of
//! the highest surface at a point no higher than a height, asked once a frame under each end of
//! each body ([`Around::ground`]).
//!
//! **Begun** ([`Ragdoll::begin`]) from the pose a figure was last drawn in and the one before it
//! ([`Start`]): every body where its bone was, moving as it moved (its joints' velocities from the
//! two poses), the whole moving as the caller says its body moves (`velocity`: the rules' own, a
//! knock's launch in it) instead of as the poses did; then [`Ragdoll::push`] adds the blow that
//! felled it at the point it landed, spread over the bodies near there. So nothing jumps as it
//! goes limp.
//!
//! **Held near** ([`Tie`]): its centre of mass may be kept within some slack of a point (the rules'
//! own body, horizontally): past it, the whole is carried towards it, as it is (no velocity
//! changed), so it ends where the rules have it.
//!
//! **Asleep.** Lying still (every body slower than [`SleepSpec::speed`] and [`SleepSpec::spin`] for
//! [`SleepSpec::seconds`]) it stops: stepping it costs nothing until it is woken (its tie pulling it
//! on). Nothing allocates after [`Ragdoll::bind`].
//!
//! Its pose ([`Ragdoll::pose_into`]) is every bone's rotation rebuilt from the bodies (the bones
//! that are none as they were), placed in any frame the caller draws it from.
//!
//! ```json
//! { "scale": { "joint": "chest", "height": 0.78 },
//!   "bones": {
//!     "hips":   { "radius": 0.13 },
//!     "chest":  { "radius": 0.15, "cone": 20, "twist": [-15, 15] },
//!     "head":   { "radius": 0.09, "tip": [0, -0.04, 0.24], "cone": 45 },
//!     "shin.l": { "radius": 0.04, "hinge": [-5, 110] },
//!     "forearm.l": { "radius": 0.04, "hinge": [0, 140], "toward": [0, 0, 1] } },
//!   "joint": { "cone": 35, "twist": [-20, 20], "damping": 4 },
//!   "ground": { "friction": 0.8 },
//!   "power": { "rate": 30, "seconds": 0.25 } }
//! ```
//!
//! Per body: [`Ragdoll::bind`] once; [`Ragdoll::begin`] (and [`Ragdoll::push`]) as it is felled;
//! [`Ragdoll::step`] every frame; [`Ragdoll::pose_into`] to draw it.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::rig::ScaleSpec;
use crate::math::{Quat, Rigid, V3};
use crate::pose::Pose;
use crate::recipe::Skeleton;

/// Kilograms a cubic metre of body weighs (water).
const DENSITY: f32 = 1000.0;
/// How far above an end the ground is looked for (metres): a body a little under a floor finds it.
const LOOK_ABOVE: f32 = 0.3;
/// How near the edge of its cone (a share of it) a joint stops turning further out.
const EDGE: f32 = 0.9;

/// A ragdoll as data (see the module docs).
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct RagdollSpec {
    /// Its radii, tips and masses are for a body whose `joint` is `height` high at rest, scaled to
    /// this one (none: as written).
    pub scale: Option<ScaleSpec>,
    /// Its bodies, by bone name (a name ending in `?`: only if the skeleton has it).
    pub bones: BTreeMap<String, BoneSpec>,
    pub joint: JointSpec,
    pub solver: SolverSpec,
    pub ground: GroundSpec,
    pub power: PowerSpec,
    pub sleep: SleepSpec,
}

/// One body (see the module docs).
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct BoneSpec {
    /// Its capsule's radius, metres.
    pub radius: f32,
    /// Its mass, kilograms (none: a capsule of water's).
    pub mass: Option<f32>,
    /// The bone whose joint its capsule ends at (none: its first child's, unless `tip`).
    pub end: Option<String>,
    /// Or where its capsule ends, from its joint, at rest (metres).
    pub tip: Option<[f32; 3]>,
    /// A ball joint: how far its bone may swing from where it points at rest (degrees), and twist
    /// about its own length (degrees, least and most).
    pub cone: Option<f32>,
    pub twist: Option<[f32; 2]>,
    /// The direction its cone is centred on, at rest (none: where its bone points): a thigh swings
    /// further forward than back.
    pub centre: Option<[f32; 3]>,
    /// A hinge: how far it turns about its axis, degrees (least and most; positive folds it).
    pub hinge: Option<[f32; 2]>,
    /// The hinge's axis (at rest)...
    pub axis: Option<[f32; 3]>,
    /// ...or the direction it folds towards (at rest).
    pub toward: Option<[f32; 3]>,
    /// How hard its joint pulls back towards its rest (per second; none: the joints' own).
    pub stiffness: Option<f32>,
}

impl Default for BoneSpec {
    fn default() -> BoneSpec {
        BoneSpec {
            radius: 0.06,
            mass: None,
            end: None,
            tip: None,
            cone: None,
            twist: None,
            centre: None,
            hinge: None,
            axis: None,
            toward: None,
            stiffness: None,
        }
    }
}

/// What every joint has unless its bone says otherwise.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct JointSpec {
    /// Degrees.
    pub cone: f32,
    pub twist: [f32; 2],
    /// Per second.
    pub stiffness: f32,
    /// How fast two bodies' turning against each other dies at their joint, per second.
    pub damping: f32,
}

impl Default for JointSpec {
    fn default() -> JointSpec {
        JointSpec { cone: 35.0, twist: [-20.0, 20.0], stiffness: 0.0, damping: 4.0 }
    }
}

/// How it is stepped.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct SolverSpec {
    /// Seconds a substep.
    pub substep: f32,
    /// Passes over its constraints a substep.
    pub iterations: u32,
    /// The most substeps one step takes (the rest of a long frame is dropped).
    pub max_substeps: u32,
    /// The fastest a body moves (m/s) and turns (rad/s).
    pub max_speed: f32,
    pub max_spin: f32,
    /// How fast moving and turning die in the air, per second.
    pub drag: f32,
    pub spin_drag: f32,
    /// The fastest a body carries on with its pose's own motion as it begins, m/s (an animation's
    /// blend can whip a bone faster than any body moves).
    pub carried: f32,
    /// The least a body weighs, as a share of the whole (a lighter one is made this heavy).
    pub lightest: f32,
}

impl Default for SolverSpec {
    fn default() -> SolverSpec {
        SolverSpec {
            substep: 1.0 / 240.0,
            iterations: 2,
            max_substeps: 10,
            max_speed: 30.0,
            max_spin: 30.0,
            drag: 0.05,
            spin_drag: 0.3,
            carried: 6.0,
            lightest: 0.03,
        }
    }
}

/// How it meets the ground.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct GroundSpec {
    /// Coulomb's: how much of how hard it presses it may slide against.
    pub friction: f32,
    /// How fast a body touching the ground stops turning, per second.
    pub rolling: f32,
}

impl Default for GroundSpec {
    fn default() -> GroundSpec {
        GroundSpec { friction: 0.8, rolling: 3.0 }
    }
}

/// The pull towards the pose it began in, dying away: muscles giving out.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct PowerSpec {
    /// How fast each joint is pulled back to how it was posed as it begins, per second.
    pub rate: f32,
    /// Seconds until it is gone (falling off as the square of what is left).
    pub seconds: f32,
}

impl Default for PowerSpec {
    fn default() -> PowerSpec {
        PowerSpec { rate: 30.0, seconds: 0.25 }
    }
}

/// When it lies still enough to stop.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct SleepSpec {
    /// Its bodies moving slower than this (m/s) and turning slower than `spin` (rad/s), each the
    /// root mean square of its bodies' weighted by what they weigh...
    pub speed: f32,
    pub spin: f32,
    /// ...for this long (seconds)...
    pub seconds: f32,
    /// ...and never before this long after it began.
    pub after: f32,
}

impl Default for SleepSpec {
    fn default() -> SleepSpec {
        SleepSpec { speed: 0.08, spin: 0.5, seconds: 0.4, after: 0.8 }
    }
}

/// What a joint lets its bone do (in its parent's frame as posed, the rest pose's axes).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Limit {
    /// Its bone's axis within `cone` radians of `centre`, its twist about it within `twist`.
    Ball { cone: f32, centre: V3, twist: [f32; 2] },
    /// Turning about `axis` only, within `range` radians (`perp`: a direction across the axis it
    /// is measured by).
    Hinge { axis: V3, perp: V3, range: [f32; 2] },
}

/// A body bound (see the module docs): what it is, then where it is.
#[derive(Clone, Debug)]
struct Body {
    bone: usize,
    /// Its centre of mass from its joint, and its capsule's ends from its centre (its bone's axes).
    com: V3,
    ends: [V3; 2],
    radius: f32,
    mass: f32,
    inv_mass: f32,
    /// Its inverse inertia about its centre, across its length and along it, and its length's
    /// direction (unit, its bone's axes).
    inv_across: f32,
    inv_along: f32,
    axis: V3,
    /// Its length's direction in the world as its substep began: what its inertia is reckoned by
    /// within the substep (a capsule's is the same about every axis across it, so this is all its
    /// turn says of it).
    turned: V3,
    /// Its centre and turn (its bone's model rotation), velocity and angular velocity (world), and
    /// where it was as the substep began.
    x: V3,
    q: Quat,
    v: V3,
    w: V3,
    px: V3,
    pq: Quat,
    /// The ground under each end this frame.
    floor: [Option<f32>; 2],
    touching: bool,
}

/// A joint bound: between body `parent` and body `child` (see the module docs).
#[derive(Clone, Debug)]
struct Joint {
    parent: usize,
    child: usize,
    /// The child's joint from the parent's centre, in the parent's axes (set as it begins: the
    /// bones carried between them as posed).
    anchor: V3,
    /// The turn of the child bone's parent in the parent body's axes, as posed (identity where
    /// the child hangs straight from the parent).
    between: Quat,
    limit: Limit,
    /// Its bone's own direction (unit, its axes): what it twists about.
    along: V3,
    stiffness: f32,
    /// The child bone's local turn as it began: what the start's power pulls back to.
    posed: Quat,
}

/// What [`Ragdoll::begin`] starts from.
#[derive(Clone, Copy, Debug)]
pub struct Start<'a> {
    /// Every bone's transform as last posed (model space: `Pose::bone_transforms_into`), and where
    /// the model stood (model → world).
    pub joints: &'a [Rigid],
    pub placement: Rigid,
    /// The pose before that, where it stood then, and the seconds between: the motion it carries
    /// on with (none: still).
    pub before: Option<(&'a [Rigid], Rigid, f32)>,
    /// How the whole body moves (world, m/s), instead of as the poses moved it (none: as they did).
    pub velocity: Option<V3>,
}

/// Its centre of mass held near a point (see the module docs).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tie {
    /// Where (world; only across the ground: x and z).
    pub at: V3,
    /// How far it may be from it freely, metres.
    pub slack: f32,
    /// Seconds to carry it most of the way back within the slack.
    pub time: f32,
}

/// What a step is told of the world around it.
pub struct Around<'a> {
    /// The height of the highest surface at `(x, z)` no higher than a height (world), if any.
    pub ground: &'a dyn Fn(f32, f32, f32) -> Option<f32>,
    /// Gravity's pull, m/s² (positive).
    pub gravity: f32,
    pub tie: Option<Tie>,
}

/// A ragdoll bound to a skeleton, and its bodies as they are (see the module docs).
#[derive(Clone, Debug)]
pub struct Ragdoll {
    bodies: Vec<Body>,
    joints: Vec<Joint>,
    parents: Vec<Option<usize>>,
    rest: Vec<V3>,
    /// Per skeleton bone, its body (if it is one).
    body_of: Vec<Option<usize>>,
    /// Per skeleton bone, its local turn as it began (what a bone that is no body keeps), and,
    /// for a root that is no body, its transform from the first body's as it began.
    locals: Vec<Quat>,
    carried: Vec<Rigid>,
    /// Scratch: every bone's transform (world) as posed now and before.
    world: Vec<Rigid>,
    before: Vec<Rigid>,
    mass: f32,
    damping: f32,
    solver: SolverSpec,
    ground: GroundSpec,
    power: PowerSpec,
    sleep: SleepSpec,
    /// Seconds since it began, seconds it has lain still, seconds owed to the substeps.
    age: f32,
    still: f32,
    owed: f32,
    asleep: bool,
}

/// The three-axis mirror of a `.l` bone's spec for its `.r` bone.
fn mirrored(spec: &BoneSpec) -> BoneSpec {
    let vector = |v: [f32; 3]| [-v[0], v[1], v[2]];
    let axial = |v: [f32; 3]| [v[0], -v[1], -v[2]];
    BoneSpec {
        end: spec.end.as_ref().map(|e| e.replace(".l", ".r")),
        tip: spec.tip.map(vector),
        centre: spec.centre.map(vector),
        twist: spec.twist.map(|[a, b]| [-b, -a]),
        axis: spec.axis.map(axial),
        toward: spec.toward.map(vector),
        ..spec.clone()
    }
}

/// `v` × `scale`, as a vector.
fn v3(v: [f32; 3], scale: f32) -> V3 {
    V3::from(v) * scale
}

/// Turned by the small rotation `r` (axis × angle, world), applied after `q`.
fn turn(q: Quat, r: V3) -> Quat {
    let d = Quat { x: r.x, y: r.y, z: r.z, w: 0.0 } * q;
    Quat { x: q.x + 0.5 * d.x, y: q.y + 0.5 * d.y, z: q.z + 0.5 * d.z, w: q.w + 0.5 * d.w }.normalize()
}

/// The signed angle from `a` to `b` about `n` (all unit; `a` and `b` across `n`).
fn angle_about(a: V3, b: V3, n: V3) -> f32 {
    a.cross(b).dot(n).atan2(a.dot(b))
}

/// A unit direction across `v` (unit).
fn across(v: V3) -> V3 {
    let other = if v.x.abs() < 0.9 { V3::X } else { V3::Y };
    (other - v * other.dot(v)).normalize()
}

impl Body {
    /// Its inverse inertia (world) applied to `v`: across its length and along it, its length as
    /// its substep began.
    fn inv_inertia(&self, v: V3) -> V3 {
        v * self.inv_across + self.turned * (self.turned.dot(v) * (self.inv_along - self.inv_across))
    }

    /// How much it gives to a push along `n` at `r` from its centre (its generalized inverse mass).
    fn give(&self, r: V3, n: V3) -> f32 {
        let rn = r.cross(n);
        self.inv_mass + rn.dot(self.inv_inertia(rn))
    }

    /// Pushed by `p` at `r` from its centre (a positional impulse).
    fn shove(&mut self, r: V3, p: V3) {
        self.x = self.x + p * self.inv_mass;
        self.q = turn(self.q, self.inv_inertia(r.cross(p)));
    }

    /// Its bone's joint and turn (world).
    fn transform(&self) -> Rigid {
        Rigid::new(self.q, self.x - self.q.rotate(self.com))
    }

    /// The point of its capsule nearest `p` (world), from its centre.
    fn nearest(&self, p: V3) -> V3 {
        let (a, b) = (self.q.rotate(self.ends[0]), self.q.rotate(self.ends[1]));
        let ab = b - a;
        let l = ab.dot(ab);
        let t = if l > 1e-9 { ((p - self.x - a).dot(ab) / l).clamp(0.0, 1.0) } else { 0.5 };
        a + ab * t
    }
}

/// Turn body `c` by `r` (axis × angle, world) against body `p`, each as far as its inertia gives.
fn rotate_pair(bodies: &mut [Body], p: usize, c: usize, r: V3) {
    let angle = r.length();
    if angle < 1e-7 || !angle.is_finite() {
        return;
    }
    let n = r * (1.0 / angle);
    let (wp, wc) = (n.dot(bodies[p].inv_inertia(n)), n.dot(bodies[c].inv_inertia(n)));
    let lambda = angle / (wp + wc).max(1e-9);
    let (dp, dc) = (bodies[p].inv_inertia(n * lambda), bodies[c].inv_inertia(n * lambda));
    bodies[c].q = turn(bodies[c].q, dc);
    bodies[p].q = turn(bodies[p].q, -dp);
}

/// Bodies `p` and `c` made to stop turning against each other by `rel` (angular velocity of `c`
/// against `p`, world), each as far as its inertia gives.
fn spin_apart(bodies: &mut [Body], p: usize, c: usize, rel: V3) {
    let speed = rel.length();
    if speed < 1e-6 {
        return;
    }
    let n = rel * (1.0 / speed);
    let (wp, wc) = (n.dot(bodies[p].inv_inertia(n)), n.dot(bodies[c].inv_inertia(n)));
    let lambda = speed / (wp + wc).max(1e-9);
    let (dp, dc) = (bodies[p].inv_inertia(n * lambda), bodies[c].inv_inertia(n * lambda));
    bodies[c].w = bodies[c].w - dc;
    bodies[p].w = bodies[p].w + dp;
}

impl Ragdoll {
    pub fn parse(json: &str, skeleton: &Skeleton) -> Result<Ragdoll, String> {
        let spec: RagdollSpec = serde_json::from_str(json).map_err(|e| e.to_string())?;
        Ragdoll::bind(&spec, skeleton)
    }

    /// `spec` bound to `skeleton`: an error names every bone it declares and the skeleton lacks.
    pub fn bind(spec: &RagdollSpec, skeleton: &Skeleton) -> Result<Ragdoll, String> {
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
        // Every body's spec by bone: those named, and each `.l` one's mirror where the `.r` is
        // not named.
        let mut missing = Vec::new();
        let mut specs: Vec<Option<BoneSpec>> = vec![None; n];
        for (name, bone) in &spec.bones {
            let (name, optional) = match name.strip_suffix('?') {
                Some(name) => (name, true),
                None => (name.as_str(), false),
            };
            match skeleton.find(name) {
                Some(b) => specs[b] = Some(bone.clone()),
                None if optional => {}
                None => missing.push(name.to_string()),
            }
            if let Some(stem) = name.strip_suffix(".l") {
                let right = format!("{stem}.r");
                let named = spec.bones.contains_key(&right) || spec.bones.contains_key(&format!("{right}?"));
                if let (false, Some(r)) = (named, skeleton.find(&right)) {
                    specs[r] = Some(mirrored(bone));
                }
            }
        }
        if !missing.is_empty() {
            return Err(format!("the skeleton has no {}", missing.join(", ")));
        }
        let first_child = |b: usize| (0..n).find(|&c| parents[c] == Some(b));
        let mut body_of: Vec<Option<usize>> = vec![None; n];
        let mut bodies: Vec<Body> = Vec::new();
        let mut joints: Vec<Joint> = Vec::new();
        for b in 0..n {
            let Some(s) = &specs[b] else { continue };
            let name = &skeleton.bones[b].name;
            // Its capsule: from its joint to its end.
            let end = match (&s.end, s.tip) {
                (Some(e), _) => {
                    let e = skeleton.find(e).ok_or_else(|| format!("{name}: the skeleton has no end {e}"))?;
                    rest[e] - rest[b]
                }
                (None, Some(tip)) => v3(tip, scale),
                (None, None) => first_child(b).map_or(V3::ZERO, |c| rest[c] - rest[b]),
            };
            let radius = s.radius * scale;
            let length = end.length();
            let mass = s.mass.map_or_else(
                || {
                    let volume = std::f32::consts::PI * radius * radius * (length + radius * 4.0 / 3.0);
                    volume * DENSITY
                },
                |m| m * scale * scale * scale,
            );
            let mass = mass.max(1e-3);
            let (across_i, along_i) = if length > 1e-4 {
                let along = 0.5 * mass * radius * radius;
                let across = mass * (3.0 * radius * radius + length * length) / 12.0;
                (across, along.max(across * 0.25))
            } else {
                let i = 0.4 * mass * radius * radius;
                (i, i)
            };
            let axis = end.normalize_or(V3::Y);
            // The body it hangs from: the nearest above it.
            let mut up = parents[b];
            while let Some(p) = up {
                if body_of[p].is_some() {
                    break;
                }
                up = parents[p];
            }
            let parent = up.and_then(|p| body_of[p]);
            if parent.is_none() && !bodies.is_empty() {
                return Err(format!("{name}: a body with no body above it (the bodies must be one tree)"));
            }
            let index = bodies.len();
            if let Some(pb) = parent {
                {
                    let along =
                        if length > 1e-4 { axis } else { (rest[b] - rest[bodies[pb].bone]).normalize_or(V3::Y) };
                    let limit = match s.hinge {
                        Some([lo, hi]) => {
                            let hinge = match (s.axis, s.toward) {
                                (Some(a), _) => V3::from(a).normalize_or(V3::X),
                                (None, Some(t)) => {
                                    let a = along.cross(V3::from(t));
                                    if a.length() < 1e-3 {
                                        return Err(format!("{name}: it cannot fold towards {t:?}, along itself"));
                                    }
                                    a.normalize()
                                }
                                (None, None) => {
                                    // The axis it is bent about at rest: from its parent bone across to it.
                                    let skeleton_parent = parents[b].expect("a body below another has a parent");
                                    let from = (rest[b] - rest[skeleton_parent]).normalize_or(V3::Y);
                                    let a = from.cross(along);
                                    if a.length() < 0.08 {
                                        return Err(format!(
                                            "{name}: a hinge straight at rest needs an `axis` or `toward`"
                                        ));
                                    }
                                    a.normalize()
                                }
                            };
                            let perp = {
                                let p = along - hinge * along.dot(hinge);
                                if p.length() > 1e-3 { p.normalize() } else { across(hinge) }
                            };
                            Limit::Hinge { axis: hinge, perp, range: [lo.to_radians(), hi.to_radians()] }
                        }
                        None => {
                            let twist = s.twist.unwrap_or(spec.joint.twist);
                            let cone = s.cone.unwrap_or(spec.joint.cone).to_radians();
                            let centre = s.centre.map_or(along, |c| V3::from(c).normalize_or(along));
                            if centre.dot(along).clamp(-1.0, 1.0).acos() > cone {
                                return Err(format!("{name}: its rest lies outside its cone"));
                            }
                            Limit::Ball {
                                cone,
                                centre,
                                twist: [twist[0].to_radians(), twist[1].to_radians()],
                            }
                        }
                    };
                    joints.push(Joint {
                        parent: pb,
                        child: index,
                        anchor: V3::ZERO,
                        between: Quat::IDENTITY,
                        limit,
                        along,
                        stiffness: s.stiffness.unwrap_or(spec.joint.stiffness),
                        posed: Quat::IDENTITY,
                    });
                }
            }
            let com = end * 0.5;
            body_of[b] = Some(index);
            bodies.push(Body {
                bone: b,
                com,
                ends: [-com, com],
                radius,
                mass,
                inv_mass: 1.0 / mass,
                inv_across: 1.0 / across_i,
                inv_along: 1.0 / along_i,
                axis,
                turned: axis,
                x: rest[b] + com,
                q: Quat::IDENTITY,
                v: V3::ZERO,
                w: V3::ZERO,
                px: rest[b] + com,
                pq: Quat::IDENTITY,
                floor: [None; 2],
                touching: false,
            });
        }
        if bodies.is_empty() {
            return Err("no bodies".into());
        }
        // No body much lighter than the rest (a paw on a leg would only shiver between its
        // constraints): the lightest weigh `lightest` of the whole, their inertia with them.
        let whole: f32 = bodies.iter().map(|b| b.mass).sum();
        let least = spec.solver.lightest * whole;
        for b in &mut bodies {
            if b.mass < least {
                let k = b.mass / least;
                b.mass = least;
                b.inv_mass = 1.0 / least;
                b.inv_across *= k;
                b.inv_along *= k;
            }
        }
        let mass = bodies.iter().map(|b| b.mass).sum();
        Ok(Ragdoll {
            bodies,
            joints,
            parents,
            rest,
            body_of,
            locals: vec![Quat::IDENTITY; n],
            carried: vec![Rigid::IDENTITY; n],
            world: vec![Rigid::IDENTITY; n],
            before: vec![Rigid::IDENTITY; n],
            mass,
            damping: spec.joint.damping,
            solver: spec.solver.clone(),
            ground: spec.ground.clone(),
            power: spec.power.clone(),
            sleep: spec.sleep.clone(),
            age: 0.0,
            still: 0.0,
            owed: 0.0,
            asleep: true,
        })
    }

    /// Go limp from `start` (see the module docs): every body where its bone was posed, moving
    /// as the two poses moved it (the whole as `start.velocity` says).
    pub fn begin(&mut self, start: &Start) {
        let n = self.rest.len();
        for i in 0..n {
            let joint = start.joints.get(i).copied().unwrap_or(Rigid::IDENTITY);
            self.world[i] = start.placement.then(&joint);
        }
        for i in 0..n {
            self.locals[i] = match self.parents[i] {
                Some(p) => (self.world[p].rotation.conjugate() * self.world[i].rotation).normalize(),
                None => self.world[i].rotation.normalize(),
            };
        }
        let before = start.before.filter(|(_, _, dt)| *dt > 1e-4);
        if let Some((joints, placement, _)) = before {
            for i in 0..n {
                let joint = joints.get(i).copied().unwrap_or(Rigid::IDENTITY);
                self.before[i] = placement.then(&joint);
            }
        }
        for b in &mut self.bodies {
            let now = self.world[b.bone];
            b.q = now.rotation.normalize();
            b.x = now.translation + b.q.rotate(b.com);
            (b.v, b.w) = match before {
                Some((_, _, dt)) => {
                    let then = self.before[b.bone];
                    let q = then.rotation.normalize();
                    let x = then.translation + q.rotate(b.com);
                    let mut d = b.q * q.conjugate();
                    if d.w < 0.0 {
                        d = Quat { x: -d.x, y: -d.y, z: -d.z, w: -d.w };
                    }
                    ((b.x - x) * (1.0 / dt), V3::new(d.x, d.y, d.z) * (2.0 / dt))
                }
                None => (V3::ZERO, V3::ZERO),
            };
            b.px = b.x;
            b.pq = b.q;
            b.turned = b.q.rotate(b.axis);
            b.touching = false;
        }
        // The whole moving as the caller says, each body carrying on with its own motion within it.
        let mean = self.bodies.iter().fold(V3::ZERO, |s, b| s + b.v * b.mass) * (1.0 / self.mass);
        let whole = start.velocity.unwrap_or(mean);
        let (carried, spin) = (self.solver.carried, self.solver.max_spin);
        for b in &mut self.bodies {
            let own = b.v - mean;
            let own = if own.length() > carried { own * (carried / own.length()) } else { own };
            b.v = whole + own;
            if b.w.length() > spin {
                b.w = b.w * (spin / b.w.length());
            }
        }
        for j in &mut self.joints {
            let (p, c) = (&self.bodies[j.parent], &self.bodies[j.child]);
            let child_bone = c.bone;
            let up = self.parents[child_bone].expect("a joint's child has a parent");
            j.anchor = p.q.conjugate().rotate(self.world[child_bone].translation - p.x);
            j.between = (p.q.conjugate() * self.world[up].rotation).normalize();
            j.posed = self.locals[child_bone];
        }
        let first = self.bodies[0].transform().inverse();
        for i in 0..n {
            if self.parents[i].is_none() && self.body_of[i].is_none() {
                self.carried[i] = first.then(&self.world[i]);
            }
        }
        self.age = 0.0;
        self.still = 0.0;
        self.owed = 0.0;
        self.asleep = false;
    }

    /// A blow at `at` (world) that would move the whole body by `impulse` (m/s), spread over the
    /// bodies within about `spread` metres of it (the one struck most), none moved faster than
    /// `most` m/s by it; `keep_centre`: the whole is not moved by it (the caller's `velocity`
    /// already holds it: a knock the rules gave), only turned and bent.
    pub fn push(&mut self, at: V3, impulse: V3, spread: f32, most: f32, keep_centre: bool) {
        if impulse.length() < 1e-5 {
            return;
        }
        let spread = spread.max(0.05);
        let near = |b: &Body| {
            let d = (b.x + b.nearest(at) - at).length();
            (-d * d / (2.0 * spread * spread)).exp()
        };
        let share: f32 = self.bodies.iter().map(|b| b.mass * near(b)).sum();
        if share < 1e-9 {
            return;
        }
        let whole = impulse * self.mass;
        let mut added = V3::ZERO;
        let spin = self.solver.max_spin;
        for i in 0..self.bodies.len() {
            let b = &self.bodies[i];
            let j = whole * (b.mass * near(b) / share);
            let mut dv = j * b.inv_mass;
            if dv.length() > most {
                dv = dv * (most / dv.length());
            }
            let r = b.nearest(at);
            let mut dw = b.inv_inertia(r.cross(dv * b.mass));
            if dw.length() > spin {
                dw = dw * (spin / dw.length());
            }
            let b = &mut self.bodies[i];
            b.v = b.v + dv;
            b.w = b.w + dw;
            added = added + dv * b.mass;
        }
        if keep_centre {
            let back = added * (1.0 / self.mass);
            for b in &mut self.bodies {
                b.v = b.v - back;
            }
        }
        self.asleep = false;
        self.still = 0.0;
    }

    /// `dt` seconds on (see the module docs). Asleep, nothing (unless its tie wakes it).
    pub fn step(&mut self, dt: f32, around: &Around) {
        let dt = if dt.is_finite() { dt.clamp(0.0, 0.25) } else { 0.0 };
        // Carried on by its tie this step: not lying still.
        let mut carried = false;
        if let Some(tie) = around.tie {
            let off = self.centre() - tie.at;
            let off = V3::new(off.x, 0.0, off.z);
            let excess = off.length() - tie.slack;
            if excess > 0.0 {
                if self.asleep && excess < 0.05 {
                    // Near enough: let it lie.
                } else {
                    self.asleep = false;
                    let k = 1.0 - (-dt / tie.time.max(1e-3)).exp();
                    let shift = off * (-excess * k / off.length());
                    carried = shift.length() > 2e-4;
                    for b in &mut self.bodies {
                        b.x = b.x + shift;
                        b.px = b.px + shift;
                    }
                }
            }
        }
        if self.asleep || dt <= 0.0 {
            return;
        }
        // The ground under each end, once a frame.
        for b in &mut self.bodies {
            for k in 0..2 {
                let p = b.x + b.q.rotate(b.ends[k]);
                b.floor[k] = (around.ground)(p.x, p.z, p.y + b.radius + LOOK_ABOVE);
            }
        }
        let h = self.solver.substep.max(1e-4);
        self.owed += dt;
        let mut steps = 0;
        while self.owed >= h && steps < self.solver.max_substeps {
            self.substep(h, around.gravity);
            self.owed -= h;
            steps += 1;
        }
        self.owed = self.owed.min(h);
        self.age += dt;
        // Something went wrong (it never should): it stops where it last was whole.
        if self.bodies.iter().any(|b| !(b.x.x.is_finite() && b.x.y.is_finite() && b.x.z.is_finite())) {
            for b in &mut self.bodies {
                (b.x, b.q, b.v, b.w) = (b.px, b.pq, V3::ZERO, V3::ZERO);
            }
            self.asleep = true;
            return;
        }
        // Still: its bodies' speeds and spins, weighted by what each weighs, low.
        let s = &self.sleep;
        let (moving, turning) =
            self.bodies.iter().fold((0.0, 0.0), |(v, w), b| (v + b.mass * b.v.dot(b.v), w + b.mass * b.w.dot(b.w)));
        let still = (moving / self.mass).sqrt() < s.speed && (turning / self.mass).sqrt() < s.spin && !carried;
        self.still = if still { self.still + dt } else { 0.0 };
        if self.still >= s.seconds && self.age >= s.after {
            self.asleep = true;
            for b in &mut self.bodies {
                b.v = V3::ZERO;
                b.w = V3::ZERO;
            }
        }
    }

    /// One substep of `h` seconds under `gravity` (see the module docs).
    fn substep(&mut self, h: f32, gravity: f32) {
        let fall = V3::new(0.0, -gravity * h, 0.0);
        let (drag, spin_drag) = ((-self.solver.drag * h).exp(), (-self.solver.spin_drag * h).exp());
        for b in &mut self.bodies {
            b.px = b.x;
            b.pq = b.q;
            b.v = (b.v + fall) * drag;
            b.w = b.w * spin_drag;
            b.x = b.x + b.v * h;
            b.q = turn(b.q, b.w * h);
            b.turned = b.q.rotate(b.axis);
            b.touching = false;
        }
        let power = if self.age < self.power.seconds {
            let left = 1.0 - self.age / self.power.seconds.max(1e-4);
            1.0 - (-self.power.rate * h * left * left).exp()
        } else {
            0.0
        };
        let friction = self.ground.friction;
        for _ in 0..self.solver.iterations.max(1) {
            // The ground first, limits and pulls next, the joints closed last (down the tree and
            // back up it), so each pass ends with the body whole.
            self.touch(friction);
            for j in 0..self.joints.len() {
                self.limit(j);
                let joint = &self.joints[j];
                let stiff = 1.0 - (-joint.stiffness * h).exp();
                if power > 0.0 {
                    self.pull(j, joint.posed, power);
                }
                if stiff > 0.0 {
                    self.pull(j, Quat::IDENTITY, stiff);
                }
            }
            for j in 0..self.joints.len() {
                self.meet(j);
            }
            for j in (0..self.joints.len()).rev() {
                self.meet(j);
            }
        }
        // The pose is built from the bodies' turns alone, so a joint left a little open does not
        // show and one past its limit does: the limits have the last word (each body's inertia
        // reckoned as it is now).
        for b in &mut self.bodies {
            b.turned = b.q.rotate(b.axis);
        }
        for j in 0..self.joints.len() {
            self.limit(j);
        }
        let inv_h = 1.0 / h;
        for b in &mut self.bodies {
            b.v = (b.x - b.px) * inv_h;
            let mut d = b.q * b.pq.conjugate();
            if d.w < 0.0 {
                d = Quat { x: -d.x, y: -d.y, z: -d.z, w: -d.w };
            }
            b.w = V3::new(d.x, d.y, d.z) * (2.0 * inv_h);
        }
        // Joints damped: two bodies turning against each other slow to turning together; and,
        // against the momentum that would carry a joint through its limit next substep, a hinge
        // turns about its axis only and a joint at the edge of its cone stops opening it.
        let k = 1.0 - (-self.damping * h).exp();
        for j in 0..self.joints.len() {
            let joint = &self.joints[j];
            let (p, c) = (joint.parent, joint.child);
            let rel = self.bodies[c].w - self.bodies[p].w;
            let frame = (self.bodies[p].q * joint.between).normalize();
            let held = match joint.limit {
                Limit::Hinge { axis, .. } => {
                    let a = frame.rotate(axis);
                    rel - a * rel.dot(a)
                }
                Limit::Ball { cone, centre, .. } => {
                    let (centre, d) = (frame.rotate(centre), self.bodies[c].q.rotate(joint.along));
                    let opening = centre.cross(d);
                    let s = opening.length();
                    let angle = centre.dot(d).clamp(-1.0, 1.0).acos();
                    if s > 1e-6 && angle > cone * EDGE {
                        let n = opening * (1.0 / s);
                        n * rel.dot(n).max(0.0)
                    } else {
                        V3::ZERO
                    }
                }
            };
            spin_apart(&mut self.bodies, p, c, held + (rel - held) * k);
        }
        let rolling = (-self.ground.rolling * h).exp();
        let (most, spin) = (self.solver.max_speed, self.solver.max_spin);
        for b in &mut self.bodies {
            if b.touching {
                b.w = b.w * rolling;
            }
            if b.v.length() > most {
                b.v = b.v * (most / b.v.length());
            }
            if b.w.length() > spin {
                b.w = b.w * (spin / b.w.length());
            }
        }
    }

    /// Every body's ends kept out of the ground, each sliding over it only as far as how hard it
    /// pressed (`friction`) allows.
    fn touch(&mut self, friction: f32) {
        for b in &mut self.bodies {
            for k in 0..2 {
                let Some(floor) = b.floor[k] else { continue };
                let r = b.q.rotate(b.ends[k]);
                let depth = floor + b.radius - (b.x + r).y;
                if depth <= 0.0 {
                    continue;
                }
                b.touching = true;
                let lambda = depth / b.give(r, V3::Y);
                b.shove(r, V3::new(0.0, lambda, 0.0));
                // Friction: the end's slide over the ground this substep, undone as far as how
                // hard it pressed allows.
                let r = b.q.rotate(b.ends[k]);
                let moved = (b.x + r) - (b.px + b.pq.rotate(b.ends[k]));
                let slide = V3::new(moved.x, 0.0, moved.z);
                let length = slide.length();
                if length > 1e-7 {
                    let t = slide * (1.0 / length);
                    let undo = length.min(friction * depth);
                    let lambda = undo / b.give(r, t);
                    b.shove(r, t * -lambda);
                }
            }
        }
    }

    /// Joint `j`'s two ends brought together.
    fn meet(&mut self, j: usize) {
        let joint = &self.joints[j];
        let (pi, ci, anchor) = (joint.parent, joint.child, joint.anchor);
        let (p, c) = (&self.bodies[pi], &self.bodies[ci]);
        let rp = p.q.rotate(anchor);
        let rc = c.q.rotate(-c.com);
        let gap = (c.x + rc) - (p.x + rp);
        let length = gap.length();
        if length < 1e-7 {
            return;
        }
        let n = gap * (1.0 / length);
        let lambda = length / (p.give(rp, n) + c.give(rc, n)).max(1e-9);
        let push = n * lambda;
        self.bodies[pi].shove(rp, push);
        self.bodies[ci].shove(rc, -push);
    }

    /// Joint `j` held within its limits.
    fn limit(&mut self, j: usize) {
        let joint = &self.joints[j];
        let (pi, ci) = (joint.parent, joint.child);
        let frame = (self.bodies[pi].q * joint.between).normalize();
        let child = self.bodies[ci].q;
        match joint.limit {
            Limit::Ball { cone, centre, twist } => {
                let c = frame.rotate(centre);
                let d = child.rotate(joint.along);
                let angle = c.dot(d).clamp(-1.0, 1.0).acos();
                if angle > cone {
                    let n = c.cross(d);
                    let n = if n.length() > 1e-6 { n.normalize() } else { across(c) };
                    rotate_pair(&mut self.bodies, pi, ci, n * -(angle - cone));
                }
                // Its twist about its own length, of its turn from its parent's frame.
                let child = self.bodies[ci].q;
                let local = (frame.conjugate() * child).normalize();
                let t = local.twist(joint.along);
                let mut a = 2.0 * V3::new(t.x, t.y, t.z).dot(joint.along).atan2(t.w);
                if a > std::f32::consts::PI {
                    a -= std::f32::consts::TAU;
                } else if a < -std::f32::consts::PI {
                    a += std::f32::consts::TAU;
                }
                let held = a.clamp(twist[0], twist[1]);
                if a != held {
                    let d = child.rotate(joint.along);
                    rotate_pair(&mut self.bodies, pi, ci, d * -(a - held));
                }
            }
            Limit::Hinge { axis, perp, range } => {
                // Turning about its axis only...
                let (a1, a2) = (frame.rotate(axis), child.rotate(axis));
                let n = a2.cross(a1);
                let s = n.length();
                if s > 1e-6 {
                    let angle = a1.dot(a2).clamp(-1.0, 1.0).acos();
                    rotate_pair(&mut self.bodies, pi, ci, n * (angle / s));
                }
                // ...within its range.
                let frame = (self.bodies[pi].q * joint.between).normalize();
                let child = self.bodies[ci].q;
                let a1 = frame.rotate(axis);
                let (b1, b2) = (frame.rotate(perp), child.rotate(perp));
                let b2 = (b2 - a1 * b2.dot(a1)).normalize_or(b1);
                let phi = angle_about(b1, b2, a1);
                let held = phi.clamp(range[0], range[1]);
                if phi != held {
                    rotate_pair(&mut self.bodies, pi, ci, a1 * -(phi - held));
                }
            }
        }
    }

    /// Joint `j` pulled `share` of the way to turning its child bone by `local` from its parent.
    fn pull(&mut self, j: usize, local: Quat, share: f32) {
        let joint = &self.joints[j];
        let (pi, ci) = (joint.parent, joint.child);
        let want = (self.bodies[pi].q * joint.between * local).normalize();
        let off = (want * self.bodies[ci].q.conjugate()).normalize();
        rotate_pair(&mut self.bodies, pi, ci, off.to_scaled_axis() * share);
    }

    /// Its pose (see the module docs), placed in `frame` (model → world): every bone's rotation and
    /// the root's offset, into `pose` (sized to the skeleton).
    pub fn pose_into(&mut self, frame: &Rigid, pose: &mut Pose) {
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
        if pose.rotations.len() != n {
            pose.rotations.resize(n, Quat::IDENTITY);
        }
        let inverse = frame.inverse();
        let mut root = None;
        for i in 0..n {
            pose.rotations[i] = match self.parents[i] {
                Some(p) => (self.world[p].rotation.conjugate() * self.world[i].rotation).normalize(),
                None => {
                    root.get_or_insert(i);
                    (inverse.rotation * self.world[i].rotation).normalize()
                }
            };
        }
        if let Some(r) = root {
            pose.root_offset = inverse.apply(self.world[r].translation) - self.rest[r];
        }
    }

    /// Its centre of mass (world).
    pub fn centre(&self) -> V3 {
        self.bodies.iter().fold(V3::ZERO, |s, b| s + b.x * b.mass) * (1.0 / self.mass)
    }

    /// Its velocity: its centre of mass's (world, m/s).
    pub fn velocity(&self) -> V3 {
        self.bodies.iter().fold(V3::ZERO, |s, b| s + b.v * b.mass) * (1.0 / self.mass)
    }

    /// Its first body's joint and turn (world): the root of its tree (a beast's hips).
    pub fn root(&self) -> Rigid {
        self.bodies[0].transform()
    }

    /// Lying still, stopped (or never begun).
    pub fn asleep(&self) -> bool {
        self.asleep
    }

    /// Seconds since it began.
    pub fn age(&self) -> f32 {
        self.age
    }

    /// How many bodies it has.
    pub fn bodies(&self) -> usize {
        self.bodies.len()
    }

    /// Wake it (a push or its tie moving it on wakes it by itself).
    pub fn wake(&mut self) {
        self.asleep = false;
        self.still = 0.0;
    }

    /// The widest any joint stands open: how far its child's joint is from where its parent holds
    /// it (metres). What the solver keeps near zero.
    pub fn widest_gap(&self) -> f32 {
        self.joints
            .iter()
            .map(|j| {
                let (p, c) = (&self.bodies[j.parent], &self.bodies[j.child]);
                ((c.x + c.q.rotate(-c.com)) - (p.x + p.q.rotate(j.anchor))).length()
            })
            .fold(0.0, f32::max)
    }

    /// The lowest any body reaches below the ground under it (metres; negative: all above it).
    pub fn deepest(&self) -> f32 {
        let mut deepest = f32::NEG_INFINITY;
        for b in &self.bodies {
            for k in 0..2 {
                if let Some(floor) = b.floor[k] {
                    let p = b.x + b.q.rotate(b.ends[k]);
                    deepest = deepest.max(floor - (p.y - b.radius));
                }
            }
        }
        deepest
    }

    /// How far each joint is past its limits, radians: the worst.
    pub fn worst_limit(&self) -> f32 {
        let mut worst = 0.0f32;
        for j in &self.joints {
            let frame = (self.bodies[j.parent].q * j.between).normalize();
            let child = self.bodies[j.child].q;
            let past = match j.limit {
                Limit::Ball { cone, centre, .. } => {
                    let a = frame.rotate(centre).dot(child.rotate(j.along)).clamp(-1.0, 1.0).acos();
                    (a - cone).max(0.0)
                }
                Limit::Hinge { axis, perp, range } => {
                    let a1 = frame.rotate(axis);
                    let off = a1.dot(child.rotate(axis)).clamp(-1.0, 1.0).acos();
                    let (b1, b2) = (frame.rotate(perp), child.rotate(perp));
                    let b2 = (b2 - a1 * b2.dot(a1)).normalize_or(b1);
                    let phi = angle_about(b1, b2, a1);
                    off.max((range[0] - phi).max(phi - range[1]).max(0.0))
                }
            };
            worst = worst.max(past);
        }
        worst
    }

    /// The fastest any body moves, m/s.
    pub fn fastest(&self) -> f32 {
        self.bodies.iter().map(|b| b.v.length()).fold(0.0, f32::max)
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::anim::rig::tests::beast;

    /// The small beast of the rig's tests as a ragdoll.
    const BEAST: &str = r#"{
        "scale": { "joint": "chest", "height": 0.78 },
        "bones": {
            "hips": { "radius": 0.12 },
            "spine": { "radius": 0.13, "cone": 20, "twist": [-10, 10] },
            "chest": { "radius": 0.14, "cone": 20, "twist": [-10, 10] },
            "neck": { "radius": 0.07, "cone": 40 },
            "head": { "radius": 0.08, "tip": [0, -0.04, 0.22], "cone": 40 },
            "tail": { "radius": 0.03, "cone": 50 },
            "upper_arm.l": { "radius": 0.05, "cone": 50 },
            "forearm.l": { "radius": 0.04, "hinge": [-10, 120] },
            "fore_paw.l": { "radius": 0.035, "tip": [0, -0.02, 0.08] },
            "thigh.l": { "radius": 0.06, "cone": 55 },
            "shin.l": { "radius": 0.045, "hinge": [-10, 110] },
            "hock.l": { "radius": 0.035, "hinge": [-10, 110] }
        } }"#;

    pub(super) fn level(_: f32, _: f32, _: f32) -> Option<f32> {
        Some(0.0)
    }

    /// The beast's rest pose's bones (model space).
    fn rest_joints(skeleton: &Skeleton) -> Vec<Rigid> {
        Pose::rest(skeleton).bone_transforms(skeleton)
    }

    pub(super) fn begun(lift: f32, velocity: Option<V3>) -> (Ragdoll, Skeleton) {
        let skeleton = beast();
        let mut ragdoll = Ragdoll::parse(BEAST, &skeleton).unwrap();
        let joints = rest_joints(&skeleton);
        let placement = Rigid::new(Quat::IDENTITY, V3::new(0.0, lift, 0.0));
        ragdoll.begin(&Start { joints: &joints, placement, before: None, velocity });
        (ragdoll, skeleton)
    }

    pub(super) const AROUND: Around = Around { ground: &level, gravity: 9.8, tie: None };

    #[test]
    fn it_binds_by_the_names_it_declares_mirroring_left_to_right() {
        let skeleton = beast();
        let ragdoll = Ragdoll::parse(BEAST, &skeleton).unwrap();
        assert_eq!(ragdoll.bodies(), 18, "12 named, the 6 `.l` ones mirrored to `.r`");
        let error = Ragdoll::parse(&BEAST.replace("\"tail\"", "\"tails\""), &skeleton).unwrap_err();
        assert!(error.contains("tails"), "{error}");
        let optional = Ragdoll::parse(&BEAST.replace("\"tail\"", "\"tails?\""), &skeleton).unwrap();
        assert_eq!(optional.bodies(), 17);
        let broken = BEAST.replace("\"spine\": {", "\"scapula.l\": { \"radius\": 0.03 }, \"spine_x?\": {");
        assert!(Ragdoll::parse(&broken, &skeleton).is_ok(), "a body between others hangs from the nearest above");
    }

    #[test]
    fn it_falls_settles_on_the_ground_and_sleeps() {
        let (mut ragdoll, _) = begun(1.0, None);
        let mut slept = None;
        for frame in 0..600 {
            ragdoll.step(1.0 / 60.0, &AROUND);
            if ragdoll.asleep() {
                slept = Some(frame);
                break;
            }
        }
        let slept = slept.expect("asleep within ten seconds");
        assert!(slept > 30, "not before it has fallen: frame {slept}");
        assert!(ragdoll.deepest() < 0.01, "nothing sunk into the ground: {}", ragdoll.deepest());
        assert!(ragdoll.centre().y < 0.45, "down on the ground: {:?}", ragdoll.centre());
        // Asleep it does not move.
        let at = ragdoll.centre();
        ragdoll.step(1.0 / 60.0, &AROUND);
        assert_eq!(ragdoll.centre(), at);
    }

    #[test]
    fn its_joints_hold_together_and_within_their_limits() {
        let (mut ragdoll, _) = begun(1.5, Some(V3::new(2.0, 3.0, 0.0)));
        ragdoll.push(V3::new(0.0, 2.4, 0.7), V3::new(0.0, 2.0, -5.0), 0.3, 8.0, false);
        let (mut gap, mut past) = (0.0f32, 0.0f32);
        for _ in 0..300 {
            ragdoll.step(1.0 / 60.0, &AROUND);
            gap = gap.max(ragdoll.widest_gap());
            past = past.max(ragdoll.worst_limit());
        }
        // A little open at the hardest landings (the limits have the last word, and the pose is
        // built from turns, so a gap never shows).
        assert!(gap < 0.04, "a joint stood open {gap} m");
        assert!(past < 8f32.to_radians(), "a joint went {}° past its limit", past.to_degrees());
    }

    #[test]
    fn its_pose_puts_each_bone_where_its_body_is() {
        let (mut ragdoll, skeleton) = begun(1.0, Some(V3::new(0.0, 2.0, 1.0)));
        for _ in 0..40 {
            ragdoll.step(1.0 / 60.0, &AROUND);
        }
        let frame = Rigid::new(Quat::from_axis_angle(V3::Y, 0.7), V3::new(3.0, 0.0, -2.0));
        let mut pose = Pose::rest(&skeleton);
        ragdoll.pose_into(&frame, &mut pose);
        let joints = pose.bone_transforms(&skeleton);
        for b in &ragdoll.bodies {
            let drawn = frame.then(&joints[b.bone]);
            let body = b.transform();
            assert!((drawn.translation - body.translation).length() < 0.02, "bone {} drawn off its body", b.bone);
            assert!(drawn.rotation.dot(body.rotation).abs() > 0.999, "bone {} turned off its body", b.bone);
        }
    }

    #[test]
    fn it_carries_on_moving_as_it_was() {
        let skeleton = beast();
        let mut ragdoll = Ragdoll::parse(BEAST, &skeleton).unwrap();
        let joints = rest_joints(&skeleton);
        let dt = 1.0 / 60.0;
        let before = Rigid::new(Quat::IDENTITY, V3::new(0.0, 0.0, -3.0 * dt));
        ragdoll.begin(&Start {
            joints: &joints,
            placement: Rigid::IDENTITY,
            before: Some((&joints, before, dt)),
            velocity: None,
        });
        assert!((ragdoll.velocity() - V3::new(0.0, 0.0, 3.0)).length() < 1e-3, "{:?}", ragdoll.velocity());
        // And as the caller says the whole moves, instead.
        ragdoll.begin(&Start {
            joints: &joints,
            placement: Rigid::IDENTITY,
            before: Some((&joints, before, dt)),
            velocity: Some(V3::new(4.0, 2.0, 0.0)),
        });
        assert!((ragdoll.velocity() - V3::new(4.0, 2.0, 0.0)).length() < 1e-3, "{:?}", ragdoll.velocity());
    }

    #[test]
    fn a_blow_bends_and_turns_it_and_keeps_its_centre_where_asked() {
        let (mut ragdoll, _) = begun(0.0, Some(V3::ZERO));
        let head = ragdoll.bodies.iter().position(|b| b.bone == 4).unwrap();
        ragdoll.push(V3::new(0.0, 1.0, 0.75), V3::new(0.0, 0.0, -4.0), 0.25, 8.0, true);
        assert!(ragdoll.velocity().length() < 1e-3, "the centre kept: {:?}", ragdoll.velocity());
        assert!(ragdoll.bodies[head].v.z < -2.0, "the head thrown back: {:?}", ragdoll.bodies[head].v);
        let hips = &ragdoll.bodies[0];
        assert!(hips.v.z > -0.5, "the far end hardly: {:?}", hips.v);
        // Not kept: the whole moves with it.
        let (mut ragdoll, _) = begun(0.0, Some(V3::ZERO));
        ragdoll.push(V3::new(0.0, 1.0, 0.75), V3::new(0.0, 0.0, -2.0), 0.25, 8.0, false);
        assert!(ragdoll.velocity().z < -1.0, "{:?}", ragdoll.velocity());
    }

    #[test]
    fn a_long_frame_never_blows_it_up() {
        for dt in [0.25, 1.0, 10.0, f32::NAN, 0.0, 1e-6] {
            let (mut ragdoll, _) = begun(1.0, Some(V3::new(5.0, 6.0, -3.0)));
            ragdoll.push(V3::new(0.0, 1.8, 0.7), V3::new(0.0, 5.0, -9.0), 0.3, 12.0, false);
            for _ in 0..40 {
                ragdoll.step(dt, &AROUND);
                assert!(ragdoll.fastest() <= ragdoll.solver.max_speed + 1e-3);
                let c = ragdoll.centre();
                assert!(c.x.is_finite() && c.y.is_finite() && c.z.is_finite(), "dt {dt}: {c:?}");
                assert!(ragdoll.widest_gap() < 0.05, "dt {dt}: a joint stood open {}", ragdoll.widest_gap());
            }
            assert!(ragdoll.centre().length() < 40.0, "dt {dt}: flew off to {:?}", ragdoll.centre());
        }
        // Frames of every length in turn.
        let (mut ragdoll, _) = begun(1.0, Some(V3::new(1.0, 4.0, 0.0)));
        for i in 0..600 {
            let dt = [0.004, 0.016, 0.033, 0.1, 0.0, 0.25][i % 6];
            ragdoll.step(dt, &AROUND);
            assert!(ragdoll.widest_gap() < 0.06, "a joint stood open {}", ragdoll.widest_gap());
        }
        assert!(ragdoll.deepest() < 0.02);
    }

    #[test]
    fn its_tie_keeps_it_near_and_wakes_it() {
        let (mut ragdoll, _) = begun(0.5, Some(V3::new(6.0, 0.0, 0.0)));
        let tie = Tie { at: V3::new(0.0, 0.0, 0.0), slack: 0.4, time: 0.2 };
        let around = Around { ground: &level, gravity: 9.8, tie: Some(tie) };
        for _ in 0..600 {
            ragdoll.step(1.0 / 60.0, &around);
        }
        let c = ragdoll.centre();
        assert!(V3::new(c.x, 0.0, c.z).length() < 0.45, "held within its slack: {c:?}");
        assert!(ragdoll.asleep());
        // The rules' body slides on: it follows, and lies down again there.
        let tie = Tie { at: V3::new(3.0, 0.0, 1.0), ..tie };
        let around = Around { tie: Some(tie), ..around };
        ragdoll.step(1.0 / 60.0, &around);
        assert!(!ragdoll.asleep(), "woken");
        for _ in 0..600 {
            ragdoll.step(1.0 / 60.0, &around);
        }
        let c = ragdoll.centre() - tie.at;
        assert!(V3::new(c.x, 0.0, c.z).length() < 0.45, "followed: {c:?}");
        assert!(ragdoll.deepest() < 0.01);
    }

    #[test]
    fn it_rests_on_the_ground_where_the_ground_is() {
        // A step: half the world a metre up.
        let ground = |x: f32, _: f32, top: f32| Some(if x > 0.3 && top >= 1.0 { 1.0 } else { 0.0 });
        let (mut ragdoll, _) = begun(1.6, Some(V3::new(1.0, 0.0, 0.0)));
        let around = Around { ground: &ground, gravity: 9.8, tie: None };
        for _ in 0..600 {
            ragdoll.step(1.0 / 60.0, &around);
        }
        assert!(ragdoll.deepest() < 0.02, "{}", ragdoll.deepest());
    }

    /// A chain of ten segments (a serpent): thrown, it bends along its length within its cones and
    /// lies down along the ground, never folded on itself.
    #[test]
    fn a_chain_whips_and_lies_down_without_folding() {
        use crate::recipe::Bone;
        let mut bones = Vec::new();
        for i in 0..11 {
            bones.push(Bone {
                name: format!("seg.{i:02}"),
                parent: (i > 0).then(|| i - 1),
                at: V3::new(0.0, 0.3, 1.5 - 0.3 * i as f32),
            });
        }
        let skeleton = Skeleton { bones };
        let names: Vec<String> = (0..10)
            .map(|i| {
                format!("\"seg.{i:02}\": {{ \"radius\": 0.07, \"cone\": 25, \"twist\": [-5, 5], \"stiffness\": 2 }}")
            })
            .collect();
        let json = format!("{{ \"bones\": {{ {} }} }}", names.join(", "));
        let mut ragdoll = Ragdoll::parse(&json, &skeleton).unwrap();
        let joints = Pose::rest(&skeleton).bone_transforms(&skeleton);
        ragdoll.begin(&Start {
            joints: &joints,
            placement: Rigid::IDENTITY,
            before: None,
            velocity: Some(V3::new(0.0, 4.0, 0.0)),
        });
        ragdoll.push(V3::new(0.0, 0.3, 1.5), V3::new(4.0, 0.0, 0.0), 0.5, 10.0, true);
        let mut past = 0.0f32;
        for _ in 0..600 {
            ragdoll.step(1.0 / 60.0, &AROUND);
            past = past.max(ragdoll.worst_limit());
        }
        assert!(past < 6f32.to_radians(), "a joint went {}° past its cone", past.to_degrees());
        assert!(ragdoll.asleep());
        let ends = (ragdoll.bodies[0].x - ragdoll.bodies[9].x).length();
        assert!(ends > 1.8, "lies along the ground, not folded: its ends {ends} m apart");
    }
}
