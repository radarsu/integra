//! Ground cover: the blades of a recipe's `cover` layers (grass, sedge, dry stalks), generated
//! square by square for drawing. Like [`mesh`] this is presentation, never part of
//! the simulation, but it is deterministic all the same: every 1 m cell of every layer draws from
//! its own seeded stream, so a square gives the same blades however the map is cut into squares,
//! and whenever it is generated again (a client streaming squares in and out around its camera).
//!
//! Where blades grow follows the ground as it is drawn ([`mesh::appearance`]): a layer's density
//! by zone (blended across zone borders), scaled by how much of the ground is turf (so none on
//! rock, soil or sand, fewer under crowns, where leaf litter covers it, and on steep slopes), never
//! under water, coloured from the ground beneath so the blades melt into the turf.

use integra_math::color::{MISSING, hex_linear};
use integra_math::ease::smoothstep;
use integra_math::random::Rng;

use crate::ecology::{Spot, ZoneDensity, cell_stream, cells};
use crate::grid::Frame;
use crate::mesh::{self, Appearance};
use crate::noise::Fractal;
use crate::num::{clamp, clamp01, derive, lerp, min, salt};
use crate::recipe::{CoverLayer, CoverPatches};
use crate::{Land, Props};

/// One blade, ready to draw.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Blade {
    /// Its root, world metres (a little under the ground, so it never floats on a slope).
    pub position: [f32; 3],
    /// Which way it bends over, radians about +Y from +X towards +Z.
    pub facing: f32,
    /// Length and width at the base, metres.
    pub height: f32,
    pub width: f32,
    /// How far it curves over, 0..1.
    pub bend: f32,
    /// Linear RGB at the base and at the tip.
    pub base: [f32; 3],
    pub tip: [f32; 3],
    /// Sky light reaching its base, 0..1.
    pub occlusion: f32,
}

/// Side of the cells each with its own random stream, metres. Squares asked for are made of them.
pub const CELL: f32 = 1.0;

/// A layer ready to generate from.
struct Layer {
    spec: CoverLayer,
    /// Blades per m².
    density: ZoneDensity,
    seed: u64,
    patches: Option<(Fractal, CoverPatches)>,
    tint: Option<([f32; 3], [f32; 2])>,
}

/// A map's cover layers with what they need from the ground, from which squares of blades are
/// generated on demand.
pub struct Cover {
    /// The ground's look at every sample: its colour and occlusion, and how much of it is turf.
    under: Vec<[f32; 4]>,
    grass: Vec<f32>,
    layers: Vec<Layer>,
}

/// Where a tuft may root (or one blade, without tufts).
struct Root {
    x: f32,
    z: f32,
    blades: u32,
    seed: u64,
    /// It is kept where the cover is denser than this, 0..1.
    keep: f32,
    /// The share of its layer's densest that grows here (before it is cut to 0..1).
    here: f32,
}

/// Roots are gone through about this many at a time.
const BATCH: usize = 512;

/// The most a [`Fractal::fbm`] comes to either way: a sum of noise is their mean, and one noise at most the corners'
/// distances from the point by their weights, most in the middle of a cell, where it is 1; and a little for rounding.
const NOISE: f32 = 1.01;

impl Cover {
    /// The cover of `land`, its ground shaped by `props` as [`mesh::ground`] draws it.
    pub fn new(land: &Land, props: Option<&Props>) -> Cover {
        if land.recipe.cover.is_empty() {
            // Nothing to grow: skip working out the ground's look.
            return Cover { under: Vec::new(), grass: Vec::new(), layers: Vec::new() };
        }
        Cover::with_appearance(land, mesh::appearance(land, props))
    }

    /// The cover of `land` over ground that looks like `look` (from [`mesh::appearance`]).
    pub fn with_appearance(land: &Land, look: Appearance) -> Cover {
        let zones = &land.recipe.zones.rules;
        let layers = land
            .recipe
            .cover
            .iter()
            .map(|spec| {
                let density = zones.iter().map(|z| spec.density.get(&z.name).copied().unwrap_or(0.0)).collect();
                let seed = derive(land.seed, salt(&format!("cover {}", spec.name)));
                let patches = spec.patches.clone().map(|p| (Fractal::fbm(derive(seed, 1) as u32, 3), p));
                let tint = spec.tint.as_ref().map(|t| (hex_linear(&t.color).unwrap_or(MISSING), t.amount));
                Layer { spec: spec.clone(), density: ZoneDensity::new(density), seed, patches, tint }
            })
            .collect();
        let under = look.colors.data.iter().zip(&look.occlusion.data).map(|(&[r, g, b], &o)| [r, g, b, o]).collect();
        let grass = look.materials.data.iter().map(|m| m[2]).collect();
        Cover { under, grass, layers }
    }

