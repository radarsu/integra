//! The matter a world starts with, regenerated, never stored: the land's ground as voxels (its
//! zone's material on top, `deep` under it, bedrock from `depth` under the surface down) and the
//! level's stamps over it. A world's edits are bricks that differ from this.

use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

use integra_kernel::math::Vec3;
use integra_math::hash::Fnv64;
use integra_terrain::{Grid, Heightfield, Land};

use crate::config::Config;
use crate::shape::Shape;
use crate::tops::Tops;
use crate::{BEDROCK, BRICK, BRICK_VOXELS, Bricks, FULL, Occupancy, PAGE, index, occupancy, quantize, voxel};

/// What a column of untouched ground is: its surface, where bedrock begins, its materials.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BaseColumn {
    /// The land's surface over the column's middle.
    pub height: f32,
    /// Bedrock's top: `height - depth`.
    pub bedrock: f32,
    /// Where the top material gives way to `deep`.
    pub soil: f32,
    pub top: u8,
    pub deep: u8,
}

/// The voxel range a world's matter is kept in, `[min, max)` on each axis (x, y, z voxels).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Extent {
    pub min: [i32; 3],
    pub max: [i32; 3],
}

impl Extent {
    pub fn contains(&self, v: [i32; 3]) -> bool {
        (0..3).all(|a| v[a] >= self.min[a] && v[a] < self.max[a])
    }

    /// Whether any voxel of brick `c` is in it.
    fn meets(&self, c: [i32; 3]) -> bool {
        (0..3).all(|a| c[a] >= self.min[a].div_euclid(BRICK) && c[a] <= (self.max[a] - 1).div_euclid(BRICK))
    }
}

/// See the module docs.
pub struct Base {
    pub config: Config,
    ground: Heightfield,
    /// The land's zone at every heightfield sample.
    zones: Grid<u8>,
    /// The bricks the stamps changed (as the world starts), by brick column, ascending by column.
    stamped_columns: Vec<Stamped>,
    /// Where each brick column of the extent is in `stamped_columns`, plus one (0: no stamp
    /// changed it), row by row ([`Columns`]): what every query asks first, a read.
    stamped_at: Vec<u32>,
    pub extent: Extent,
    fingerprint: u64,
    /// The brick columns of the extent.
    columns: Columns,
    /// The pages of brick columns of the extent ([`crate::PAGE`]).
    pages: Columns,
    /// [`Base::ground_ceiling`] of every brick column of the extent, row by row.
    ceilings: Vec<f32>,
    /// What tops every voxel column of each brick column of the extent as the world starts (the
    /// land and the stamps), row by row, each made when first asked for ([`crate::tops`]).
    tops: Vec<OnceLock<Box<Tops>>>,
}

/// The stamped bricks of one brick column.
struct Stamped {
    at: [i32; 2],
    /// `(by, voxels)` ascending.
    bricks: Bricks,
    /// Each brick's [`Occupancy`], in the same order.
    occupied: Vec<Occupancy>,
}

/// The brick columns an extent covers: `width` by `depth` of them from `at`, numbered row by row.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Columns {
    at: [i32; 2],
    width: i32,
    depth: i32,
}

impl Columns {
    /// The brick columns holding voxel columns `min..max` (each `[x, z]`).
    pub(crate) fn over(min: [i32; 2], max: [i32; 2], per: i32) -> Columns {
        let at = [min[0].div_euclid(per), min[1].div_euclid(per)];
        let last = [(max[0] - 1).div_euclid(per), (max[1] - 1).div_euclid(per)];
        Columns { at, width: (last[0] - at[0] + 1).max(0), depth: (last[1] - at[1] + 1).max(0) }
    }

    /// The groups of `per` by `per` of these columns that hold them (pages of brick columns).
    fn grouped(&self, per: i32) -> Columns {
        Columns::over(self.at, [self.at[0] + self.width, self.at[1] + self.depth], per)
    }

    pub(crate) fn len(&self) -> usize {
        (self.width * self.depth) as usize
    }

    /// The number of column `(x, z)`, if it is one of them.
    #[inline]
    pub(crate) fn cell(&self, x: i32, z: i32) -> Option<usize> {
        let (dx, dz) = (x.wrapping_sub(self.at[0]), z.wrapping_sub(self.at[1]));
        ((dx as u32) < self.width as u32 && (dz as u32) < self.depth as u32).then(|| (dz * self.width + dx) as usize)
    }

