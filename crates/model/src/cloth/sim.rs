//! The cloth solver: small-step XPBD in world space (see the module docs of [`super`]).

use super::{CLOTH, Cloth, ColliderShape, NONE, Particle, normals};
use crate::bake::Vertex;
use crate::deform::{Skinning, skin_point};
use crate::math::{Quat, Rigid, V3};

/// Seconds per substep: 120 a second (two a frame at 60 fps), one constraint pass each.
pub const SUBSTEP: f32 = 1.0 / 120.0;
/// The most substeps one [`ClothState::step`] takes (a longer frame drops the rest of its time).
const MAX_SUBSTEPS: u32 = 8;
/// Pins moving further than this (metres) in one step are a teleport: the cloth starts over.
const TELEPORT: f32 = 1.5;
/// Fastest a particle may move, m/s.
const MAX_SPEED: f32 = 40.0;
/// Drag per second for drag 1 on 1 kg/m² cloth, per m/s of air across it.
const DRAG: f32 = 2.0;
const GRAVITY: f32 = 9.81;

/// What a state has done, for profiling.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stats {
    pub steps: u64,
    pub substeps: u64,
    pub resets: u64,
}

/// One drawn instance's cloth, simulated.
#[derive(Clone, Debug)]
pub struct ClothState {
    /// Particles, world space.
    x: Vec<V3>,
    v: Vec<V3>,
    prev: Vec<V3>,
    /// Where skinning puts each particle (world), at the last step and at this one.
    goal_from: Vec<V3>,
    goal_to: Vec<V3>,
    normals: Vec<V3>,
    /// Colliders placed (world), at the last step and at this one.
    placed_from: Vec<Placed>,
    placed_to: Vec<Placed>,
    /// This substep's colliders.
    live: Vec<Live>,
    /// Per particle, the sides it keeps to of the thin boxes in its slots (as [`Particle::sides`]).
    sides: Vec<u8>,
    /// Model → world at the last step.
    transform: Rigid,
    /// Time not yet simulated.
    clock: f32,
    started: bool,
    pub stats: Stats,
}

impl ClothState {
    pub fn new(cloth: &Cloth) -> ClothState {
        let n = cloth.particles.len();
        let c = cloth.colliders.len();
        ClothState {
            x: vec![V3::ZERO; n],
            v: vec![V3::ZERO; n],
            prev: vec![V3::ZERO; n],
            goal_from: vec![V3::ZERO; n],
            goal_to: vec![V3::ZERO; n],
            normals: vec![V3::Y; n],
            placed_from: vec![Placed::default(); c],
            placed_to: vec![Placed::default(); c],
            live: Vec::with_capacity(c),
            sides: cloth.particles.iter().map(|p| p.sides).collect(),
            transform: Rigid::IDENTITY,
            clock: 0.0,
            started: false,
            stats: Stats::default(),
        }
    }

    /// Start over at the next step: every particle where skinning puts it, at rest.
    pub fn reset(&mut self) {
        self.started = false;
    }

    /// Particles, world space.
    pub fn positions(&self) -> &[V3] {
        &self.x
    }

