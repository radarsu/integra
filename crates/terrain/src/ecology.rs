//! Ecology: what the ground offers a small plant or a stone at a point, read from the land and
//! its props, so that drawing-only growth ([`crate::details`], [`crate::recipe::Pigment`]) lands
//! where it would have grown instead of where a density says it may.
//!
//! A [`Site`] is everything a rule may ask of a point: moisture, slope, sun exposure, the signed
//! distance to the waterline, the distance to the nearest tree trunk, the shade of crowns over it
//! and the height of the ground. An [`Ecology`] (recipe data) asks for a [`Band`] of any of them,
//! and how well a site suits it is the product of how well each asked band is met.
//!
//! The [`Field`] holds what is costly to ask per point: the crowns' shade and the distance to the
//! nearest tree, each on a coarse grid built once from the map's props (layers with a `canopy`
//! are trees). Like [`crate::mesh`] this is presentation: any float math is fine.

use integra_math::ease::smoothstep;
use integra_math::random::Rng;
use integra_math::vec;

use crate::grid::{Frame, Grid};
use crate::num::{clamp01, derive, hash2, lerp};
use crate::recipe::{Band, Ecology};
use crate::{Land, Props};

/// Side of the field's cells, metres.
pub const FIELD_CELL: f32 = 2.0;
/// The farthest tree distance the field knows, metres: anything farther reads as this.
pub const TREE_REACH: f32 = 30.0;

/// What a point offers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Site {
    /// The land's moisture, 0..1.
    pub moisture: f32,
    /// Rise over run.
    pub slope: f32,
    /// Sun reaching the ground: 0 in full shade or turned away from the sun, 0.5 on open flat
    /// ground, 1 on open ground turned square to it.
    pub sun: f32,
    /// Signed distance to the waterline, metres (positive on land, negative in water).
    pub shore: f32,
    /// Distance to the nearest tree trunk, metres (at most [`TREE_REACH`]).
    pub trees: f32,
    /// Shade of crowns over it, 0 (open sky) to 1 (deep under a crown).
    pub canopy: f32,
    /// Ground height, metres.
    pub height: f32,
    /// The ground's unit normal.
    pub normal: [f32; 3],
}

/// How well `x` meets a band `[from, full, until, to]`: 0 below `from` and above `to`, rising to 1
/// at `full`, 1 up to `until`, falling to 0 at `to` (smoothly). Equal neighbours make a hard edge.
pub fn band(b: Band, x: f32) -> f32 {
    let [a, full, until, d] = b;
    if x < a || x > d {
        return 0.0;
    }
    let rise = if x >= full { 1.0 } else { smoothstep(a, full, x) };
    let fall = if x <= until { 1.0 } else { 1.0 - smoothstep(until, d, x) };
    rise * fall
}

impl Ecology {
    /// How well `site` suits it, 0..1: the product of every band it asks for.
    pub fn suit(&self, site: &Site) -> f32 {
        let mut s = 1.0;
        for (b, x) in [
            (self.moisture, site.moisture),
            (self.slope, site.slope),
            (self.sun, site.sun),
            (self.shore, site.shore),
            (self.trees, site.trees),
            (self.canopy, site.canopy),
            (self.height, site.height),
        ] {
            if let Some(b) = b {
                s *= band(b, x);
                if s <= 0.0 {
                    return 0.0;
                }
            }
        }
        s
    }
}

/// Crowns' shade and distance to the nearest trunk over a whole map, on a coarse grid.
pub struct Field {
    frame: Frame,
    canopy: Grid<f32>,
    trees: Grid<f32>,
}

/// Bilinear sample of a grid on `frame` at a world point (clamped to the grid): how every grid of
/// the land and of the field is read between its samples.
pub(crate) fn bilinear(frame: &Frame, grid: &Grid<f32>, x: f32, z: f32) -> f32 {
    blend(frame, x, z, |i, j| [grid.get(i, j)])[0]
}

