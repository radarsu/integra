//! Slung gear: rigid gear worn off the body (a great blade across the back, a gourd, a quiver)
//! that hangs from a bone of its own and is kept out of the body that wears it.
//!
//! Gear welded to one bone (`chest`) is only right while the body keeps the shape it had at rest:
//! as soon as the hips turn under the chest, or the thighs swing up behind, the body goes into it
//! (a blade's lower end through the seat). A **slung** bone (`"slung": true`, with a `parent` it
//! hangs from and its joint where the sling holds the gear: the pivot) is posed after the rest of
//! the skeleton, every frame, by turning and shifting its gear just out of the body:
//!
//! ```text
//! bake:  gear  = the slung bone's parts flagged `collider` (cloth::part_shape; a thin box keeps
//!                the body on the side its parent's joint is on, so it is passed only round its edges)
//!        sentinels = the visible surface of the trunk and thighs within REACH of the gear at rest,
//!                one per CELL, each with its skinning and the clearance it keeps (its rest distance,
//!                clamped to −PRESS..MARGIN)
//! draw:  SlingState::step(joints, skinning, dt): skin the sentinels as the renderer does (one too
//!        far from the gear for the body to reach it soon is looked at again only once it could:
//!        REACH_SPEED); ease the gear's offset (a turn about the pivot and a shift) back towards
//!        none over SETTLE_S; push it out of every sentinel closer than its clearance
//!        (position-based, the pivot holding the gear more than the body pushing it: a contact far
//!        out turns it, one near the pivot shifts it); write the bone's joint and skinning transform
//! ```
//!
//! Its gear is also **meshed apart** from the rest of the model at bake (`Field::only`): resting
//! on the body, a union with it would weld the two into one surface, torn as soon as the gear
//! moves.
//!
//! The gear only ever moves out of the body, never into it, and comes back to where its bone
//! holds it as the body moves away. What it rests on at rest it may press into by at most
//! [`PRESS`] (cloth and flesh give under it); deeper is an authoring error (the bake warns, and it
//! is pushed out when drawn). Its gear is rigid on it (`separate`: neither the skin under it nor a
//! garment it meets lends it weights, so it never bends with the body), and nothing else follows
//! it. Only the trunk and thighs push: an arm or a leg swinging round it would knock it about (and
//! may pass behind it, where pushing would drive it into the back).
//! Cloth colliding with the gear (`cloth`) rides the slung bone, so it follows.
//!
//! Presentation only: a function of the pose and of the offset it held, nothing the game reads.

use std::collections::hash_map::{Entry, HashMap};

use crate::anim::humanoid::{self, bone};
use crate::bake::{HAIR, Vertex};
use crate::cloth::{CLOTH, ColliderShape};
use crate::math::{Quat, Rigid, V3};
use crate::recipe::{Model, Skeleton};

/// The clearance a sentinel keeps from the gear when it had more at rest (metres).
pub const MARGIN: f32 = 0.003;
/// How far the gear may press into what it rests on (metres): a sentinel inside it at rest keeps
/// that depth up to this, never more.
pub const PRESS: f32 = 0.004;
/// Body surface this close to the gear at rest (metres) can push it (a thigh swung back reaches
/// a blade's tip from this far).
const REACH: f32 = 0.2;
/// Sentinels are about this far apart (metres): the surface's nearest point to the gear per cell
/// of this size, within [`NEAR`] of the gear at rest; further out (where only a limb swinging in
/// meets it, broadside) [`FAR_CELL`].
const CELL: f32 = 0.03;
const NEAR: f32 = 0.06;
const FAR_CELL: f32 = 0.04;
/// The most sentinels one slung bone keeps (its nearest to the gear).
pub const MAX_SENTINELS: usize = 768;
/// How long the gear takes to ease back to where its bone holds it (seconds, the time constant).
pub const SETTLE_S: f32 = 0.12;
/// How freely the sling lets the gear shift, against turning about the pivot (1: as freely as a
/// free body of its size).
const GIVE: f32 = 0.4;
/// The most the gear is ever turned (radians) and shifted (metres) out of the body: a pose it
/// cannot get out of in that shows it through the body rather than the gear flung about.
const MAX_TURN: f32 = 0.6;
const MAX_SHIFT: f32 = 0.08;
/// Rounds of pushing per step, over the sentinels near enough to touch it ([`SLACK`]).
const ROUNDS: usize = 8;
const SLACK: f32 = 0.015;