    /// Advance by `dt` seconds to a new pose: `skinning` the per-bone transforms the renderer gets
    /// (rest → posed, model space: `Pose::skinning_into`), `transform` the model's placement
    /// (model → world, rigid), `wind` the air's velocity (m/s, world).
    pub fn step(&mut self, cloth: &Cloth, skinning: &[Rigid], transform: &Rigid, dt: f32, wind: V3) {
        if cloth.particles.len() != self.x.len() {
            *self = ClothState::new(cloth);
        }
        self.stats.steps += 1;
        self.transform = *transform;
        let bone = |b: u8| skinning.get(b as usize).copied().unwrap_or(Rigid::IDENTITY);
        // Pins are skinned exactly like the body under them; the rest only need a goal for their
        // reach, which their strongest bone gives well enough (and far more cheaply).
        for (goal, p) in self.goal_to.iter_mut().zip(&cloth.particles) {
            let posed = if p.inv_mass == 0.0 {
                skin_point(skinning, p.joints, p.weights, p.rest, p.centre, Skinning::CentreOfRotation)
            } else {
                bone(p.joints[0]).apply(p.rest)
            };
            *goal = transform.apply(posed);
        }
        for (placed, c) in self.placed_to.iter_mut().zip(&cloth.colliders) {
            let to_world = transform.then(&bone(c.bone));
            *placed = match c.shape {
                ColliderShape::Capsule { a, b, .. } => {
                    Placed { a: to_world.apply(a), b: to_world.apply(b), rotation: Quat::IDENTITY }
                }
                ColliderShape::Box { c, rotation, .. } | ColliderShape::Ellipsoid { c, rotation, .. } => {
                    Placed { a: to_world.apply(c), b: V3::ZERO, rotation: to_world.rotation * rotation }
                }
            };
        }
        let jumped = self.started
            && cloth
                .particles
                .iter()
                .zip(self.goal_from.iter().zip(&self.goal_to))
                .any(|(p, (a, b))| p.inv_mass == 0.0 && (*a - *b).length() > TELEPORT);
        if !self.started || jumped || !self.x.iter().all(|p| p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) {
            self.x.copy_from_slice(&self.goal_to);
            self.prev.copy_from_slice(&self.goal_to);
            self.v.iter_mut().for_each(|v| *v = V3::ZERO);
            self.goal_from.copy_from_slice(&self.goal_to);
            self.placed_from.copy_from_slice(&self.placed_to);
            self.sides.iter_mut().zip(&cloth.particles).for_each(|(s, p)| *s = p.sides);
            self.started = true;
            self.clock = 0.0;
            self.stats.resets += 1;
            self.update_normals(cloth);
            if dt <= 0.0 {
                return;
            }
        }
        self.clock += dt.max(0.0);
        let mut n = (self.clock / SUBSTEP).floor() as u32;
        self.clock -= n as f32 * SUBSTEP;
        if n > MAX_SUBSTEPS {
            n = MAX_SUBSTEPS;
            self.clock = 0.0;
        }
        for k in 1..=n {
            self.substep(cloth, k as f32 / n as f32, wind);
        }
        self.stats.substeps += n as u64;
        if n > 0 {
            self.goal_from.copy_from_slice(&self.goal_to);
            self.placed_from.copy_from_slice(&self.placed_to);
            self.update_normals(cloth);
        }
    }

    fn update_normals(&mut self, cloth: &Cloth) {
        normals::update(
            bytemuck::cast_slice(&self.x),
            cloth.triangles(),
            bytemuck::cast_slice_mut(&mut self.normals),
            &cloth.normal_grids,
        );
    }

