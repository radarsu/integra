//! Indirect light baked on the CPU, for a caller to hand the renderer: a ray tracer over boxes
//! and a heightfield that gives surfaces their ambient occlusion and the sky they see
//! ([`Tracer::light_at`], [`Tracer::box_light`]; what [`BuiltVertex::with_light`] and
//! [`Instance::with_light`] carry), and traces irradiance probes ([`Probing`]) whose rays end on
//! the sky or on surfels, lighting-free ([`ProbeSet`], `indirect.rs`: the renderer relights them as
//! the sun and sky change). Deterministic: the same scene bakes the same, bit for bit, on every
//! target and thread, so a caller may bake off its page's thread and hand the result over.
//!
//! What light meets is the caller's ([`Surroundings`]): solids, each a box ([`Solid`]) in a tree
//! (`bake/tree.rs`), met on its box or, for an `exact` one, on the shape the caller traces inside it
//! (a convex hull); the ground under them, a heightfield's own triangles (`bake/ground.rs`), and
//! water over it; and what is translucent or roofed:
//!
//! - **Panes** ([`Pane`]): patches of a solid that are clear glass (a window in a wall): a ray
//!   that meets the solid inside one goes on through it as through an opening, so the sky, the
//!   sun and what stands outside reach a room through its windows, and a room is seen from
//!   outside.
//! - **Rooms** ([`Room`]): spaces whose surfaces show a share of the sky besides the light that
//!   reaches them ([`Tracer::new`]'s `indoor`: what an eye adapted to a room's dark sees), on what
//!   of their surroundings they see and, as a probe sees them, along each ray that meets them
//!   ([`Surfel::fill`]).
//!
//! - **Occlusion and sky.** A surface sample casts [`SURFACE_RAYS`] rays into its hemisphere,
//!   cosine-weighted: those meeting something within [`AO_REACH`] occlude it (the nearer the
//!   darker), those meeting nothing within [`SKY_REACH`] see the sky.
//! - **Probes.** At the cells a caller places them on (the renderer's lattice,
//!   [`PROBE_SPACING`](crate::PROBE_SPACING)), each of [`PROBE_RAYS`](crate::PROBE_RAYS) rays ends
//!   on the sky or on a surfel ([`SURFEL`]-metre patches shared by every ray that meets them): its
//!   albedo, which sun directions reach it, how open it is, the light of the caller's lamps
//!   falling on it ([`Lamp`]), and the probe in front of it, whose light it throws on. Between a
//!   probe and the next, what stands there is found too ([`ProbeWalls`](crate::ProbeWalls)).
//!
//! Work is counted in rays ([`Tracer::rays`]), so a caller can slice it.
//!
//! [`BuiltVertex::with_light`]: crate::BuiltVertex::with_light
//! [`Instance::with_light`]: crate::Instance::with_light

mod ground;
mod tree;

use std::collections::{BTreeMap, HashMap, HashSet};

use ground::Ground;
use tree::Tree;

use integra_math::vec::{UP, add, cross, dot, neg, normalize_or, perpendicular, scale, sub};

use crate::{PROBE_SKY, PROBE_SPACING, PROBE_SUN_BINS, Probe, ProbeSet, ProbeWalls, Surfel};

/// Side of the columns the tracer buckets solids in, metres.
const COLUMN: f32 = 2.0;
/// How far rays look for what occludes a surface (ambient occlusion), metres: nearer is darker.
pub const AO_REACH: f32 = 2.0;
/// How far a surface's rays look for what hides the sky from it, metres.
pub const SKY_REACH: f32 = 24.0;
/// How far a probe's rays look for a surface, and a surfel's for what hides the sun, metres.
pub const PROBE_REACH: f32 = 48.0;
pub const SUN_REACH: f32 = 64.0;
/// Rays each surface sample casts.
pub const SURFACE_RAYS: usize = 12;
/// Side of a surfel, metres.
pub const SURFEL: f32 = 2.0;
/// Off a surface, before a ray starts, metres.
const LIFT: f32 = 0.03;
/// How far round a room's box a surface still counts as inside it, and how far off a surface the
/// point is that must be inside it too, metres.
const ROOM_MARGIN: f32 = 0.05;
const ROOM_OFF: f32 = 0.25;
/// How far inside a pane's box a ray must meet its solid to go through the pane, metres (its
/// frame is solid).
const PANE_MARGIN: f32 = 0.02;

