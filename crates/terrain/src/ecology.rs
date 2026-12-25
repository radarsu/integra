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

use crate::grid::{Frame, Grid, Heightfield};
use crate::num::{clamp01, derive, hash2, lerp};
use crate::recipe::{Band, Ecology};
use crate::{Land, Over, Props};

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

/// A world point on a grid (clamped to it): the cell it is in and how far into that, found once for every value read
/// there.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Spot {
    /// The cell, and how far into it the point is, each 0..1 ([`Frame::cell_at`]).
    pub(crate) i: usize,
    pub(crate) j: usize,
    pub(crate) fx: f32,
    pub(crate) fz: f32,
    /// The index of the cell's first sample, and from it to the one below.
    pub(crate) k: usize,
    nx: usize,
}

impl Spot {
    #[inline]
    pub(crate) fn new(frame: &Frame, x: f32, z: f32) -> Spot {
        let (i, j, fx, fz) = frame.cell_at(x, z);
        Spot::in_cell(frame, [i, j], [fx, fz])
    }

    /// The point `[fx, fz]` into cell `[i, j]`.
    #[inline]
    pub(crate) fn in_cell(frame: &Frame, [i, j]: [usize; 2], [fx, fz]: [f32; 2]) -> Spot {
        Spot { i, j, fx, fz, k: j * frame.nx + i, nx: frame.nx }
    }

    /// `values` at the cell's corners: at its first sample, to the right of it, and the two below those.
    #[inline]
    pub(crate) fn corners<T: Copy>(&self, values: &[T]) -> [T; 4] {
        let ([a, b], [c, d]) = (pair(values, self.k), pair(values, self.k + self.nx));
        [a, b, c, d]
    }

    /// `corners` blended bilinearly.
    #[inline]
    pub(crate) fn blend<const N: usize>(&self, [a, b, c, d]: [[f32; N]; 4]) -> [f32; N] {
        let across = |a: [f32; N], b: [f32; N]| -> [f32; N] { std::array::from_fn(|n| lerp(a[n], b[n], self.fx)) };
        let (top, bottom) = (across(a, b), across(c, d));
        std::array::from_fn(|n| lerp(top[n], bottom[n], self.fz))
    }

    /// `values` at the point, bilinearly.
    #[inline]
    pub(crate) fn read(&self, values: &[f32]) -> f32 {
        self.blend(self.corners(values).map(|v| [v]))[0]
    }

    /// The height of the ground there.
    #[inline]
    pub(crate) fn height(&self, ground: &Heightfield) -> f32 {
        ground.height_in(self.i, self.j, self.fx, self.fz)
    }

    /// The level of the water over it ([`Land::water_at`]).
    #[inline]
    pub(crate) fn water(&self, land: &Land) -> Option<f32> {
        if self.corners(&land.hydrology.lake.data) == [0; 4] { None } else { land.water_in(self.i, self.j) }
    }
}

/// `values` at `k` and after it.
#[inline]
fn pair<T: Copy>(values: &[T], k: usize) -> [T; 2] {
    *values[k..].first_chunk().expect("a cell of the grid")
}

/// Bilinear sample of a grid on `frame` at a world point (clamped to the grid): how every grid of
/// the land and of the field is read between its samples.
pub(crate) fn bilinear(frame: &Frame, grid: &Grid<f32>, x: f32, z: f32) -> f32 {
    Spot::new(frame, x, z).read(&grid.data)
}

/// A drawing-only layer's density by zone, as [`zone_density`] reads it.
pub(crate) struct ZoneDensity {
    /// Per zone index, per m².
    of: Vec<f32>,
    /// The most any zone has.
    pub(crate) most: f32,
    /// The zones that have any, as [`Over::zones`] names them.
    zones: u64,
}

impl ZoneDensity {
    pub(crate) fn new(of: Vec<f32>) -> ZoneDensity {
        let most = of.iter().fold(0.0f32, |a, &b| a.max(b));
        let zones = of.iter().zip(0u8..).filter(|(d, _)| **d > 0.0).fold(0, |all, (_, z)| all | 1 << z.min(Over::REST));
        ZoneDensity { of, most, zones }
    }

    /// Whether the layer can grow at any point of what `over` was asked of.
    pub(crate) fn may_grow(&self, over: Over) -> bool {
        self.zones & over.zones != 0
    }

    /// The density at a point: blended across zone borders and weighted by the layer's `ramp`.
    #[inline]
    pub(crate) fn at(&self, land: &Land, ramp: Option<[f32; 2]>, spot: &Spot) -> f32 {
        let by_zone = spot.blend(spot.corners(&land.zones.data).map(|zone| [self.of[usize::from(zone)]]))[0];
        by_zone * land.ramp_weight(ramp, spot.k)
    }
}