    /// Every column, in the order they are numbered.
    fn all(self) -> impl Iterator<Item = (i32, i32)> {
        (0..self.depth).flat_map(move |dz| (0..self.width).map(move |dx| (self.at[0] + dx, self.at[1] + dz)))
    }
}

impl std::fmt::Debug for Base {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Base")
            .field("voxel", &self.config.voxel)
            .field("extent", &self.extent)
            .field("stamped", &self.stamped_columns.iter().map(|c| c.bricks.len()).sum::<usize>())
            .finish()
    }
}

impl Base {
    /// The matter of `land` under `config`.
    pub fn new(config: Config, land: &Land) -> Base {
        let s = config.voxel;
        let [x0, z0, x1, z1] = land.frame().bounds();
        let (low, high) = land.ground.range();
        let mut top = high;
        for stamp in config.stamps.iter().filter(|s| s.material.is_some()) {
            top = if stamp.shape.bounds().max.y > top { stamp.shape.bounds().max.y } else { top };
        }
        // Room above everything for heaps and walls the rules raise.
        let headroom = 8.0;
        let extent = Extent {
            min: [floor(x0 / s), floor((low - config.depth) / s) - 1, floor(z0 / s)],
            max: [floor(x1 / s) + 1, floor((top + headroom) / s) + 1, floor(z1 / s) + 1],
        };
        let mut fp = Fnv64::default();
        fp.write_u64(config.fingerprint());
        fp.write_u64(land.fingerprint());
        let mut base = Base {
            config,
            ground: land.ground.clone(),
            zones: land.zones.clone(),
            stamped_columns: Vec::new(),
            stamped_at: Vec::new(),
            extent,
            fingerprint: fp.finish(),
            columns: Columns::default(),
            pages: Columns::default(),
            ceilings: Vec::new(),
            tops: Vec::new(),
        };
        let columns = Columns::over([extent.min[0], extent.min[2]], [extent.max[0], extent.max[2]], BRICK);
        base.columns = columns;
        base.pages = columns.grouped(PAGE);
        base.ceilings = columns.all().map(|(bx, bz)| base.ceiling_of(bx, bz)).collect();
        base.stamp();
        base.tops = columns.all().map(|_| OnceLock::new()).collect();
        base
    }

    /// A hash of everything this matter is generated from.
    pub fn fingerprint(&self) -> u64 {
        self.fingerprint
    }

    pub fn voxel_size(&self) -> f32 {
        self.config.voxel
    }

    /// The land's heightfield this matter was made from.
    pub fn ground(&self) -> &Heightfield {
        &self.ground
    }

    /// The untouched column whose middle is over voxel column `(i, k)`.
    pub fn column(&self, i: i32, k: i32) -> BaseColumn {
        let s = self.config.voxel;
        let (x, z) = ((i as f32 + 0.5) * s, (k as f32 + 0.5) * s);
        let height = self.height(i, k);
        let (si, sj) = self.ground.frame.nearest(x, z);
        let zone = self.zones.get(si, sj) as usize;
        let top = self.config.zones.get(zone).copied().unwrap_or(self.config.default);
        BaseColumn {
            height,
            bedrock: height - self.config.depth,
            soil: height - self.config.soil_depth,
            top,
            deep: self.config.deep,
        }
    }

    /// The land's surface over the middle of voxel column `(i, k)` ([`BaseColumn::height`]).
    #[inline]
    pub fn height(&self, i: i32, k: i32) -> f32 {
        let s = self.config.voxel;
        self.ground.height_at((i as f32 + 0.5) * s, (k as f32 + 0.5) * s)
    }

    /// How full untouched ground `height` high leaves voxel `j` of its column (stamps aside):
    /// [`Base::ground_voxel`]'s fill, without its material.
    #[inline]
    pub fn ground_fill(&self, height: f32, j: i32) -> u8 {
        let s = self.config.voxel;
        let y0 = j as f32 * s;
        if y0 >= height {
            return 0;
        }
        if y0 + s <= height { FULL } else { quantize((height - y0) / s) }
    }