/// What light is traced against besides the tracer's boxes: the exact shapes inside the solids
/// that have one, and the ground.
pub trait Surroundings {
    /// Where the ray from `o` along unit `d` first meets the shape of exact solid `solid` (one
    /// whose box it meets), and the shape's outward normal there; none if it misses it.
    fn meet(&self, solid: u32, o: [f32; 3], d: [f32; 3]) -> Option<(f32, [f32; 3])>;
    /// The water's level over the ground at `(x, z)`, where there is water.
    fn water(&self, x: f32, z: f32) -> Option<f32>;
    /// The ground's albedo at `(x, z)` (linear RGB).
    fn albedo(&self, x: f32, z: f32) -> [f32; 3];
}

/// A solid light meets: its box, its albedo (linear RGB), whether it is met on the exact shape
/// the caller traces inside its box ([`Surroundings::meet`]) rather than on the box, and whether
/// it is gone (not met at all: [`Tracer::set_gone`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Solid {
    pub min: [f32; 3],
    pub max: [f32; 3],
    pub albedo: [f32; 3],
    pub exact: bool,
    pub gone: bool,
}

/// A clear patch of solid `solid` (a glazed window in a wall): the box it fills and the way
/// its outside faces (unit).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pane {
    pub solid: u32,
    pub min: [f32; 3],
    pub max: [f32; 3],
    pub out: [f32; 3],
}

/// A space whose surfaces show a share of the sky (a room: [`Tracer::new`]'s `indoor`): its box, and how high
/// its own floor's box reaches (above that, up under a roof, a surface counts only where a solid
/// is over it).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Room {
    pub min: [f32; 3],
    pub max: [f32; 3],
    pub ceiling: f32,
}

/// The ground's samples the tracer skips over: its grid's corner, its cell's side (metres), its
/// samples across and along, and each sample's height ([`Tracer::new`]'s `sample`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Heights {
    pub origin: [f32; 2],
    pub cell: f32,
    pub nx: usize,
    pub nz: usize,
}

/// What a ray met.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub t: f32,
    pub normal: [f32; 3],
    /// The solid, or none: the ground (or water over it).
    pub solid: Option<u32>,
    pub water: bool,
}

/// What light is traced against (see the module docs): the solids bucketed in columns over the
/// ground, the ground's tiles, the panes and the rooms.
pub struct Tracer {
    solids: Vec<Solid>,
    tree: Tree,
    ground: Ground,
    /// The columns the rooms are bucketed in: their corner, how many across and along.
    origin: [f32; 2],
    cols: usize,
    rows: usize,
    panes: Vec<Pane>,
    /// The panes in each solid that has any.
    panes_of: HashMap<u32, Vec<u32>>,
    rooms: Vec<Room>,
    room_columns: Vec<Vec<u32>>,
    /// The share of the open sky a room's surfaces show besides what reaches them.
    indoor: f32,
    /// Rays cast so far.
    pub rays: u64,
}

impl Tracer {
    /// What light meets: `solids`, the clear `panes` in them, the `rooms` (whose surfaces show
    /// `indoor` of the open sky besides what reaches them), and the ground of `heights`
    /// (`sample(i, j)`: sample `i` across, `j` along).
    pub fn new(
        solids: Vec<Solid>,
        panes: Vec<Pane>,
        rooms: Vec<Room>,
        heights: Heights,
        sample: impl Fn(usize, usize) -> f32,
        indoor: f32,
    ) -> Tracer {
        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
        for s in &solids {
            lo = [lo[0].min(s.min[0]), lo[1].min(s.min[2])];
            hi = [hi[0].max(s.max[0]), hi[1].max(s.max[2])];
        }
        if solids.is_empty() {
            (lo, hi) = ([0.0; 2], [0.0; 2]);
        }
        let origin = [lo[0] - COLUMN, lo[1] - COLUMN];
        let cols = ((hi[0] - origin[0]) / COLUMN).ceil() as usize + 2;
        let rows = ((hi[1] - origin[1]) / COLUMN).ceil() as usize + 2;
        let column = |x: f32, z: f32| {
            (
                ((x - origin[0]) / COLUMN).floor().clamp(0.0, (cols - 1) as f32) as usize,
                ((z - origin[1]) / COLUMN).floor().clamp(0.0, (rows - 1) as f32) as usize,
            )
        };
        let mut panes_of: HashMap<u32, Vec<u32>> = HashMap::new();
        for (i, p) in panes.iter().enumerate() {
            panes_of.entry(p.solid).or_default().push(i as u32);
        }
        let mut room_columns = vec![Vec::new(); cols * rows];
        for (i, room) in rooms.iter().enumerate() {
            let (c0, r0) = column(room.min[0] - ROOM_MARGIN, room.min[2] - ROOM_MARGIN);
            let (c1, r1) = column(room.max[0] + ROOM_MARGIN, room.max[2] + ROOM_MARGIN);
            for r in r0..=r1 {
                for c in c0..=c1 {
                    room_columns[r * cols + c].push(i as u32);
                }
            }
        }
        Tracer {
            tree: Tree::new(&solids.iter().map(|s| (s.min, s.max)).collect::<Vec<_>>()),
            ground: Ground::new(heights, sample),
            solids,
            origin,
            cols,
            rows,
            panes,
            panes_of,
            rooms,
            room_columns,
            indoor,
            rays: 0,
        }
    }

