//! **Shattered meshes**: an object broken into pieces of itself (a boulder, a building's piece, a
//! mass of earth), drawn in one draw per object per pass, its pieces moving in the vertex shader
//! as a pure function of the time since it broke. Nothing is simulated and nothing per piece is
//! touched on the CPU from frame to frame.
//!
//! What it is made of:
//!
//! - **A fragment mesh**, uploaded once ([`Renderer::upload_shattered`] for [`MeshVertex`]es drawn
//!   [`Shading::Plain`], [`Shading::Stone`] or [`Shading::Ground`]; [`Renderer::upload_shattered_built`]
//!   for a building's [`BuiltVertex`]es): the output of `integra_fracture` (one mesh ordered by
//!   fragment, each fragment's centroid, volume and radius). Beside its vertices, in the format
//!   every static mesh is uploaded in (static_mesh.rs, *Vertex formats*), goes one record a
//!   vertex: its fragment's centroid, size (the radius of a ball of its volume) and index. A
//!   prop variant fractured once is uploaded once and drawn as often as it breaks.
//! - **A launch** per object ([`Launch`], handed over each frame in
//!   [`Vfx::shattered`](crate::Vfx::shattered) with its age: [`Shattered`]): the whole's rest
//!   transform, where the blow landed and how hard, which way it pushed and how far it reaches,
//!   the velocity the whole carried, gravity, the floor, the seed, how long it holds whole, when
//!   its pieces fade and whether they cast shadows. Packed into seven `vec4`s of instance data:
//!   the only bytes that go to the GPU a frame.
//!
//! **The motion** ([`Launch::pose`], and `shatter_pose` in shatter_motion.wgsl, term for term:
//! a test holds the two together). Until [`Launch::hold`] seconds after the start the pieces stay
//! where they are in the whole, and the whole is drawn where its transform puts it (a caller may
//! move it each frame: a falling mass that breaks where it lands). From the break each piece is
//! thrown from its rest centroid: out from the impact (or along [`Launch::push`], by its length),
//! as fast as [`Launch::speed`] falling off with distance (`1 / (1 + (d / reach)²)`), turned and
//! sped by a hash of the seed and its index ([`JITTER`], [`SPEED_SPREAD`]), lifted a little
//! ([`LIFT`]), plus [`Launch::carried`]. It flies a ballistic arc until its centroid comes down
//! to [`REST_HEIGHT`] of its size over the floor (or the height it started at, if lower), bounces
//! once ([`RESTITUTION`], with Coulomb [`FRICTION`] taking its speed along the floor), lands again
//! and slides to rest ([`SLIDE`]). It tumbles about a hashed axis from the break, at a rate that
//! grows with its throw and falls with its size ([`TUMBLE`], at most [`MAX_SPIN`]), slower after
//! the bounce ([`SPIN_KEPT`]) and slowing to a stop as it slides. Over [`Launch::fade`] it sinks
//! ([`SINK`] sizes) and dissolves through the ordered dither everything dissolves through.
//!
//! **Drawing.** Every pass draws it as the scene's static meshes are drawn: the sun's shadow
//! cascades (in their moving layer, `shadow_cache.rs`; per object switchable,
//! [`Launch::shadows`]), the hero shadows, the ambient-occlusion prepass and the scene, lit,
//! shadowed and weathered alike. Its normals turn with its pieces; the shadings drawn in world
//! space (stone's grain, the ground's rock, soil and turf, a building's dressing and weathering)
//! take their pattern from where each point was at rest, so patterns ride on the tumbling pieces
//! instead of swimming through them. A piece's shadow shrinks as it dissolves. Both tiers draw it
//! (WebGL2 too: what a piece needs is vertex attributes, what an object needs instance data; at
//! most 16 attributes, a building's).
//!
//! **Culling.** Each object is culled on the CPU, per view, by a sphere round everywhere its
//! pieces can be by then ([`Shattered::sphere`]): the whole's own before it breaks, then grown by
//! the furthest any piece can have been thrown by its age and no further than its slide can take
//! it, from the highest a piece can climb down to the floor (less how far it sinks): Niagara
//! Destruction's lesson, flying pieces never culled with the whole's bounds. A view that sees an
//! object draws it in one instanced draw, with any others of the same mesh beside it.

