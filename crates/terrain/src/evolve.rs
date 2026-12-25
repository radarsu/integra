//! Landscape evolution: the shaped ground read as **where the crust rises**, and the land grown
//! from it by the processes that make real relief, instead of taken as the heights themselves.
//!
//! Noise gives mountains no drainage: its ridges and hollows lie where the noise put them, so
//! valleys do not join, ridges do not part around them and nothing tells where water would
//! leave. Here the shape is the *uplift* (how fast each place rises, relative to the lowest), and
//! the land starts low and rises at that rate while three processes work on it every step:
//!
//! - **Rivers cut** by the stream power law, `dh/dt = U - K·√A·S`: erosion grows with the area
//!   `A` a place drains and the slope `S` to where its water goes. Solved implicitly down the
//!   drainage order (Braun & Willett 2013, the FastScape method), so steps can be large: a place
//!   is solved after the one its water runs to, from the outlets up.
//! - **Hollows fill**: water is routed over the ground with every pit filled to its spill point
//!   (priority flood, Barnes et al. 2014, with a rise of a hair per sample so every flat drains),
//!   and the ground takes that filled height: sediment settles in closed basins, the flat valley
//!   floors and plains of real land. Water leaves at the outlets only ([`Outlets`]).
//! - **Hillslopes creep**: soil diffuses down every slope (`dh/dt = D·∇²h`), rounding hilltops
//!   and the shoulders of valleys, over the recipe's `diffusion` length.
//!
//! With **strata**, rock is laid in beds of alternating hardness ([`Strata`]): hard beds erode
//! and creep slower, so they stand as ledges, cliff bands, caprocks over mesas and cuestas where
//! the beds dip, the way differential erosion shapes real plateaus and crags.
//!
//! The simulation runs on a grid `coarse` times coarser than the map (it shapes the land's form,
//! not its texture); the result is rescaled to the shape's own relief, drawn back onto the map
//! with Catmull-Rom interpolation, and the shape's detail finer than the simulation's cells is
//! added back on top (`detail`), for droplets, the talus slide and gullies to weather after.
//!
//! Like every stage, it follows the simulation's math (basic float operations and `sqrt`,
//! `min`/`max` as comparisons, a fixed order, one thread), so every target makes the same land.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, VecDeque};
use std::ops::Range;

use integra_math::ease::smoothstep;

use crate::climate::{self, Climate};
use crate::course::Course;
use crate::glacier::{Glaciers, Ice};
use crate::grid::Heightfield;
use crate::noise::Fractal;
use crate::num::{derive, max, min, order_key, salt};
use crate::recipe::{Evolve, Outlets, Strata};

/// Every how many steps pits are filled (and always on the last, so the land drains) and rain is
/// found again.
const FILL_EVERY: u32 = 8;
/// Every how many steps the ice is found again (it changes slowly).
const ICE_EVERY: u32 = 16;

/// Grow the land of `field` (its shaped ground, read as uplift) by landscape evolution, in place.
/// With a `climate`, rain (read from the land as it grows, every [`FILL_EVERY`] steps) weights the
/// area each place drains: rivers cut harder where more rain falls. With a `course` and the spec's
/// `floor`, the course's floor is kept as shaped and the grown land meets it beyond its edge. So is
/// the ground where `kept` says (the play map a backdrop lies round, and the river its water
/// leaves by, laid as shaped): the base level the land round it grows from and drains to.
pub fn evolve(
    field: &mut Heightfield,
    spec: &Evolve,
    climate: Option<&Climate>,
    course: Option<&Course>,
    kept: Option<&dyn Fn(f32, f32) -> bool>,
    seed: u64,
) {
    let frame = field.frame;
    let c = spec.coarse as usize;
    // Enough samples to cover the map, the last row and column past its edge where `c` does not
    // divide it (their ground carried on from the edge).
    let (nx, nz) = ((frame.nx - 1).div_ceil(c) + 1, (frame.nz - 1).div_ceil(c) + 1);
    let dx = frame.cell * c as f32;

    let mut shaped = vec![0.0f32; nx * nz];
    for j in 0..nz {
        for i in 0..nx {
            shaped[j * nx + i] = field.heights.get(min_index(i * c, frame.nx - 1), min_index(j * c, frame.nz - 1));
        }
    }
    let (low, high) = range(&shaped);
    // A course's floor kept (`floor`), and what `kept` says: held at its shaped height through the
    // run, the base level the land beside it drains to, as the course's river (or the map's) carries
    // the water away.
    let floor = spec.floor.and(course);
    let held: Option<Vec<bool>> = (floor.is_some() || kept.is_some()).then(|| {
        (0..nx * nz)
            .map(|k| {
                let (i, j) = (min_index((k % nx) * c, frame.nx - 1), min_index((k / nx) * c, frame.nz - 1));
                let [x, z] = frame.position(i, j);
                floor.is_some_and(|course| course.beyond.get(i, j) <= 0.0) || kept.is_some_and(|kept| kept(x, z))
            })
            .collect()
    });
    let mut sim = Sim::new(nx, nz, dx, spec, &shaped, low, held.as_deref());
    let lattice = sim.drainage.lattice;
    let beds = spec.strata.as_ref().map(|s| Beds::new(s, lattice, dx, frame.origin, seed));
    let mut ice = spec.ice.as_ref().map(|s| (s, Glaciers::new(lattice)));
    let mut before_last = Vec::new();
    let mut grown = vec![0.0f32; nx * nz];
    let mut rain = vec![1.0f32; if climate.is_some() { nx * nz } else { 0 }];
    for step in 0..spec.steps {
        let refresh = step % FILL_EVERY == 0;
        if let Some(c) = climate.filter(|_| refresh) {
            lattice.unframed(&sim.h, &mut grown);
            climate::rain(c, &grown, nx, nz, dx, &mut rain);
            sim.rain = lattice.framed(&rain, 0.0);
        }
        if step + 1 == spec.steps && ice.as_ref().is_some_and(|(s, _)| s.tarns) {
            before_last.clone_from(&sim.h);
        }
        sim.step(
            beds.as_ref(),
            ice.as_mut().map(|(s, g)| (&**s, g)),
            step % ICE_EVERY == 0,
            refresh || step + 1 == spec.steps,
        );
    }
    // Tarns: the hollows the ice scoured since the last filling, left open where it lay.
    if let Some((_, g)) = &ice {
        for (k, &before) in before_last.iter().enumerate() {
            if g.depth[k] > 1.0 {
                sim.h[k] = min(sim.h[k], before);
            }
        }
    }

    // Rescaled to the shape's relief: the uplift sets where the land is high, the processes how.
    // Round held ground the land is what it rose less what wore away, so it meets it.
    lattice.unframed(&sim.h, &mut grown);
    if held.is_none() {
        let (bottom, top) = range(&grown);
        let scale = if top - bottom > 1e-6 { (high - low) / (top - bottom) } else { 0.0 };
        for h in &mut grown {
            *h = low + (*h - bottom) * scale;
        }
    }

    // Back onto the map, with the shape's detail finer than the simulation's cells on top.
    let weights: Vec<[f32; 4]> = (0..c).map(|k| catmull_rom(k as f32 / c as f32)).collect();
    let mut coarse_shape = Stretched::new(&shaped, nx, frame.nx, &weights);
    let mut land = Stretched::new(&grown, nx, frame.nx, &weights);
    let mut keep = vec![0.0f32; frame.nx];
    for (j, row) in field.heights.data.chunks_exact_mut(frame.nx).enumerate() {
        // The course's floor as shaped, the grown land beyond it.
        if let (Some(band), Some(course)) = (spec.floor, course) {
            for (keep, &beyond) in keep.iter_mut().zip(&course.beyond.data[j * frame.nx..]) {
                *keep = 1.0 - smoothstep(0.0, band, beyond);
            }
        }
        lay(row, coarse_shape.around(j / c), land.around(j / c), &weights[j % c], spec.detail, &keep);
    }
}

