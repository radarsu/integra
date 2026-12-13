//! What a world gives the navigation ([`Source`]): its solids and its ground, column by column,
//! and an exact account of what a region is made of, so a tile is built again only when that
//! changed.

use integra_kernel::math::Vec3;
use integra_spatial::Hull;

/// A region of the ground plane, `[min, max]` in metres along x and z (inclusive).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub min: [f32; 2],
    pub max: [f32; 2],
}

impl Area {
    /// Whether `(x, z)` lies in it.
    pub fn contains(&self, x: f32, z: f32) -> bool {
        x >= self.min[0] && x <= self.max[0] && z >= self.min[1] && z <= self.max[1]
    }
}

/// What a run of solid is made of, as far as walking on its top goes.
pub mod surface {
    /// The top of the land itself as generated (a heightfield's slope, walked by a profile's
    /// `slope` rather than its `step`).
    pub const LAND: u8 = 1;
    /// Water's surface (walked on, by whoever walks on water).
    pub const WATER: u8 = 2;
    /// A barrier nobody passes, stands on or holds to (a wall of force): a run of it is a wall to
    /// every profile, its top is no floor, and nobody climbs it, however they climb.
    pub const BARRIER: u8 = 4;
}

/// A square of columns asked about at once ([`Source::ground`]): the global column of its first
/// (along x and z), how many it is across, and how wide a column is. Columns are numbered row by
/// row along x.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Columns {
    pub first: [i32; 2],
    pub width: u32,
    pub cell: f32,
}

impl Columns {
    /// How many columns it holds.
    pub fn len(&self) -> u32 {
        self.width * self.width
    }

    pub fn is_empty(&self) -> bool {
        self.width == 0
    }

    /// The middle of column `c`, metres: `((i + 0.5) * cell, (k + 0.5) * cell)` of its global
    /// column, the same whatever square asks.
    pub fn middle(&self, c: u32) -> (f32, f32) {
        let (u, v) = ((c % self.width) as i32, (c / self.width) as i32);
        let m = |i: i32| (i as f32 + 0.5) * self.cell;
        (m(self.first[0] + u), m(self.first[1] + v))
    }

    /// The area it covers.
    pub fn area(&self) -> Area {
        let lo = [self.first[0] as f32 * self.cell, self.first[1] as f32 * self.cell];
        let across = self.width as f32 * self.cell;
        Area { min: lo, max: [lo[0] + across, lo[1] + across] }
    }
}

/// A run of solid in one upright line: from `bottom` to `top`, metres (`bottom` may be
/// `f32::NEG_INFINITY`: the ground under everything), with what its top is ([`surface`] bits).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Run {
    pub bottom: f32,
    pub top: f32,
    pub surface: u8,
}

/// What a world is made of, as the navigation asks it. A game implements it over its own solids
/// and ground; the navigation never names either.
///
/// Every answer must be a pure function of the world it is asked of (the same to the bit on every
/// target), and [`Source::inputs`] must change whenever anything [`Source::solids`] or
/// [`Source::ground`] answers within a region does: a tile is reused for as long as the words of
/// its region are the same.
pub trait Source {
    /// A number that is the same only for the same world geometry everywhere (the world's stamps,
    /// hashed): tiles found for one epoch are handed out again under it without asking
    /// [`Source::inputs`]. Two worlds whose geometry differs anywhere never share an epoch.
    fn epoch(&self) -> u64;
    /// Everything in `area` that its floors depend on, as words appended to `out`: the solids'
    /// planes, the ground's own key, the map's fingerprint. Equal words, equal floors.
    fn inputs(&self, area: Area, out: &mut Vec<u64>);
    /// Every solid whose box reaches over `area` (at any height), in a fixed order.
    fn solids(&self, area: Area, out: &mut Vec<Hull>);
    /// The ground's solid runs in the upright line through the middle of every column of
    /// `columns` (none over the void), each with the column it is in, columns in order. Solids from
    /// [`Source::solids`] are not repeated here; what is solid but is no hull (a trunk, matter, a
    /// lake's surface) is. A column's runs depend on what stands on its line alone, whatever
    /// other columns are asked with it.
    fn ground(&self, columns: &Columns, out: &mut Vec<(u32, Run)>);
}

/// A [`Source`] made of plain lists, for tests and tools: hulls over an optional flat or sloped
/// ground (`height(x, z)`, its top [`surface::LAND`]).
pub struct Plain<F: Fn(f32, f32) -> Option<f32>> {
    pub hulls: Vec<Hull>,
    pub height: F,
    /// Changes whenever `hulls` or `height` do (a test bumps it).
    pub epoch: u64,
}

impl<F: Fn(f32, f32) -> Option<f32>> Source for Plain<F> {
    fn epoch(&self) -> u64 {
        self.epoch
    }

    fn inputs(&self, area: Area, out: &mut Vec<u64>) {
        let mut hulls = Vec::new();
        self.solids(area, &mut hulls);
        for h in &hulls {
            hull_words(h, out);
        }
        // The ground of a plain source is a function fixed for its lifetime, sampled at the
        // area's corners and middle to tell two of them apart.
        let (cx, cz) = ((area.min[0] + area.max[0]) * 0.5, (area.min[1] + area.max[1]) * 0.5);
        for (x, z) in [(area.min[0], area.min[1]), (area.max[0], area.max[1]), (cx, cz)] {
            out.push((self.height)(x, z).map_or(u64::MAX, |h| u64::from(h.to_bits())));
        }
    }

    fn solids(&self, area: Area, out: &mut Vec<Hull>) {
        out.extend(self.hulls.iter().filter(|h| {
            h.bounds.max.x >= area.min[0]
                && h.bounds.min.x <= area.max[0]
                && h.bounds.max.z >= area.min[1]
                && h.bounds.min.z <= area.max[1]
        }));
    }

    fn ground(&self, columns: &Columns, out: &mut Vec<(u32, Run)>) {
        for c in 0..columns.len() {
            let (x, z) = columns.middle(c);
            if let Some(top) = (self.height)(x, z) {
                out.push((c, Run { bottom: f32::NEG_INFINITY, top, surface: surface::LAND }));
            }
        }
    }
}

/// A hull to the bit, as words: its box and every plane cutting it.
pub fn hull_words(hull: &Hull, out: &mut Vec<u64>) {
    let v = |v: Vec3| (u64::from(v.x.to_bits()) << 32 | u64::from(v.y.to_bits()), u64::from(v.z.to_bits()));
    let (a, b) = v(hull.bounds.min);
    let (c, d) = v(hull.bounds.max);
    out.extend([a, b, c, d, hull.cuts().len() as u64]);
    for cut in hull.cuts() {
        let (n0, n1) = v(cut.normal);
        out.extend([n0, n1 << 32 | u64::from(cut.offset.to_bits())]);
    }
}