use bytemuck::{Pod, Zeroable};
use integra_fracture::{Attributes, Fractured};
use integra_math::vec::{add, cross, length, scale, sub};

use crate::{BuiltVertex, MeshVertex, Shading};

pub(crate) mod gpu;
#[cfg(test)]
mod tests;

/// Share of a piece's throw added straight up: a blow lifts what it breaks.
pub const LIFT: f32 = 0.35;
/// How far a piece's way is turned at random from the blow's, as a share of it.
pub const JITTER: f32 = 0.5;
/// How much faster or slower than the blow's speed a piece is thrown: from `1 - SPEED_SPREAD / 2`
/// to `1 + SPEED_SPREAD / 2` of it.
pub const SPEED_SPREAD: f32 = 0.5;
/// Share of its speed into the floor a piece bounces back up with.
pub const RESTITUTION: f32 = 0.3;
/// Coulomb friction at a touch: the speed along the floor it takes is this much of the impulse
/// into it.
pub const FRICTION: f32 = 0.45;
/// Sliding friction: a sliding piece slows by this much of gravity.
pub const SLIDE: f32 = 0.55;
/// A piece's centroid comes to rest this share of its size over the floor.
pub const REST_HEIGHT: f32 = 0.7;
/// Radians a second a piece tumbles for each m/s it is thrown, at a size of a metre (smaller ones
/// faster, as `1 / size`).
pub const TUMBLE: f32 = 0.8;
/// The fastest a piece tumbles, radians a second.
pub const MAX_SPIN: f32 = 25.0;
/// Share of its tumble a piece keeps through the bounce.
pub const SPIN_KEPT: f32 = 0.5;
/// How far a piece sinks over its fade, in its sizes.
pub const SINK: f32 = 1.6;
/// The least size a piece is taken to have, metres (a sliver tumbles no faster than this).
pub const LEAST_SIZE: f32 = 0.02;
/// The least gravity the motion takes, m/s² (it must come down).
pub const LEAST_GRAVITY: f32 = 0.1;
/// Bits of [`Launch::seed`] the motion reads (they go to the GPU as an exact float).
pub const SEED_BITS: u32 = 24;

/// A fragment mesh on the GPU ([`Renderer::upload_shattered`]): valid until
/// [`Renderer::remove_shattered`]; ids are never reused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ShatteredId(pub(crate) usize);

/// How one object breaks: see the module docs. Its fields are world space and seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Launch {
    /// The whole at rest, mesh space → world: its turn (a unit quaternion, x, y, z, w), where its
    /// origin stands, and its uniform scale.
    pub turn: [f32; 4],
    pub at: [f32; 3],
    pub scale: f32,
    /// Where the blow landed.
    pub impact: [f32; 3],
    /// How fast the blow throws what lies at the impact, m/s (0: the pieces just fall apart).
    pub speed: f32,
    /// The way the blow pushes; its length, 0..1, is the share of each piece's throw along it
    /// rather than straight out from the impact (0: a burst from within, 1: a shove).
    pub push: [f32; 3],
    /// How far the blow reaches, metres: a piece this far from the impact is thrown half as fast.
    pub reach: f32,
    /// The velocity the whole carried as it broke (a falling mass's, a thrown prop's), which
    /// every piece keeps, m/s.
    pub carried: [f32; 3],
    /// Gravity, m/s², downwards (at least [`LEAST_GRAVITY`]).
    pub gravity: f32,
    /// The height of the floor its pieces land on, world space: the ground under the object
    /// where it breaks (one height for all of them).
    pub floor: f32,
    /// Seconds from the start it holds whole: until then its pieces stay in place and the whole
    /// is drawn where `turn`, `at` and `scale` put it (which the caller may change each frame);
    /// from then they fly from there. 0: it breaks at once.
    pub hold: f32,
    /// Seconds after the break its pieces start to sink and dissolve, and how long that takes.
    pub fade: [f32; 2],
    /// Each piece's variation (its low [`SEED_BITS`] bits).
    pub seed: u32,
    /// The surface's gloss, 0..1 ([`MeshInstance::color`](crate::MeshInstance::color)'s alpha); a
    /// building's wear.
    pub gloss: f32,
    /// How hot its pieces glow ([`MeshInstance::glowing`](crate::MeshInstance::glowing)'s), 0: not.
    pub glow: f32,
    /// Whether its pieces cast shadows.
    pub shadows: bool,
}