    /// Untouched ground's voxel `j` of a column (stamps aside).
    #[inline]
    pub fn ground_voxel(&self, column: &BaseColumn, j: i32) -> u8 {
        let s = self.config.voxel;
        let y0 = j as f32 * s;
        if y0 >= column.height {
            return 0;
        }
        let fill = self.ground_fill(column.height, j);
        let middle = y0 + s * 0.5;
        let material = if middle < column.bedrock || j < self.extent.min[1] + 1 {
            BEDROCK
        } else if middle < column.soil {
            column.deep
        } else {
            column.top
        };
        voxel(material, fill)
    }

    /// [`Base::ground_voxel`] of voxels `j0..j0 + out.len()` of a column, into `out`. Going up,
    /// the ground ends, its voxels stop being full, and its material changes from bedrock to
    /// `deep` to `top`, each at one voxel: those are found (with the comparisons `ground_voxel`
    /// makes) rather than every voxel worked out.
    pub fn ground_voxels(&self, column: &BaseColumn, j0: i32, out: &mut [u8]) {
        let s = self.config.voxel;
        let j1 = j0 + out.len() as i32;
        // The lowest voxel of `j0..j1` where `holds` stops holding (`j1` if it never does), for a
        // `holds` that stays false once false going up (every height compared is `j as f32 * s`
        // plus something, which never falls as `j` rises).
        let until = |holds: &dyn Fn(i32) -> bool| {
            let (mut lo, mut hi) = (j0, j1);
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                if holds(mid) {
                    lo = mid + 1;
                } else {
                    hi = mid;
                }
            }
            lo
        };
        let ground = until(&|j| j as f32 * s < column.height);
        let full = until(&|j| j as f32 * s + s <= column.height).min(ground);
        let rock = until(&|j| j as f32 * s + s * 0.5 < column.bedrock || j < self.extent.min[1] + 1).min(full);
        let deep = until(&|j| j as f32 * s + s * 0.5 < column.soil).clamp(rock, full);
        let at = |j: i32| (j - j0) as usize;
        out[..at(rock)].fill(voxel(BEDROCK, FULL));
        out[at(rock)..at(deep)].fill(voxel(column.deep, FULL));
        out[at(deep)..at(full)].fill(voxel(column.top, FULL));
        for j in full..ground {
            out[at(j)] = self.ground_voxel(column, j);
        }
        out[at(ground)..].fill(0);
    }

    /// No column of brick column `(bx, bz)` has untouched ground as high as this: the highest
    /// heightfield sample its surface is interpolated from, plus a voxel (the land's triangles
    /// never rise over their corners; the voxel covers a fill's rounding up).
    pub fn ground_ceiling(&self, bx: i32, bz: i32) -> f32 {
        match self.columns.cell(bx, bz) {
            Some(cell) => self.ceilings[cell],
            None => self.ceiling_of(bx, bz),
        }
    }

    /// The pages of brick columns of the extent.
    #[inline]
    pub(crate) fn pages(&self) -> Columns {
        self.pages
    }

    /// The tops kept for brick column `(bx, bz)` as the world starts (no edit in it), if it is
    /// one of the extent's.
    #[inline]
    pub(crate) fn tops(&self, bx: i32, bz: i32) -> Option<&Tops> {
        Some(&**self.tops[self.columns.cell(bx, bz)?].get_or_init(Tops::new))
    }

    fn ceiling_of(&self, bx: i32, bz: i32) -> f32 {
        let e = self.config.voxel * BRICK as f32;
        let frame = &self.ground.frame;
        let (i0, j0, _, _) = frame.cell_at(bx as f32 * e, bz as f32 * e);
        let (i1, j1, _, _) = frame.cell_at((bx + 1) as f32 * e, (bz + 1) as f32 * e);
        let mut top = f32::NEG_INFINITY;
        for j in j0..=j1 + 1 {
            for i in i0..=i1 + 1 {
                let h = self.ground.heights.get(i, j);
                top = if h > top { h } else { top };
            }
        }
        top + self.config.voxel
    }

    /// The highest voxel of untouched ground in a column with anything in it.
    pub fn ground_top(&self, column: &BaseColumn) -> i32 {
        let s = self.config.voxel;
        let j = floor(column.height / s);
        if j as f32 * s >= column.height { j - 1 } else { j }
    }

    /// The stamped bricks of brick column `(bx, bz)`, `(by, voxels)` ascending.
    #[inline]
    pub fn stamped(&self, bx: i32, bz: i32) -> &[(i32, Arc<[u8]>)] {
        self.stamp_of(bx, bz).map_or(&[], |s| s.bricks.as_slice())
    }

    /// The [`Occupancy`] of each of [`Base::stamped`]'s bricks, in the same order.
    pub fn stamped_occupancy(&self, bx: i32, bz: i32) -> &[Occupancy] {
        self.stamp_of(bx, bz).map_or(&[], |s| s.occupied.as_slice())
    }

    /// What the stamps made of brick column `(bx, bz)`, if they changed it (every stamped brick
    /// is in the extent: [`Base::stamp`]).
    #[inline]
    fn stamp_of(&self, bx: i32, bz: i32) -> Option<&Stamped> {
        match self.stamped_at[self.columns.cell(bx, bz)?] {
            0 => None,
            n => Some(&self.stamped_columns[n as usize - 1]),
        }
    }

    /// Whether any stamp changed anything.
    pub fn has_stamps(&self) -> bool {
        !self.stamped_columns.is_empty()
    }

    /// Every brick column a stamp changed.
    pub fn stamped_columns(&self) -> impl Iterator<Item = [i32; 2]> + '_ {
        self.stamped_columns.iter().map(|s| s.at)
    }

    /// Whether any stamp changed brick column `(bx, bz)`.
    #[inline]
    pub fn is_stamped(&self, bx: i32, bz: i32) -> bool {
        self.stamp_of(bx, bz).is_some()
    }

    /// The brick at `c` as the world starts.
    pub fn brick(&self, c: [i32; 3]) -> Arc<[u8]> {
        match self.stamped_brick(c) {
            Some(b) => b.clone(),
            None => Arc::from(&self.ground_brick(c)[..]),
        }
    }

    /// [`Base::brick`], its voxels copied out.
    pub(crate) fn voxels(&self, c: [i32; 3]) -> [u8; BRICK_VOXELS] {
        match self.stamped_brick(c) {
            Some(b) => *b.as_array().expect("a brick's voxels"),
            None => self.ground_brick(c),
        }
    }

    fn stamped_brick(&self, [bx, by, bz]: [i32; 3]) -> Option<&Arc<[u8]>> {
        let bricks = self.stamped(bx, bz);
        bricks.binary_search_by_key(&by, |(b, _)| *b).ok().map(|n| &bricks[n].1)
    }

    /// The brick at `c` of untouched ground (stamps aside).
    fn ground_brick(&self, [bx, by, bz]: [i32; 3]) -> [u8; BRICK_VOXELS] {
        let mut out = [0u8; BRICK_VOXELS];
        if (by * BRICK) as f32 * self.config.voxel >= self.ground_ceiling(bx, bz) {
            return out;
        }
        for lz in 0..BRICK {
            for lx in 0..BRICK {
                let column = self.column(bx * BRICK + lx, bz * BRICK + lz);
                for ly in 0..BRICK {
                    out[index(lx, ly, lz)] = self.ground_voxel(&column, by * BRICK + ly);
                }
            }
        }
        out
    }

    /// Bake the config's stamps, in order, into the bricks they touch.
    fn stamp(&mut self) {
        let s = self.config.voxel;
        let stamps = self.config.stamps.clone();
        let mut bricks: BTreeMap<[i32; 3], Box<[u8; BRICK_VOXELS]>> = BTreeMap::new();
        for stamp in &stamps {
            let b = stamp.shape.bounds();
            let lo = [floor(b.min.x / s), floor(b.min.y / s), floor(b.min.z / s)];
            let hi = [floor(b.max.x / s), floor(b.max.y / s), floor(b.max.z / s)];
            let ys = lo[1].div_euclid(BRICK)..=hi[1].div_euclid(BRICK);
            let zs = lo[2].div_euclid(BRICK)..=hi[2].div_euclid(BRICK);
            let reuse_intervals = ys.start() < ys.end() && matches!(stamp.shape, Shape::Capsule { .. });
            // Group each capsule stack by its horizontal coordinates. Other stamps keep Y then Z order.
            let (outer, inner) = if reuse_intervals { (zs, ys) } else { (ys, zs) };
            for bx in lo[0].div_euclid(BRICK)..=hi[0].div_euclid(BRICK) {
                for outer_axis in outer.clone() {
                    let mut intervals: Option<[_; (BRICK * BRICK) as usize]> = None;
                    for inner_axis in inner.clone() {
                        let (by, bz) = if reuse_intervals { (inner_axis, outer_axis) } else { (outer_axis, inner_axis) };
                        let c = [bx, by, bz];
                        if !self.extent.meets(c) {
                            continue;
                        }
                        let interval = |lx, lz| {
                            let x = ((bx * BRICK + lx) as f32 + 0.5) * s;
                            let z = ((bz * BRICK + lz) as f32 + 0.5) * s;
                            stamp.shape.interval(x, z, 1.0)
                        };
                        let brick = bricks.entry(c).or_insert_with(|| Box::new(self.ground_brick(c)));
                        if reuse_intervals {
                            // A capsule's interval depends on horizontal coordinates only.
                            // Compute each once for the whole stack, including misses.
                            let intervals = intervals.get_or_insert_with(|| {
                                std::array::from_fn(|i| interval(i as i32 % BRICK, i as i32 / BRICK))
                            });
                            stamp_brick(&mut **brick, by, stamp.material, s, |lx, lz| intervals[(lz * BRICK + lx) as usize]);
                        } else {
                            stamp_brick(&mut **brick, by, stamp.material, s, interval);
                        }
                    }
                }
            }
        }
        let mut changed: Vec<([i32; 3], Arc<[u8]>)> = bricks
            .into_iter()
            .filter(|(c, voxels)| **voxels != self.ground_brick(*c))
            .map(|(c, voxels)| (c, Arc::from(voxels as Box<[u8]>)))
            .collect();
        changed.sort_by_key(|([bx, by, bz], _)| [*bx, *bz, *by]);
        self.stamped_at = vec![0; self.columns.len()];
        for column in changed.chunk_by(|(a, _), (b, _)| [a[0], a[2]] == [b[0], b[2]]) {
            let at = [column[0].0[0], column[0].0[2]];
            let bricks: Bricks = column.iter().map(|(c, voxels)| (c[1], voxels.clone())).collect();
            let occupied = bricks.iter().map(|(_, v)| occupancy(v)).collect();
            let cell = self.columns.cell(at[0], at[1]).expect("a stamped brick is in the extent");
            self.stamped_columns.push(Stamped { at, bricks, occupied });
            self.stamped_at[cell] = self.stamped_columns.len() as u32;
        }
    }

    /// The world box of brick `c`.
    pub fn brick_bounds(&self, c: [i32; 3]) -> integra_kernel::math::Aabb {
        let e = self.config.voxel * BRICK as f32;
        let min = Vec3::new(c[0] as f32 * e, c[1] as f32 * e, c[2] as f32 * e);
        integra_kernel::math::Aabb { min, max: min + Vec3::ONE * e }
    }
}