    /// Mark which solids are there to meet: `gone(s)` for those that are not.
    pub fn set_gone(&mut self, gone: impl Fn(u32) -> bool) {
        for (i, s) in self.solids.iter_mut().enumerate() {
            s.gone = gone(i as u32);
        }
    }

    /// Whether solid `s` is gone (not met).
    pub fn gone(&self, s: u32) -> bool {
        self.solids[s as usize].gone
    }

    /// The albedo of what `hit` met at `at`.
    pub fn albedo(&self, surroundings: &impl Surroundings, hit: &Hit, at: [f32; 3]) -> [f32; 3] {
        match hit.solid {
            Some(s) => self.solids[s as usize].albedo,
            None if hit.water => [0.05, 0.07, 0.08],
            None => surroundings.albedo(at[0], at[2]),
        }
    }

    /// The first thing the ray from `o` along unit `d` meets within `reach` (with `any`, just
    /// whether something does, not necessarily the first).
    pub fn trace(
        &mut self,
        surroundings: &impl Surroundings,
        o: [f32; 3],
        d: [f32; 3],
        reach: f32,
        any: bool,
    ) -> Option<Hit> {
        self.rays += 1;
        let mut best = self.first_solid(surroundings, o, d, reach, any);
        if any && best.is_some() {
            return best;
        }
        if let Some(met) = self.first_ground(surroundings, o, d, best.map_or(reach, |b| b.t)) {
            best = Some(met);
        }
        best
    }

    /// The nearest solid the ray meets within `reach` (with `any`, one it meets).
    fn first_solid(
        &mut self,
        surroundings: &impl Surroundings,
        o: [f32; 3],
        d: [f32; 3],
        reach: f32,
        any: bool,
    ) -> Option<Hit> {
        let (solids, panes, panes_of) = (&self.solids, &self.panes, &self.panes_of);
        let mut best: Option<Hit> = None;
        self.tree.walk(o, d, reach, |i, limit| {
            let solid = &solids[i as usize];
            if solid.gone {
                return Some(limit);
            }
            let met = if solid.exact { surroundings.meet(i, o, d) } else { box_entry(o, d, solid.min, solid.max) };
            let Some((t, normal)) = met else { return Some(limit) };
            // Of two met at once, the first of them, whatever order they came in.
            if !(t > 0.0 && (t < limit || t == limit && best.is_some_and(|b| Some(i) < b.solid))) {
                return Some(limit);
            }
            // Through a pane, as through an opening: the solid is not met.
            let through = panes_of.get(&i).is_some_and(|held| {
                let at = add(o, scale(d, t));
                held.iter().any(|&p| {
                    let b = &panes[p as usize];
                    let out = b.out.map(f32::abs);
                    (0..3).all(|k| {
                        let margin = PANE_MARGIN * (1.0 - out[k]) - 0.01 * out[k];
                        at[k] > b.min[k] + margin && at[k] < b.max[k] - margin
                    })
                })
            });
            if through {
                return Some(limit);
            }
            best = Some(Hit { t, normal, solid: Some(i), water: false });
            if any { None } else { Some(t) }
        });
        best
    }

    /// Where the ray first goes under the ground (or the water over it) within `reach`.
    fn first_ground(&self, surroundings: &impl Surroundings, o: [f32; 3], d: [f32; 3], reach: f32) -> Option<Hit> {
        let met = self.ground.cross(o, d, reach)?;
        let at = add(o, scale(d, met.t));
        // Water over the ground there: met at its top, if the ray comes down to it.
        if let Some(level) = surroundings.water(at[0], at[2])
            && level > at[1]
            && d[1] < 0.0
        {
            let t = (level - o[1]) / d[1];
            if t > 0.0 && t <= met.t {
                return Some(Hit { t, normal: UP, solid: None, water: true });
            }
        }
        let normal = normalize_or([-met.slope[0], 1.0, -met.slope[1]], UP);
        Some(Hit { t: met.t, normal, solid: None, water: false })
    }