impl Launch {
    /// A whole standing at `at`, unturned, unscaled, broken by a blow at `impact` throwing what
    /// is there at `speed`, reaching `reach`, landing on `floor`: no push, nothing carried, the
    /// world's gravity, breaking at once, its pieces fading from 3 s over 1.5 s, shadowed.
    pub fn new(at: [f32; 3], impact: [f32; 3], speed: f32, reach: f32, floor: f32) -> Launch {
        Launch {
            turn: [0.0, 0.0, 0.0, 1.0],
            at,
            scale: 1.0,
            impact,
            speed,
            push: [0.0; 3],
            reach,
            carried: [0.0; 3],
            gravity: 9.81,
            floor,
            hold: 0.0,
            fade: [3.0, 1.5],
            seed: 0,
            gloss: 0.0,
            glow: 0.0,
            shadows: true,
        }
    }

    /// Seconds from the start it is gone: its pieces wholly dissolved.
    pub fn end(&self) -> f32 {
        self.hold.max(0.0) + self.fade[0] + self.fade[1].max(1e-3)
    }

    /// Where the piece `index` (its `centroid` and `size` in mesh space: [`Extent`] of the mesh it
    /// is in, `integra_fracture::Fragment`) is `age` seconds after the start: exactly what the
    /// vertex shader draws (shatter_motion.wgsl `shatter_pose`).
    pub fn pose(&self, age: f32, centroid: [f32; 3], size: f32, index: u32) -> Pose {
        pose(&self.gpu(age), centroid, size, index)
    }

    /// Where a point of the mesh (`position`, mesh space) of the piece `index` is drawn `age`
    /// seconds after the start, as the vertex shader puts it.
    pub fn point(&self, age: f32, position: [f32; 3], centroid: [f32; 3], size: f32, index: u32) -> [f32; 3] {
        let turn = self.unit_turn();
        if age <= self.hold.max(0.0) {
            // Held whole: where the whole puts it, so pieces meet without a crack.
            return add(self.at, rotate(turn, scale(position, self.scale)));
        }
        let p = self.pose(age, centroid, size, index);
        let offset = rotate(turn, scale(sub(position, centroid), self.scale));
        add(p.at, rotate(p.turn, offset))
    }

    fn unit_turn(&self) -> [f32; 4] {
        let [x, y, z, w] = self.turn;
        let n = (x * x + y * y + z * z + w * w).sqrt();
        if n > 1e-12 { [x / n, y / n, z / n, w / n] } else { [0.0, 0.0, 0.0, 1.0] }
    }

    /// As the instance data carries it, `age` seconds after the start.
    pub(crate) fn gpu(&self, age: f32) -> ShatterGpu {
        let [px, py, pz] = self.push;
        let [vx, vy, vz] = self.carried;
        ShatterGpu {
            turn: self.unit_turn(),
            place: [self.at[0], self.at[1], self.at[2], self.scale],
            impact: [self.impact[0], self.impact[1], self.impact[2], self.speed.max(0.0)],
            push: [px, py, pz, self.reach.max(1e-3)],
            carried: [vx, vy, vz, self.gravity.max(LEAST_GRAVITY)],
            timing: [age, self.hold.max(0.0), self.fade[0], self.fade[1].max(1e-3)],
            ground: [self.floor, (self.seed & ((1 << SEED_BITS) - 1)) as f32, self.gloss.clamp(0.0, 1.0), self.glow.max(0.0)],
        }
    }
}