/// [`bilinear`] for a grid of vectors (colours, material weights), each part alike.
pub(crate) fn bilinear_n<const N: usize>(frame: &Frame, grid: &Grid<[f32; N]>, x: f32, z: f32) -> [f32; N] {
    blend(frame, x, z, |i, j| grid.get(i, j))
}

/// `value` at the four samples of `frame` around a world point, blended bilinearly.
fn blend<const N: usize>(frame: &Frame, x: f32, z: f32, value: impl Fn(usize, usize) -> [f32; N]) -> [f32; N] {
    let (i, j, fx, fz) = frame.cell_at(x, z);
    let (i1, j1) = ((i + 1).min(frame.nx - 1), (j + 1).min(frame.nz - 1));
    let (a, b, c, d) = (value(i, j), value(i1, j), value(i, j1), value(i1, j1));
    std::array::from_fn(|k| lerp(lerp(a[k], b[k], fx), lerp(c[k], d[k], fx), fz))
}

/// A drawing-only layer's density by zone at a point (`density` per zone index, per m²): blended
/// across zone borders and weighted by the layer's `ramp`.
pub(crate) fn zone_density(land: &Land, density: &[f32], ramp: Option<[f32; 2]>, x: f32, z: f32) -> f32 {
    let frame = land.ground.frame;
    let by_zone = blend(&frame, x, z, |i, j| [density[land.zones.get(i, j) as usize]])[0];
    let (i, j, _, _) = frame.cell_at(x, z);
    by_zone * land.ramp_weight(ramp, land.zones.index(i, j))
}

/// The cells of side `cell` metres that the drawing-only layers ([`crate::cover`],
/// [`crate::details`]) scatter by, `n` on a side from cell `first`, row by row: those that overlap
/// the map.
pub(crate) fn cells(land: &Land, first: [i32; 2], n: i32, cell: f32) -> impl Iterator<Item = [i32; 2]> {
    let [x0, z0, x1, z1] = land.frame().bounds();
    (first[1]..first[1] + n).flat_map(move |cz| (first[0]..first[0] + n).map(move |cx| [cx, cz])).filter(
        move |&[cx, cz]| {
            let (wx, wz) = (cx as f32 * cell, cz as f32 * cell);
            wx + cell > x0 && wz + cell > z0 && wx < x1 && wz < z1
        },
    )
}

/// The seeded stream of cell `[cx, cz]` of a layer seeded `seed`, and how many candidates it
/// holds when `expected` is their mean: every cell draws its own numbers, so a square holds the
/// same things however the map is cut into squares and whenever it is generated again.
pub(crate) fn cell_stream(seed: u64, [cx, cz]: [i32; 2], expected: f32) -> (Rng, u32) {
    let h = hash2(seed as u32 ^ (seed >> 32) as u32, cx, cz);
    let mut rng = Rng { state: derive(seed, h as u64) };
    let count = chance_count(&mut rng, expected);
    (rng, count)
}

/// How many of a mean `expected` come up this time: its whole part, and one more with its
/// fraction's chance (one draw).
pub(crate) fn chance_count(rng: &mut Rng, expected: f32) -> u32 {
    expected.floor() as u32 + u32::from(rng.unit() < expected - expected.floor())
}