/// A row of the map's ground, `row`, given way to the grown land's: the four rows of either grid round it weighted
/// `w`, `detail` of what the ground has over the shape's, and `keep` of the ground as it was.
#[inline(never)]
fn lay(row: &mut [f32], shape: [&[f32]; 4], land: [&[f32]; 4], w: &[f32; 4], detail: f32, keep: &[f32]) {
    let n = row.len();
    let (shape, land, keep) = (shape.map(|r| &r[..n]), land.map(|r| &r[..n]), &keep[..n]);
    for i in 0..n {
        let down = |r: &[&[f32]; 4]| 0.0 + w[0] * r[0][i] + w[1] * r[1][i] + w[2] * r[2][i] + w[3] * r[3][i];
        let grown = down(&land) + detail * (row[i] - down(&shape));
        row[i] = grown * (1.0 - keep[i]) + row[i] * keep[i];
    }
}

/// A coarse grid's rows as long as the map's, by Catmull-Rom weights, the four round the row last asked for.
struct Stretched<'a> {
    values: &'a [f32],
    nx: usize,
    weights: &'a [[f32; 4]],
    rows: [Vec<f32>; 4],
    /// The coarse row the second of `rows` is.
    at: Option<usize>,
    /// A coarse row with the samples beyond the border, which are taken as the border's.
    long: Vec<f32>,
}

impl<'a> Stretched<'a> {
    fn new(values: &'a [f32], nx: usize, wide: usize, weights: &'a [[f32; 4]]) -> Stretched<'a> {
        let rows = std::array::from_fn(|_| vec![0.0; wide]);
        Stretched { values, nx, weights, rows, at: None, long: vec![0.0; nx + 3] }
    }

    /// Rows `at - 1` to `at + 2` (those beyond the border taken as the border's); `at` is that of the last time, or
    /// the next.
    fn around(&mut self, at: usize) -> [&[f32]; 4] {
        let last = self.values.len() / self.nx - 1;
        let row = |b: usize| (at + b).saturating_sub(1).min(last);
        match self.at {
            None => (0..4).for_each(|b| self.stretch(b, row(b))),
            Some(before) if before != at => {
                debug_assert_eq!(before + 1, at);
                self.rows.rotate_left(1);
                self.stretch(3, row(3));
            }
            _ => {}
        }
        self.at = Some(at);
        self.rows.each_ref().map(|r| &r[..])
    }

    /// Coarse row `row` into the `b`th of `rows`.
    fn stretch(&mut self, b: usize, row: usize) {
        let from = &self.values[row * self.nx..][..self.nx];
        self.long[0] = from[0];
        self.long[1..=self.nx].copy_from_slice(from);
        self.long[self.nx + 1..].fill(from[self.nx - 1]);
        for (out, four) in self.rows[b].chunks_mut(self.weights.len()).zip(self.long.windows(4)) {
            for (out, w) in out.iter_mut().zip(self.weights) {
                *out = 0.0 + w[0] * four[0] + w[1] * four[1] + w[2] * four[2] + w[3] * four[3];
            }
        }
    }
}

