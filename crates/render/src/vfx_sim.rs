//! **Simulated particles** ([`VfxSimParticle`]): particles that are kept from one step to the
//! next and stepped at a fixed rate, so they can meet the scene (bounce, slide, come to rest,
//! stick, die there), ride authored air (curl-noise turbulence, a vortex, a gust, a pull) and, on
//! a hit or at their death, spawn particles of another layer (the effect format's `simulate`,
//! `integra-vfx`'s `sim.rs`, which owns the pools, the spawn schedule and the drawing).
//!
//! This module is the step itself, the same on the CPU and the GPU:
//!
//! - **On the CPU** ([`step`], [`child`], [`air`]): the reference, and what plays where the
//!   renderer has no compute (and in tools and tests). It meets the ground through a height
//!   function.
//! - **On the GPU** ([`GpuSim`], vfx_sim.wgsl): the same step in a compute pass, one dispatch a
//!   step, over pools held in one storage buffer (each layer's a range of it); a particle that
//!   hits spawns its children into the target layer's range with atomics, each event to its cap
//!   a step. It meets the ground through a grid of heights handed over with each layer
//!   ([`GROUND_CELLS`]² of them round the instance), and, with [`VfxSimLayer::depth`], what the
//!   previous frame's depth buffer holds (screen-space collision: a particle that passes behind
//!   the surface it was in front of, within a thickness, has hit it; the surface's normal
//!   reconstructed from the depth round it). The test
//!   `simulated_particles_step_on_the_gpu_as_on_the_cpu` holds the two to each other.
//!
//! **Records.** A layer as one instance plays it is a [`VfxSimLayer`] (its forces, its air in the
//! world, how it collides, its events, how a child of it is born, its range of the pool); a
//! particle is a [`VfxSimParticle`] (where it is, how it moves, its state, its own randomness
//! for drawing, rolled at its birth). An event is a [`VfxSimEvent`].

use bytemuck::{Pod, Zeroable};
use integra_math::vec::{add, cross, dot, length, normalize_or, scale, sub};

use crate::emit_hash;
use crate::vfx_emit::{sphere, stray};

/// The most flows a layer holds.
pub const MAX_FLOWS: usize = 4;
/// The ground grid's cells a side (a layer's heights round its instance, on the GPU).
pub const GROUND_CELLS: usize = 16;
/// Below this speed into a surface (metres a second, at the layer's authored size) a particle no
/// longer bounces: it slides.
pub const SETTLE_SPEED: f32 = 0.35;
/// Below this speed along a surface (metres a second, at the layer's authored size) a sliding
/// particle comes to rest.
pub const REST_SPEED: f32 = 0.06;
/// How thick a surface seen in the depth buffer is taken to be, metres at the layer's authored
/// size: a particle further behind it than this has passed behind it, not into it.
pub const DEPTH_THICKNESS: f32 = 0.35;

/// One simulated particle (vfx_sim.wgsl `Particle`).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct VfxSimParticle {
    pub position: [f32; 3],
    /// When it was born (its effect's age).
    pub born: f32,
    pub velocity: [f32; 3],
    /// How long it lives (until it settles with a rest: [`VfxSimParticle::ends`]).
    pub life: f32,
    /// When it settled on a surface (its age), where its curves were then (0..1), and the
    /// seconds it lies (negative age: it has not).
    pub settled: [f32; 3],
    /// Its state (`flags & 15`: [`VfxSimParticle::FLYING`], ...), how many times it has hit
    /// (`flags >> 4 & 255`), and whether it is alive ([`VfxSimParticle::ALIVE`]).
    pub flags: u32,
    /// Its own randomness for drawing, rolled at its birth: its rank (thinning), its size's
    /// multiple, its spin, its spin a second, its seed, its first frame (each 0..1).
    pub rolls: [f32; 6],
    /// Which particle it is (a spawn's index, or a child's id: [`VfxSimParticle::CHILD`] set).
    pub id: u32,
    /// How far it has travelled, metres.
    pub travelled: f32,
}

impl VfxSimParticle {
    pub const FLYING: u32 = 0;
    pub const SLIDING: u32 = 1;
    pub const RESTING: u32 = 2;
    pub const STUCK: u32 = 3;
    pub const ALIVE: u32 = 1 << 31;
    /// A child's id has this bit.
    pub const CHILD: u32 = 1 << 30;

    /// One born at `born` where it is, setting off at `velocity`, living `life` seconds.
    pub fn new(id: u32, born: f32, life: f32, position: [f32; 3], velocity: [f32; 3], rolls: [f32; 6]) -> VfxSimParticle {
        VfxSimParticle {
            position,
            born,
            velocity,
            life,
            settled: [-1.0, 0.0, 0.0],
            flags: VfxSimParticle::ALIVE,
            rolls,
            id,
            travelled: 0.0,
        }
    }

    pub fn state(&self) -> u32 {
        self.flags & 15
    }

    pub fn hits(&self) -> u32 {
        (self.flags >> 4) & 255
    }

    pub fn alive(&self) -> bool {
        self.flags & VfxSimParticle::ALIVE != 0
    }

    fn set_state(&mut self, state: u32) {
        self.flags = (self.flags & !15) | state;
    }

    fn hit(&mut self) {
        let hits = (self.hits() + 1).min(255);
        self.flags = (self.flags & !(255 << 4)) | (hits << 4);
    }

    /// The age it dies at: its life's end, or its rest's once it settled.
    pub fn ends(&self) -> f32 {
        if self.settled[0] >= 0.0 { self.settled[0] + self.settled[2] } else { self.life }
    }

    /// Where its curves are read at `a` seconds old (0..1): through its life, or from where they
    /// were when it settled to their end over its rest.
    pub fn u(&self, a: f32) -> f32 {
        let [at, u, rest] = self.settled;
        if at < 0.0 {
            (a / self.life).clamp(0.0, 1.0)
        } else if rest > 0.0 {
            // Held where they were for the first half of its rest, then run out to their end.
            (u + (1.0 - u) * ((a - at) / rest * 2.0 - 1.0).max(0.0)).clamp(0.0, 1.0)
        } else {
            1.0
        }
    }