impl Field {
    /// The field of `land` with the trees of `props` (none without).
    pub fn new(land: &Land, props: Option<&Props>) -> Field {
        let frame = Frame::centred(land.recipe.size, FIELD_CELL);
        let mut canopy = Grid::new(frame.nx, frame.nz, 0.0f32);
        let mut trees = Grid::new(frame.nx, frame.nz, TREE_REACH);
        for prop in props.map_or(&[][..], |p| &p.items[..]) {
            let layer = &props.expect("items come with their props").layers[prop.layer as usize];
            if layer.canopy <= 0.0 {
                continue;
            }
            let r = layer.canopy * prop.scale;
            let reach = TREE_REACH.max(r * 1.35);
            let (i0, j0) = frame.nearest(prop.x - reach, prop.z - reach);
            let (i1, j1) = frame.nearest(prop.x + reach, prop.z + reach);
            for j in j0..=j1 {
                for i in i0..=i1 {
                    let [x, z] = frame.position(i, j);
                    let d = ((x - prop.x) * (x - prop.x) + (z - prop.z) * (z - prop.z)).sqrt();
                    let k = canopy.index(i, j);
                    if d < trees.data[k] {
                        trees.data[k] = d;
                    }
                    let s = 1.0 - smoothstep(r * 0.35, r * 1.35, d);
                    if s > 0.0 {
                        canopy.data[k] = 1.0 - (1.0 - canopy.data[k]) * (1.0 - s);
                    }
                }
            }
        }
        Field { frame, canopy, trees }
    }

    /// The crowns' shade at a point, 0..1.
    pub fn canopy(&self, x: f32, z: f32) -> f32 {
        bilinear(&self.frame, &self.canopy, x, z)
    }

    /// Distance to the nearest trunk, metres (at most [`TREE_REACH`]).
    pub fn trees(&self, x: f32, z: f32) -> f32 {
        bilinear(&self.frame, &self.trees, x, z)
    }

    /// Everything `land` offers at a point, the hero sun towards `sun` (a unit vector).
    pub fn site(&self, land: &Land, sun: [f32; 3], x: f32, z: f32) -> Site {
        let frame = land.ground.frame;
        let ground = &land.ground;
        let e = frame.cell;
        let (hl, hr) = (ground.height_at(x - e, z), ground.height_at(x + e, z));
        let (hb, hf) = (ground.height_at(x, z - e), ground.height_at(x, z + e));
        let normal = vec::normalize_or([(hl - hr) / (2.0 * e), 1.0, (hb - hf) / (2.0 * e)], vec::UP);
        let canopy = self.canopy(x, z);
        let facing = normal[0] * sun[0] + normal[1] * sun[1] + normal[2] * sun[2];
        let sun = clamp01(0.5 * facing / sun[1].max(0.2)) * (1.0 - canopy);
        Site {
            moisture: bilinear(&frame, &land.moisture, x, z),
            slope: bilinear(&frame, &land.slope, x, z),
            sun,
            shore: bilinear(&frame, &land.hydrology.shore, x, z),
            trees: self.trees(x, z),
            canopy,
            height: ground.height_at(x, z),
            normal,
        }
    }

    /// [`Field::site`] at a sample of the land's own grid, without the sun (0.5: open and flat),
    /// for what is painted before a sun is known (pigments).
    pub fn sample_site(&self, land: &Land, i: usize, j: usize) -> Site {
        let frame = land.ground.frame;
        let [x, z] = frame.position(i, j);
        let n = land.ground.normal(i, j);
        Site {
            moisture: land.moisture.get(i, j),
            slope: land.slope.get(i, j),
            sun: 0.5,
            shore: land.hydrology.shore.get(i, j),
            trees: self.trees(x, z),
            canopy: self.canopy(x, z),
            height: land.ground.heights.get(i, j),
            normal: [n.x, n.y, n.z],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::band;

    #[test]
    fn bands_rise_hold_and_fall() {
        let b = [0.0, 1.0, 2.0, 3.0];
        assert_eq!(band(b, -0.1), 0.0);
        assert_eq!(band(b, 1.5), 1.0);
        assert!(band(b, 0.5) > 0.0 && band(b, 0.5) < 1.0);
        assert!(band(b, 2.5) > 0.0 && band(b, 2.5) < 1.0);
        assert_eq!(band(b, 3.1), 0.0);
        // Hard edges.
        let hard = [1.0, 1.0, 2.0, 2.0];
        assert_eq!(band(hard, 0.99), 0.0);
        assert_eq!(band(hard, 1.0), 1.0);
        assert_eq!(band(hard, 2.0), 1.0);
        assert_eq!(band(hard, 2.01), 0.0);
    }
}