    /// Whether there is any cover to draw at all.
    pub fn is_empty(&self) -> bool {
        self.layers.iter().all(|l| l.density.most <= 0.0)
    }

    /// Whether `land` grows any cover at all: what [`Cover::is_empty`] says of its cover, without
    /// working out how its ground looks.
    pub fn grows(land: &Land) -> bool {
        let zones = &land.recipe.zones.rules;
        land.recipe.cover.iter().any(|spec| zones.iter().any(|z| spec.density.get(&z.name).is_some_and(|&d| d > 0.0)))
    }

    /// The blades of every layer rooted in the square of `size` cells from `corner` (in whole
    /// cells: x from `corner[0]` to `corner[0] + size`, likewise z), with each layer's density
    /// scaled by `density` (0..1, for weaker machines: a thinner cover is a subset of the full one).
    pub fn blades(&self, land: &Land, corner: [i32; 2], size: u32, density: f32) -> Vec<Blade> {
        let mut out = Vec::new();
        let density = clamp01(density);
        if density <= 0.0 || self.is_empty() {
            return out;
        }
        let cells = cells(land, corner, size as i32, CELL);
        let mut roots = Vec::with_capacity(BATCH + SHEAF);
        for layer in &self.layers {
            let mut strewn = Strewn::new(layer);
            // A cell where the layer cannot grow is not looked at: each draws numbers of its own.
            for &(cell, _) in cells.iter().filter(|(_, over)| layer.density.may_grow(*over)) {
                let (mut rng, count) = cell_stream(layer.seed, cell, strewn.in_a_cell);
                for _ in 0..count {
                    if strewn.count == SHEAF {
                        self.keep(land, layer, &mut strewn, density, &mut roots);
                    }
                    strewn.draw(&mut rng, cell);
                }
                if roots.len() >= BATCH {
                    self.grow(land, layer, density, &mut roots, &mut out);
                }
            }
            self.keep(land, layer, &mut strewn, density, &mut roots);
            self.grow(land, layer, density, &mut roots, &mut out);
        }
        out
    }

    /// The roots of `strewn` that are kept unless the layer's patches thin it there, into `roots`; `strewn` is left empty.
    fn keep(&self, land: &Land, layer: &Layer, strewn: &mut Strewn, density: f32, roots: &mut Vec<Root>) {
        let spec = &layer.spec;
        let frame = land.frame();
        let n = std::mem::take(&mut strewn.count);
        strewn.place(&frame);
        let s = &*strewn;
        // The most the patches make of a place.
        let patch = layer.patches.as_ref().map_or(1.0, |(_, p)| 1.0 + NOISE * 2.0 * p.density.abs());
        for r in 0..n {
            if s.on_map[r] == 0 {
                continue;
            }
            // The share of the layer's densest that grows here is a product of shares: a root is out as soon as those
            // found so far leave too little.
            let out = |here: f32| here <= 0.0 || s.keep[r] >= clamp01(here * patch) * density;
            let spot = Spot::in_cell(&frame, [s.i[r] as usize, s.j[r] as usize], [s.fx[r], s.fz[r]]);
            let mut here = layer.density.at(land, spec.ramp, &spot) / layer.density.most;
            if out(here) {
                continue;
            }
            here *= smoothstep(spec.grass[0], spec.grass[1], spot.read(&self.grass));
            if out(here) {
                continue;
            }
            here *= 1.0 - smoothstep(spec.max_slope * 0.7, spec.max_slope, spot.read(&land.slope.data));
            if out(here) {
                continue;
            }
            if let Some(range) = spec.shore {
                let d = spot.read(&land.hydrology.shore.data);
                if d < range[0] || d > range[1] {
                    continue;
                }
            }
            roots.push(Root { x: s.x[r], z: s.z[r], blades: s.blades[r], seed: s.seed[r], keep: s.keep[r], here });
        }
    }