/// The smaller of two indices.
fn min_index(a: usize, b: usize) -> usize {
    if a < b { a } else { b }
}

/// The lowest and highest of `values`.
fn range(values: &[f32]) -> (f32, f32) {
    values.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &v| (min(lo, v), max(hi, v)))
}

/// A grid whose samples all have eight neighbours: the map's rows with a rim of one sample round them. What the rim
/// holds is for whoever works on it to choose, so that no edge needs a case of its own.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Lattice {
    pub(crate) nx: usize,
    pub(crate) nz: usize,
    /// From a sample to the one below it.
    pub(crate) stride: usize,
}

impl Lattice {
    pub(crate) fn new(nx: usize, nz: usize) -> Lattice {
        Lattice { nx, nz, stride: nx + 2 }
    }

    /// Samples in all, the rim's among them.
    pub(crate) fn len(&self) -> usize {
        self.stride * (self.nz + 2)
    }

    /// Where each row of the map lies, from the first.
    pub(crate) fn rows(self) -> impl DoubleEndedIterator<Item = Range<usize>> {
        (1..=self.nz).map(move |j| j * self.stride + 1..j * self.stride + 1 + self.nx)
    }

    /// The map's `values`, row by row, in a rim of `rim`.
    pub(crate) fn framed<T: Copy>(self, values: &[T], rim: T) -> Vec<T> {
        let mut out = vec![rim; self.len()];
        for (row, values) in self.rows().zip(values.chunks_exact(self.nx)) {
            out[row].copy_from_slice(values);
        }
        out
    }

    /// The map's own of `values`, row by row, into `out`.
    pub(crate) fn unframed<T: Copy>(self, values: &[T], out: &mut [T]) {
        for (row, out) in self.rows().zip(out.chunks_exact_mut(self.nx)) {
            out.copy_from_slice(&values[row]);
        }
    }

    /// Set the whole rim to `rim`.
    pub(crate) fn set_rim(self, values: &mut [f32], rim: f32) {
        let last = values.len() - self.stride;
        values[..self.stride].fill(rim);
        values[last..].fill(rim);
        for row in self.rows() {
            values[row.start - 1] = rim;
            values[row.end] = rim;
        }
    }

    /// Set the rim to the map's sample beside each of its own (but for the four corners).
    pub(crate) fn carry_on(self, values: &mut [f32]) {
        let (top, bottom) = (self.stride + 1, self.nz * self.stride + 1);
        values.copy_within(top..top + self.nx, 1);
        values.copy_within(bottom..bottom + self.nx, bottom + self.stride);
        for row in self.rows() {
            values[row.start - 1] = values[row.start];
            values[row.end] = values[row.end - 1];
        }
    }
}

/// The landscape under evolution, with its working space, on a [`Lattice`].
struct Sim {
    /// Metres between samples.
    dx: f32,
    /// Ground height; no end of it on the rim, so nothing drains there.
    h: Vec<f32>,
    /// What a step raises each sample by: -0 (which changes no height, not even a zero's sign) where water leaves the
    /// land.
    lift: Vec<f32>,
    /// All ones where the land may change; 0 where water leaves it (held at its height, never uplifted) and on the rim.
    drains: Vec<u32>,
    /// How many samples water leaves the land at.
    outlets: usize,
    dt: f32,
    erodibility: f32,
    /// `D·dt/dx²` per creep pass, and how many passes a step takes.
    creep: f32,
    creep_passes: u32,
    /// The rise a filled pit's samples take over the one they drain to, so every flat drains.
    epsilon: f32,
    drainage: Drainage,
    /// The area each sample drains, m².
    area: Vec<f32>,
    /// How fast a river cuts at each sample over a step, against the drop to the next.
    rate: Vec<f32>,
    /// Erodibility factor per sample (1: soft; the strata's contrast in hard beds).
    hardness: Vec<f32>,
    /// Rain per sample relative to the mean (1 everywhere without a climate).
    rain: Vec<f32>,
    /// The ground a creep pass makes.
    crept: Vec<f32>,
    flood: Flood,
}

impl Sim {
    fn new(nx: usize, nz: usize, dx: f32, spec: &Evolve, shaped: &[f32], low: f32, held: Option<&[bool]>) -> Sim {
        let n = nx * nz;
        let border = |k: usize| {
            let (i, j) = (k % nx, k / nx);
            i == 0 || j == 0 || i == nx - 1 || j == nz - 1
        };
        let mut outlet = vec![false; n];
        match spec.outlets {
            Outlets::Edges => (0..n).filter(|&k| border(k)).for_each(|k| outlet[k] = true),
            Outlets::Lowest => {
                // The lowest of the border (the first in row order, of equals).
                let lowest = (0..n).filter(|&k| border(k)).fold(None::<usize>, |best, k| match best {
                    Some(b) if shaped[b] <= shaped[k] => Some(b),
                    _ => Some(k),
                });
                outlet[lowest.expect("a map has a border")] = true;
            }
        }
        let uplift: Vec<f32> = shaped.iter().map(|s| s - low).collect();
        let mut h: Vec<f32> = (0..n).map(|k| if outlet[k] { low } else { low + uplift[k] * spec.start }).collect();
        if let Some(held) = held {
            for k in (0..n).filter(|&k| held[k]) {
                outlet[k] = true;
                h[k] = shaped[k];
            }
        }
        let dt = 1.0 / spec.steps as f32;
        let stability = spec.diffusion * spec.diffusion * dt / (dx * dx);
        let creep_passes = (stability / 0.2).floor() as u32 + 1;
        let (_, high) = range(shaped);
        let lift: Vec<f32> = uplift.iter().zip(&outlet).map(|(u, &out)| if out { -0.0 } else { u * dt }).collect();
        let drains: Vec<u32> = outlet.iter().map(|&out| if out { 0 } else { !0 }).collect();
        let lattice = Lattice::new(nx, nz);
        Sim {
            dx,
            h: lattice.framed(&h, f32::INFINITY),
            lift: lattice.framed(&lift, -0.0),
            drains: lattice.framed(&drains, 0),
            outlets: outlet.iter().filter(|&&out| out).count(),
            dt,
            erodibility: spec.erodibility,
            creep: stability / creep_passes as f32,
            creep_passes: if spec.diffusion > 0.0 { creep_passes } else { 0 },
            epsilon: max(1e-4 * dx, 2e-6 * (high - low + 1.0)),
            drainage: Drainage::new(lattice),
            area: vec![0.0; lattice.len()],
            rate: vec![0.0; lattice.len()],
            hardness: vec![1.0; lattice.len()],
            rain: vec![1.0; lattice.len()],
            crept: vec![0.0; lattice.len()],
            flood: Flood::new(lattice),
        }
    }

