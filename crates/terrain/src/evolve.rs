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
use std::collections::BinaryHeap;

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

/// The eight neighbours' offsets `(di, dj)` and distances in cells, in a fixed order.
const NEIGHBOURS: [(isize, isize, f32); 8] = [
    (-1, 0, 1.0),
    (1, 0, 1.0),
    (0, -1, 1.0),
    (0, 1, 1.0),
    (-1, -1, std::f32::consts::SQRT_2),
    (1, -1, std::f32::consts::SQRT_2),
    (-1, 1, std::f32::consts::SQRT_2),
    (1, 1, std::f32::consts::SQRT_2),
];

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
    let beds = spec.strata.as_ref().map(|s| Beds::new(s, nx, nz, dx, frame.origin, seed));
    let mut ice = spec.ice.as_ref().map(|s| (s, Glaciers::new(nx * nz)));
    let mut before_last = Vec::new();
    for step in 0..spec.steps {
        let refresh = step % FILL_EVERY == 0;
        if let Some(c) = climate.filter(|_| refresh) {
            climate::rain(c, &sim.h, nx, nz, dx, &mut sim.rain);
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
    let grown: Vec<f32> = if held.is_some() {
        sim.h.clone()
    } else {
        let (bottom, top) = range(&sim.h);
        let scale = if top - bottom > 1e-6 { (high - low) / (top - bottom) } else { 0.0 };
        sim.h.iter().map(|h| low + (h - bottom) * scale).collect()
    };

    // Back onto the map, with the shape's detail finer than the simulation's cells on top.
    let weights: Vec<[f32; 4]> = (0..c).map(|k| catmull_rom(k as f32 / c as f32)).collect();
    for j in 0..frame.nz {
        let (cj, wj) = (j / c, weights[j % c]);
        for i in 0..frame.nx {
            let (ci, wi) = (i / c, weights[i % c]);
            let index = j * frame.nx + i;
            let coarse_shape = interpolate(&shaped, nx, nz, ci, cj, wi, wj);
            let land = interpolate(&grown, nx, nz, ci, cj, wi, wj);
            let grown = land + spec.detail * (field.heights.data[index] - coarse_shape);
            // The course's floor as shaped, the grown land beyond it.
            let keep = match (spec.floor, course) {
                (Some(band), Some(course)) => 1.0 - smoothstep(0.0, band, course.beyond.data[index]),
                _ => 0.0,
            };
            field.heights.data[index] = grown * (1.0 - keep) + field.heights.data[index] * keep;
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

/// The landscape under evolution, with its working space.
struct Sim {
    nx: usize,
    nz: usize,
    /// Metres between samples.
    dx: f32,
    /// Ground height.
    h: Vec<f32>,
    /// Uplift per unit of time (the whole run is one unit).
    uplift: Vec<f32>,
    /// Where water leaves the land: held at their height, never uplifted.
    outlet: Vec<bool>,
    dt: f32,
    erodibility: f32,
    /// `D·dt/dx²` per creep pass, and how many passes a step takes.
    creep: f32,
    creep_passes: u32,
    /// The rise a filled pit's samples take over the one they drain to, so every flat drains.
    epsilon: f32,
    /// Drainage order (outlets first: every sample after the one its water runs to), each
    /// sample's receiver and the distance to it, and the area it drains, m².
    order: Vec<u32>,
    receiver: Vec<u32>,
    distance: Vec<f32>,
    area: Vec<f32>,
    visited: Vec<bool>,
    /// The samples draining straight into each sample: `donors[donors_start[k]..donors_start[k + 1]]`.
    donors_start: Vec<u32>,
    donors: Vec<u32>,
    cursor: Vec<u32>,
    heap: BinaryHeap<Reverse<(u32, u32)>>,
    /// Erodibility factor per sample (1: soft; the strata's contrast in hard beds).
    hardness: Vec<f32>,
    /// Rain per sample relative to the mean (1 everywhere without a climate).
    rain: Vec<f32>,
    scratch: Vec<f32>,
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
        Sim {
            nx,
            nz,
            dx,
            h,
            uplift,
            outlet,
            dt,
            erodibility: spec.erodibility,
            creep: stability / creep_passes as f32,
            creep_passes: if spec.diffusion > 0.0 { creep_passes } else { 0 },
            epsilon: max(1e-4 * dx, 2e-6 * (high - low + 1.0)),
            order: Vec::with_capacity(n),
            receiver: vec![0; n],
            distance: vec![1.0; n],
            area: vec![0.0; n],
            visited: vec![false; n],
            donors_start: vec![0; n + 1],
            donors: vec![0; n],
            cursor: vec![0; n],
            heap: BinaryHeap::with_capacity(n),
            hardness: vec![1.0; n],
            rain: vec![1.0; n],
            scratch: vec![0.0; n],
        }
    }

    /// One step: uplift, creep, routing (pits filled with `fill`), rivers cutting and, with `ice`,
    /// glaciers scouring (the ice found again over the land with `refresh`).
    fn step(&mut self, beds: Option<&Beds>, ice: Option<(&Ice, &mut Glaciers)>, refresh: bool, fill: bool) {
        for (h, (&u, &out)) in self.h.iter_mut().zip(self.uplift.iter().zip(&self.outlet)) {
            if !out {
                *h += u * self.dt;
            }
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
                let (nx, nz, dx) = (self.nx, self.nz, self.dx);
                glaciers.settle(spec, &self.h, nx, nz, dx, &self.order, &self.receiver, &self.rain);
            }
            self.scour(spec, &glaciers.depth);
        }
    }

    /// The bed wearing under the ice, in proportion to the ice over it.
    fn scour(&mut self, spec: &Ice, depth: &[f32]) {
        let rate = spec.scour * self.dt;
        for k in 0..self.h.len() {
            if !self.outlet[k] && depth[k] > 0.0 {
                self.h[k] -= rate * self.hardness[k] * depth[k];
            }
        }
    }

    /// Route water down the steepest descent and find the drainage order. Uplift and creep leave
    /// a few pits: with `fill`, every pit is first filled to its spill point (plus a hair per
    /// sample, so every flat drains: sediment settling in a closed basin); without it, a pit is
    /// a lake for the step, the base level of what drains into it (filling every step costs a
    /// priority flood over the whole land, for the handful of pits a step leaves).
    fn route(&mut self, fill: bool) {
        if self.descend() > 0 && fill {
            self.flood();
            self.descend();
        }
        self.stack();
    }

    /// Each sample's receiver, the steepest way down from it (itself where there is none), and
    /// how many samples other than outlets have none: the pits.
    fn descend(&mut self) -> usize {
        let (nx, nz) = (self.nx as isize, self.nz as isize);
        let mut pits = 0;
        for k in 0..self.h.len() {
            self.receiver[k] = k as u32;
            if self.outlet[k] {
                continue;
            }
            let (i, j) = ((k % self.nx) as isize, (k / self.nx) as isize);
            let mut best = 0.0f32;
            for &(di, dj, d) in &NEIGHBOURS {
                let (a, b) = (i + di, j + dj);
                if a < 0 || b < 0 || a >= nx || b >= nz {
                    continue;
                }
                let next = (b * nx + a) as usize;
                let drop = (self.h[k] - self.h[next]) / d;
                if drop > best {
                    best = drop;
                    self.receiver[k] = next as u32;
                    self.distance[k] = d * self.dx;
                }
            }
            if self.receiver[k] as usize == k {
                pits += 1;
            }
        }
        pits
    }

    /// Fill every pit to its spill point, plus a hair per sample (a priority flood from the
    /// outlets), so the sample that floods another is lower than it.
    fn flood(&mut self) {
        let (nx, nz) = (self.nx as isize, self.nz as isize);
        self.visited.iter_mut().for_each(|v| *v = false);
        for k in 0..self.h.len() {
            if self.outlet[k] {
                self.visited[k] = true;
                self.heap.push(Reverse((order_key(self.h[k]), k as u32)));
            }
        }
        while let Some(Reverse((_, k))) = self.heap.pop() {
            let k = k as usize;
            let (i, j) = ((k % self.nx) as isize, (k / self.nx) as isize);
            let floor = self.h[k] + self.epsilon;
            for &(di, dj, _) in &NEIGHBOURS {
                let (a, b) = (i + di, j + dj);
                if a < 0 || b < 0 || a >= nx || b >= nz {
                    continue;
                }
                let next = (b * nx + a) as usize;
                if !self.visited[next] {
                    self.visited[next] = true;
                    self.h[next] = max(self.h[next], floor);
                    self.heap.push(Reverse((order_key(self.h[next]), next as u32)));
                }
            }
        }
    }

    /// The drainage order: outlets and pits first, then breadth first up the receivers' tree, so every
    /// sample comes after the one its water runs to.
    fn stack(&mut self) {
        let n = self.h.len();
        self.donors_start.iter_mut().for_each(|s| *s = 0);
        for k in 0..n {
            let r = self.receiver[k] as usize;
            if r != k {
                self.donors_start[r + 1] += 1;
            }
        }
        for k in 0..n {
            self.donors_start[k + 1] += self.donors_start[k];
        }
        self.cursor.copy_from_slice(&self.donors_start[..n]);
        for k in 0..n {
            let r = self.receiver[k] as usize;
            if r != k {
                self.donors[self.cursor[r] as usize] = k as u32;
                self.cursor[r] += 1;
            }
        }
        self.order.clear();
        // Outlets, and pits left unfilled: each the root of what drains to it.
        self.order.extend((0..n as u32).filter(|&k| self.receiver[k as usize] == k));
        let mut next = 0;
        while next < self.order.len() {
            let k = self.order[next] as usize;
            next += 1;
            let (from, to) = (self.donors_start[k] as usize, self.donors_start[k + 1] as usize);
            self.order.extend_from_slice(&self.donors[from..to]);
        }
        debug_assert_eq!(self.order.len(), n, "every sample drains to an outlet or a pit");
    }

    /// The area every sample drains, passed down the drainage order.
    fn accumulate(&mut self) {
        let cell = self.dx * self.dx;
        for (a, &r) in self.area.iter_mut().zip(&self.rain) {
            *a = cell * r;
        }
        for &k in self.order.iter().rev() {
            let r = self.receiver[k as usize] as usize;
            if r != k as usize {
                self.area[r] += self.area[k as usize];
            }
        }
    }

    /// The stream power law, implicitly, from the outlets up.
    fn incise(&mut self) {
        for &k in &self.order {
            let k = k as usize;
            let r = self.receiver[k] as usize;
            if r == k {
                continue;
            }
            let f = self.erodibility * self.hardness[k] * self.dt * self.area[k].sqrt() / self.distance[k];
            self.h[k] = (self.h[k] + f * self.h[r]) / (1.0 + f);
        }
    }

    /// Hillslope creep: explicit diffusion, no flow across the border, outlets held.
    fn creep(&mut self) {
        let (nx, nz) = (self.nx, self.nz);
        for _ in 0..self.creep_passes {
            self.scratch.copy_from_slice(&self.h);
            let h = &self.scratch;
            for j in 0..nz {
                for i in 0..nx {
                    let k = j * nx + i;
                    if self.outlet[k] {
                        continue;
                    }
                    let here = h[k];
                    let west = if i > 0 { h[k - 1] } else { here };
                    let east = if i + 1 < nx { h[k + 1] } else { here };
                    let north = if j > 0 { h[k - nx] } else { here };
                    let south = if j + 1 < nz { h[k + nx] } else { here };
                    let laplacian = (west - here) + (east - here) + (north - here) + (south - here);
                    self.h[k] = here + self.creep * self.hardness[k] * laplacian;
                }
            }
        }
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
    fn new(spec: &'a Strata, nx: usize, nz: usize, dx: f32, origin: [f32; 2], seed: u64) -> Beds<'a> {
        let noise = Fractal::fbm(derive(seed, salt("strata")) as u32, 3);
        let mut offset = vec![0.0f32; nx * nz];
        for j in 0..nz {
            for i in 0..nx {
                let (x, z) = (origin[0] + i as f32 * dx, origin[1] + j as f32 * dx);
                let warp = spec.warp[0] * noise.sample(x / spec.warp[1], z / spec.warp[1]);
                offset[j * nx + i] = spec.dip[0] * x + spec.dip[1] * z + warp;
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

/// The coarse grid `values` at a point past sample `(ci, cj)`, weighted by `wi` across and `wj`
/// down, samples beyond the border taken as the border's.
fn interpolate(values: &[f32], nx: usize, nz: usize, ci: usize, cj: usize, wi: [f32; 4], wj: [f32; 4]) -> f32 {
    let clamp = |v: isize, n: usize| v.clamp(0, n as isize - 1) as usize;
    let mut sum = 0.0f32;
    for (b, &wb) in wj.iter().enumerate() {
        let row = clamp(cj as isize + b as isize - 1, nz) * nx;
        let mut across = 0.0f32;
        for (a, &wa) in wi.iter().enumerate() {
            across += wa * values[row + clamp(ci as isize + a as isize - 1, nx)];
        }
        sum += wb * across;
    }
    sum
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