/// A slung bone and what keeps its gear out of the body, baked.
#[derive(Clone, Debug, PartialEq)]
pub struct Sling {
    pub bone: u8,
    /// Its gear at rest (model space).
    pub gear: Vec<Gear>,
    /// How much a push turns it rather than shifts it: its inverse moment of inertia over its
    /// inverse mass (1/m²), from its size about the pivot.
    pub turn: f32,
    pub sentinels: Vec<Sentinel>,
    /// Per solid of its gear, a sphere round it (centre, radius): what spares measuring most.
    pub bounds: Vec<(V3, f32)>,
}

impl Sling {
    pub fn new(bone: u8, gear: Vec<Gear>, turn: f32, sentinels: Vec<Sentinel>) -> Sling {
        let bounds = gear.iter().map(Gear::bound).collect();
        Sling { bone, gear, turn, sentinels, bounds }
    }
}

/// A solid of gear: a shape riding the slung bone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gear {
    pub shape: ColliderShape,
    /// A thin box's side the body is on (+1: its local +z, −1: its −z); 0 for any other shape.
    pub side: f32,
}

/// A point of the body's surface that pushes the gear.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sentinel {
    /// Rest position (model space) and skinning, as its vertex has them.
    pub rest: V3,
    pub joints: [u8; 4],
    pub weights: [u8; 4],
    pub centre: V3,
    /// The least distance from the gear it keeps (metres; negative: that deep inside).
    pub clearance: f32,
}

impl Gear {
    /// Signed distance of `p` (metres, negative inside), the body's side of a thin box counted as
    /// outside: over its outline, a point is as far as it is on the body's side of the box.
    pub fn distance(&self, p: V3) -> f32 {
        match self.shape {
            ColliderShape::Box { c, rotation, core, round } if self.side != 0.0 => {
                let q = rotation.conjugate().rotate(p - c);
                if q.x.abs() < core.x + round && q.y.abs() < core.y + round {
                    self.side * q.z - core.z - round
                } else {
                    self.shape.distance(p)
                }
            }
            _ => self.shape.distance(p),
        }
    }

    /// Which way out of it `p` lies (unit): along which [`Gear::distance`] grows.
    fn normal(&self, p: V3) -> V3 {
        match self.shape {
            ColliderShape::Capsule { a, b, .. } => {
                let (q, _) = integra_math::vec::closest_on_segment(a.to_array(), b.to_array(), p.to_array());
                (p - V3::from(q)).normalize_or(V3::Y)
            }
            ColliderShape::Box { c, rotation, core, round } => {
                let q = rotation.conjugate().rotate(p - c);
                let over = q.x.abs() < core.x + round && q.y.abs() < core.y + round;
                let sign = |v: f32| if v < 0.0 { -1.0 } else { 1.0 };
                let local = if self.side != 0.0 && over {
                    V3::new(0.0, 0.0, self.side)
                } else {
                    let e = q.abs() - core;
                    if e.max_element() > 0.0 {
                        let out = e.max(V3::ZERO);
                        V3::new(out.x * sign(q.x), out.y * sign(q.y), out.z * sign(q.z)).normalize()
                    } else if e.x >= e.y && e.x >= e.z {
                        V3::new(sign(q.x), 0.0, 0.0)
                    } else if e.y >= e.z {
                        V3::new(0.0, sign(q.y), 0.0)
                    } else {
                        V3::new(0.0, 0.0, sign(q.z))
                    }
                };
                rotation.rotate(local)
            }
            ColliderShape::Ellipsoid { .. } => {
                let h = 1e-3;
                let d = |o: V3| self.shape.distance(p + o) - self.shape.distance(p - o);
                V3::new(d(V3::X * h), d(V3::Y * h), d(V3::Z * h)).normalize_or(V3::Y)
            }
        }
    }

    /// A sphere round it: centre and radius.
    fn bound(&self) -> (V3, f32) {
        match self.shape {
            ColliderShape::Capsule { a, b, ra, rb } => ((a + b) * 0.5, (b - a).length() * 0.5 + ra.max(rb)),
            ColliderShape::Box { c, core, round, .. } => (c, core.length() + round),
            ColliderShape::Ellipsoid { c, r, .. } => (c, r.max_element()),
        }
    }
}

impl Sling {
    /// How far `p` (the gear's rest frame) is from its gear, and which of its solids is nearest.
    pub fn distance(&self, p: V3) -> (f32, usize) {
        let mut best = (f32::INFINITY, 0);
        for (i, (g, (c, r))) in self.gear.iter().zip(&self.bounds).enumerate() {
            // No nearer than its bounding sphere: past the best, it cannot be the nearest.
            if (p - *c).length() - r >= best.0 {
                continue;
            }
            let d = g.distance(p);
            if d < best.0 {
                best = (d, i);
            }
        }
        best
    }
}