    /// One step: uplift, creep, routing (pits filled with `fill`), rivers cutting and, with `ice`,
    /// glaciers scouring (the ice found again over the land with `refresh`).
    fn step(&mut self, beds: Option<&Beds>, ice: Option<(&Ice, &mut Glaciers)>, refresh: bool, fill: bool) {
        for (h, lift) in self.h.iter_mut().zip(&self.lift) {
            *h += lift;
        }
        if let Some(beds) = beds {
            beds.hardness(&self.h, &mut self.hardness);
        }
        self.creep();
        self.route(fill);
        self.accumulate();
        self.incise();
        if let Some((spec, glaciers)) = ice {
            if refresh {
                glaciers.settle(spec, &self.h, self.dx, &self.drainage, &self.rain);
            }
            scour(&mut self.h, &self.hardness, &glaciers.depth, &self.drains, spec.scour * self.dt);
        }
    }

    /// Route water down the steepest descent and find the drainage order. Uplift and creep leave
    /// a few pits: with `fill`, every pit is first filled to its spill point (plus a hair per
    /// sample, so every flat drains: sediment settling in a closed basin); without it, a pit is
    /// a lake for the step, the base level of what drains into it (filling every step costs a
    /// priority flood, for the handful of pits a step leaves).
    fn route(&mut self, fill: bool) {
        self.drainage.route(&self.h, &self.drains);
        if fill && self.drainage.roots().len() > self.outlets {
            self.flood.fill(&mut self.h, &self.drains, &self.drainage, self.epsilon);
            self.drainage.route(&self.h, &self.drains);
        }
    }

    /// The area every sample drains, passed down the drainage order.
    fn accumulate(&mut self) {
        let cell = self.dx * self.dx;
        for (a, &r) in self.area.iter_mut().zip(&self.rain) {
            *a = cell * r;
        }
        self.drainage.pass_down(&mut self.area, |a| a);
    }

    /// The stream power law, implicitly, from the outlets up.
    fn incise(&mut self) {
        let way = &self.drainage.way;
        let lengths = [self.dx, std::f32::consts::SQRT_2 * self.dx];
        rates(&mut self.rate, &self.area, &self.hardness, way, [self.erodibility, self.dt], lengths);
        for &k in self.drainage.running() {
            let k = k as usize;
            let f = self.rate[k];
            self.h[k] = (self.h[k] + f * self.h[self.drainage.below(k)]) / (1.0 + f);
        }
    }

    /// Hillslope creep: explicit diffusion, no flow across the border, outlets held.
    fn creep(&mut self) {
        let lattice = self.drainage.lattice;
        for _ in 0..self.creep_passes {
            lattice.carry_on(&mut self.h);
            for row in lattice.rows() {
                let (from, to, h) = (row.start, row.end, &self.h);
                let around = [&h[from - lattice.stride..to], &h[from - 1..to + 1], &h[from + lattice.stride..]];
                creep(&mut self.crept[row.clone()], around, &self.hardness[row.clone()], &self.drains[row], self.creep);
            }
            std::mem::swap(&mut self.h, &mut self.crept);
        }
        lattice.set_rim(&mut self.h, f32::INFINITY);
    }
}

/// A row of the ground after a pass of creep of `rate`: `around` are the row above it, its own from a sample before to
/// one after, and the row below. What does not drain stays.
#[inline(never)]
fn creep(out: &mut [f32], around: [&[f32]; 3], hardness: &[f32], drains: &[u32], rate: f32) {
    let n = out.len();
    let [north, row, south] = around;
    let (north, south, hardness, drains) = (&north[..n], &south[..n], &hardness[..n], &drains[..n]);
    let (west, at, east) = (&row[..n], &row[1..][..n], &row[2..][..n]);
    for i in 0..n {
        let here = at[i];
        let laplacian = (west[i] - here) + (east[i] - here) + (north[i] - here) + (south[i] - here);
        let crept = here + rate * hardness[i] * laplacian;
        out[i] = if drains[i] == 0 { here } else { crept };
    }
}

/// How fast a river cuts at each sample over a step of `dt`, against the drop to the next, which is one of `lengths`
/// away: straight or aslant.
#[inline(never)]
fn rates(
    out: &mut [f32],
    area: &[f32],
    hardness: &[f32],
    way: &[u8],
    [erodibility, dt]: [f32; 2],
    [straight, aslant]: [f32; 2],
) {
    let n = out.len();
    let (area, hardness, way) = (&area[..n], &hardness[..n], &way[..n]);
    for i in 0..n {
        let length = if way[i] >= SLANT { aslant } else { straight };
        out[i] = erodibility * hardness[i] * dt * area[i].sqrt() / length;
    }
}