    /// The tufts of `roots` that are kept, grown into `out`; `roots` is left empty.
    fn grow(&self, land: &Land, layer: &Layer, density: f32, roots: &mut Vec<Root>, out: &mut Vec<Blade>) {
        let spec = &layer.spec;
        let mut sheaf = Sheaf::new();
        let mut taller = Vec::new();
        if let Some((noise, p)) = &layer.patches {
            // The noise of every root at once ([`Fractal::sample_many`]).
            let sample = |roots: &[Root], off: [f32; 2]| {
                let mut xs: Vec<f32> = roots.iter().map(|r| r.x / p.scale + off[0]).collect();
                let mut zs: Vec<f32> = roots.iter().map(|r| r.z / p.scale + off[1]).collect();
                let mut out = vec![0.0; roots.len()];
                noise.sample_many(&mut xs, &mut zs, &mut out);
                out
            };
            let thinned = sample(roots, [0.0, 0.0]);
            for (root, noise) in roots.iter_mut().zip(thinned) {
                root.here *= 1.0 + noise * 2.0 * p.density;
            }
            roots.retain(|r| r.keep < clamp01(r.here) * density);
            taller = sample(roots, [31.7, -12.9]);
            taller.iter_mut().for_each(|noise| *noise *= p.height);
        }
        let leaning = spec.tufts.as_ref().is_some_and(|t| t.radius > 0.0);
        for (n, root) in roots.iter().enumerate() {
            let scale = [1.0 + taller.get(n).copied().unwrap_or(0.0), 0.75 + 0.25 * clamp01(root.here).sqrt()];
            let mut t = Rng { state: root.seed };
            for k in 0..root.blades {
                if sheaf.count == SHEAF {
                    self.lay(land, layer, &mut sheaf, out);
                }
                sheaf.draw(&mut t, [root.x, root.z], scale, leaning && k > 0, layer.tint.is_some());
            }
        }
        self.lay(land, layer, &mut sheaf, out);
        roots.clear();
    }

    /// The blades of `sheaf`, those on dry ground of the map, into `out`; the sheaf is left empty.
    fn lay(&self, land: &Land, layer: &Layer, sheaf: &mut Sheaf, out: &mut Vec<Blade>) {
        let spec = &layer.spec;
        let radius = spec.tufts.as_ref().map_or(0.0, |t| t.radius.max(0.0));
        let frame = land.frame();
        let n = std::mem::take(&mut sheaf.count);
        sheaf.lean(n, radius);
        sheaf.pose(spec, &frame, radius);
        let s = &*sheaf;
        out.reserve(n);
        for b in 0..n {
            if s.on_map[b] == 0 {
                continue;
            }
            let spot = Spot::in_cell(&frame, [s.i[b] as usize, s.j[b] as usize], [s.fx[b], s.fz[b]]);
            // Never under water.
            let ground = spot.height(&land.ground);
            if spot.water(land).is_some_and(|level| level > ground - 0.05) {
                continue;
            }
            let [r, g, blue, occlusion] = spot.blend(spot.corners(&self.under));
            let color = [r, g, blue];
            let (vary, hue) = (s.vary[b], s.hue[b]);
            let shift = [1.0 + 0.6 * hue, 1.0 + 0.25 * hue, 1.0 - 0.5 * hue];
            let base: [f32; 3] = std::array::from_fn(|c| color[c] * spec.base[c] * (1.0 + vary) * shift[c]);
            let mut tip: [f32; 3] = std::array::from_fn(|c| color[c] * spec.tip[c] * (1.0 + vary) * shift[c]);
            if let Some((c, [least, most])) = layer.tint {
                let share = clamp01(least + (most - least) * s.tint[b]);
                tip = std::array::from_fn(|k| lerp(tip[k], c[k] * (1.0 + 0.5 * vary), share));
            }
            out.push(Blade {
                position: [s.x[b], ground - 0.03, s.z[b]],
                facing: s.facing[b],
                height: s.height[b],
                width: s.width[b],
                bend: s.bend[b],
                base,
                tip,
                occlusion,
            });
        }
    }
}