/// One shattered object this frame: its mesh, how it breaks, and how long since it started (on
/// the caller's clock, the same one [`Launch::hold`] and [`Launch::fade`] are on).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shattered {
    pub mesh: ShatteredId,
    pub launch: Launch,
    pub age: f32,
}

impl Shattered {
    /// A sphere (centre, radius) round everywhere a vertex of its mesh (`extent`) can be drawn
    /// at its age: see the module docs, *Culling*.
    pub fn sphere(&self, extent: &Extent) -> ([f32; 3], f32) {
        let l = &self.launch;
        let s = l.scale;
        let centre = add(l.at, rotate(l.unit_turn(), scale(extent.centre, s)));
        let radius = extent.radius * s;
        let t = self.age - l.hold.max(0.0);
        if t <= 0.0 {
            return (centre, radius);
        }
        let piece = extent.fragment_radius * s;
        let size = (extent.fragment_size * s).max(LEAST_SIZE);
        let g = l.gravity.max(LEAST_GRAVITY);
        let throw = l.speed.max(0.0) * (1.0 + SPEED_SPREAD * 0.5) * (1.0 + LIFT);
        let across = l.carried[0].hypot(l.carried[2]) + throw;
        let up = l.carried[1].max(0.0) + throw;
        // The furthest a centroid climbs, and comes down from to the floor (or to below where it
        // started, if that is lower).
        let climb = (up * t).min(up * up / (2.0 * g));
        let lowest = (centre[1] - radius).min(l.floor);
        let drop = (centre[1] + radius - lowest).max(0.0);
        let landing = (up * up + 2.0 * g * drop).sqrt();
        let flight = (up + landing) / g;
        let hop = 2.0 * RESTITUTION * landing / g;
        let furthest = across * (flight + hop) + across * across / (2.0 * SLIDE * g);
        let side = radius + (across * t).min(furthest) + piece;
        let top = centre[1] + radius + climb + piece;
        let bottom = lowest - piece - SINK * size;
        let middle = [centre[0], (top + bottom) * 0.5, centre[2]];
        let half_height = (top - bottom) * 0.5;
        (middle, (2.0 * side * side + half_height * half_height).sqrt())
    }
}

/// Where a piece is: its centroid, how it has turned since it broke (a unit quaternion, world
/// space, applied after the whole's own turn), and the share of it dissolved.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub at: [f32; 3],
    pub turn: [f32; 4],
    pub dissolve: f32,
}

/// What culling needs of a fragment mesh, mesh space: a sphere round it, the farthest any
/// fragment's vertex lies from its centroid, and the largest fragment's size (the radius of a
/// ball of its volume).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Extent {
    pub centre: [f32; 3],
    pub radius: f32,
    pub fragment_radius: f32,
    pub fragment_size: f32,
}

impl Extent {
    /// The extent of a fractured mesh.
    pub fn of<V: Attributes>(fractured: &Fractured<V>) -> Extent {
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for v in &fractured.vertices {
            let p = v.position();
            for a in 0..3 {
                lo[a] = lo[a].min(p[a]);
                hi[a] = hi[a].max(p[a]);
            }
        }
        if fractured.vertices.is_empty() {
            return Extent { centre: [0.0; 3], radius: 0.0, fragment_radius: 0.0, fragment_size: 0.0 };
        }
        let centre = std::array::from_fn(|a| (lo[a] + hi[a]) * 0.5);
        let radius = fractured.vertices.iter().map(|v| length(sub(v.position(), centre))).fold(0.0, f32::max);
        let fragment_radius = fractured.fragments.iter().map(|f| f.radius).fold(0.0, f32::max);
        let fragment_size = fractured.fragments.iter().map(|f| size_of_volume(f.volume)).fold(0.0, f32::max);
        Extent { centre, radius, fragment_radius, fragment_size }
    }
}