/// The bed wearing under the ice, in proportion to the ice over it (`depth`), where the land may change.
#[inline(never)]
fn scour(h: &mut [f32], hardness: &[f32], depth: &[f32], drains: &[u32], rate: f32) {
    let n = h.len();
    let (hardness, depth, drains) = (&hardness[..n], &depth[..n], &drains[..n]);
    for i in 0..n {
        let worn = if depth[i] > 0.0 { rate * hardness[i] * depth[i] } else { 0.0 };
        h[i] -= if drains[i] == 0 { 0.0 } else { worn };
    }
}

/// The ways water can run, in the order they are tried: to the left, to the right, up, down, then the slants (up to the
/// left, up to the right, down to the left, down to the right). A way's number is one more than its place here; 0 is
/// none.
const WAYS: [(isize, isize); 8] = [(-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (1, -1), (-1, 1), (1, 1)];
/// The number of the first slant.
const SLANT: u8 = 5;

/// Which way the water of every sample runs, and the order that follows from it.
pub(crate) struct Drainage {
    pub(crate) lattice: Lattice,
    /// The steepest way down from each sample ([`WAYS`]; 0 where there is none, and where water leaves the land).
    way: Vec<u8>,
    /// Which neighbours' water runs to each sample, a bit each, that of the lowest index first.
    donors: Vec<u8>,
    /// The samples, each after the one its water runs to; first the `roots`, whose water runs to none.
    order: Vec<u32>,
    roots: usize,
    /// From a sample to where its water runs, by its way.
    down: [u32; 16],
    /// From a sample to those whose water runs to it, by its donors, one after another.
    up: Vec<[u32; 8]>,
}

impl Drainage {
    fn new(lattice: Lattice) -> Drainage {
        let step = |(di, dj): (isize, isize)| (dj * lattice.stride as isize + di) as u32;
        let mut down = [0; 16];
        for (to, &way) in down[1..].iter_mut().zip(&WAYS) {
            *to = step(way);
        }
        // By their index, from the lowest.
        let around = [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)].map(step);
        let up = (0..256usize)
            .map(|donors| {
                let mut steps = [0; 8];
                for (step, bit) in steps.iter_mut().zip((0..8).filter(|bit| donors >> bit & 1 == 1)) {
                    *step = around[bit];
                }
                steps
            })
            .collect();
        Drainage {
            lattice,
            way: vec![0; lattice.len()],
            donors: vec![0; lattice.len()],
            // Eight more than there are samples: donors are written eight at a time.
            order: vec![0; lattice.nx * lattice.nz + 8],
            roots: 0,
            down,
            up,
        }
    }

    /// Where the water of sample `k` runs (`k` itself for a root).
    #[inline(always)]
    pub(crate) fn below(&self, k: usize) -> usize {
        (k as u32).wrapping_add(self.down[usize::from(self.way[k] & 15)]) as usize
    }

    /// The samples whose water runs nowhere: outlets, and pits left unfilled.
    fn roots(&self) -> &[u32] {
        &self.order[..self.roots]
    }

    /// All the others, each after the one its water runs to.
    fn running(&self) -> &[u32] {
        &self.order[self.roots..self.lattice.nx * self.lattice.nz]
    }

    /// Find the steepest way down from every sample of `h` where `drains` lets it, and the order that follows: roots
    /// first, then breadth first up the tree of what runs to them.
    fn route(&mut self, h: &[f32], drains: &[u32]) {
        let (lattice, stride) = (self.lattice, self.lattice.stride);
        // A row of the map and those round it, each with a sample more at both ends.
        let around = |row: &Range<usize>| {
            let (from, to) = (row.start - 1, row.end + 1);
            [from - stride..to - stride, from..to, from + stride..to + stride]
        };
        for row in lattice.rows() {
            steepest(around(&row).map(|r| &h[r]), &drains[row.clone()], &mut self.way[row]);
        }
        let mut count = 0;
        for row in lattice.rows() {
            donors(around(&row).map(|r| &self.way[r]), &mut self.donors[row.clone()]);
            // Eight samples looked at for roots at once: a way is less than 128, so 127 more sets the highest bit of
            // all but the zeros.
            for (at, eight) in (row.start as u32..).step_by(8).zip(self.way[row].chunks(8)) {
                let mut ways = [1; 8];
                ways[..eight.len()].copy_from_slice(eight);
                let mut none =
                    !(u64::from_le_bytes(ways) + u64::from_le_bytes([127; 8])) & u64::from_le_bytes([128; 8]);
                while none != 0 {
                    self.order[count] = at + none.trailing_zeros() / 8;
                    count += 1;
                    none &= none - 1;
                }
            }
        }
        self.roots = count;
        let mut next = 0;
        while next < count {
            let k = self.order[next];
            next += 1;
            let donors = self.donors[k as usize];
            let to = self.order[count..].first_chunk_mut::<8>().expect("room for eight more");
            for (to, step) in to.iter_mut().zip(&self.up[usize::from(donors)]) {
                *to = k.wrapping_add(*step);
            }
            count += donors.count_ones() as usize;
        }
        debug_assert_eq!(count, lattice.nx * lattice.nz, "every sample drains to an outlet or a pit");
    }

    /// Pass what every sample holds down the land: each, once all that reaches it has, keeps and passes on what
    /// `leaves` makes of it.
    #[inline(always)]
    pub(crate) fn pass_down(&self, values: &mut [f32], leaves: impl Fn(f32) -> f32) {
        for &k in self.running().iter().rev() {
            let k = k as usize;
            let value = leaves(values[k]);
            values[k] = value;
            values[self.below(k)] += value;
        }
        for &k in self.roots() {
            values[k as usize] = leaves(values[k as usize]);
        }
    }
}