    /// The ambient occlusion and the sky seen at `p` on a surface facing unit `n` (each 0..1).
    /// The sky counts what it sees of it through panes; a room's surface ([`Room`]) also shows
    /// the tracer's `indoor` share of the sky on what of it it sees.
    pub fn light_at(&mut self, surroundings: &impl Surroundings, p: [f32; 3], n: [f32; 3]) -> [f32; 2] {
        let (t, b) = basis(n);
        let o = add(p, scale(n, LIFT));
        let (mut occluded, mut sky) = (0.0f32, 0.0f32);
        for local in cosine_rays() {
            let d = normalize_or(add(add(scale(t, local[0]), scale(n, local[1])), scale(b, local[2])), UP);
            let Some(h) = self.trace(surroundings, o, d, SKY_REACH, false) else {
                sky += 1.0;
                continue;
            };
            if h.t < AO_REACH {
                let near = 1.0 - h.t / AO_REACH;
                occluded += near * near;
            }
        }
        let rays = SURFACE_RAYS as f32;
        let sky = (sky / rays).min(1.0);
        let indoor = if self.room_at(surroundings, p, n).is_some() { self.indoor } else { 0.0 };
        [1.0 - occluded / rays, sky + (1.0 - sky) * indoor]
    }

    /// The room a surface at `p` facing unit `n` is a surface of: whose space holds it and the
    /// point a little off it the way it faces, which, over the room's own floor's box (up under
    /// a roof), is under a solid.
    pub fn room_at(&mut self, surroundings: &impl Surroundings, p: [f32; 3], n: [f32; 3]) -> Option<u32> {
        let c = (((p[0] - self.origin[0]) / COLUMN).floor() as i64).clamp(0, self.cols as i64 - 1) as usize;
        let r = (((p[2] - self.origin[1]) / COLUMN).floor() as i64).clamp(0, self.rows as i64 - 1) as usize;
        let off = add(p, scale(n, ROOM_OFF));
        let inside = |q: [f32; 3], lo: [f32; 3], hi: [f32; 3]| {
            (0..3).all(|k| q[k] > lo[k] - ROOM_MARGIN && q[k] < hi[k] + ROOM_MARGIN)
        };
        let room = self.room_columns[r * self.cols + c].iter().copied().find(|&i| {
            let room = &self.rooms[i as usize];
            inside(p, room.min, room.max) && inside(off, room.min, room.max)
        })?;
        let space = self.rooms[room as usize];
        if off[1].max(p[1]) <= space.ceiling + ROOM_MARGIN {
            return Some(room);
        }
        let reach = space.max[1] - off[1] + 1.0;
        self.trace(surroundings, off, [0.0, 1.0, 0.0], reach, true).map(|_| room)
    }

    /// The faces of a box `(min, max)` lit: each `[occlusion, sky]`, faces −x, +x, −y, +y, −z,
    /// +z, each the mean of a sample or two over it (along its longer side, where it is long); a
    /// small box (under 0.15 m every way from its middle) lit as a whole, facing up.
    pub fn box_light(&mut self, surroundings: &impl Surroundings, min: [f32; 3], max: [f32; 3]) -> [[f32; 2]; 6] {
        let c = [0, 1, 2].map(|k| (min[k] + max[k]) * 0.5);
        let h = [0, 1, 2].map(|k| (max[k] - min[k]) * 0.5);
        if h.iter().fold(0.0f32, |m, v| m.max(*v)) < 0.15 {
            let at = add(c, [0.0, h[1], 0.0]);
            return [self.light_at(surroundings, at, [0.0, 1.0, 0.0]); 6];
        }
        std::array::from_fn(|f| {
            let axis = f / 2;
            let sign = if f % 2 == 1 { 1.0 } else { -1.0 };
            let mut n = [0.0; 3];
            n[axis] = sign;
            let mut at = c;
            at[axis] += sign * h[axis];
            // Across the face: its two other axes, the longer first.
            let (u, v) = match axis {
                0 => (1, 2),
                1 => (0, 2),
                _ => (0, 1),
            };
            let long = if h[u] >= h[v] { u } else { v };
            let samples: Vec<[f32; 3]> = if h[long] > 0.5 {
                [-0.5f32, 0.5]
                    .iter()
                    .map(|s| {
                        let mut p = at;
                        p[long] += s * h[long];
                        p
                    })
                    .collect()
            } else {
                vec![at]
            };
            let mut sum = [0.0f32; 2];
            for p in &samples {
                let l = self.light_at(surroundings, *p, n);
                sum = [sum[0] + l[0], sum[1] + l[1]];
            }
            let k = samples.len() as f32;
            [sum[0] / k, sum[1] / k]
        })
    }
}