    /// Settled `a` seconds old, to lie `rest` seconds (negative: it lives out its life).
    fn settle(&mut self, a: f32, rest: f32) {
        if self.settled[0] < 0.0 && rest >= 0.0 {
            self.settled = [a, (a / self.life).min(1.0), rest];
        }
    }
}

/// A layer as one instance plays it (vfx_sim.wgsl `Layer`): every length already sized, every
/// place and direction in the world.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct VfxSimLayer {
    pub gravity: [f32; 3],
    /// How fast its speed relaxes towards the air's, per second.
    pub drag: f32,
    /// Steps a step is cut into; what a hit does ([`VfxSimLayer::NO_HIT`], ...); the share of
    /// its speed into a surface it bounces back with; how much a hit and sliding slow it along it.
    pub substeps: u32,
    pub hit: u32,
    pub bounce: f32,
    pub friction: f32,
    /// Seconds it lies once settled (negative: it lives out its life); whether it meets what the
    /// depth buffer holds (GPU); the layer's size (speeds it settles below scale by it); how many
    /// of `flow` it has.
    pub rest: f32,
    pub depth: u32,
    pub scale: f32,
    pub flows: u32,
    /// Its air, three vec4 a flow ([`VfxSimLayer::flow`]).
    pub flow: [[f32; 4]; 3 * MAX_FLOWS],
    /// Its events: the layer spawned (its place among the frame's layers; `u32::MAX`: none), how
    /// many each spawns, the most a step, and (a hit's) the most of one particle's hits that fire.
    pub on_hit: [u32; 4],
    pub on_death: [u32; 4],
    /// Each event's chance, 0..1.
    pub chance: [f32; 2],
    /// Its own randomness (a child's rolls), and how a child of it is born round where its event
    /// was ([`VfxSimLayer::POINT`], ...).
    pub seed: u32,
    pub shape: u32,
    /// A child's speed and life (least, most).
    pub speed: [f32; 2],
    pub life: [f32; 2],
    /// A [`VfxSimLayer::FRAME`] child's direction, in the world, and its direction kind.
    pub direction: [f32; 3],
    pub kind: u32,
    /// The effect's up (what an event with no surface sends a `normal` child along), and how far
    /// (radians) a child's direction strays.
    pub up: [f32; 3],
    pub spread: f32,
    /// The share of its parent's velocity a child carries; the radius it is born within.
    pub inherit: f32,
    pub radius: f32,
    /// Its range of the pool (GPU): its first slot and how many.
    pub first: u32,
    pub capacity: u32,
    /// Its ground grid (GPU): its corner's x and z, a cell's side, and the cells a side (0: no ground).
    pub ground: [f32; 4],
    /// Where its grid's heights start among the frame's.
    pub ground_at: u32,
    /// Its steps this frame (GPU): the age the first starts at, and how many.
    pub start: f32,
    pub steps: u32,
    pub pad: u32,
}

impl VfxSimLayer {
    pub const NO_HIT: u32 = 0;
    pub const BOUNCE: u32 = 1;
    pub const STICK: u32 = 2;
    pub const DIE: u32 = 3;
    /// A child's shape: at its event, through a ball of `radius`, on its skin.
    pub const POINT: u32 = 0;
    pub const SPHERE: u32 = 1;
    pub const SURFACE: u32 = 2;
    /// A child's direction: out from its spot, any way, `direction`, off the surface hit.
    pub const OUTWARD: u32 = 0;
    pub const RANDOM: u32 = 1;
    pub const FRAME: u32 = 2;
    pub const NORMAL: u32 = 3;
    /// No layer.
    pub const NONE: u32 = u32::MAX;
    /// Flow kinds (`flow[3k][0]`).
    pub const CURL: f32 = 0.0;
    pub const VORTEX: f32 = 1.0;
    pub const GUST: f32 = 2.0;
    pub const ATTRACT: f32 = 3.0;

    /// A layer with nothing but `gravity` and `drag` (fill in the rest).
    pub fn new(gravity: [f32; 3], drag: f32, scale: f32) -> VfxSimLayer {
        VfxSimLayer {
            gravity,
            drag,
            substeps: 1,
            hit: VfxSimLayer::NO_HIT,
            bounce: 0.0,
            friction: 0.0,
            rest: -1.0,
            depth: 0,
            scale,
            flows: 0,
            flow: [[0.0; 4]; 3 * MAX_FLOWS],
            on_hit: [VfxSimLayer::NONE, 0, 0, 0],
            on_death: [VfxSimLayer::NONE, 0, 0, 0],
            chance: [1.0; 2],
            seed: 0,
            shape: VfxSimLayer::POINT,
            speed: [0.0; 2],
            life: [1.0; 2],
            direction: [0.0, 1.0, 0.0],
            kind: VfxSimLayer::FRAME,
            up: [0.0, 1.0, 0.0],
            spread: 0.0,
            inherit: 0.0,
            radius: 0.0,
            first: 0,
            capacity: 0,
            ground: [0.0; 4],
            ground_at: 0,
            start: 0.0,
            steps: 0,
            pad: 0,
        }
    }

    /// Add a flow (its three vec4); past [`MAX_FLOWS`] it is left out (false).
    pub fn with_flow(&mut self, flow: [[f32; 4]; 3]) -> bool {
        let k = self.flows as usize;
        if k >= MAX_FLOWS {
            return false;
        }
        self.flow[3 * k..3 * k + 3].copy_from_slice(&flow);
        self.flows += 1;
        true
    }

    /// A curl flow: eddies `size` metres across at about `strength` m/s, changing `evolve` times a second.
    pub fn curl(strength: f32, size: f32, evolve: f32) -> [[f32; 4]; 3] {
        [[VfxSimLayer::CURL, strength, size, evolve], [0.0; 4], [0.0; 4]]
    }