/// The cells of side `cell` metres that the drawing-only layers ([`crate::cover`],
/// [`crate::details`]) scatter by, `n` on a side from cell `first`, row by row: those that overlap
/// the map, and what the land may be over each.
pub(crate) fn cells(land: &Land, first: [i32; 2], n: i32, cell: f32) -> Vec<([i32; 2], Over)> {
    let [x0, z0, x1, z1] = land.frame().bounds();
    let mut out = Vec::new();
    for cz in first[1]..first[1] + n {
        for cx in first[0]..first[0] + n {
            let (wx, wz) = (cx as f32 * cell, cz as f32 * cell);
            if wx + cell > x0 && wz + cell > z0 && wx < x1 && wz < z1 {
                out.push(([cx, cz], land.over([wx, wz, (cx + 1) as f32 * cell, (cz + 1) as f32 * cell])));
            }
        }
    }
    out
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
        // Squared until every tree has been: the root of the least is the least of the roots.
        let mut trees = Grid::new(frame.nx, frame.nz, TREE_REACH * TREE_REACH);
        let xs: Vec<f32> = (0..frame.nx).map(|i| frame.position(i, 0)[0]).collect();
        for prop in props.map_or(&[][..], |p| &p.items[..]) {
            let layer = &props.expect("items come with their props").layers[prop.layer as usize];
            if layer.canopy <= 0.0 {
                continue;
            }
            // The rows of samples within `reach` of the trunk, each with its share of the squared distance.
            let near = |reach: f32| {
                let (i0, j0) = frame.nearest(prop.x - reach, prop.z - reach);
                let (i1, j1) = frame.nearest(prop.x + reach, prop.z + reach);
                (j0..=j1).map(move |j| {
                    let dz = frame.position(0, j)[1] - prop.z;
                    (j * frame.nx + i0..j * frame.nx + i1 + 1, i0..i1 + 1, dz * dz)
                })
            };
            for (row, columns, dz2) in near(TREE_REACH) {
                for (nearest, &x) in trees.data[row].iter_mut().zip(&xs[columns]) {
                    let d2 = (x - prop.x) * (x - prop.x) + dz2;
                    *nearest = if d2 < *nearest { d2 } else { *nearest };
                }
            }
            let r = layer.canopy * prop.scale;
            let rim = r * 1.35;
            // A little past the rim, from which on there is no shade: rounding leaves nothing out.
            let rim2 = rim * rim * 1.0001;
            for (row, columns, dz2) in near(rim) {
                for (shade, &x) in canopy.data[row].iter_mut().zip(&xs[columns]) {
                    let d2 = (x - prop.x) * (x - prop.x) + dz2;
                    if d2 < rim2 {
                        let s = 1.0 - smoothstep(r * 0.35, rim, d2.sqrt());
                        if s > 0.0 {
                            *shade = 1.0 - (1.0 - *shade) * (1.0 - s);
                        }
                    }
                }
            }
        }
        trees.data.iter_mut().for_each(|d| *d = d.sqrt());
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
        let mut site = self.shaded(land, x, z, &Spot::new(&land.ground.frame, x, z));
        self.lit(land, sun, x, z, &mut site);
        site
    }

    /// [`Field::site`] but for the sun and the ground's normal, which [`Field::lit`] adds: all that is read off the
    /// grids at the point itself (`spot`, on the land's).
    pub(crate) fn shaded(&self, land: &Land, x: f32, z: f32, spot: &Spot) -> Site {
        let own = Spot::new(&self.frame, x, z);
        Site {
            moisture: spot.read(&land.moisture.data),
            slope: spot.read(&land.slope.data),
            sun: 0.0,
            shore: spot.read(&land.hydrology.shore.data),
            trees: own.read(&self.trees.data),
            canopy: own.read(&self.canopy.data),
            height: spot.height(&land.ground),
            normal: vec::UP,
        }
    }

    /// The normal of the ground at the point of `site` and how the hero sun towards `sun` falls on it.
    pub(crate) fn lit(&self, land: &Land, sun: [f32; 3], x: f32, z: f32, site: &mut Site) {
        let ground = &land.ground;
        let e = ground.frame.cell;
        let (hl, hr) = (ground.height_at(x - e, z), ground.height_at(x + e, z));
        let (hb, hf) = (ground.height_at(x, z - e), ground.height_at(x, z + e));
        let normal = vec::normalize_or([(hl - hr) / (2.0 * e), 1.0, (hb - hf) / (2.0 * e)], vec::UP);
        let facing = normal[0] * sun[0] + normal[1] * sun[1] + normal[2] * sun[2];
        site.normal = normal;
        site.sun = clamp01(0.5 * facing / sun[1].max(0.2)) * (1.0 - site.canopy);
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
    use integra_math::ease::smoothstep;
    use serde_json::json;

    use super::{FIELD_CELL, Field, TREE_REACH, band};
    use crate::{Frame, Land, Recipe};

    #[test]
    fn every_sample_has_its_nearest_trunk_and_the_shade_of_every_crown() {
        let mut value = crate::tests::valley_json();
        value["scatter"][0]["canopy"] = json!(2.5);
        let land = Land::shape(&Recipe::from_value(value).unwrap(), 3);
        let mut props = land.scatter(&[]);
        assert!(props.items.len() > 20);
        // Crowns of every size: one shades nothing, one farther than the field knows trunks.
        for (prop, k) in props.items.iter_mut().zip(0..) {
            prop.scale *= [1.0, 0.01, 14.0, 3.0][k % 4];
        }
        let field = Field::new(&land, Some(&props));
        let frame = Frame::centred(land.recipe.size, FIELD_CELL);
        for j in 0..frame.nz {
            for i in 0..frame.nx {
                let [x, z] = frame.position(i, j);
                let (mut nearest, mut shade) = (TREE_REACH, 0.0f32);
                for prop in props.items.iter().filter(|p| props.layers[p.layer as usize].canopy > 0.0) {
                    let r = props.layers[prop.layer as usize].canopy * prop.scale;
                    let d = ((x - prop.x) * (x - prop.x) + (z - prop.z) * (z - prop.z)).sqrt();
                    nearest = nearest.min(d);
                    let s = 1.0 - smoothstep(r * 0.35, r * 1.35, d);
                    if s > 0.0 {
                        shade = 1.0 - (1.0 - shade) * (1.0 - s);
                    }
                }
                assert_eq!(field.trees.get(i, j).to_bits(), nearest.to_bits(), "the trunk nearest {x}, {z}");
                assert_eq!(field.canopy.get(i, j).to_bits(), shade.to_bits(), "the shade at {x}, {z}");
            }
        }
    }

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