/// The radius of a ball of `volume`: what the motion takes a piece's size to be.
pub fn size_of_volume(volume: f32) -> f32 {
    (volume.max(0.0) * (3.0 / (4.0 * std::f32::consts::PI))).cbrt()
}

/// One shattered object as its instance data carries it to the vertex shader: seven `vec4`s
/// (`LaunchIn` in static_mesh/shatter.wgsl, `Launch` in shatter_motion.wgsl).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct ShatterGpu {
    pub(crate) turn: [f32; 4],
    /// Where it stands (xyz) and its scale (w).
    pub(crate) place: [f32; 4],
    /// The impact (xyz) and the blow's speed (w).
    pub(crate) impact: [f32; 4],
    /// The push (xyz) and its reach (w).
    pub(crate) push: [f32; 4],
    /// The velocity carried (xyz) and gravity (w).
    pub(crate) carried: [f32; 4],
    /// Its age, how long it holds whole, when its pieces start to fade, and how long they take.
    pub(crate) timing: [f32; 4],
    /// The floor, the seed (an exact float), gloss, glow.
    pub(crate) ground: [f32; 4],
}

/// What each vertex of a fragment mesh carries of its fragment: its centroid and size (mesh
/// space) and its index (`FragmentIn` in static_mesh/shatter.wgsl).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct FragmentRecord {
    pub(crate) centroid: [f32; 3],
    pub(crate) size: f32,
    pub(crate) index: u32,
}

/// Each vertex's record of its fragment, in vertex order.
pub(crate) fn records<V>(fractured: &Fractured<V>) -> Vec<FragmentRecord> {
    let mut out = vec![FragmentRecord::zeroed(); fractured.vertices.len()];
    for (index, f) in fractured.fragments.iter().enumerate() {
        let record = FragmentRecord { centroid: f.centroid, size: size_of_volume(f.volume), index: index as u32 };
        out[f.vertices.start as usize..f.vertices.end as usize].fill(record);
    }
    out
}

/// Whether a fragment mesh of `shading` can be drawn: the shadings a shattered mesh is drawn with.
pub(crate) fn drawable(shading: Shading) -> bool {
    matches!(shading, Shading::Plain | Shading::Stone | Shading::Ground | Shading::Built)
}

// ---- the motion: shatter_motion.wgsl, term for term ------------------------------------------

/// PCG's output permutation of a 32-bit state (common.wgsl `pcg`).
pub(crate) fn pcg(v: u32) -> u32 {
    let state = v.wrapping_mul(747796405).wrapping_add(2891336453);
    let word = ((state >> ((state >> 28) + 4)) ^ state).wrapping_mul(277803737);
    (word >> 22) ^ word
}

/// 0..1 from a hash's top 24 bits.
fn unit(h: u32) -> f32 {
    (h >> 8) as f32 * (1.0 / 16_777_216.0)
}

/// `v` turned by the unit quaternion `q`.
pub(crate) fn rotate(q: [f32; 4], v: [f32; 3]) -> [f32; 3] {
    let u = [q[0], q[1], q[2]];
    let t = scale(cross(u, v), 2.0);
    add(add(v, scale(t, q[3])), cross(u, t))
}

fn normalized(v: [f32; 3], fallback: [f32; 3]) -> [f32; 3] {
    let n = length(v);
    if n > 1e-6 { scale(v, 1.0 / n) } else { fallback }
}