    /// A vortex about the unit `axis` through `at`.
    pub fn vortex(strength: f32, at: [f32; 3], axis: [f32; 3], radius: f32, pull: f32) -> [[f32; 4]; 3] {
        [[VfxSimLayer::VORTEX, strength, radius, pull], [at[0], at[1], at[2], 0.0], [axis[0], axis[1], axis[2], 0.0]]
    }

    /// Wind at `wind` (m/s), gusting `pulse` times a second.
    pub fn gust(wind: [f32; 3], pulse: f32) -> [[f32; 4]; 3] {
        [[VfxSimLayer::GUST, 0.0, pulse, 0.0], [wind[0], wind[1], wind[2], 0.0], [0.0; 4]]
    }

    /// A pull of `strength` m/s² towards the line from `at` to `to` (a point where they are one).
    pub fn attract(strength: f32, at: [f32; 3], to: [f32; 3], radius: f32) -> [[f32; 4]; 3] {
        [[VfxSimLayer::ATTRACT, strength, radius, 0.0], [at[0], at[1], at[2], 0.0], [to[0], to[1], to[2], 0.0]]
    }
}

/// Something that happened to a particle in a step (vfx_sim.wgsl spawns its children in place).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VfxSimEvent {
    /// A hit (else a death).
    pub hit: bool,
    pub position: [f32; 3],
    /// The surface's normal (a death's: the effect's up).
    pub normal: [f32; 3],
    /// The particle's velocity then (after the hit).
    pub velocity: [f32; 3],
    /// The particle's id, and which of its events it is (a hit's: its count of hits).
    pub id: u32,
    pub serial: u32,
}

/// The curl noise's waves: for each of the potential's three channels, three directions and a
/// phase (fixed, so the field is the same here and in vfx_sample.wgsl).
pub const CURL_WAVES: [[[f32; 4]; 3]; 3] = [
    [[0.83, 0.42, -0.37, 0.0], [-0.31, 0.91, 0.27, 1.7], [0.47, -0.22, 0.85, 4.1]],
    [[-0.56, 0.38, 0.73, 2.3], [0.71, 0.18, -0.68, 5.2], [0.12, -0.95, 0.29, 0.6]],
    [[0.29, -0.73, 0.62, 3.9], [-0.84, -0.27, -0.47, 1.1], [0.61, 0.66, 0.44, 5.9]],
];
/// Each wave's frequency multiple and weight.
pub const CURL_OCTAVES: [[f32; 2]; 3] = [[1.0, 1.0], [1.93, 0.5], [3.71, 0.25]];

/// The curl of the noise potential at `p` (in eddies), at time `t` (radians of evolution):
/// divergence-free, of about unit size.
pub fn curl(p: [f32; 3], t: f32) -> [f32; 3] {
    curl_over(p, t, |_| 1.0)
}

/// The curl at `p` (in eddies) summed over the time from `t` to `t + span` (radians of
/// evolution), in closed form: what a body held at `p` is carried by while the field turns over
/// beneath it at a radian a second (each wave's cosine summed over the span).
pub fn curl_swept(p: [f32; 3], t: f32, span: f32) -> [f32; 3] {
    // cos(c + m t) summed over the span is cos(c + m (t + span / 2)) * 2 sin(m span / 2) / m.
    curl_over(p, t + 0.5 * span, |m| 2.0 * (0.5 * m * span).sin() / m)
}

/// The curl at `p` at time `t`, each wave weighted by `weight` of its time multiple.
fn curl_over(p: [f32; 3], t: f32, weight: impl Fn(f32) -> f32) -> [f32; 3] {
    let mut d = [[0.0f32; 3]; 3];
    for (c, waves) in CURL_WAVES.iter().enumerate() {
        for (w, octave) in waves.iter().zip(CURL_OCTAVES) {
            let k = octave[0] * std::f32::consts::TAU;
            let arg = k * (w[0] * p[0] + w[1] * p[1] + w[2] * p[2]) + w[3] + t * octave[0];
            let slope = arg.cos() * k * octave[1] * weight(octave[0]);
            for j in 0..3 {
                d[c][j] += w[j] * slope;
            }
        }
    }
    let n = 1.0 / (std::f32::consts::TAU * 1.2);
    [(d[2][1] - d[1][2]) * n, (d[0][2] - d[2][0]) * n, (d[1][0] - d[0][1]) * n]
}

fn xyz(v: [f32; 4]) -> [f32; 3] {
    [v[0], v[1], v[2]]
}

/// The air's velocity at `p` at the effect's age `t`, and the pull on what is there, by `layer`'s flows.
pub fn air(layer: &VfxSimLayer, p: [f32; 3], t: f32) -> ([f32; 3], [f32; 3]) {
    let mut u = [0.0; 3];
    let mut pull = [0.0; 3];
    for k in 0..(layer.flows as usize).min(MAX_FLOWS) {
        let [head, b, c] = [layer.flow[3 * k], layer.flow[3 * k + 1], layer.flow[3 * k + 2]];
        let kind = head[0];
        if kind == VfxSimLayer::CURL {
            let (strength, size, evolve) = (head[1], head[2].max(1e-4), head[3]);
            u = add(u, scale(curl(scale(p, 1.0 / size), t * evolve * std::f32::consts::TAU), strength));
        } else if kind == VfxSimLayer::VORTEX {
            let (strength, radius, inward) = (head[1], head[2].max(1e-4), head[3]);
            let (at, axis) = (xyz(b), xyz(c));
            let r = sub(p, at);
            let across = sub(r, scale(axis, dot(r, axis)));
            let d = length(across);
            if d > 1e-5 {
                let falloff = if d < radius { d / radius } else { radius / d };
                u = add(u, scale(cross(axis, across), strength * falloff / d));
                u = add(u, scale(across, -inward * falloff / d));
            }
        } else if kind == VfxSimLayer::GUST {
            let pulse = head[2];
            let gusting = if pulse > 0.0 { 0.7 + 0.3 * (t * pulse * std::f32::consts::TAU).sin() } else { 1.0 };
            u = add(u, scale(xyz(b), gusting));
        } else {
            let (strength, radius) = (head[1], head[2].max(1e-4));
            let (at, to) = (xyz(b), xyz(c));
            let line = sub(to, at);
            let along = dot(line, line);
            let f = if along > 1e-8 { (dot(sub(p, at), line) / along).clamp(0.0, 1.0) } else { 0.0 };
            let toward = sub(add(at, scale(line, f)), p);
            let d = length(toward);
            if d > 1e-5 {
                pull = add(pull, scale(toward, strength * (d / radius).min(1.0) / d));
            }
        }
    }
    (u, pull)
}