    /// One substep, `s` of the way (0..1] from the last step's pose to this one's.
    fn substep(&mut self, cloth: &Cloth, s: f32, wind: V3) {
        let h = SUBSTEP;
        let gravity = V3::new(0.0, -GRAVITY, 0.0);
        // Predict.
        for piece in &cloth.pieces {
            let p = &piece.params;
            let drag = (p.drag * DRAG / p.mass * h).min(1.0);
            let damping = (1.0 - p.damping * h).max(0.0);
            for i in piece.start as usize..piece.end as usize {
                let goal = self.goal_from[i].lerp(self.goal_to[i], s);
                self.prev[i] = self.x[i];
                if cloth.particles[i].inv_mass == 0.0 {
                    self.x[i] = goal;
                    continue;
                }
                let n = self.normals[i];
                let mut v = self.v[i];
                // Air pushes on the cloth's face, against its motion through the air.
                v = v - n * (n.dot(v - wind) * drag);
                v = v * damping + gravity * (p.gravity * h);
                self.v[i] = v;
                self.x[i] += v * h;
            }
        }
        // Constraints, in order from the pins outwards.
        let (x, particles) = (&mut self.x, &cloth.particles);
        for c in &cloth.constraints {
            let (a, b) = (c.a as usize, c.b as usize);
            let (wa, wb) = (particles[a].inv_mass, particles[b].inv_mass);
            let w = wa + wb;
            let d = x[b] - x[a];
            let length = d.length();
            if length < 1e-9 {
                continue;
            }
            let k = (length - c.rest) / length * c.stiffness / w;
            x[a] += d * (k * wa);
            x[b] += d * (-k * wb);
        }
        // Colliders where they are this substep.
        let live = &mut self.live;
        live.clear();
        live.extend(cloth.colliders.iter().zip(self.placed_from.iter().zip(&self.placed_to)).map(|(c, (from, to))| {
            match c.shape {
                ColliderShape::Capsule { ra, rb, .. } => {
                    let (a, b) = (from.a.lerp(to.a, s), from.b.lerp(to.b, s));
                    let ab = b - a;
                    Live::Capsule { a, ab, inv: 1.0 / ab.dot(ab).max(1e-12), ra, dr: rb - ra }
                }
                ColliderShape::Box { core, round, .. } => Live::Box {
                    c: from.a.lerp(to.a, s),
                    axes: axes(from.rotation.nlerp(to.rotation, s)),
                    core,
                    round,
                    thin: c.shape.thin(),
                },
                ColliderShape::Ellipsoid { r, .. } => {
                    Live::Ellipsoid { c: from.a.lerp(to.a, s), axes: axes(from.rotation.nlerp(to.rotation, s)), r }
                }
            }
        }));
        for piece in &cloth.pieces {
            let range = piece.start as usize..piece.end as usize;
            // Stretch the long-range attachments allow: none for stiff cloth.
            let slack = 1.0 + (1.0 - piece.params.stiffness) * 0.15;
            for i in range.clone() {
                let p = &particles[i];
                if p.inv_mass == 0.0 {
                    continue;
                }
                let e = x[i] - x[p.anchor as usize];
                let l2 = e.dot(e);
                let max = p.anchor_length * slack;
                if l2 > max * max {
                    x[i] = x[p.anchor as usize] + e * (max / l2.sqrt());
                }
                let reach = p.reach;
                let goal = self.goal_from[i].lerp(self.goal_to[i], s);
                let e = x[i] - goal;
                let l2 = e.dot(e);
                if l2 > reach * reach {
                    x[i] = goal + e * (reach / l2.sqrt().max(1e-9));
                }
            }
            // Collisions last: nothing pulls cloth back into what it met.
            let thickness = piece.params.thickness;
            for i in range {
                let p = &particles[i];
                if p.colliders[0] == NONE {
                    continue;
                }
                let (mut at, mut sides) = (x[i], self.sides[i]);
                for (slot, &k) in p.colliders.iter().enumerate() {
                    if k == NONE {
                        break;
                    }
                    let mut negative = sides & (1 << slot) != 0;
                    at = push(at, &live[k as usize], thickness, &mut negative, self.normals[i]);
                    sides = (sides & !(1 << slot)) | (negative as u8) << slot;
                }
                x[i] = at;
                self.sides[i] = sides;
            }
        }
        // Velocities from what the step did.
        for i in 0..self.x.len() {
            let mut v = (self.x[i] - self.prev[i]) / h;
            let speed = v.length();
            if speed > MAX_SPEED {
                v = v * (MAX_SPEED / speed);
            }
            self.v[i] = v;
        }
    }

    /// The cloth's render vertices posed (model space, for the model's transform at the last
    /// step), from the model's own (`vertices`, all of them): what the renderer draws in place of
    /// `vertices[cloth.first_vertex..]`.
    pub fn write(&self, cloth: &Cloth, vertices: &[Vertex], out: &mut Vec<Vertex>) {
        out.clear();
        let first = cloth.first_vertex as usize;
        if !self.started || vertices.len() < first + cloth.render.len() {
            out.extend_from_slice(&vertices[first.min(vertices.len())..]);
            return;
        }
        let inverse = Rigid::new(self.transform.rotation.conjugate(), V3::ZERO);
        let inverse = Rigid::new(inverse.rotation, -inverse.apply(self.transform.translation));
        let to_model = |v: V3| inverse.rotation.rotate(v);
        // Per particle once: its posed position and tangent frame, in model space.
        let mut frames = Vec::with_capacity(self.x.len());
        for (i, p) in cloth.particles.iter().enumerate() {
            let (fx, fy, fz) = frame(&self.x, &self.normals, i, p);
            let half = cloth.pieces[p.piece as usize].params.thickness * 0.5;
            frames.push((inverse.apply(self.x[i]), to_model(fx), to_model(fy), to_model(fz), half));
        }
        out.reserve(cloth.render.len());
        for (r, base) in cloth.render.iter().zip(&vertices[first..]) {
            let (x, fx, fy, n, half) = frames[r.particle as usize];
            let side = if r.inner { -n } else { n };
            let mut v = *base;
            v.position = (x + side * half).to_array();
            v.normal = side.to_array();
            if v.tangent != [0.0; 4] {
                let t = fx * r.tangent[0] + fy * r.tangent[1] + n * r.tangent[2];
                v.tangent = [t.x, t.y, t.z, base.tangent[3]];
            }
            v.material |= CLOTH;
            out.push(v);
        }
    }
}

/// A collider placed in the world: a capsule's ends (`a`, `b`), or a shape's centre (`a`) and
/// rotation.
#[derive(Clone, Copy, Debug, Default)]
struct Placed {
    a: V3,
    b: V3,
    rotation: Quat,
}