/// Where a ray from `o` along `d` enters the box `min`..`max` (none if it starts inside or misses,
/// [`integra_math::ray::intersect`]), and the normal of the face it enters by: of the axis whose
/// slab it enters last.
fn box_entry(o: [f32; 3], d: [f32; 3], min: [f32; 3], max: [f32; 3]) -> Option<(f32, [f32; 3])> {
    let (enter, _) = integra_math::ray::intersect(min, max, o, d)?;
    if enter <= 0.0 {
        return None;
    }
    let mut axis = 0;
    let mut last = f32::MIN;
    for k in 0..3 {
        if d[k] != 0.0 {
            let t = ((if d[k] > 0.0 { min[k] } else { max[k] }) - o[k]) / d[k];
            if t > last {
                (last, axis) = (t, k);
            }
        }
    }
    let mut n = [0.0; 3];
    n[axis] = -d[axis].signum();
    Some((enter, n))
}

/// Two directions across unit `n`.
fn basis(n: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    let t = neg(perpendicular(n));
    (t, cross(n, t))
}

/// [`SURFACE_RAYS`] directions over the hemisphere round +y, spread as the cosine is (more
/// towards the normal), in its frame: `[across, along the normal, across]`. Hammersley's points
/// (as far out as they come, turned by van der Corput's sequence): of twelve rays against a
/// thousand over four valleys' towns they are off by a sixth less than a golden spiral's, whose
/// turns happen to line up with walls.
fn cosine_rays() -> [[f32; 3]; SURFACE_RAYS] {
    std::array::from_fn(|i| {
        let r = ((i as f32 + 0.5) / SURFACE_RAYS as f32).sqrt();
        let turn = (i as u32).reverse_bits() as f32 / 4_294_967_296.0;
        let (sin, cos) = integra_math::elementary::sin_cos(std::f32::consts::TAU * turn);
        [r * cos, (1.0 - r * r).max(0.0).sqrt(), r * sin]
    })
}

/// A lamp as it lights probes' surfels: where it is, its light (colour × intensity: irradiance at
/// a metre), how far it reaches, and whether it is lit at every hour rather than of an evening
/// ([`Surfel::always`], [`Surfel::lamp`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lamp {
    pub at: [f32; 3],
    pub light: [f32; 3],
    pub radius: f32,
    pub always: bool,
}

/// Irradiance from a light at squared distance `d2` that reaches `radius` (common.wgsl
/// `point_falloff`).
fn falloff(d2: f32, radius: f32) -> f32 {
    let f = d2 / (radius * radius).max(1e-4);
    let window = (1.0 - f * f).clamp(0.0, 1.0);
    window * window / (d2 + 0.25)
}

/// Probes being traced (see the module docs), a step at a time.
pub struct Probing {
    /// The cells to probe, and those to fill from a neighbour, in order.
    cells: Vec<[i32; 3]>,
    fills: Vec<[i32; 3]>,
    next: usize,
    lamps: Vec<Lamp>,
    set: ProbeSet,
    /// What stands between the cells, by the lower of the two (`ProbeWalls`).
    walls: BTreeMap<[i32; 3], [u8; 3]>,
    buried: HashSet<[i32; 3]>,
    surfels: HashMap<([i32; 3], u8, u32), u16>,
    /// Where each surfel is lit: where a ray first met it.
    at: Vec<[f32; 3]>,
}

impl Probing {
    /// Probes at `cells` (each traced), and `fills` (each given a neighbour's light: inside a
    /// solid, under the ground), their surfels lit by `lamps`.
    pub fn new(cells: Vec<[i32; 3]>, fills: Vec<[i32; 3]>, lamps: Vec<Lamp>) -> Probing {
        let buried = fills.iter().copied().collect();
        Probing {
            cells,
            fills,
            next: 0,
            lamps,
            set: ProbeSet::default(),
            walls: BTreeMap::new(),
            buried,
            surfels: HashMap::new(),
            at: Vec::new(),
        }
    }

    /// Trace probes until `tracer` has cast `until` rays; whether all are done.
    pub fn step(&mut self, tracer: &mut Tracer, surroundings: &impl Surroundings, until: u64) -> bool {
        let directions = crate::probe_ray_directions();
        while self.next < self.cells.len() {
            if tracer.rays >= until {
                return false;
            }
            let cell = self.cells[self.next];
            self.next += 1;
            let o = ProbeSet::centre(cell);
            let rays =
                std::array::from_fn(|i| match tracer.trace(surroundings, o, directions[i], PROBE_REACH, false) {
                    None => PROBE_SKY,
                    Some(hit) => self.surfel(tracer, surroundings, add(o, scale(directions[i], hit.t)), &hit),
                });
            self.set.probes.push(Probe { cell, rays });
            self.wall_in(tracer, surroundings, cell);
        }
        true
    }