/// One particle moved `h` seconds under gravity `g`, `drag` (towards the air's velocity `u`) and
/// a pull `acc`, exactly for forces constant over `h`.
pub fn flight(p: [f32; 3], v: [f32; 3], g: [f32; 3], drag: f32, u: [f32; 3], acc: [f32; 3], h: f32) -> ([f32; 3], [f32; 3]) {
    let force = add(g, acc);
    if drag > 1e-4 {
        let terminal = add(scale(force, 1.0 / drag), u);
        let decay = (-drag * h).exp();
        let v1 = add(terminal, scale(sub(v, terminal), decay));
        let p1 = add(p, add(scale(terminal, h), scale(sub(v, terminal), (1.0 - decay) / drag)));
        (p1, v1)
    } else {
        let v1 = add(v, scale(force, h));
        let p1 = add(p, add(add(scale(v, h), scale(force, 0.5 * h * h)), scale(u, h)));
        (p1, v1)
    }
}

/// The surface's normal under `p` by the ground's slopes there.
pub fn ground_normal(ground: &dyn Fn(f32, f32) -> f32, p: [f32; 3]) -> [f32; 3] {
    const E: f32 = 0.08;
    let dx = ground(p[0] + E, p[2]) - ground(p[0] - E, p[2]);
    let dz = ground(p[0], p[2] + E) - ground(p[0], p[2] - E);
    if !(dx.is_finite() && dz.is_finite()) {
        return [0.0, 1.0, 0.0];
    }
    normalize_or([-dx, 2.0 * E, -dz], [0.0, 1.0, 0.0])
}

/// Step `p` of `layer` from the effect's age `t0` to `t1` (the particle born by `t0`), meeting
/// `ground` (a height at (x, z); not finite: nothing there), recording its events. False: it died.
pub fn step(layer: &VfxSimLayer, p: &mut VfxSimParticle, t0: f32, t1: f32, ground: &dyn Fn(f32, f32) -> f32, events: &mut Vec<VfxSimEvent>) -> bool {
    let n = layer.substeps.max(1);
    let h = (t1 - t0) / n as f32;
    if h <= 0.0 || !p.alive() {
        return p.alive();
    }
    let up = layer.up;
    for k in 0..n {
        let ta = t0 + h * k as f32;
        let a1 = ta + h - p.born;
        if a1 > p.ends() {
            events.push(VfxSimEvent { hit: false, position: p.position, normal: up, velocity: p.velocity, id: p.id, serial: 0 });
            p.flags &= !VfxSimParticle::ALIVE;
            return false;
        }
        let state = p.state();
        if state == VfxSimParticle::RESTING || state == VfxSimParticle::STUCK {
            continue;
        }
        let before = p.position;
        let (u, pull) = air(layer, p.position, ta);
        let (mut q, mut v) = flight(p.position, p.velocity, layer.gravity, layer.drag, u, pull, h);
        if layer.hit != VfxSimLayer::NO_HIT {
            let floor = ground(q[0], q[2]);
            if state == VfxSimParticle::SLIDING {
                if floor.is_finite() {
                    let n = ground_normal(ground, q);
                    let into = dot(v, n);
                    if into < 0.0 {
                        v = sub(v, scale(n, into));
                    }
                    q[1] = floor;
                    v = scale(v, (-layer.friction * 8.0 * h).exp());
                    if length(v) < REST_SPEED * layer.scale {
                        p.set_state(VfxSimParticle::RESTING);
                        v = [0.0; 3];
                    }
                } else {
                    // Slid off the edge of anything there is: flying again.
                    p.set_state(VfxSimParticle::FLYING);
                }
            } else if floor.is_finite() && q[1] < floor {
                let n = ground_normal(ground, q);
                q[1] = floor;
                let into = dot(v, n);
                if into < 0.0 {
                    let (q1, v1, dies) = respond(layer, p, q, v, n, into, a1);
                    events.push(VfxSimEvent { hit: true, position: q1, normal: n, velocity: v1, id: p.id, serial: p.hits() });
                    p.travelled += length(sub(q1, before));
                    p.position = q1;
                    p.velocity = v1;
                    if dies {
                        events.push(VfxSimEvent { hit: false, position: q1, normal: n, velocity: v1, id: p.id, serial: 0 });
                        p.flags &= !VfxSimParticle::ALIVE;
                        return false;
                    }
                    continue;
                }
            }
        }
        p.travelled += length(sub(q, before));
        p.position = q;
        p.velocity = v;
    }
    true
}

/// What a hit on a surface of normal `n` at `q` does to `p` (moving at `v`, `into` of it into the
/// surface, `a` seconds old): where it is and how it moves after, and whether it dies.
fn respond(layer: &VfxSimLayer, p: &mut VfxSimParticle, q: [f32; 3], v: [f32; 3], n: [f32; 3], into: f32, a: f32) -> ([f32; 3], [f32; 3], bool) {
    p.hit();
    match layer.hit {
        VfxSimLayer::DIE => (q, v, true),
        VfxSimLayer::STICK => {
            p.set_state(VfxSimParticle::STUCK);
            p.settle(a, layer.rest);
            (q, [0.0; 3], false)
        }
        _ => {
            let along = sub(v, scale(n, into));
            let back = -into * layer.bounce;
            if back < SETTLE_SPEED * layer.scale {
                p.set_state(VfxSimParticle::SLIDING);
                p.settle(a, layer.rest);
                (q, scale(along, 1.0 - layer.friction), false)
            } else {
                (q, add(scale(along, 1.0 - layer.friction), scale(n, back)), false)
            }
        }
    }
}