/// A collider at one substep, ready to push particles out of.
#[derive(Clone, Copy, Debug)]
pub(super) enum Live {
    /// Start, axis, 1 / axis², radius at the start and its change along the axis.
    Capsule {
        a: V3,
        ab: V3,
        inv: f32,
        ra: f32,
        dr: f32,
    },
    Box {
        c: V3,
        axes: [V3; 3],
        core: V3,
        round: f32,
        thin: bool,
    },
    Ellipsoid {
        c: V3,
        axes: [V3; 3],
        r: V3,
    },
}

fn axes(q: Quat) -> [V3; 3] {
    [q.rotate(V3::X), q.rotate(V3::Y), q.rotate(V3::Z)]
}

/// `x` pushed out of `collider` inflated by `t`, along `normal` when nothing better says which
/// way. `negative`: for a thin box, the side (its −z) the particle keeps to: over the box's
/// outline it is put back on that side, however far through it went; off the outline (past an
/// edge or the tip) the side becomes the one it is on.
pub(super) fn push(x: V3, collider: &Live, t: f32, negative: &mut bool, normal: V3) -> V3 {
    match *collider {
        Live::Capsule { a, ab, inv, ra, dr } => {
            let s = ((x - a).dot(ab) * inv).clamp(0.0, 1.0);
            let q = a + ab * s;
            let r = ra + dr * s + t;
            let d = x - q;
            let d2 = d.dot(d);
            if d2 >= r * r {
                return x;
            }
            let length = d2.sqrt();
            q + if length > 1e-6 { d / length } else { normal } * r
        }
        Live::Ellipsoid { c, axes, r } => {
            let d = x - c;
            let q = V3::new(d.dot(axes[0]), d.dot(axes[1]), d.dot(axes[2]));
            let r = r + V3::splat(t);
            let k0 = q.div_elem(r).length();
            if k0 >= 1.0 {
                return x;
            }
            // A step out along the gradient (by the estimated distance), then onto the surface.
            let g = q.div_elem(r.mul_elem(r));
            let k1 = g.length();
            let q = if k1 < 1e-9 { V3::new(0.0, 0.0, r.z) } else { q - g * (k0 * (k0 - 1.0) / (k1 * k1)) };
            let q = q / q.div_elem(r).length().max(1e-9);
            c + axes[0] * q.x + axes[1] * q.y + axes[2] * q.z
        }
        Live::Box { c, axes, core, round, thin } => {
            let d = x - c;
            let mut q = V3::new(d.dot(axes[0]), d.dot(axes[1]), d.dot(axes[2]));
            let r = round + t;
            let side = if *negative { -1.0 } else { 1.0 };
            let over = thin && q.x.abs() < core.x + r && q.y.abs() < core.y + r;
            let mut moved = false;
            if over && q.z * side <= 0.0 {
                // Through it (or onto its plane): back on its side.
                q.z = side * 1e-6;
                moved = true;
            }
            let k = q.max(-core).min(core);
            let e = q - k;
            let e2 = e.dot(e);
            if e2 > 1e-12 {
                if e2 < r * r {
                    q = k + e * (r / e2.sqrt());
                    moved = true;
                }
            } else {
                // Inside its core: out through the nearest face (a thin box's: its side's).
                let gap = core - q.abs();
                if thin || (gap.z <= gap.x && gap.z <= gap.y) {
                    q.z = if thin { side } else { q.z.signum() } * (core.z + r);
                } else if gap.y <= gap.x {
                    q.y = q.y.signum() * (core.y + r);
                } else {
                    q.x = q.x.signum() * (core.x + r);
                }
                moved = true;
            }
            if thin && !over && q.z != 0.0 {
                *negative = q.z < 0.0;
            }
            if moved { c + axes[0] * q.x + axes[1] * q.y + axes[2] * q.z } else { x }
        }
    }
}

/// A particle's frame: x towards its frame neighbour (square to the normal), y = z × x, z the
/// normal.
pub(crate) fn frame(positions: &[V3], normals: &[V3], i: usize, p: &Particle) -> (V3, V3, V3) {
    let z = normals[i];
    let e = (positions[p.frame as usize] - positions[i]) * p.frame_sign;
    let mut x = (e - z * e.dot(z)).normalize();
    if x == V3::ZERO {
        x = z.cross(if z.y.abs() < 0.9 { V3::Y } else { V3::X }).normalize();
    }
    (x, z.cross(x), z)
}