/// The steepest way down from each sample of a row (the first of equals in the order of [`WAYS`]), none where `drains`
/// is 0: `around` are the row above it, its own and the one below, each a sample longer at both ends.
#[inline(never)]
fn steepest(around: [&[f32]; 3], drains: &[u32], way: &mut [u8]) {
    let n = way.len();
    let [above, here, below] = around;
    let (north_west, north, north_east) = (&above[..n], &above[1..][..n], &above[2..][..n]);
    let (west, at, east) = (&here[..n], &here[1..][..n], &here[2..][..n]);
    let (south_west, south, south_east) = (&below[..n], &below[1..][..n], &below[2..][..n]);
    let drains = &drains[..n];
    for i in 0..n {
        let h = at[i];
        let aslant = |to: f32| (h - to) / std::f32::consts::SQRT_2;
        let drops = [
            h - west[i],
            h - east[i],
            h - north[i],
            h - south[i],
            aslant(north_west[i]),
            aslant(north_east[i]),
            aslant(south_west[i]),
            aslant(south_east[i]),
        ];
        let (mut most, mut best) = (0.0f32, 0u32);
        for (step, drop) in (1..).zip(drops) {
            best = if drop > most { step } else { best };
            most = if drop > most { drop } else { most };
        }
        way[i] = (best & drains[i]) as u8;
    }
}

/// Which neighbours' water runs to each sample of a row: `around` are the ways of the row above it, its own and the one
/// below, each a sample longer at both ends.
#[inline(never)]
fn donors(around: [&[u8]; 3], out: &mut [u8]) {
    let n = out.len();
    let [above, here, below] = around;
    let (north_west, north, north_east) = (&above[..n], &above[1..][..n], &above[2..][..n]);
    let (west, east) = (&here[..n], &here[2..][..n]);
    let (south_west, south, south_east) = (&below[..n], &below[1..][..n], &below[2..][..n]);
    for i in 0..n {
        // Down to the right, down, down to the left, to the right, to the left, up to the right, up, up to the left.
        out[i] = u8::from(north_west[i] == 8)
            | u8::from(north[i] == 4) << 1
            | u8::from(north_east[i] == 7) << 2
            | u8::from(west[i] == 2) << 3
            | u8::from(east[i] == 1) << 4
            | u8::from(south_west[i] == 6) << 5
            | u8::from(south[i] == 3) << 6
            | u8::from(south_east[i] == 5) << 7;
    }
}

/// Pits filled to their spill point, plus a hair per sample, so the sample that floods another is lower than it: a
/// priority flood (Barnes et al. 2014) over only what may need one, most of it without the queue's sorting.
///
/// What a sample ends at is the least it can be, no lower than it was and a hair over some neighbour, and that does not
/// hang on the order they are looked at in. So whatever already runs down to an outlet a hair or more at a time stays
/// as it is, and is known from the drainage. Of the rest, a sample a hair or more over a neighbour that is done is done
/// too, at once, and has to wait its turn (`waiting`, the lowest first) only if there is lower ground beside it yet to
/// be flooded. And the samples raised are raised from the lowest up, each a hair over the one it is flooded from: they
/// come in the order of their heights by themselves (`raised`).
struct Flood {
    /// 0 where a sample's height is not yet what it ends at; else 1, and 2 once it has been looked round from (or is
    /// to be), as on the rim.
    done: Vec<u8>,
    /// Those not done from the start.
    open: Vec<u32>,
    /// Those done and yet to be looked round from.
    climbed: Vec<u32>,
    /// Those looked round from that had lower ground beside them.
    above: Vec<u32>,
    /// Those that still had when nothing was left to climb, by [`order_key`] of their height, then index.
    waiting: BinaryHeap<Reverse<u64>>,
    raised: VecDeque<u32>,
    stride: usize,
    /// From a sample to its neighbours, by the bit [`Flood::beside`] gives each.
    around: [u32; 32],
}

impl Flood {
    fn new(lattice: Lattice) -> Flood {
        // One more than there are: neighbours are looked at four at a time.
        let mut done = vec![2; lattice.len() + 1];
        lattice.rows().for_each(|row| done[row].fill(1));
        let mut around = [0; 32];
        for (dj, row) in (-1..=1isize).enumerate() {
            for di in 0..3 {
                around[di * 8 + dj] = (row * lattice.stride as isize + di as isize - 1) as u32;
            }
        }
        Flood {
            done,
            open: Vec::new(),
            climbed: Vec::new(),
            above: Vec::new(),
            waiting: BinaryHeap::new(),
            raised: VecDeque::new(),
            stride: lattice.stride,
            around,
        }
    }