    /// The walls between the probe of `cell` and the next ones up its axes, and those between it
    /// and a cell to fill down them (nothing is traced from inside a solid).
    fn wall_in(&mut self, tracer: &mut Tracer, surroundings: &impl Surroundings, cell: [i32; 3]) {
        let o = ProbeSet::centre(cell);
        for k in 0..3 {
            let mut way = [0.0; 3];
            way[k] = 1.0;
            if let Some(hit) = tracer.trace(surroundings, o, way, PROBE_SPACING, false) {
                self.walls.entry(cell).or_default()[k] = ProbeWalls::step(hit.t / PROBE_SPACING);
            }
            let mut behind = cell;
            behind[k] -= 1;
            if self.buried.contains(&behind)
                && let Some(hit) = tracer.trace(surroundings, o, neg(way), PROBE_SPACING, false)
            {
                self.walls.entry(behind).or_default()[k] = ProbeWalls::step(1.0 - hit.t / PROBE_SPACING);
            }
        }
    }

    /// The surfel where a ray met `hit` at `at` (made the first time one meets its patch).
    fn surfel(&mut self, tracer: &mut Tracer, surroundings: &impl Surroundings, at: [f32; 3], hit: &Hit) -> u16 {
        let n = hit.normal;
        let a = [n[0].abs(), n[1].abs(), n[2].abs()];
        let axis = if a[0] >= a[1] && a[0] >= a[2] {
            0
        } else if a[1] >= a[2] {
            1
        } else {
            2
        };
        let side = (axis * 2 + usize::from(n[axis] > 0.0)) as u8;
        let key = (at.map(|c| (c / SURFEL).floor() as i32), side, hit.solid.unwrap_or(u32::MAX));
        if let Some(&i) = self.surfels.get(&key) {
            return i;
        }
        let albedo = tracer.albedo(surroundings, hit, at);
        let i = self.lit(tracer, surroundings, add(at, scale(n, LIFT)), n, albedo);
        if i != PROBE_SKY {
            self.surfels.insert(key, i);
        }
        i
    }

    /// A new surfel at `o` (just off its surface) facing `n`, of `albedo`, lit by what of the
    /// sun, the sky and the lamps reaches it there, and showing the tracer's `indoor` share of the
    /// sky as a room's surface (none past the most a set holds).
    fn lit(
        &mut self,
        tracer: &mut Tracer,
        surroundings: &impl Surroundings,
        o: [f32; 3],
        n: [f32; 3],
        albedo: [f32; 3],
    ) -> u16 {
        if self.set.surfels.len() >= PROBE_SKY as usize {
            return PROBE_SKY;
        }
        let bins = crate::probe_sun_bins();
        let mut sun = 0u32;
        let mut open = 0.0f32;
        // Each bin stands for an equal share (2π / bins) of the sky; the cosine-weighted
        // hemisphere is π.
        let share = 2.0 / PROBE_SUN_BINS as f32;
        for (k, b) in bins.iter().enumerate() {
            let facing = dot(n, *b);
            if facing <= 0.0 {
                continue;
            }
            if tracer.trace(surroundings, o, *b, SUN_REACH, true).is_none() {
                sun |= 1 << k;
                open += facing * share;
            }
        }
        let (mut lamp, mut always) = ([0.0f32; 3], [0.0f32; 3]);
        for l in &self.lamps {
            let to = sub(l.at, o);
            let d2 = dot(to, to);
            if d2 >= l.radius * l.radius {
                continue;
            }
            let d = d2.sqrt();
            let dir = scale(to, 1.0 / d.max(1e-4));
            let facing = dot(n, dir);
            if facing <= 0.0 || tracer.trace(surroundings, o, dir, (d - 0.4).max(0.0), true).is_some() {
                continue;
            }
            let e = falloff(d2, l.radius) * facing / std::f32::consts::PI;
            let sum = if l.always { &mut always } else { &mut lamp };
            *sum = add(*sum, scale(l.light, e));
        }
        let fill = if tracer.room_at(surroundings, o, n).is_some() { tracer.indoor } else { 0.0 };
        let i = self.set.surfels.len() as u16;
        self.set.surfels.push(Surfel {
            albedo,
            normal: n,
            open: open.min(1.0),
            sun,
            lamp,
            always,
            probe: Surfel::ALONE,
            fill,
        });
        self.at.push(o);
        i
    }