/// Stamp the supplied intervals into a brick: voxels whose middle they cover become `material`
/// (whole, or up to the shape's top where that falls inside the voxel), or empty for a cut.
/// Bedrock stays.
fn stamp_brick(
    brick: &mut [u8], by: i32, material: Option<u8>, s: f32, interval: impl Fn(i32, i32) -> Option<(f32, f32)>,
) {
    for lz in 0..BRICK {
        for lx in 0..BRICK {
            let Some((bottom, top)) = interval(lx, lz) else { continue };
            for ly in 0..BRICK {
                let y0 = (by * BRICK + ly) as f32 * s;
                let (middle, y1) = (y0 + s * 0.5, y0 + s);
                let at = index(lx, ly, lz);
                let old = brick[at];
                if crate::material(old) == BEDROCK && crate::fill(old) > 0 {
                    continue;
                }
                match material {
                    Some(m) => {
                        if middle >= bottom && middle <= top {
                            brick[at] = voxel(m, FULL);
                        } else if bottom <= y0 && top > y0 && top < y1 {
                            let f = quantize((top - y0) / s);
                            if f > crate::fill(old) {
                                brick[at] = voxel(m, f);
                            }
                        }
                    }
                    None => {
                        if middle >= bottom && middle <= top {
                            brick[at] = 0;
                        }
                    }
                }
            }
        }
    }
}

/// `floor(x)` as an integer (same on every target): exactly `x.floor() as i32`, saturating, NaN
/// as 0, without calling `floorf` (which a target without SSE4.1 does, in every voxel lookup).
#[inline]
pub(crate) fn floor(x: f32) -> i32 {
    let i = x as i32;
    if (i as f32) > x { i.saturating_sub(1) } else { i }
}