/// A child's id: from its parent's id, which of its parent's events it is (`serial`, a hit's
/// count; a death's 0, `hit` apart) and which of that event's spawns.
pub fn child_id(parent: u32, hit: bool, serial: u32, j: u32) -> u32 {
    let x = emit_hash(parent, 0x51D0 + serial * 2 + hit as u32, j);
    VfxSimParticle::CHILD | ((x * 16_777_216.0) as u32 & 0x3FFF_FFC0) | (j & 63)
}

/// Whether `event` of a particle of `parent` fires (its chance rolled).
pub fn fires(parent: &VfxSimLayer, event: &VfxSimEvent) -> bool {
    let (spec, chance) = if event.hit { (parent.on_hit, parent.chance[0]) } else { (parent.on_death, parent.chance[1]) };
    if spec[0] == VfxSimLayer::NONE || (event.hit && event.serial > spec[3]) {
        return false;
    }
    emit_hash(parent.seed, 40 + event.hit as u32, event.id.wrapping_mul(16).wrapping_add(event.serial)) < chance
}

/// The `j`th child of `layer` an event spawns, born at `born` where the event was (lifted onto
/// `ground` if born under it).
pub fn child(layer: &VfxSimLayer, event: &VfxSimEvent, j: u32, born: f32, ground: &dyn Fn(f32, f32) -> f32) -> VfxSimParticle {
    let id = child_id(event.id, event.hit, event.serial, j);
    let h = |k: u32| emit_hash(layer.seed, k, id);
    let (spot, outward) = match layer.shape {
        VfxSimLayer::POINT => ([0.0; 3], sphere(h(3), h(4))),
        shape => {
            let d = sphere(h(3), h(4));
            let reach = if shape == VfxSimLayer::SURFACE { layer.radius } else { layer.radius * h(5).cbrt() };
            (scale(d, reach), d)
        }
    };
    let direction = match layer.kind {
        VfxSimLayer::OUTWARD => outward,
        VfxSimLayer::RANDOM => sphere(h(6), h(7)),
        VfxSimLayer::NORMAL => event.normal,
        _ => layer.direction,
    };
    let direction = stray(direction, layer.spread, h(8), h(9));
    let speed = layer.speed[0] + (layer.speed[1] - layer.speed[0]) * h(10);
    let velocity = add(scale(direction, speed), scale(event.velocity, layer.inherit));
    let life = layer.life[0] + (layer.life[1] - layer.life[0]) * h(1);
    let mut at = add(event.position, spot);
    let floor = ground(at[0], at[2]);
    if floor.is_finite() {
        at[1] = at[1].max(floor + 1e-3);
    }
    VfxSimParticle::new(id, born, life, at, velocity, [h(2), h(17), h(18), h(19), h(20), h(21)])
}

/// The ground of a layer's grid (`layer.ground`, its heights from `heights`): bilinear, held at
/// its edges, none where it has no grid. What vfx_sim.wgsl meets; a CPU step given this as its
/// ground steps as the GPU does.
pub fn grid_height(layer: &VfxSimLayer, heights: &[f32], x: f32, z: f32) -> f32 {
    let n = layer.ground[3] as usize;
    if n < 2 {
        return f32::NEG_INFINITY;
    }
    let fx = ((x - layer.ground[0]) / layer.ground[2]).clamp(0.0, (n - 1) as f32);
    let fz = ((z - layer.ground[1]) / layer.ground[2]).clamp(0.0, (n - 1) as f32);
    let (ix, iz) = ((fx.floor() as usize).min(n - 2), (fz.floor() as usize).min(n - 2));
    let (tx, tz) = (fx - ix as f32, fz - iz as f32);
    let at = layer.ground_at as usize + iz * n + ix;
    let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
    mix(mix(heights[at], heights[at + 1], tx), mix(heights[at + n], heights[at + n + 1], tx), tz)
}

/// How a layer's particles are drawn (vfx_sim.wgsl `Look`): as soft particles or flipbook sprites,
/// what `integra-vfx`'s drawing of them needs (a trail drawn as a streak: `stretch`).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct VfxSimLook {
    /// The instance's age now, and the age its last step left its particles at.
    pub age: f32,
    pub at: f32,
    /// The share drawn (by each particle's rank; 0: none), and its brightness.
    pub keep: f32,
    pub intensity: f32,
    /// A [`crate::Sprite`] as u32 (soft particles); lying flat; drawn longer along its flight by so
    /// many seconds of it; its sprite's own number (negative: the sprite's default).
    pub sprite: u32,
    pub flat: u32,
    pub stretch: f32,
    pub param: f32,
    pub size_random: [f32; 2],
    pub spin: [f32; 2],
    pub spin_rate: [f32; 2],
    /// The layer's size.
    pub scale: f32,
    /// Its curves' row (size, alpha, glow, erosion over a life) and its colours' (rgb), among the
    /// frame's [`VfxSimFrame::rows`].
    pub curves: u32,
    pub colors: u32,
    /// Where its slots are drawn (the renderer's, by the frame's order).
    pub out: u32,
    /// [`VfxSimLook::PARTICLES`] or [`VfxSimLook::SPRITES`], and a sprite's book.
    pub kind: u32,
    pub book: u32,
    /// A sprite's frames a second (negative: over its life), the frames that spans, its ramp, how
    /// lit, how soft (negative: by its size).
    pub fps: f32,
    pub frame_span: f32,
    pub ramp: f32,
    pub lit: f32,
    pub soft: f32,
    /// About how many are alive (the fill budget's and the cost's estimate).
    pub count: f32,
    /// The first frame a particle may start at.
    pub frame_from: f32,
    pub pad: f32,
    /// Where they are, about, and their mean size over a life: what the order and the budget weigh.
    pub centre: [f32; 3],
    pub size_mean: f32,
}

impl VfxSimLook {
    pub const PARTICLES: u32 = 0;
    pub const SPRITES: u32 = 1;