/// What baking the slung bones makes: their slings, and what an author should hear.
pub(crate) struct Built {
    pub slings: Vec<Sling>,
    pub warnings: Vec<String>,
}

/// The slings of `model`'s slung bones, their sentinels taken from `surface` (the visible surface
/// baked so far: no hair, no cloth).
pub(crate) fn build(model: &Model, surface: &[Vertex]) -> Result<Built, String> {
    let skeleton = &model.skeleton;
    let mut built = Built { slings: Vec::new(), warnings: Vec::new() };
    // What can push gear: the trunk and the thighs (by the humanoid rig's names).
    let pushes = |b: usize| {
        skeleton.bones.get(b).and_then(|b| humanoid::index(&b.name)).is_some_and(|c| {
            matches!(c, bone::HIPS | bone::SPINE | bone::CHEST | bone::NECK | bone::THIGH_L | bone::THIGH_R)
        })
    };
    for &slung in &model.slung {
        let name = &skeleton.bones[slung].name;
        let inside = skeleton.bones[slung].parent.map_or(skeleton.bones[slung].at, |p| skeleton.bones[p].at);
        let gear: Vec<Gear> = model
            .parts
            .iter()
            .filter(|p| p.bone == slung && p.collider)
            .filter_map(crate::cloth::part_shape)
            .map(|shape| {
                let side = match shape {
                    ColliderShape::Box { c, rotation, .. } if shape.thin() => {
                        if rotation.conjugate().rotate(inside - c).z < 0.0 { -1.0 } else { 1.0 }
                    }
                    _ => 0.0,
                };
                Gear { shape, side }
            })
            .collect();
        if gear.is_empty() {
            return Err(format!("slung bone `{name}` carries no gear: flag the parts it carries `\"collider\": true`"));
        }
        let pivot = skeleton.bones[slung].at;
        let reach = gear.iter().map(|g| g.bound()).map(|(c, r)| (c - pivot).length() + r).fold(0.0f32, f32::max);
        let mut sling = Sling::new(slung as u8, gear, 3.0 / reach.max(0.05).powi(2), Vec::new());
        // The surface near it, one point per cell: the cell's nearest to the gear.
        let mut cells: HashMap<[i32; 4], usize> = HashMap::new();
        let mut sentinels: Vec<Sentinel> = Vec::new();
        for v in surface {
            if v.material & (HAIR | CLOTH) != 0 {
                continue;
            }
            let bones = (0..4).filter(|&s| v.weights[s] > 0).map(|s| v.joints[s] as usize);
            if bones.clone().any(|b| model.slung.contains(&b)) {
                continue;
            }
            let dominant = (0..4).max_by_key(|&s| v.weights[s]).map(|s| v.joints[s] as usize);
            if !dominant.is_some_and(pushes) {
                continue;
            }
            let p = V3::from(v.position);
            let (d, _) = sling.distance(p);
            if d >= REACH {
                continue;
            }
            let (far, cell) = if d < NEAR { (0, CELL) } else { (1, FAR_CELL) };
            let [x, y, z] = [p.x, p.y, p.z].map(|x| (x / cell).floor() as i32);
            let key = [x, y, z, far];
            let sentinel =
                Sentinel { rest: p, joints: v.joints, weights: v.weights, centre: V3::from(v.centre), clearance: d };
            match cells.entry(key) {
                Entry::Occupied(cell) => {
                    let kept = &mut sentinels[*cell.get()];
                    if d < kept.clearance {
                        *kept = sentinel;
                    }
                }
                Entry::Vacant(cell) => {
                    cell.insert(sentinels.len());
                    sentinels.push(sentinel);
                }
            }
        }
        // Those as near and as high stay as the surface has them.
        sentinels.sort_by(|a, b| a.clearance.total_cmp(&b.clearance).then(a.rest.y.total_cmp(&b.rest.y)));
        sentinels.truncate(MAX_SENTINELS);
        if sentinels.is_empty() {
            built.warnings.push(format!("slung bone `{name}`: no body near its gear to rest on (it hangs where its bone holds it)"));
        } else if sentinels[0].clearance < -PRESS {
            built.warnings.push(format!(
                "slung bone `{name}`: its gear is {:.1} cm inside the body at rest (pushed out when drawn): fit it clear",
                -sentinels[0].clearance * 100.0
            ));
        }
        for s in &mut sentinels {
            s.clearance = s.clearance.clamp(-PRESS, MARGIN);
        }
        sling.sentinels = sentinels;
        built.slings.push(sling);
    }
    Ok(built)
}