/// The motion of the piece `index` of an object as the vertex shader has it (`shatter_pose`).
pub(crate) fn pose(l: &ShatterGpu, centroid: [f32; 3], size: f32, index: u32) -> Pose {
    let place = [l.place[0], l.place[1], l.place[2]];
    let rest = add(place, rotate(l.turn, scale(centroid, l.place[3])));
    let t = l.timing[0] - l.timing[1];
    if t <= 0.0 {
        return Pose { at: rest, turn: [0.0, 0.0, 0.0, 1.0], dissolve: 0.0 };
    }
    let s = (size * l.place[3]).max(LEAST_SIZE);
    // The piece's own variation.
    let h0 = pcg(l.ground[1] as u32 ^ pcg(index));
    let h1 = pcg(h0);
    let h2 = pcg(h1);
    let h3 = pcg(h2);
    let h4 = pcg(h3);
    let h5 = pcg(h4);
    let h6 = pcg(h5);
    let h7 = pcg(h6);
    let jitter = [unit(h0) * 2.0 - 1.0, unit(h1) * 2.0 - 1.0, unit(h2) * 2.0 - 1.0];
    let axis = normalized([unit(h4) * 2.0 - 1.0, unit(h5) * 2.0 - 1.0, unit(h6) * 2.0 - 1.0], [0.0, 1.0, 0.0]);
    // Its throw.
    let away = sub(rest, [l.impact[0], l.impact[1], l.impact[2]]);
    let d = length(away);
    let out = if d > 1e-4 { scale(away, 1.0 / d) } else { [0.0, 1.0, 0.0] };
    let push = [l.push[0], l.push[1], l.push[2]];
    let share = length(push).min(1.0);
    let along = normalized(push, [0.0; 3]);
    let way = normalized(add(add(scale(out, 1.0 - share), scale(along, share)), scale(jitter, JITTER)), [0.0, 1.0, 0.0]);
    let q = d / l.push[3];
    let speed = l.impact[3] / (1.0 + q * q) * (1.0 - SPEED_SPREAD * 0.5 + SPEED_SPREAD * unit(h3));
    let v0 = add(add([l.carried[0], l.carried[1], l.carried[2]], scale(way, speed)), [0.0, LIFT * speed, 0.0]);
    let g = l.carried[3];
    let spin = (TUMBLE * speed / s).min(MAX_SPIN) * (0.5 + unit(h7));
    // Down to the floor (or where it started, if lower).
    let contact = (l.ground[0] + REST_HEIGHT * s).min(rest[1]);
    let t1 = (v0[1] + (v0[1] * v0[1] + 2.0 * g * (rest[1] - contact)).max(0.0).sqrt()) / g;
    let (mut at, angle);
    if t <= t1 {
        at = [rest[0] + v0[0] * t, rest[1] + v0[1] * t - 0.5 * g * t * t, rest[2] + v0[2] * t];
        angle = spin * t;
    } else {
        // The bounce: back up with a share of its speed into the floor, its speed along it cut
        // by friction.
        let land = [rest[0] + v0[0] * t1, contact, rest[2] + v0[2] * t1];
        let into = (g * t1 - v0[1]).max(0.0);
        let across = (v0[0] * v0[0] + v0[2] * v0[2]).sqrt();
        let kept = if across > 1e-4 { (1.0 - FRICTION * (1.0 + RESTITUTION) * into / across).max(0.0) } else { 0.0 };
        let (vx, vz) = (v0[0] * kept, v0[2] * kept);
        let up = RESTITUTION * into;
        let hop = 2.0 * up / g;
        let spun = spin * t1;
        let spin1 = spin * SPIN_KEPT;
        if t <= t1 + hop {
            let u = t - t1;
            at = [land[0] + vx * u, contact + up * u - 0.5 * g * u * u, land[2] + vz * u];
            angle = spun + spin1 * u;
        } else {
            // Down again, friction once more, then sliding to rest.
            let across1 = across * kept;
            let kept1 = if across1 > 1e-4 { (1.0 - FRICTION * up / across1).max(0.0) } else { 0.0 };
            let slide_speed = across1 * kept1;
            let slowing = SLIDE * g;
            let sliding = slide_speed / slowing;
            let u = (t - t1 - hop).min(sliding);
            let gone = if across1 > 1e-4 { kept1 * (u - 0.5 * slowing * u * u / slide_speed.max(1e-6)) } else { 0.0 };
            at = [land[0] + vx * hop + vx * gone, contact, land[2] + vz * hop + vz * gone];
            let turning = if sliding > 1e-6 { spin1 * (u - 0.5 * u * u / sliding) } else { 0.0 };
            angle = spun + spin1 * hop + turning;
        }
    }
    let fade = ((t - l.timing[2]) / l.timing[3]).clamp(0.0, 1.0);
    at[1] -= fade * fade * SINK * s;
    let half = angle * 0.5;
    let (sin, cos) = half.sin_cos();
    Pose { at, turn: [axis[0] * sin, axis[1] * sin, axis[2] * sin, cos], dissolve: fade }
}