    /// The screens' worth of picture its particles cover from `screen`, as the fill budget counts
    /// them: `count` of them at their mean size at their centre's distance.
    pub(crate) fn screens(&self, screen: &crate::fill::Screen) -> f32 {
        let size = self.size_mean;
        let depth = integra_math::vec::dot(sub(self.centre, screen.eye), screen.forward).max(size.max(0.1));
        let high = 2.0 * depth * screen.tan_half.max(1e-3);
        let one = (2.0 * size / high).powi(2) / screen.aspect.max(1e-3);
        one.min(4.0) * self.count * self.keep.clamp(0.0, 1.0) * if self.kind == VfxSimLook::SPRITES { 0.8 } else { 0.55 }
    }
}

/// A frame's simulation on the GPU (`Vfx::sim`): the layers playing (their ranges of the pool,
/// their steps this frame), how each is drawn, the rows those name, their ground grids, the
/// particles born since the last frame (each into its slot), the ranges to clear first (a pool
/// started again), and how many steps the longest runs. Made by whoever keeps the pools'
/// ranges (`integra-vfx`'s `sim.rs`).
#[derive(Clone, Copy, Debug)]
pub struct VfxSimFrame<'a> {
    pub layers: &'a [VfxSimLayer],
    pub looks: &'a [VfxSimLook],
    pub rows: &'a [crate::VfxRow],
    pub heights: &'a [f32],
    pub births: &'a [(u32, VfxSimParticle)],
    pub clears: &'a [[u32; 2]],
    pub steps: u32,
    /// Seconds a step.
    pub dt: f32,
    /// Which frame of its maker's this is: a frame drawn again (an image renderer's several passes
    /// over one frame) is drawn, not stepped again.
    pub serial: u64,
}

impl VfxSimFrame<'_> {
    pub const NONE: VfxSimFrame<'static> =
        VfxSimFrame { layers: &[], looks: &[], rows: &[], heights: &[], births: &[], clears: &[], steps: 0, dt: 1.0 / 60.0, serial: 0 };
}

/// One step's uniforms (vfx_sim.wgsl `Step`), each at its own 256-byte offset.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct StepUniform {
    k: u32,
    dt: f32,
    depth_on: u32,
    pad: u32,
    view_proj: [[f32; 4]; 4],
    inverse: [[f32; 4]; 4],
    size: [f32; 2],
    pad2: [f32; 2],
    rest: [f32; 24],
}

/// The most steps a frame's pass runs (a pool asked for a later age than that is stepped on over
/// the next frames).
pub const MAX_STEPS: usize = 240;
/// Slots of the pool a workgroup steps.
pub const BLOCK: u32 = 64;
/// The pool's size on the GPU, particles: as many as the CPU tier steps a frame at `max`
/// (`integra_vfx::most_in_frame`; twice what it steps at `high`), so a pool of `max`'s (twice
/// `high`'s at most) finds its range where the CPU would step it. About 320 bytes a particle on the
/// GPU (the particle, its drawn particle and sprite, its staging): 10 MB.
pub const POOL: u32 = 32768;
/// The most layers a frame simulates on the GPU.
pub const MAX_LAYERS: u32 = 512;
/// Floats a drawn particle is (particles.rs `Particle`).
const DRAWN: u64 = 19;

/// The depth buffer a frame's steps meet: its view (single-sampled), the view-projection it was
/// drawn with, and its size in texels.
pub struct SimDepth<'a> {
    pub view: &'a wgpu::TextureView,
    pub view_proj: [[f32; 4]; 4],
    pub size: [u32; 2],
}

/// The GPU's side of the simulation (see the module docs): the pool, every layer's record, the
/// counters, the ground grids, the compute passes that step and draw them, and what they drew
/// (soft particles, a slot each).
pub struct GpuSim {
    step: crate::ComputePipeline,
    draw: crate::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    counter_layout: wgpu::BindGroupLayout,
    look_layout: wgpu::BindGroupLayout,
    steps: wgpu::Buffer,
    layers: wgpu::Buffer,
    /// The pool: every layer's range of particles.
    pub particles: wgpu::Buffer,
    heads: wgpu::Buffer,
    fired: wgpu::Buffer,
    heights: wgpu::Buffer,
    blocks: wgpu::Buffer,
    looks: wgpu::Buffer,
    rows: wgpu::Buffer,
    /// What the draw pass made: a soft particle a slot (none: no size), drawn as instances.
    pub drawn: wgpu::Buffer,
    /// And as flipbook sprites, a slot each (`VfxSprite`).
    pub sprites: wgpu::Buffer,
    /// Per slot drawn, its layer's depth along the view (the shared order's, `soft_order.rs`): the
    /// soft particles' and the sprites', each farthest layer first.
    pub particle_depths: Vec<f32>,
    pub sprite_depths: Vec<f32>,
    none: wgpu::TextureView,
    group: Option<wgpu::BindGroup>,
    counter_group: Option<wgpu::BindGroup>,
    look_group: Option<wgpu::BindGroup>,
    clears: Vec<[u32; 2]>,
    /// This frame's births: staged, then copied into their slots after the clears.
    staging: wgpu::Buffer,
    births: Vec<u32>,
    count: u32,
    dispatched: u32,
    /// The serial of the frame last stepped.
    stepped: Option<u64>,
    /// Whether this frame's work is still to be encoded (an image renderer encodes one prepared
    /// frame several times: it is stepped and drawn at the first).
    fresh: std::cell::Cell<bool>,
    /// The slots drawn this frame (the highest range's end).
    pub slots: u32,
}

/// What both passes bind (group 0: the steps' uniforms, the layers, the pool, the ground grids, the
/// blocks, the depth met), and what each reads and writes besides (group 1): the step its counters,
/// the draw the looks, their rows and what it draws into.
pub(crate) fn layouts(device: &wgpu::Device) -> [wgpu::BindGroupLayout; 3] {
    let entry = |binding, ty| wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::COMPUTE, ty, count: None };
    let storage = |read_only| wgpu::BindingType::Buffer {
        ty: wgpu::BufferBindingType::Storage { read_only },
        has_dynamic_offset: false,
        min_binding_size: None,
    };
    let both = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("vfx sim"),
        entries: &[
            entry(
                0,
                wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: wgpu::BufferSize::new(size_of::<StepUniform>() as u64),
                },
            ),
            entry(1, storage(true)),
            entry(2, storage(false)),
            entry(3, storage(true)),
            entry(4, storage(true)),
            entry(
                5,
                wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
            ),
        ],
    });
    let counters = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("vfx sim counters"),
        entries: &[entry(4, storage(false)), entry(5, storage(false))],
    });
    let looks = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("vfx sim looks"),
        entries: &[entry(0, storage(true)), entry(1, storage(true)), entry(2, storage(false)), entry(3, storage(false))],
    });
    [both, counters, looks]
}