    /// Fill the pits of `h`, whose water runs as `drainage` says, `epsilon` a sample; where `drains` is 0 it leaves.
    fn fill(&mut self, h: &mut [f32], drains: &[u32], drainage: &Drainage, epsilon: f32) {
        self.open.clear();
        for &k in drainage.roots() {
            let pit = drains[k as usize] != 0;
            self.done[k as usize] = u8::from(!pit);
            if pit {
                self.open.push(k);
            }
        }
        for &k in drainage.running() {
            let (at, below) = (k as usize, drainage.below(k as usize));
            let done = self.done[below] & u8::from(h[at] >= h[below] + epsilon);
            self.done[at] = done;
            if done == 0 {
                self.open.push(k);
            }
        }
        // From the shore of what is done, then from the lowest up.
        for next in 0..self.open.len() {
            let k = self.open[next];
            for bit in Bits(self.beside(k, 1)) {
                let shore = k.wrapping_add(self.around[bit]);
                self.done[shore as usize] = 2;
                self.climbed.push(shore);
            }
            self.climb(h, epsilon);
        }
        self.wait(h);
        loop {
            // The lower of the first raised and the first waiting.
            let raised = self.raised.front().map(|&k| Self::turn(h, k));
            let waiting = self.waiting.peek().map(|key| key.0);
            let next = match (raised, waiting) {
                (Some(a), Some(b)) if a <= b => self.raised.pop_front(),
                (Some(_), None) => self.raised.pop_front(),
                (_, Some(key)) => {
                    self.waiting.pop();
                    Some(key as u32)
                }
                (None, None) => None,
            };
            let Some(k) = next else { break };
            let level = h[k as usize] + epsilon;
            for bit in Bits(self.beside(k, 0)) {
                let beside = k.wrapping_add(self.around[bit]);
                self.done[beside as usize] = 2;
                if h[beside as usize] >= level {
                    self.climbed.push(beside);
                } else {
                    h[beside as usize] = level;
                    self.raised.push_back(beside);
                }
            }
            self.climb(h, epsilon);
            self.wait(h);
        }
    }

    /// Look round from every sample climbed to, and from those that adds: what is higher beside it is done, and with
    /// lower ground beside it, it waits its turn to flood that.
    #[inline(always)]
    fn climb(&mut self, h: &[f32], epsilon: f32) {
        while let Some(k) = self.climbed.pop() {
            let level = h[k as usize] + epsilon;
            let mut floods = false;
            for bit in Bits(self.beside(k, 0)) {
                let beside = k.wrapping_add(self.around[bit]);
                if h[beside as usize] >= level {
                    self.done[beside as usize] = 2;
                    self.climbed.push(beside);
                } else {
                    floods = true;
                }
            }
            if floods {
                self.above.push(k);
            }
        }
    }

    /// Have those with ground beside them yet to be flooded wait their turn. Most of what was lower has been reached from
    /// another side by now.
    #[inline(always)]
    fn wait(&mut self, h: &[f32]) {
        while let Some(k) = self.above.pop() {
            if self.beside(k, 0) != 0 {
                self.waiting.push(Reverse(Self::turn(h, k)));
            }
        }
    }

    /// When a sample's turn comes: by height, then index.
    #[inline(always)]
    fn turn(h: &[f32], k: u32) -> u64 {
        u64::from(order_key(h[k as usize])) << 32 | u64::from(k)
    }

    /// Which neighbours of sample `k` are at `stage` of being done: for each, the bit whose place in `around` leads to
    /// it.
    #[inline(always)]
    fn beside(&self, k: u32, stage: u8) -> u32 {
        let from = k as usize - self.stride - 1;
        let row = |j: usize| {
            let four = self.done[from + j * self.stride..].first_chunk::<4>().expect("a sample of the map");
            // The highest bit of every byte that is `stage`: none is over 2, so 127 more sets it for all but 0.
            let off = u32::from_le_bytes(*four) ^ u32::from_le_bytes([stage; 4]);
            !(off + 0x7f7f_7f7f) & 0x0080_8080
        };
        (row(0) >> 7 | row(1) >> 6 | row(2) >> 5) & !(1 << 9)
    }
}

/// The places of the bits set, from the lowest.
struct Bits(u32);

impl Iterator for Bits {
    type Item = usize;

    #[inline(always)]
    fn next(&mut self) -> Option<usize> {
        let bit = self.0.trailing_zeros() as usize;
        self.0 &= self.0.wrapping_sub(1);
        (bit < 32).then_some(bit)
    }
}

/// Rock beds of alternating hardness: each bed's height (dipping and warped across the map) at
/// every sample, ready to read against the ground.
struct Beds<'a> {
    spec: &'a Strata,
    /// What to add to a height to find its place in the beds (the dip and the warp).
    offset: Vec<f32>,
}