    /// The probes traced and the walls between them, with each cell to fill given the first of its
    /// neighbours that is a probe (above first, then beside, then below), and each surfel the probe
    /// in front of it (in the cell half a lattice step off it, else a step), whose light it throws
    /// on.
    pub fn finish(mut self) -> ProbeSet {
        let mut index: BTreeMap<[i32; 3], u32> =
            self.set.probes.iter().enumerate().map(|(i, p)| (p.cell, i as u32)).collect();
        const ORDER: [[i32; 3]; 10] = [
            [0, 1, 0],
            [1, 0, 0],
            [-1, 0, 0],
            [0, 0, 1],
            [0, 0, -1],
            [1, 1, 0],
            [-1, 1, 0],
            [0, 1, 1],
            [0, 1, -1],
            [0, -1, 0],
        ];
        for cell in std::mem::take(&mut self.fills) {
            if let Some(&p) = ORDER.iter().find_map(|o| index.get(&[cell[0] + o[0], cell[1] + o[1], cell[2] + o[2]])) {
                self.set.fills.push((cell, p));
            }
        }
        self.set.walls =
            std::mem::take(&mut self.walls).into_iter().map(|(cell, at)| ProbeWalls { cell, at }).collect();
        index.extend(self.set.fills.iter().copied());
        for (s, at) in self.set.surfels.iter_mut().zip(&self.at) {
            let off = |k: f32| ProbeSet::cell_of(add(*at, scale(s.normal, PROBE_SPACING * k)));
            s.probe = [0.5, 1.0].iter().find_map(|&k| index.get(&off(k)).copied()).unwrap_or(Surfel::ALONE);
        }
        self.set
    }

