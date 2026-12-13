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

use crate::ecology::{bilinear, bilinear_n, cell_stream, cells, zone_density};
use crate::grid::Grid;
use crate::mesh::{self, Appearance};
use crate::noise::Fractal;
use crate::num::{clamp01, derive, lerp, salt};
use crate::recipe::CoverLayer;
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
    /// Density per zone index (blades per m²).
    density: Vec<f32>,
    /// The most any zone has.
    most: f32,
    seed: u64,
    patches: Option<Fractal>,
    tint: Option<[f32; 3]>,
}

/// A map's cover layers with what they need from the ground, from which squares of blades are
/// generated on demand.
pub struct Cover {
    look: Appearance,
    layers: Vec<Layer>,
}

impl Cover {
    /// The cover of `land`, its ground shaped by `props` as [`mesh::ground`] draws it.
    pub fn new(land: &Land, props: Option<&Props>) -> Cover {
        if land.recipe.cover.is_empty() {
            // Nothing to grow: skip working out the ground's look.
            let (nx, nz) = (1, 1);
            let look = Appearance {
                colors: Grid::new(nx, nz, [0.0; 3]),
                materials: Grid::new(nx, nz, [0.0; 4]),
                occlusion: Grid::new(nx, nz, 1.0),
            };
            return Cover { look, layers: Vec::new() };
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
                let density: Vec<f32> =
                    zones.iter().map(|z| spec.density.get(&z.name).copied().unwrap_or(0.0)).collect();
                let most = density.iter().fold(0.0f32, |a, &b| a.max(b));
                let seed = derive(land.seed, salt(&format!("cover {}", spec.name)));
                let patches = spec.patches.as_ref().map(|_| Fractal::fbm(derive(seed, 1) as u32, 3));
                let tint = spec.tint.as_ref().map(|t| hex_linear(&t.color).unwrap_or(MISSING));
                Layer { spec: spec.clone(), density, most, seed, patches, tint }
            })
            .collect();
        Cover { look, layers }
    }

    /// Whether there is any cover to draw at all.
    pub fn is_empty(&self) -> bool {
        self.layers.iter().all(|l| l.most <= 0.0)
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
        if density <= 0.0 {
            return out;
        }
        for layer in &self.layers {
            if layer.most <= 0.0 {
                continue;
            }
            for cell in cells(land, corner, size as i32, CELL) {
                self.cell(land, layer, cell, density, &mut out);
            }
        }
        out
    }

    /// One cell of one layer.
    fn cell(&self, land: &Land, layer: &Layer, [cx, cz]: [i32; 2], density: f32, out: &mut Vec<Blade>) {
        let spec = &layer.spec;
        let (per_tuft, radius) = match &spec.tufts {
            Some(t) => ([t.blades[0] as f32, t.blades[1] as f32], t.radius.max(0.0)),
            None => ([1.0, 1.0], 0.0),
        };
        // Candidate roots at the densest the layer gets, each kept by how dense it is here.
        let mean_tuft = (per_tuft[0] + per_tuft[1]) * 0.5;
        let (mut rng, count) = cell_stream(layer.seed, [cx, cz], layer.most * CELL * CELL / mean_tuft);
        let frame = land.frame();
        for _ in 0..count {
            let x = (cx as f32 + rng.unit()) * CELL;
            let z = (cz as f32 + rng.unit()) * CELL;
            let keep = rng.unit();
            let blades = rng.range(per_tuft[0], per_tuft[1] + 0.999).floor() as u32;
            // Every root draws the same numbers whether kept or not, so neighbours stay put.
            let tuft_seed = rng.next_u64();
            if !frame.contains(x, z) {
                continue;
            }
            let here = self.density_at(land, layer, x, z);
            if keep >= here * density {
                continue;
            }
            let mut t = Rng { state: tuft_seed };
            let lush = here.sqrt();
            let patch = layer
                .patches
                .as_ref()
                .zip(spec.patches.as_ref())
                .map_or(0.0, |(noise, p)| noise.sample(x / p.scale + 31.7, z / p.scale - 12.9) * p.height);
            for k in 0..blades {
                // Around the tuft's root, leaning outwards.
                let (bx, bz, out_dir) = if radius > 0.0 && k > 0 {
                    let angle = t.unit() * std::f32::consts::TAU;
                    let r = radius * t.unit().sqrt();
                    (x + angle.cos() * r, z + angle.sin() * r, Some((angle, r / radius)))
                } else {
                    let _ = (t.unit(), t.unit());
                    (x, z, None)
                };
                let facing = match out_dir {
                    Some((angle, _)) => angle + (t.unit() - 0.5) * 1.2,
                    None => t.unit() * std::f32::consts::TAU,
                };
                let outward = out_dir.map_or(0.0, |(_, r)| r);
                let height = t.range(spec.height[0], spec.height[1]) * (1.0 + patch) * (0.75 + 0.25 * lush);
                let width = t.range(spec.width[0], spec.width[1]);
                let bend = clamp01(t.range(spec.bend[0], spec.bend[1]) + 0.25 * outward);
                let vary = (t.unit() - 0.5) * 2.0 * spec.variation;
                let hue = (t.unit() - 0.5) * 2.0 * spec.variation;
                let tint_share =
                    layer.tint.zip(spec.tint.as_ref()).map(|(c, tint)| (c, t.range(tint.amount[0], tint.amount[1])));
                if !frame.contains(bx, bz) {
                    continue;
                }
                // Never under water.
                let ground = land.ground.height_at(bx, bz);
                if land.water_at(bx, bz).is_some_and(|level| level > ground - 0.05) {
                    continue;
                }
                let color = bilinear_n(&frame, &self.look.colors, bx, bz);
                let shift = [1.0 + 0.6 * hue, 1.0 + 0.25 * hue, 1.0 - 0.5 * hue];
                let base: [f32; 3] = std::array::from_fn(|c| color[c] * spec.base[c] * (1.0 + vary) * shift[c]);
                let mut tip: [f32; 3] = std::array::from_fn(|c| color[c] * spec.tip[c] * (1.0 + vary) * shift[c]);
                if let Some((c, share)) = tint_share {
                    tip = std::array::from_fn(|k| lerp(tip[k], c[k] * (1.0 + 0.5 * vary), clamp01(share)));
                }
                out.push(Blade {
                    position: [bx, ground - 0.03, bz],
                    facing,
                    height: height.max(0.02),
                    width,
                    bend,
                    base,
                    tip,
                    occlusion: bilinear(&frame, &self.look.occlusion, bx, bz),
                });
            }
        }
    }

    /// The share of a layer's densest that grows at a point, 0..1.
    fn density_at(&self, land: &Land, layer: &Layer, x: f32, z: f32) -> f32 {
        let spec = &layer.spec;
        let by_zone = zone_density(land, &layer.density, spec.ramp, x, z);
        if by_zone <= 0.0 {
            return 0.0;
        }
        let frame = land.frame();
        let grass = bilinear_n(&frame, &self.look.materials, x, z)[2];
        let turf = smoothstep(spec.grass[0], spec.grass[1], grass);
        let slope = bilinear(&frame, &land.slope, x, z);
        let flat = 1.0 - smoothstep(spec.max_slope * 0.7, spec.max_slope, slope);
        let shore = match spec.shore {
            Some(range) => {
                let d = bilinear(&frame, &land.hydrology.shore, x, z);
                if d < range[0] || d > range[1] { 0.0 } else { 1.0 }
            }
            None => 1.0,
        };
        let patch = layer
            .patches
            .as_ref()
            .zip(spec.patches.as_ref())
            .map_or(1.0, |(noise, p)| 1.0 + noise.sample(x / p.scale, z / p.scale) * 2.0 * p.density);
        clamp01(by_zone / layer.most * turf * flat * shore * patch)
    }
}