/// Roots and blades worked on at once.
const SHEAF: usize = 64;

/// A number for each blade of a [`Sheaf`].
type Each = [f32; SHEAF];

/// Candidate roots of a layer, strewn at the densest it gets, before anything is asked of the ground under them.
struct Strewn {
    /// How many of them a cell holds on average, and the least and the most blades of a tuft.
    in_a_cell: f32,
    per_tuft: [f32; 2],
    count: usize,
    x: Each,
    z: Each,
    /// As [`Root`]'s.
    keep: Each,
    blades: [u32; SHEAF],
    seed: [u64; SHEAF],
    on_map: [u32; SHEAF],
    i: [u32; SHEAF],
    j: [u32; SHEAF],
    fx: Each,
    fz: Each,
}

impl Strewn {
    fn new(layer: &Layer) -> Strewn {
        let per_tuft = layer.spec.tufts.as_ref().map_or([1.0, 1.0], |t| t.blades.map(|n| n as f32));
        let mean_tuft = (per_tuft[0] + per_tuft[1]) * 0.5;
        let none = [0.0; SHEAF];
        Strewn {
            in_a_cell: layer.density.most * CELL * CELL / mean_tuft,
            per_tuft,
            count: 0,
            x: none,
            z: none,
            keep: none,
            blades: [0; SHEAF],
            seed: [0; SHEAF],
            on_map: [0; SHEAF],
            i: [0; SHEAF],
            j: [0; SHEAF],
            fx: none,
            fz: none,
        }
    }

    /// One more root in cell `[cx, cz]`. Every root draws the same numbers whether kept or not, so neighbours stay put.
    #[inline(always)]
    fn draw(&mut self, rng: &mut Rng, [cx, cz]: [i32; 2]) {
        let r = self.count;
        self.count += 1;
        self.x[r] = (cx as f32 + rng.unit()) * CELL;
        self.z[r] = (cz as f32 + rng.unit()) * CELL;
        self.keep[r] = rng.unit();
        self.blades[r] = rng.range(self.per_tuft[0], self.per_tuft[1] + 0.999).floor() as u32;
        self.seed[r] = rng.next_u64();
    }

    /// In which cell of `frame` each is.
    #[inline(never)]
    fn place(&mut self, frame: &Frame) {
        on_map(frame, &self.x, &self.z, &mut self.on_map);
        cell(&self.x, frame.origin[0], frame.cell, frame.nx, &mut self.i, &mut self.fx);
        cell(&self.z, frame.origin[1], frame.cell, frame.nz, &mut self.j, &mut self.fz);
    }
}

/// Blades on their way from the numbers drawn for them (0..1) to how each stands, a step at a time for all of them.
struct Sheaf {
    count: usize,
    /// Roots of their tufts at first, then their own.
    x: Each,
    z: Each,
    /// What their tuft's patch and its lushness make of their height.
    taller: [Each; 2],
    /// 1 for a blade beside its tuft's root, leaning outwards; 0 for one at it.
    leans: Each,
    /// The angle it stands at from the root, then its cosine and sine.
    angle: Each,
    cos: Each,
    sin: Each,
    /// How far from the root it stands: drawn, then metres.
    away: Each,
    facing: Each,
    height: Each,
    width: Each,
    bend: Each,
    vary: Each,
    hue: Each,
    tint: Each,
    /// 1 for a blade on the map, else 0; the cell it is in and how far into that.
    on_map: [u32; SHEAF],
    i: [u32; SHEAF],
    j: [u32; SHEAF],
    fx: Each,
    fz: Each,
}

impl Sheaf {
    fn new() -> Sheaf {
        let none = [0.0; SHEAF];
        Sheaf {
            count: 0,
            x: none,
            z: none,
            taller: [none; 2],
            leans: none,
            angle: none,
            cos: none,
            sin: none,
            away: none,
            facing: none,
            height: none,
            width: none,
            bend: none,
            vary: none,
            hue: none,
            tint: none,
            on_map: [0; SHEAF],
            i: [0; SHEAF],
            j: [0; SHEAF],
            fx: none,
            fz: none,
        }
    }