// ---- what the fracture clips ----------------------------------------------------------------

impl Attributes for MeshVertex {
    fn position(&self) -> [f32; 3] {
        self.position
    }

    fn lerp(&self, to: &Self, t: f32) -> Self {
        let mix3 = |a: [f32; 3], b: [f32; 3]| std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t);
        let mix = |a: f32, b: f32| a + (b - a) * t;
        MeshVertex {
            position: mix3(self.position, to.position),
            normal: mix3(self.normal, to.normal),
            color: mix3(self.color, to.color),
            occlusion: mix(self.occlusion, to.occlusion),
            sway: mix(self.sway, to.sway),
            params: mix3(self.params, to.params),
        }
    }
}

impl Attributes for BuiltVertex {
    fn position(&self) -> [f32; 3] {
        self.position
    }

    /// Its frame on its face, its distances to the face's ends, its module, glow and ground
    /// interpolated; the face's height, its dressing, seed and baked light its own.
    fn lerp(&self, to: &Self, t: f32) -> Self {
        let mix3 = |a: [f32; 3], b: [f32; 3]| std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t);
        let mix = |a: f32, b: f32| a + (b - a) * t;
        BuiltVertex {
            position: mix3(self.position, to.position),
            normal: mix3(self.normal, to.normal),
            color: mix3(self.color, to.color),
            u: mix(self.u, to.u),
            rise: mix(self.rise, to.rise),
            ends: std::array::from_fn(|i| mix(self.ends[i], to.ends[i])),
            unit: mix(self.unit, to.unit),
            emissive: mix(self.emissive, to.emissive),
            ground: mix(self.ground, to.ground),
            ..*self
        }
    }
}

impl crate::Renderer {
    /// Put a fractured mesh on the GPU, drawn [`Shading::Plain`], [`Shading::Stone`] or
    /// [`Shading::Ground`] (its vertices as a static mesh's of that shading: see there), each
    /// fragment's pieces moving as its object's [`Launch`] says. Draw it by naming the id in a
    /// [`Shattered`] handed over in [`Vfx::shattered`](crate::Vfx::shattered); it stays valid
    /// until [`Renderer::remove_shattered`] (and is made again on a renderer that takes over).
    pub fn upload_shattered(&mut self, fractured: &Fractured<MeshVertex>, shading: Shading) -> ShatteredId {
        self.shatters.upload(&self.device, &self.queue, fractured, shading)
    }

    /// Put a fractured building's mesh on the GPU ([`Shading::Built`]): drawn and removed as any
    /// shattered mesh is. Its vertices take no part in a [`Handover`](crate::Handover).
    pub fn upload_shattered_built(&mut self, fractured: &Fractured<BuiltVertex>) -> ShatteredId {
        self.shatters.upload_built(&self.device, &self.queue, fractured)
    }

    /// Free a shattered mesh's buffers; its id draws nothing afterwards.
    pub fn remove_shattered(&mut self, id: ShatteredId) {
        self.shatters.remove(id);
    }

    /// What culling knows of a shattered mesh (none once removed).
    pub fn shattered_extent(&self, id: ShatteredId) -> Option<Extent> {
        self.shatters.extent(id)
    }

    /// The draws the frame last drawn gave view `view` for its shattered objects (0: the
    /// camera's; then the sun's cascades): one per run of objects of one mesh.
    pub fn shattered_draws(&self, view: usize) -> usize {
        self.shatters.draw_count(view)
    }
}