impl<'a> Beds<'a> {
    fn new(spec: &'a Strata, lattice: Lattice, dx: f32, origin: [f32; 2], seed: u64) -> Beds<'a> {
        let noise = Fractal::fbm(derive(seed, salt("strata")) as u32, 3);
        let mut offset = vec![0.0f32; lattice.len()];
        let (mut xs, mut zs) = (vec![0.0f32; lattice.nx], vec![0.0f32; lattice.nx]);
        for (j, row) in lattice.rows().enumerate() {
            let z = origin[1] + j as f32 * dx;
            let x = |i: usize| origin[0] + i as f32 * dx;
            for (i, (to_x, to_z)) in xs.iter_mut().zip(&mut zs).enumerate() {
                (*to_x, *to_z) = (x(i) / spec.warp[1], z / spec.warp[1]);
            }
            let offset = &mut offset[row];
            noise.sample_many(&mut xs, &mut zs, offset);
            for (i, offset) in offset.iter_mut().enumerate() {
                let warp = spec.warp[0] * *offset;
                *offset = spec.dip[0] * x(i) + spec.dip[1] * z + warp;
            }
        }
        Beds { spec, offset }
    }

    /// Erodibility factor at every sample of `h`: `contrast` in a hard bed, 1 in a soft one,
    /// eased across a tenth of a bed at each contact.
    fn hardness(&self, h: &[f32], out: &mut [f32]) {
        let s = self.spec;
        for ((out, &h), &offset) in out.iter_mut().zip(h).zip(&self.offset) {
            let u = (h + offset) / s.spacing;
            let f = u - u.floor();
            let hard = smoothstep(0.0, 0.05, f) * (1.0 - smoothstep(s.hard, s.hard + 0.1, f));
            *out = 1.0 + hard * (s.contrast - 1.0);
        }
    }
}

/// Catmull-Rom weights of the four samples around a point a share `t` of the way between the
/// middle two.
fn catmull_rom(t: f32) -> [f32; 4] {
    let (t2, t3) = (t * t, t * t * t);
    [0.5 * (-t3 + 2.0 * t2 - t), 0.5 * (3.0 * t3 - 5.0 * t2 + 2.0), 0.5 * (-3.0 * t3 + 4.0 * t2 + t), 0.5 * (t3 - t2)]
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::Land;
    use crate::recipe::Recipe;
    use crate::tests::valley_json;

    fn evolved(evolve: serde_json::Value) -> Recipe {
        let mut v = valley_json();
        v["evolve"] = evolve;
        Recipe::from_value(v).unwrap()
    }

    #[test]
    fn evolved_land_is_the_same_for_a_seed_and_keeps_its_relief() {
        let recipe = evolved(json!({ "coarse": 2, "steps": 60, "outlets": "lowest",
            "strata": { "spacing": 4, "hard": 0.4, "contrast": 0.2, "dip": [0.05, 0], "warp": [2, 30] } }));
        let a = Land::shape(&recipe, 3);
        assert_eq!(a.fingerprint(), Land::shape(&recipe, 3).fingerprint());
        let plain = Recipe::from_value(valley_json()).unwrap();
        assert_ne!(plain.fingerprint(), recipe.fingerprint());
        assert_ne!(a.ground.heights.data, Land::shape(&plain, 3).ground.heights.data);
        let (low, high) = a.ground.range();
        assert!(high - low > 8.0 && high - low < 60.0, "{low}..{high}");
    }

    #[test]
    fn evolved_land_drains_to_its_outlets() {
        // With the shape's finer detail left off and no weathering after it, the land drains:
        // every sample but the outlets has lower ground beside it, so no closed hollow is left.
        let spec: crate::recipe::Evolve =
            serde_json::from_value(json!({ "coarse": 1, "steps": 40, "detail": 0 })).unwrap();
        let recipe = Recipe::from_value(valley_json()).unwrap();
        let frame = crate::grid::Frame::centred(recipe.size, recipe.cell);
        let mut field = crate::shape::shape(&recipe, frame, 5, None);
        super::evolve(&mut field, &spec, None, None, None, 5);
        let h = &field.heights;
        for j in 1..h.nz - 1 {
            for i in 1..h.nx - 1 {
                let k = h.index(i, j);
                assert!(h.neighbours8(k).any(|(n, _)| h.data[n] < h.data[k]), "a pit at ({i}, {j})");
            }
        }
    }

    #[test]
    fn ice_wears_down_the_land_above_the_snow_line() {
        let base = json!({ "coarse": 2, "steps": 64, "outlets": "lowest" });
        let mut iced = base.clone();
        iced["ice"] = json!({ "snowline": 0.3, "scour": 3, "tarns": false });
        let (plain, iced) = (Land::shape(&evolved(base), 4), Land::shape(&evolved(iced.clone()), 4));
        assert_eq!(iced.fingerprint(), Land::shape(&evolved(iced_json()), 4).fingerprint());
        // Rescaled to the same relief, the iced land has more of it low: its high valleys are
        // scoured into troughs, its ridges standing over them.
        let mean = |l: &Land| l.ground.heights.data.iter().sum::<f32>() / l.ground.heights.data.len() as f32;
        let share = |l: &Land| {
            let (low, high) = l.ground.range();
            (mean(l) - low) / (high - low)
        };
        assert!(share(&iced) < share(&plain) - 0.01, "{} vs {}", share(&iced), share(&plain));
    }

    fn iced_json() -> serde_json::Value {
        json!({ "coarse": 2, "steps": 64, "outlets": "lowest", "ice": { "snowline": 0.3, "scour": 3, "tarns": false } })
    }

    #[test]
    fn climate_ice_and_streams_are_checked() {
        for (patch, says) in [
            (json!({ "climate": { "wind": [0, 0] } }), "climate.wind"),
            (json!({ "climate": { "rise": 0 } }), "climate.rise"),
            (json!({ "evolve": { "coarse": 2, "ice": { "snowline": 2 } } }), "evolve.ice.snowline"),
        ] {
            let mut v = valley_json();
            crate::patch(&mut v, &patch);
            let err = Recipe::from_value(v).unwrap_err();
            assert!(err.contains(says), "{err}");
        }
    }

    #[test]
    fn a_coarse_that_does_not_divide_the_map_covers_it() {
        // 5 does not divide the valley's cells: the simulation reaches past the map's far edges.
        let land = Land::shape(&evolved(json!({ "coarse": 5, "steps": 40 })), 3);
        assert!(land.ground.heights.data.iter().all(|h| h.is_finite()));
        let mut v = valley_json();
        v["evolve"] = json!({ "coarse": 0 });
        assert!(Recipe::from_value(v).unwrap_err().contains("evolve.coarse"));
    }
}