/// Keep a part's vertex `v` (of a part on bone `owner`) to its side of the slung bones in
/// `slung`: a slung bone's gear rigid on it, anything else off it.
pub(crate) fn separate(v: &mut Vertex, owner: Option<usize>, slung: &[usize]) {
    if let Some(bone) = owner.filter(|b| slung.contains(b)) {
        v.joints = [bone as u8, 0, 0, 0];
        v.weights = [255, 0, 0, 0];
        v.centre = v.position;
        return;
    }
    let on = |s: usize| v.weights[s] > 0 && slung.contains(&(v.joints[s] as usize));
    if !(0..4).any(on) {
        return;
    }
    let mut kept: Vec<(usize, f32)> =
        (0..4).filter(|&s| v.weights[s] > 0 && !on(s)).map(|s| (v.joints[s] as usize, v.weights[s] as f32)).collect();
    let total: f32 = kept.iter().map(|k| k.1).sum();
    if total <= 0.0 {
        kept = vec![(owner.unwrap_or(0), 1.0)];
    } else {
        kept.iter_mut().for_each(|k| k.1 /= total);
    }
    kept.sort_by(|a, b| b.1.total_cmp(&a.1));
    (v.joints, v.weights) = crate::bake::quantise_weights(&kept);
}

/// The slung gear of one drawn figure: how far each sling's gear is turned and shifted from where
/// its bone holds it (a turn about the pivot, then a shift; the gear's rest frame).
#[derive(Clone, Debug, Default)]
pub struct SlingState {
    held: Vec<(Quat, V3)>,
    /// Per sling, per sentinel: how many more steps it is left unlooked at (too far from the gear
    /// for the body to have brought it there sooner: [`REACH_SPEED`]).
    due: Vec<Vec<u8>>,
    /// Reused each step: every bone's rest → posed transform (and its rotation and rows, to
    /// blend), and the sentinels that may touch.
    bones: Vec<Rigid>,
    rows: Vec<[[f32; 4]; 3]>,
    near: Vec<(V3, f32)>,
}

/// The fastest the body is taken to move against its gear (m/s): a sentinel `x` metres further
/// from the gear than it may touch is next looked at `x / (REACH_SPEED · dt)` steps on.
const REACH_SPEED: f32 = 1.5;

impl SlingState {
    pub fn new(slings: &[Sling]) -> SlingState {
        SlingState {
            held: vec![(Quat::IDENTITY, V3::ZERO); slings.len()],
            due: slings.iter().map(|s| vec![0; s.sentinels.len()]).collect(),
            ..SlingState::default()
        }
    }