impl GpuSim {
    /// A simulator with a pool of [`POOL`] particles and [`MAX_LAYERS`] layers, stepping and drawing
    /// with the renderer's pipelines (`compute`: `Pipelines::vfx_compute`).
    pub(crate) fn new(device: &wgpu::Device, compute: &crate::pipelines::VfxCompute) -> GpuSim {
        let (step, draw) = (compute.step.clone(), compute.draw.clone());
        let crate::pipelines::VfxComputeLayouts { sim: layout, counters: counter_layout, looks: look_layout, .. } =
            compute.layouts.clone();
        let buffer =|label, size: u64, usage| device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size: size.max(16), usage, mapped_at_creation: false });
        let copy = wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC;
        let storage_usage = wgpu::BufferUsages::STORAGE | copy;
        let none = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("vfx sim no depth"),
                size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Depth32Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&Default::default());
        let layers = MAX_LAYERS as u64;
        GpuSim {
            step,
            draw,
            layout,
            counter_layout,
            look_layout,
            steps: buffer("vfx sim steps", 256 * MAX_STEPS as u64, wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST),
            layers: buffer("vfx sim layers", size_of::<VfxSimLayer>() as u64 * layers, storage_usage),
            particles: buffer("vfx sim pool", size_of::<VfxSimParticle>() as u64 * POOL as u64, storage_usage),
            heads: buffer("vfx sim heads", 4 * (POOL / BLOCK) as u64, storage_usage),
            fired: buffer("vfx sim fired", 8 * layers, storage_usage),
            heights: buffer("vfx sim ground", 4 * layers * (GROUND_CELLS * GROUND_CELLS) as u64, storage_usage),
            blocks: buffer("vfx sim blocks", 8 * (POOL / BLOCK) as u64, storage_usage),
            looks: buffer("vfx sim looks", size_of::<VfxSimLook>() as u64 * layers, storage_usage),
            rows: buffer("vfx sim rows", size_of::<crate::VfxRow>() as u64 * 2 * layers, storage_usage),
            drawn: buffer("vfx sim drawn", 4 * DRAWN * POOL as u64, storage_usage | wgpu::BufferUsages::VERTEX),
            sprites: buffer("vfx sim sprites", size_of::<crate::VfxSprite>() as u64 * POOL as u64, storage_usage | wgpu::BufferUsages::VERTEX),
            particle_depths: Vec::new(),
            sprite_depths: Vec::new(),
            none,
            group: None,
            counter_group: None,
            look_group: None,
            clears: Vec::new(),
            staging: buffer("vfx sim births", size_of::<VfxSimParticle>() as u64 * POOL as u64, storage_usage),
            births: Vec::new(),
            count: 0,
            dispatched: 0,
            slots: 0,
            stepped: None,
            fresh: std::cell::Cell::new(false),
        }
    }

    /// This frame's work (`frame`), meeting `depth` (the previous frame's, as it was seen).
    /// Its layers are drawn in the frame's back-to-front order from `eye` along `forward` (each a
    /// block of slots at its centre's depth), thinned by `kept` (the fill budget's share).
    #[allow(clippy::too_many_arguments)]
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &VfxSimFrame,
        depth: Option<SimDepth>,
        eye: [f32; 3],
        forward: [f32; 3],
        kept: f32,
    ) {
        // The same frame again: drawn, not stepped (nor cleared, nor born) again.
        let again = self.stepped == Some(frame.serial) && !frame.layers.is_empty();
        self.stepped = Some(frame.serial);
        self.fresh.set(true);
        let write = |buffer: &wgpu::Buffer, offset: u64, bytes: &[u8]| {
            if !bytes.is_empty() && offset + bytes.len() as u64 <= buffer.size() {
                queue.write_buffer(buffer, offset, bytes);
            }
        };
        let layers = &frame.layers[..frame.layers.len().min(MAX_LAYERS as usize)];
        write(&self.layers, 0, bytemuck::cast_slice(layers));
        write(&self.heights, 0, bytemuck::cast_slice(frame.heights));
        // Each layer's slots drawn as a block at its centre's depth, the farthest first, each kind apart.
        let mut looks: Vec<VfxSimLook> = frame.looks[..frame.looks.len().min(layers.len())].to_vec();
        let depth_of = |k: &VfxSimLook| integra_math::vec::dot(sub(k.centre, eye), forward);
        let mut order: Vec<(f32, u32)> = looks.iter().enumerate().map(|(i, k)| (depth_of(k), i as u32)).collect();
        crate::sort::stable_descending(&mut order, &mut Vec::new());
        self.particle_depths.clear();
        self.sprite_depths.clear();
        for (d, i) in order {
            let i = i as usize;
            let n = layers[i].capacity as usize;
            let depths = if looks[i].kind == VfxSimLook::SPRITES { &mut self.sprite_depths } else { &mut self.particle_depths };
            looks[i].out = depths.len() as u32;
            looks[i].keep *= kept.clamp(0.0, 1.0);
            depths.extend(std::iter::repeat_n(d, n));
        }
        self.particle_depths.truncate(POOL as usize);
        self.sprite_depths.truncate(POOL as usize);
        write(&self.looks, 0, bytemuck::cast_slice(&looks));
        write(&self.rows, 0, bytemuck::cast_slice(&frame.rows[..frame.rows.len().min(2 * MAX_LAYERS as usize)]));
        self.clears = if again { Vec::new() } else { frame.clears.to_vec() };
        let mut blocks: Vec<[u32; 2]> = Vec::new();
        self.slots = 0;
        for (i, l) in layers.iter().enumerate() {
            let mut at = l.first;
            while at < l.first + l.capacity && at < POOL {
                blocks.push([i as u32, at]);
                at += BLOCK;
            }
            self.slots = self.slots.max((l.first + l.capacity).min(POOL));
        }
        write(&self.blocks, 0, bytemuck::cast_slice(&blocks));
        self.dispatched = blocks.len() as u32;
        let (view_proj, size, depth_on) = depth.as_ref().map_or(([[0.0; 4]; 4], [1, 1], 0), |d| (d.view_proj, d.size, 1));
        let inverse = if depth_on == 1 { crate::math::Mat4(view_proj).inverse().0 } else { [[0.0; 4]; 4] };
        self.count = if again { 0 } else { (frame.steps as usize).min(MAX_STEPS) as u32 };
        let uniforms: Vec<u8> = (0..self.count)
            .flat_map(|k| {
                let u = StepUniform { k, dt: frame.dt, depth_on, pad: 0, view_proj, inverse, size: [size[0] as f32, size[1] as f32], pad2: [0.0; 2], rest: [0.0; 24] };
                bytemuck::bytes_of(&u).to_vec()
            })
            .collect();
        write(&self.steps, 0, &uniforms);
        let births = if again { &[] } else { &frame.births[..frame.births.len().min(POOL as usize)] };
        let staged: Vec<VfxSimParticle> = births.iter().map(|(_, p)| *p).collect();
        write(&self.staging, 0, bytemuck::cast_slice(&staged));
        self.births = births.iter().map(|(slot, _)| *slot).collect();
        let view = depth.map_or(&self.none, |d| d.view);
        self.group = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("vfx sim"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &self.steps,
                        offset: 0,
                        size: wgpu::BufferSize::new(size_of::<StepUniform>() as u64),
                    }),
                },
                wgpu::BindGroupEntry { binding: 1, resource: self.layers.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: self.particles.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: self.heights.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 4, resource: self.blocks.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(view) },
            ],
        }));
        if self.look_group.is_none() {
            self.counter_group = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("vfx sim counters"),
                layout: &self.counter_layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 4, resource: self.heads.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 5, resource: self.fired.as_entire_binding() },
                ],
            }));
            self.look_group = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("vfx sim looks"),
                layout: &self.look_layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: self.looks.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: self.rows.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 2, resource: self.drawn.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 3, resource: self.sprites.as_entire_binding() },
                ],
            }));
        }
    }

    /// The frame's work: the ranges started again cleared (their particles and their counts of
    /// children), the births written, each step a pass (the events' caps cleared before every
    /// one), then the draw pass. The steps are timed as one pass, `vfx sim` (from the first's
    /// start to the last's end: a frame may run up to [`MAX_STEPS`] of them, more than a frame's
    /// timestamps hold), the draw as `vfx sim draw`.
    pub(crate) fn encode(&self, encoder: &mut wgpu::CommandEncoder, profiler: &crate::timing::Profiler) {
        let (Some(group), Some(counters), Some(looks)) = (&self.group, &self.counter_group, &self.look_group) else {
            return;
        };
        if !self.fresh.replace(false) {
            return;
        }
        let particle = size_of::<VfxSimParticle>() as u64;
        for [first, count] in &self.clears {
            encoder.clear_buffer(&self.particles, *first as u64 * particle, Some(*count as u64 * particle));
            encoder.clear_buffer(&self.heads, (*first / BLOCK) as u64 * 4, Some(4));
        }
        for (k, slot) in self.births.iter().enumerate() {
            if *slot < POOL {
                encoder.copy_buffer_to_buffer(&self.staging, k as u64 * particle, &self.particles, *slot as u64 * particle, particle);
            }
        }
        if self.dispatched == 0 {
            return;
        }
        let stamp = if self.count > 0 { profiler.pass("vfx sim") } else { None };
        for k in 0..self.count {
            encoder.clear_buffer(&self.fired, 0, None);
            // The first step writes the start, the last the end; one between writes nothing (a
            // pass's timestamp writes must name at least one of the two).
            let writes = stamp.as_ref().filter(|_| k == 0 || k + 1 == self.count).map(|s| {
                let mut writes = s.compute();
                if k > 0 {
                    writes.beginning_of_pass_write_index = None;
                }
                if k + 1 < self.count {
                    writes.end_of_pass_write_index = None;
                }
                writes
            });
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("vfx sim"), timestamp_writes: writes });
            pass.set_pipeline(&self.step);
            pass.set_bind_group(0, group, &[256 * k]);
            pass.set_bind_group(1, counters, &[]);
            pass.dispatch_workgroups(self.dispatched, 1, 1);
        }
        let stamp = profiler.pass("vfx sim draw");
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("vfx sim draw"),
            timestamp_writes: stamp.as_ref().map(crate::timing::Stamp::compute),
        });
        pass.set_pipeline(&self.draw);
        pass.set_bind_group(0, group, &[0]);
        pass.set_bind_group(1, looks, &[]);
        pass.dispatch_workgroups(self.dispatched, 1, 1);
    }

    /// Forget every particle and every layer's count of children (a new pool).
    pub fn reset(&self, encoder: &mut wgpu::CommandEncoder) {
        encoder.clear_buffer(&self.particles, 0, None);
        encoder.clear_buffer(&self.heads, 0, None);
    }

    /// Whether a frame was ever prepared (none is until one hands over a simulated layer).
    pub(crate) fn started(&self) -> bool {
        self.stepped.is_some()
    }

    pub(crate) fn walk(&self, walk: &mut crate::memory::Walk) {
        for buffer in [
            &self.steps,
            &self.layers,
            &self.particles,
            &self.heads,
            &self.fired,
            &self.heights,
            &self.blocks,
            &self.looks,
            &self.rows,
            &self.drawn,
            &self.sprites,
            &self.staging,
        ] {
            walk.buffer(crate::GpuUse::Frame, buffer);
        }
    }
}

#[cfg(test)]
#[path = "vfx_sim_tests.rs"]
mod tests;