    /// Probes it will hold.
    pub fn planned(&self) -> usize {
        self.cells.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cosine_rays_lean_towards_the_normal() {
        let rays = cosine_rays();
        assert!(rays.iter().all(|r| r[1] > 0.0));
        let mean = rays.iter().map(|r| r[1]).sum::<f32>() / SURFACE_RAYS as f32;
        // A cosine-weighted hemisphere's mean cosine is 2/3.
        assert!((mean - 2.0 / 3.0).abs() < 0.05, "{mean}");
    }

    #[test]
    fn a_ray_enters_a_box_only_ahead_of_it_by_the_face_it_meets() {
        let (lo, hi) = ([2.0, -1.0, -1.0], [3.0, 1.0, 1.0]);
        assert_eq!(box_entry([0.0; 3], [1.0, 0.0, 0.0], lo, hi), Some((2.0, [-1.0, 0.0, 0.0])));
        assert_eq!(box_entry([0.0; 3], [-1.0, 0.0, 0.0], lo, hi), None);
        assert_eq!(box_entry([2.5, 0.0, 0.0], [1.0, 0.0, 0.0], lo, hi), None, "from inside it enters nothing");
        let d = normalize_or([1.0, 0.0, 0.2], UP);
        let (t, n) = box_entry([0.0, 0.0, -0.5], d, lo, hi).expect("it meets the box");
        assert!((t - 2.0 / d[0]).abs() < 1e-5 && n == [-1.0, 0.0, 0.0]);
    }

    /// Flat ground at 0 and nothing on it; one box solid.
    struct Flat;

    impl Surroundings for Flat {
        fn meet(&self, _: u32, _: [f32; 3], _: [f32; 3]) -> Option<(f32, [f32; 3])> {
            None
        }
        fn water(&self, _: f32, _: f32) -> Option<f32> {
            None
        }
        fn albedo(&self, _: f32, _: f32) -> [f32; 3] {
            [0.3; 3]
        }
    }

    #[test]
    fn a_wall_occludes_the_ground_at_its_foot_and_hides_half_the_sky() {
        let wall = Solid { min: [-5.0, 0.0, 0.0], max: [5.0, 4.0, 0.3], albedo: [0.5; 3], exact: false, gone: false };
        let heights = Heights { origin: [-20.0, -20.0], cell: 1.0, nx: 41, nz: 41 };
        let mut tracer = Tracer::new(vec![wall], Vec::new(), Vec::new(), heights, |_, _| 0.0, 0.5);
        let [open_ao, open_sky] = tracer.light_at(&Flat, [0.0, 0.0, -10.0], [0.0, 1.0, 0.0]);
        let [foot_ao, foot_sky] = tracer.light_at(&Flat, [0.0, 0.0, -0.1], [0.0, 1.0, 0.0]);
        assert!(open_ao > 0.99 && open_sky > 0.99, "{open_ao} {open_sky}");
        assert!(foot_ao < open_ao && foot_sky < 0.8, "{foot_ao} {foot_sky}");
        tracer.set_gone(|_| true);
        assert_eq!(
            tracer.light_at(&Flat, [0.0, 0.0, -0.1], [0.0, 1.0, 0.0]),
            [open_ao, open_sky],
            "a gone wall is not met"
        );
    }

    #[test]
    fn a_window_lets_the_sky_and_the_sun_through_its_wall() {
        // A wall facing -z with a window in it; a point behind the wall facing the window.
        let wall = Solid { min: [-5.0, 0.0, 0.0], max: [5.0, 4.0, 0.3], albedo: [0.5; 3], exact: false, gone: false };
        let heights = Heights { origin: [-20.0, -20.0], cell: 1.0, nx: 41, nz: 41 };
        let behind = [0.0, 2.0, 0.6];
        let facing = [0.0, 0.0, -1.0];
        let mut solid = Tracer::new(vec![wall], Vec::new(), Vec::new(), heights, |_, _| 0.0, 0.5);
        let [_, walled] = solid.light_at(&Flat, behind, facing);
        let pane = Pane { solid: 0, min: [-1.0, 1.0, 0.0], max: [1.0, 3.0, 0.3], out: [0.0, 0.0, -1.0] };
        let mut glazed = Tracer::new(vec![wall], vec![pane], Vec::new(), heights, |_, _| 0.0, 0.5);
        let [_, through] = glazed.light_at(&Flat, behind, facing);
        assert!(walled < 0.05 && through > walled + 0.2, "the sky through the window: {walled} → {through}");
        // Straight out through the middle of the window, nothing is met; through the wall
        // beside it, the wall is.
        assert!(glazed.trace(&Flat, behind, facing, 10.0, true).is_none());
        assert!(glazed.trace(&Flat, [3.0, 2.0, 0.6], facing, 10.0, true).is_some());
    }

    /// Probes two metres apart: a wall between the first and the second, a pillar round the
    /// third's place, the ground half a metre over a fourth's.
    #[test]
    fn what_stands_between_two_probes_is_found_and_between_one_and_a_cell_to_fill() {
        let solid = |min, max| Solid { min, max, albedo: [0.5; 3], exact: false, gone: false };
        let wall = solid([0.6, 0.0, -9.0], [0.9, 9.0, 9.0]);
        let pillar = solid([3.5, 0.0, -0.5], [4.5, 9.0, 0.5]);
        let heights = Heights { origin: [-20.0, -20.0], cell: 1.0, nx: 41, nz: 41 };
        let mut tracer = Tracer::new(vec![wall, pillar], Vec::new(), Vec::new(), heights, |_, _| 0.5, 0.5);
        let cells = vec![[0, 1, 0], [1, 1, 0], [3, 1, 0]];
        let mut probing = Probing::new(cells, vec![[2, 1, 0], [0, 0, 0]], Vec::new());
        while !probing.step(&mut tracer, &Flat, u64::MAX) {}
        let walls: Vec<_> = probing.finish().walls.iter().map(|w| (w.cell, w.at)).collect();
        assert_eq!(
            walls,
            [([0, 0, 0], [0, 32, 0]), ([0, 1, 0], [38, 0, 0]), ([1, 1, 0], [95, 0, 0]), ([2, 1, 0], [32, 0, 0])]
        );
    }

    /// Boxes and a rolling ground: of every ray the first thing it meets, as looking at each finds.
    #[test]
    fn a_ray_meets_the_nearest_of_all_the_boxes_the_first_of_those_met_at_once() {
        let mut state = 5u32;
        let mut next = move || {
            state = state.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
            ((state >> 12 ^ state) >> 8) as f32 / 16_777_216.0
        };
        let heights = Heights { origin: [-200.0, -200.0], cell: 100.0, nx: 5, nz: 5 };
        for count in [1, 2, 3, 4, 5, 9, 64, 700] {
            let solids: Vec<Solid> = (0..count)
                .map(|i| {
                    let lo = [0, 1, 2].map(|_| (next() * 40.0 - 20.0).round());
                    let size = [5, 7, 99].map(|flat| if i % flat == 0 { 0.0 } else { next() * next() * 9.0 });
                    let (min, max) = if i % 11 == 10 { ([1.0; 3], [2.0; 3]) } else { (lo, add(lo, size)) };
                    Solid { min, max, albedo: [0.0; 3], exact: false, gone: false }
                })
                .collect();
            let mut tracer = Tracer::new(solids.clone(), Vec::new(), Vec::new(), heights, |_, _| -500.0, 0.5);
            for ray in 0..400 {
                let o = [0, 1, 2].map(|_| (next() * 60.0 - 30.0).round());
                let d = [1, 2, 4].map(|k| if ray / k % 4 == 0 { 0.0 } else { next() * 2.0 - 1.0 });
                let (d, reach) = (normalize_or(d, UP), next() * 60.0);
                let mut nearest: Option<(f32, u32)> = None;
                for (i, s) in solids.iter().enumerate() {
                    if let Some((t, _)) = box_entry(o, d, s.min, s.max)
                        && t < nearest.map_or(reach, |n| n.0)
                    {
                        nearest = Some((t, i as u32));
                    }
                }
                let hit = tracer.trace(&Flat, o, d, reach, false);
                assert_eq!(hit.map(|h| (h.t, h.solid.unwrap())), nearest, "{count} boxes: {o:?} {d:?}");
                assert_eq!(tracer.trace(&Flat, o, d, reach, true).is_some(), nearest.is_some());
            }
        }
    }
}