    /// Pose the slung bones of a figure posed as `joints` and `skinning` (each bone's transform and
    /// its skinning, model space, as [`crate::Pose::skinning_into`] leaves them) `dt` seconds after
    /// the last step (infinite: as if it had stood so a long while): their joints and skinning are
    /// rewritten with their gear out of the body.
    pub fn step(
        &mut self,
        slings: &[Sling],
        skeleton: &Skeleton,
        joints: &mut [Rigid],
        skinning: &mut [Rigid],
        dt: f32,
    ) {
        if slings.is_empty() || joints.len() != skeleton.bones.len() || skinning.len() != joints.len() {
            return;
        }
        if self.held.len() != slings.len() {
            *self = SlingState::new(slings);
        }
        if self.due.iter().zip(slings).any(|(due, s)| due.len() != s.sentinels.len()) {
            *self = SlingState::new(slings);
        }
        self.bones.clear();
        self.bones.extend_from_slice(skinning);
        self.rows.clear();
        self.rows.extend(self.bones.iter().map(|b| {
            let m = b.to_cols();
            [0, 1, 2].map(|r| [m[0][r], m[1][r], m[2][r], m[3][r]])
        }));
        let ease = if dt.is_finite() { 1.0 - (-dt.max(0.0) / SETTLE_S).exp() } else { 1.0 };
        // How far the body may come towards the gear in a step: none to wait for a still.
        let stride = if dt.is_finite() { REACH_SPEED * dt.max(1e-3) } else { f32::INFINITY };
        for ((sling, held), due) in slings.iter().zip(&mut self.held).zip(&mut self.due) {
            let g = sling.bone as usize;
            let pivot = skeleton.bones[g].at;
            let driven = self.bones[g];
            let back = driven.inverse();
            let (mut turn, mut shift) = (held.0.slerp(Quat::IDENTITY, ease), held.1 * (1.0 - ease));
            // The sentinels as the body has them now, in the gear's rest frame (where its bone
            // alone would hold it): those near enough to touch it.
            self.near.clear();
            for (s, due) in sling.sentinels.iter().zip(due.iter_mut()) {
                if *due > 0 {
                    *due -= 1;
                    continue;
                }
                let u = back.apply(skin(&self.bones, &self.rows, s));
                let v = turn.conjugate().rotate(u - pivot - shift) + pivot;
                let slack = sling.distance(v).0 - s.clearance - SLACK;
                if slack < 0.0 {
                    self.near.push((u, s.clearance));
                } else {
                    *due = (slack / stride).min(u8::MAX as f32) as u8;
                }
            }
            // Push it out of each: as much as it moves at that point, shared between turning about
            // the pivot (where it is now) and shifting by how far out the point is.
            for _ in 0..ROUNDS {
                let mut pushed = false;
                for &(u, clearance) in &self.near {
                    let v = turn.conjugate().rotate(u - pivot - shift) + pivot;
                    let (d, k) = sling.distance(v);
                    let depth = clearance - d;
                    if depth <= 1e-5 {
                        continue;
                    }
                    let n = turn.rotate(sling.gear[k].normal(v));
                    let lever = (u - pivot - shift).cross(n);
                    let lambda = depth / (GIVE + lever.dot(lever) * sling.turn);
                    shift = shift - n * (lambda * GIVE);
                    turn = (Quat::from_scaled_axis(lever * (-lambda * sling.turn)) * turn).normalize();
                    pushed = true;
                }
                if !pushed {
                    break;
                }
            }
            let angle = turn.angle();
            if angle > MAX_TURN {
                turn = turn.scale(MAX_TURN / angle);
            }
            if shift.length() > MAX_SHIFT {
                shift = shift.normalize() * MAX_SHIFT;
            }
            *held = (turn, shift);
            // Rest → posed: where its bone holds it, after the offset (`x ↦ turn (x − pivot) + pivot + shift`).
            let offset = Rigid::new(turn, pivot + shift - turn.rotate(pivot));
            let posed = driven.then(&offset);
            skinning[g] = Rigid::new(posed.rotation.normalize(), posed.translation);
            joints[g] = posed.then(&Rigid::new(Quat::IDENTITY, pivot));
        }
    }
}

/// Where the body has sentinel `s` (model space), skinned as the renderer skins it (centres of
/// rotation: `deform::skin_point`), its bones' blend taken from their `rows` (3×4).
fn skin(bones: &[Rigid], rows: &[[[f32; 4]; 3]], s: &Sentinel) -> V3 {
    if s.weights[0] == 255 {
        return bones[s.joints[0] as usize].apply(s.rest);
    }
    let first = bones[s.joints[0] as usize].rotation;
    let (mut m, mut q) = ([[0.0f32; 4]; 3], [0.0f32; 4]);
    for k in 0..4 {
        if s.weights[k] == 0 {
            continue;
        }
        let w = s.weights[k] as f32 / 255.0;
        let j = s.joints[k] as usize;
        for (row, bone) in m.iter_mut().zip(&rows[j]) {
            for (a, b) in row.iter_mut().zip(bone) {
                *a += b * w;
            }
        }
        let r = bones[j].rotation;
        let w = if r.dot(first) < 0.0 { -w } else { w };
        for (a, b) in q.iter_mut().zip([r.x, r.y, r.z, r.w]) {
            *a += b * w;
        }
    }
    let c = s.centre;
    let centre = V3::new(
        m[0][0] * c.x + m[0][1] * c.y + m[0][2] * c.z + m[0][3],
        m[1][0] * c.x + m[1][1] * c.y + m[1][2] * c.z + m[1][3],
        m[2][0] * c.x + m[2][1] * c.y + m[2][2] * c.z + m[2][3],
    );
    let q = Quat { x: q[0], y: q[1], z: q[2], w: q[3] };
    let turn = if q.dot(q) < 1e-16 { first } else { q.normalize() };
    turn.rotate(s.rest - c) + centre
}

/// [`SlingState::step`] for a pose alone (a still, a measure): the gear pushed out of the body
/// from where its bone holds it.
pub fn settle(slings: &[Sling], skeleton: &Skeleton, joints: &mut [Rigid], skinning: &mut [Rigid]) {
    SlingState::new(slings).step(slings, skeleton, joints, skinning, f32::INFINITY);
}