    /// One more blade of the tuft at `root`, its numbers drawn from `t`.
    #[inline(always)]
    fn draw(&mut self, t: &mut Rng, root: [f32; 2], taller: [f32; 2], leans: bool, tinted: bool) {
        let b = self.count;
        self.count += 1;
        [self.x[b], self.z[b]] = root;
        [self.taller[0][b], self.taller[1][b]] = taller;
        self.leans[b] = f32::from(u8::from(leans));
        self.angle[b] = t.unit();
        self.away[b] = t.unit();
        self.facing[b] = t.unit();
        self.height[b] = t.unit();
        self.width[b] = t.unit();
        self.bend[b] = t.unit();
        self.vary[b] = t.unit();
        self.hue[b] = t.unit();
        if tinted {
            self.tint[b] = t.unit();
        }
    }

    /// Where the first `n` stand round the roots of their tufts, up to `radius` away.
    #[inline(never)]
    fn lean(&mut self, n: usize, radius: f32) {
        for angle in &mut self.angle {
            *angle *= std::f32::consts::TAU;
        }
        for b in 0..SHEAF {
            self.away[b] = if self.leans[b] == 0.0 { 0.0 } else { radius * self.away[b].sqrt() };
        }
        for b in 0..n {
            (self.cos[b], self.sin[b]) =
                if self.leans[b] == 0.0 { (0.0, 0.0) } else { (self.angle[b].cos(), self.angle[b].sin()) };
        }
    }

    /// How each stands and in which cell of `frame`.
    #[inline(never)]
    fn pose(&mut self, spec: &CoverLayer, frame: &Frame, radius: f32) {
        let range = |[low, high]: [f32; 2], drawn: f32| low + (high - low) * drawn;
        for b in 0..SHEAF {
            self.x[b] += self.cos[b] * self.away[b];
            self.z[b] += self.sin[b] * self.away[b];
        }
        for b in 0..SHEAF {
            let outward = self.angle[b] + (self.facing[b] - 0.5) * 1.2;
            self.facing[b] = if self.leans[b] == 0.0 { self.facing[b] * std::f32::consts::TAU } else { outward };
        }
        for b in 0..SHEAF {
            self.height[b] = (range(spec.height, self.height[b]) * self.taller[0][b] * self.taller[1][b]).max(0.02);
            self.width[b] = range(spec.width, self.width[b]);
        }
        for b in 0..SHEAF {
            let outward = if self.leans[b] == 0.0 { 0.0 } else { self.away[b] / radius };
            self.bend[b] = clamp01(range(spec.bend, self.bend[b]) + 0.25 * outward);
        }
        for drawn in [&mut self.vary, &mut self.hue] {
            for drawn in drawn {
                *drawn = (*drawn - 0.5) * 2.0 * spec.variation;
            }
        }
        on_map(frame, &self.x, &self.z, &mut self.on_map);
        cell(&self.x, frame.origin[0], frame.cell, frame.nx, &mut self.i, &mut self.fx);
        cell(&self.z, frame.origin[1], frame.cell, frame.nz, &mut self.j, &mut self.fz);
    }
}

/// [`Frame::contains`] of each point: 1 for yes, 0 for no.
#[inline(always)]
fn on_map(frame: &Frame, x: &Each, z: &Each, on: &mut [u32; SHEAF]) {
    let [x0, z0, x1, z1] = frame.bounds();
    for b in 0..SHEAF {
        let (x, z) = (x[b], z[b]);
        on[b] = u32::from(x >= x0) & u32::from(x <= x1) & u32::from(z >= z0) & u32::from(z <= z1);
    }
}

/// [`Frame::cell_at`] along one axis of `n` samples `cell` apart from `origin`: the cell each of `at` is in, and how
/// far into it.
#[inline(never)]
fn cell(at: &Each, origin: f32, cell: f32, n: usize, index: &mut [u32; SHEAF], into: &mut Each) {
    // A number this large has no place for a fraction: its last bits are the whole part.
    const WHOLE: f32 = 8_388_608.0;
    let (last_sample, last_cell) = ((n - 1) as f32, (n - 2) as f32);
    for b in 0..SHEAF {
        let g = clamp((at[b] - origin) / cell, 0.0, last_sample);
        let whole = min(g.floor(), last_cell);
        index[b] = (whole + WHOLE).to_bits() - WHOLE.to_bits();
        into[b] = g - whole;
    }
}
