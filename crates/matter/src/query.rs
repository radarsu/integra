//! What the rules ask of matter: where the floor under a point is, which walls and ceilings are
//! near a body, whether a box touches it, where a ray meets it.
//!
//! **Slow and fast columns.** A column of voxels in a brick column with no edited or stamped
//! brick is exactly the land's ground, and every query answers it from the heightfield as the
//! rules always did; only columns where something was dug, filled or stamped are read voxel by
//! voxel. A map nobody has touched costs nothing more than before.
//!
//! **Tops.** What a slow column is asked most is the floor under a body standing on it, and
//! whether it rises over what the body steps up: both are said by what tops the column, which is
//! kept per voxel column once read ([`crate::tops`]), so neither reads a voxel again.

use std::cell::{Cell, OnceCell};
use std::sync::Arc;

use integra_kernel::math::{Aabb, Vec3};
use integra_terrain::grid::{self, Start};

use crate::base::{Base, BaseColumn, floor};
use crate::state::Matter;
use crate::tops::{Top, Tops};
use crate::{BEDROCK, BRICK, CELL, CELLS, FULL, Occupancy, cell_bit, fill, index, material, split};

pub(crate) const EPS: f32 = 1e-4;

/// One vertical line of voxels, read through the edits, the stamps and the base.
pub struct Column<'a> {
    base: &'a Base,
    /// The untouched ground under it, read when first needed (`Column::ground`).
    ground: OnceCell<BaseColumn>,
    i: i32,
    k: i32,
    edited: &'a [(i32, Arc<[u8]>)],
    stamped: &'a [(i32, Arc<[u8]>)],
    lx: i32,
    lz: i32,
    /// Whether anything but the land's ground is in its brick column.
    pub slow: bool,
}

/// What lies under a height in a column ([`Column::under`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Under {
    /// The top of the highest solid run whose top is at or below the height.
    Floor(f32),
    /// The height is inside a solid run, which reaches up to here.
    Inside(f32),
}

fn find<'a>(list: &'a [(i32, Arc<[u8]>)], by: i32) -> Option<&'a [u8]> {
    list.binary_search_by_key(&by, |(b, _)| *b).ok().map(|i| &*list[i].1)
}

/// [`find`], with the brick's [`Occupancy`] from `occupied` (the list's, in its order).
fn find_occupied<'a>(list: &'a [(i32, Arc<[u8]>)], occupied: &[Occupancy], by: i32) -> Option<(&'a [u8], Occupancy)> {
    list.binary_search_by_key(&by, |(b, _)| *b).ok().map(|i| (&*list[i].1, occupied[i]))
}

impl Column<'_> {
    /// The height its lowest edited or stamped brick begins at, if any: under it the column is the
    /// land's untouched ground, so its runs from there up are every run it has (a cave's floor, a
    /// niche's carved deep under the land's top).
    pub fn changed_from(&self) -> Option<f32> {
        let low = [self.edited, self.stamped].into_iter().filter_map(|list| list.first().map(|(b, _)| *b)).min()?;
        Some((low * BRICK) as f32 * self.base.config.voxel)
    }

    /// The untouched ground under the column ([`Base::column`]).
    #[inline]
    pub fn ground(&self) -> &BaseColumn {
        self.ground.get_or_init(|| self.base.column(self.i, self.k))
    }

    #[inline]
    fn brick(&self, by: i32) -> Option<&[u8]> {
        find(self.edited, by).or_else(|| find(self.stamped, by))
    }

    /// Voxel `j` of the column.
    #[inline]
    pub fn voxel(&self, j: i32) -> u8 {
        let e = &self.base.extent;
        if j < e.min[1] {
            return crate::voxel(BEDROCK, FULL);
        }
        if j >= e.max[1] {
            return 0;
        }
        let (by, ly) = split(j);
        match self.brick(by) {
            Some(b) => b[index(self.lx, ly, self.lz)],
            None => self.base.ground_voxel(self.ground(), j),
        }
    }

    /// Voxels `j0..j0 + out.len()` of the column into `out`, each as [`Column::voxel`] reads it,
    /// a brick's at a time and the untouched ground's between them in one go
    /// ([`Base::ground_voxels`]).
    pub fn voxels(&self, j0: i32, out: &mut [u8]) {
        let e = &self.base.extent;
        let at = index(self.lx, 0, self.lz);
        let j1 = j0 + out.len() as i32;
        let mut j = j0;
        while j < j1 {
            let n = (j - j0) as usize;
            if j < e.min[1] {
                let stop = e.min[1].min(j1);
                out[n..(stop - j0) as usize].fill(crate::voxel(BEDROCK, FULL));
                j = stop;
                continue;
            }
            if j >= e.max[1] {
                out[n..].fill(0);
                return;
            }
            let (by, ly) = split(j);
            if let Some(b) = self.brick(by) {
                let stop = ((by + 1) * BRICK).min(e.max[1]).min(j1);
                out[n..(stop - j0) as usize].copy_from_slice(&b[at + ly as usize..][..(stop - j) as usize]);
                j = stop;
                continue;
            }
            // Untouched ground up to the next brick.
            let next = [self.edited, self.stamped]
                .into_iter()
                .filter_map(|list| list.get(list.partition_point(|(b, _)| *b <= by)))
                .map(|(b, _)| b * BRICK)
                .min()
                .unwrap_or(i32::MAX);
            let stop = next.min(e.max[1]).min(j1);
            self.base.ground_voxels(self.ground(), j, &mut out[n..(stop - j0) as usize]);
            j = stop;
        }
    }

    /// The lowest voxel of the extent: under it all is bedrock.
    #[inline]
    pub(crate) fn bottom(&self) -> i32 {
        self.base.extent.min[1]
    }

    /// The highest voxel anything could be in.
    pub(crate) fn highest(&self) -> i32 {
        let mut top = self.base.ground_top(self.ground());
        for list in [self.edited, self.stamped] {
            if let Some((by, _)) = list.last() {
                let t = by * BRICK + BRICK - 1;
                top = if t > top { t } else { top };
            }
        }
        top
    }

    /// The next voxel at or below `j` worth reading: below the ground's top, or in a brick.
    pub(crate) fn next_down(&self, j: i32) -> i32 {
        let (by, _) = split(j);
        if self.brick(by).is_some() {
            return j;
        }
        let ground = self.base.ground_top(self.ground());
        let mut target = ground;
        for list in [self.edited, self.stamped] {
            for &(b, _) in list.iter().rev() {
                if b < by {
                    let t = b * BRICK + BRICK - 1;
                    target = if t > target { t } else { target };
                    break;
                }
            }
        }
        if target < j { target } else { j }
    }

    /// Where solid matter is, and is not, at and under height `y` ([`Under`]).
    pub fn under(&self, y: f32) -> Under {
        let s = self.base.config.voxel;
        let unit = s / FULL as f32;
        let high = self.highest();
        let jr = floor(y / s);
        let mut j = if jr > high {
            high
        } else {
            let v = self.voxel(jr);
            let f = fill(v);
            if f > 0 {
                let top = jr as f32 * s + f as f32 * unit;
                if f == FULL && fill(self.voxel(jr + 1)) > 0 {
                    return Under::Inside(self.run_top(jr + 1));
                }
                return if top <= y + EPS { Under::Floor(top) } else { Under::Inside(top) };
            }
            jr - 1
        };
        let bottom = self.base.extent.min[1];
        while j >= bottom {
            j = self.next_down(j);
            let f = fill(self.voxel(j));
            if f > 0 {
                return Under::Floor(j as f32 * s + f as f32 * unit);
            }
            j -= 1;
        }
        Under::Floor(bottom as f32 * s)
    }

    /// The top of the solid run voxel `j` (solid) is in.
    fn run_top(&self, mut j: i32) -> f32 {
        let s = self.base.config.voxel;
        let high = self.highest();
        // Under the map it is solid all the way.
        j = j.max(self.base.extent.min[1] - 1);
        loop {
            let f = fill(self.voxel(j));
            if f < FULL || j >= high || fill(self.voxel(j + 1)) == 0 {
                return j as f32 * s + f as f32 * s / FULL as f32;
            }
            j += 1;
        }
    }

    /// The solid runs meeting heights `y0..y1`, bottom up, as `(bottom, top)` (cut off a voxel
    /// beyond the range: what lies further is not asked about).
    pub fn runs(&self, y0: f32, y1: f32, out: &mut Vec<(f32, f32)>) {
        let s = self.base.config.voxel;
        let e = &self.base.extent;
        let (j0, j1) = (floor(y0 / s).saturating_sub(1), floor(y1 / s).saturating_add(1).min(e.max[1] - 1));
        // `Column::voxel`, with the brick looked up once per brick rather than once per voxel,
        // and untouched ground's fill from its height alone: over its top and every brick,
        // nothing is solid, and nothing further up is read.
        let end = bricks_end(self.edited, self.stamped);
        let mut height = self.ground.get().map(|g| g.height);
        let mut brick: (i32, Option<&[u8]>) = (i32::MIN, None);
        let at = index(self.lx, 0, self.lz);
        gather(j0, j1, e.min[1], s, out, |j| {
            let (by, ly) = split(j);
            if brick.0 != by {
                brick = (by, self.brick(by));
            }
            if let Some(b) = brick.1 {
                return Some(fill(b[at + ly as usize]));
            }
            let h = *height.get_or_insert_with(|| self.base.height(self.i, self.k));
            if j >= end && j as f32 * s >= h {
                return None;
            }
            Some(self.base.ground_fill(h, j))
        });
    }

    /// Whether height `y` is inside solid matter.
    pub fn solid_at(&self, y: f32) -> bool {
        let s = self.base.config.voxel;
        let j = floor(y / s);
        let f = fill(self.voxel(j));
        f > 0 && y < j as f32 * s + f as f32 * s / FULL as f32
    }

    /// The material at height `y`, if there is any matter there.
    pub fn material_at(&self, y: f32) -> Option<u8> {
        let s = self.base.config.voxel;
        let v = self.voxel(floor(y / s));
        (fill(v) > 0).then_some(material(v))
    }
}

/// The first voxel over every brick in `edited` and `stamped` (each ascending), `i32::MIN` if none.
fn bricks_end(edited: &[(i32, Arc<[u8]>)], stamped: &[(i32, Arc<[u8]>)]) -> i32 {
    let mut end = i32::MIN;
    for list in [edited, stamped] {
        if let Some((by, _)) = list.last() {
            let e = (by + 1) * BRICK;
            end = if e > end { e } else { end };
        }
    }
    end
}

/// The solid runs of voxels `j0..=j1` (voxel size `s`) whose fills `fill_at` gives, bottom up,
/// into `out` ([`Column::runs`]). `None` is an empty voxel with none solid above it: nothing
/// further up is read. Under voxel `low` it is solid all the way.
#[inline]
fn gather(j0: i32, j1: i32, low: i32, s: f32, out: &mut Vec<(f32, f32)>, mut fill_at: impl FnMut(i32) -> Option<u8>) {
    let unit = s / FULL as f32;
    let below = (j0 < low && j0 <= j1).then(|| (j0 as f32 * s, j1.min(low - 1) as f32 * s + FULL as f32 * unit));
    let mut open: Option<(f32, f32)> = below;
    for j in j0.max(low)..=j1 {
        let Some(f) = fill_at(j) else { break };
        let bottom = j as f32 * s;
        if f == 0 {
            if let Some(r) = open.take() {
                out.push(r);
            }
            continue;
        }
        let top = bottom + f as f32 * unit;
        open = match open {
            Some((b, t)) if t >= bottom - EPS => Some((b, top)),
            Some(r) => {
                out.push(r);
                Some((bottom, top))
            }
            None => Some((bottom, top)),
        };
        if f < FULL
            && let Some(r) = open.take()
        {
            out.push(r);
        }
    }
    if let Some(r) = open {
        out.push(r);
    }
}

/// A brick column as a query reads it: its edited and stamped bricks, and the tops kept for its
/// voxel columns.
#[derive(Clone, Copy)]
struct Spot<'a> {
    at: [i32; 2],
    edited: &'a [(i32, Arc<[u8]>)],
    stamped: &'a [(i32, Arc<[u8]>)],
    tops: Option<&'a Tops>,
}

impl Spot<'_> {
    /// Whether anything but the land's ground is in it.
    #[inline]
    fn slow(&self) -> bool {
        !self.edited.is_empty() || !self.stamped.is_empty()
    }
}

/// The lists [`Matter::walls`] gathers a region's runs in, kept between calls (it is asked for
/// every body every tick, and so would allocate them every time).
#[derive(Default)]
struct Scratch {
    runs: Vec<(f32, f32)>,
    /// The runs of the previous column in the row, for merging, and of this one.
    previous: Vec<(f32, f32, usize)>,
    current: Vec<(f32, f32, usize)>,
}

thread_local! {
    static SCRATCH: Cell<Scratch> = Cell::new(Scratch::default());
}

impl Matter {
    /// Brick column `(bx, bz)`.
    #[inline]
    fn spot(&self, bx: i32, bz: i32) -> Spot<'_> {
        let stamped = self.base.stamped(bx, bz);
        match self.edits(bx, bz) {
            Some(column) => Spot { at: [bx, bz], edited: &column.bricks, stamped, tops: column.tops(&self.base) },
            None => Spot { at: [bx, bz], edited: &[], stamped, tops: self.base.tops(bx, bz) },
        }
    }

    /// What tops voxel column `(i, k)` of `spot`, where that is kept.
    #[inline]
    fn top_in(&self, spot: &Spot<'_>, i: i32, k: i32) -> Option<Top> {
        Some(spot.tops?.top(i, k, || Top::of(&self.column_in(i, k, spot.edited, spot.stamped))))
    }

    /// [`Column::under`] of voxel column `(i, k)` of `spot` at `y` (in voxel `jr`), from what
    /// tops it where that says ([`Top::under`]).
    #[inline]
    fn under_in(&self, spot: &Spot<'_>, i: i32, k: i32, y: f32, jr: i32) -> Under {
        match self.top_in(spot, i, k).and_then(|top| top.under(y, jr, self.base.voxel_size())) {
            Some(under) => under,
            None => self.column_in(i, k, spot.edited, spot.stamped).under(y),
        }
    }

    /// Voxel column `(i, k)`.
    pub fn column(&self, i: i32, k: i32) -> Column<'_> {
        let (bx, bz) = (i.div_euclid(BRICK), k.div_euclid(BRICK));
        self.column_in(i, k, self.edited_column(bx, bz), self.base.stamped(bx, bz))
    }

    /// Voxel column `(i, k)`, whose brick column's edited and stamped bricks are these.
    pub(crate) fn column_in<'a>(
        &'a self,
        i: i32,
        k: i32,
        edited: &'a [(i32, Arc<[u8]>)],
        stamped: &'a [(i32, Arc<[u8]>)],
    ) -> Column<'a> {
        let (lx, lz) = (i.rem_euclid(BRICK), k.rem_euclid(BRICK));
        Column {
            base: &self.base,
            ground: OnceCell::new(),
            i,
            k,
            edited,
            stamped,
            lx,
            lz,
            slow: !edited.is_empty() || !stamped.is_empty(),
        }
    }

    /// Whether voxel column `(i, k)` is anything but the land's ground.
    #[inline]
    pub fn slow(&self, i: i32, k: i32) -> bool {
        let (bx, bz) = (i.div_euclid(BRICK), k.div_euclid(BRICK));
        self.base.is_stamped(bx, bz) || self.edits(bx, bz).is_some()
    }

    /// Whether anything but the land's ground is within the footprint of `region`.
    pub fn slow_within(&self, region: &Aabb) -> bool {
        let e = self.base.voxel_size() * BRICK as f32;
        let (bx0, bx1) = (floor(region.min.x / e), floor(region.max.x / e));
        let (bz0, bz1) = (floor(region.min.z / e), floor(region.max.z / e));
        (bx0..=bx1).any(|bx| (bz0..=bz1).any(|bz| self.base.is_stamped(bx, bz) || self.edits(bx, bz).is_some()))
    }

    /// The voxel column a point is over.
    pub fn column_at(&self, x: f32, z: f32) -> Column<'_> {
        let s = self.base.voxel_size();
        self.column(floor(x / s), floor(z / s))
    }

    /// The floor under `(x, z)` no higher than `reference` (a body's feet plus what it steps up),
    /// smooth between voxel columns (blended from the four nearest), or `None` where the land's
    /// own ground is all there is (ask the heightfield). Columns where `reference` is inside
    /// matter count only if all are: then the lowest top they reach up to (a body put inside
    /// matter stands on it).
    pub fn floor_under(&self, x: f32, z: f32, reference: f32) -> Option<f32> {
        let s = self.base.voxel_size();
        let (fx, fz) = (x / s - 0.5, z / s - 0.5);
        let (i0, k0) = (floor(fx), floor(fz));
        let (tx, tz) = (fx - i0 as f32, fz - k0 as f32);
        // The brick columns the four are in: one, away from its edges.
        let (bx0, bz0) = (i0.div_euclid(BRICK), k0.div_euclid(BRICK));
        let (bx1, bz1) = ((i0 + 1).div_euclid(BRICK), (k0 + 1).div_euclid(BRICK));
        let near = self.spot(bx0, bz0);
        let east = if bx1 == bx0 { near } else { self.spot(bx1, bz0) };
        let (south, far) = if bz1 == bz0 { (near, east) } else { (self.spot(bx0, bz1), self.spot(bx1, bz1)) };
        if !(near.slow() || east.slow() || south.slow() || far.slow()) {
            return None;
        }
        let corners = [
            (near, i0, k0, (1.0 - tx) * (1.0 - tz)),
            (east, i0 + 1, k0, tx * (1.0 - tz)),
            (south, i0, k0 + 1, (1.0 - tx) * tz),
            (far, i0 + 1, k0 + 1, tx * tz),
        ];
        let jr = floor(reference / s);
        let (mut sum, mut weight) = (0.0f32, 0.0f32);
        let mut inside: Option<f32> = None;
        for (spot, i, k, w) in &corners {
            let (i, k, w) = (*i, *k, *w);
            match self.under_in(spot, i, k, reference, jr) {
                Under::Floor(top) => {
                    sum += top * w;
                    weight += w;
                }
                Under::Inside(top) => {
                    inside = Some(inside.map_or(top, |t: f32| if top < t { top } else { t }));
                }
            }
        }
        if weight > 1e-6 {
            Some(sum / weight)
        } else {
            inside
        }
    }

    /// The highest surface over `(x, z)` (what the ground is from above), smooth like
    /// [`Matter::floor_under`]; `None` where it is the land's own.
    pub fn top(&self, x: f32, z: f32) -> Option<f32> {
        self.floor_under(x, z, f32::INFINITY)
    }

    /// The floor under `reference` of every voxel column `i0..=i1` by `k0..=k1`, into `out` (emptied
    /// first), row after row along `k`, each row along `i`: what [`Column::under`] says of it
    /// there, or `f32::INFINITY` where `reference` is inside its matter (a wall there, no floor).
    /// The land's own columns too, whatever was edited. A column's floor is the floor
    /// [`Matter::floor_under`] has over its middle, so a game can read the ground round a body
    /// column by column (which of it is a ledge, how far off) without blending each point.
    pub fn floors(&self, [i0, i1]: [i32; 2], [k0, k1]: [i32; 2], reference: f32, out: &mut Vec<f32>) {
        out.clear();
        let jr = floor(reference / self.base.voxel_size());
        let mut here: Option<Spot<'_>> = None;
        for k in k0..=k1 {
            for i in i0..=i1 {
                let at = [i.div_euclid(BRICK), k.div_euclid(BRICK)];
                let spot = match here {
                    Some(spot) if spot.at == at => spot,
                    _ => *here.insert(self.spot(at[0], at[1])),
                };
                out.push(match self.under_in(&spot, i, k, reference, jr) {
                    Under::Floor(top) => top,
                    Under::Inside(_) => f32::INFINITY,
                });
            }
        }
    }

    /// Whether any voxel column within the footprint of `region`, the land's own included, could
    /// be topped over `least`: false only where none is (what is kept of the columns' tops says
    /// it for sixteen at once, [`Matter::walls`]' own test), so true may be said of ground that
    /// turns out no higher.
    pub fn tops_over(&self, region: &Aabb, least: f32) -> bool {
        let s = self.base.voxel_size();
        let (i0, i1) = (floor(region.min.x / s), floor(region.max.x / s));
        let (k0, k1) = (floor(region.min.z / s), floor(region.max.z / s));
        self.any_over([i0, i1], [k0, k1], least, true)
    }

    /// Solid runs of slow columns within `region` whose tops are above `limit(x, z)` (for a body:
    /// its feet plus what it steps up, and what a walkable slope rises over the way to the
    /// column's middle `(x, z)`): the walls it runs into and the ceilings it bumps, as boxes
    /// (columns side by side with the same run merged along x). Lower runs are floors
    /// ([`Matter::floor_under`]). `least` is a height no `limit` is under (`f32::NEG_INFINITY`
    /// says nothing): where nothing in `region` is topped over it, which what is kept of the
    /// columns' tops says for sixteen of them at once, there is no wall, and no column is read
    /// nor any limit asked for. A body on a floor, most ticks.
    pub fn walls(&self, region: &Aabb, least: f32, limit: impl Fn(f32, f32) -> f32) -> Vec<Aabb> {
        self.walls_in(region, least, limit, false)
    }

    /// [`Matter::walls`], with the land's own columns within `region` as well, once anything
    /// there is slow: where dug ground meets ground nothing touched (a pit cut to the edge of
    /// what was edited, a crater reaching into the next brick column) the floor leaps from one
    /// to the other between two columns, and the land's side of that is a wall like the
    /// matter's. For a body, whose floor near slow columns is theirs and the land's blended
    /// ([`Matter::floor_under`]); not for what judges the land by its heightfield.
    pub fn walls_with_land(&self, region: &Aabb, least: f32, limit: impl Fn(f32, f32) -> f32) -> Vec<Aabb> {
        self.walls_in(region, least, limit, true)
    }

    /// The height no voxel column of cell `(ci, ck)` (of [`CELL`] × [`CELL`] voxel columns) of
    /// `spot` is topped over ([`Tops::highest`]): the highest of their tops' heights, and no
    /// height at all (infinite) where the tops are not kept or a column has none.
    fn cell_top(&self, spot: &Spot<'_>, ci: i32, ck: i32) -> f32 {
        let Some(tops) = spot.tops else { return f32::INFINITY };
        tops.highest(ci, ck, || {
            let s = self.base.voxel_size();
            let mut highest = f32::NEG_INFINITY;
            for k in ck * CELL..(ck + 1) * CELL {
                for i in ci * CELL..(ci + 1) * CELL {
                    match self.top_in(spot, i, k).and_then(|top| top.height(s)) {
                        Some(top) if top > highest => highest = top,
                        Some(_) => {}
                        None => return f32::INFINITY,
                    }
                }
            }
            highest
        })
    }

    /// Whether any voxel column `i0..=i1` by `k0..=k1` that [`Matter::walls_in`] reads could have
    /// a run over `least`: by brick column what `walls_in` itself bounds a column by (the land's
    /// ceiling and the bricks' top), then by cell what tops its columns ([`Matter::cell_top`]).
    /// False only where `walls_in` would find every column no higher than its limit, which is
    /// `least` or more.
    fn any_over(&self, [i0, i1]: [i32; 2], [k0, k1]: [i32; 2], least: f32, land: bool) -> bool {
        let s = self.base.voxel_size();
        let brick = |v: i32| v.div_euclid(BRICK);
        // The cells of brick column `b` (along one axis) that voxel columns `lo..=hi` are in.
        let cells = |lo: i32, hi: i32, b: i32| {
            let (first, last) = (b * BRICK, b * BRICK + BRICK - 1);
            (if lo > first { lo } else { first }).div_euclid(CELL)..=(if hi < last { hi } else { last }).div_euclid(CELL)
        };
        (brick(k0)..=brick(k1)).any(|bz| {
            (brick(i0)..=brick(i1)).any(|bx| {
                let spot = self.spot(bx, bz);
                if !(land || spot.slow()) {
                    return false;
                }
                let ceiling = self.base.ground_ceiling(bx, bz);
                let bricks = (bricks_end(spot.edited, spot.stamped) as f32 + 1.0) * s;
                let highest = if bricks > ceiling { bricks } else { ceiling };
                // Written so that a `least` that is no number rules nothing out.
                !(highest <= least + EPS)
                    && cells(k0, k1, bz)
                        .any(|ck| cells(i0, i1, bx).any(|ci| !(self.cell_top(&spot, ci, ck) <= least + EPS)))
            })
        })
    }

    fn walls_in(&self, region: &Aabb, least: f32, limit: impl Fn(f32, f32) -> f32, land: bool) -> Vec<Aabb> {
        let s = self.base.voxel_size();
        let mut out: Vec<Aabb> = Vec::new();
        if !self.slow_within(region) {
            return out;
        }
        let (i0, i1) = (floor(region.min.x / s), floor(region.max.x / s));
        let (k0, k1) = (floor(region.min.z / s), floor(region.max.z / s));
        if !self.any_over([i0, i1], [k0, k1], least, land) {
            return out;
        }
        // Taken, not borrowed: `limit` is the caller's, and may ask for walls itself.
        let Scratch { mut runs, mut previous, mut current } = SCRATCH.take();
        // The brick column the last voxel column was in.
        let mut here: Option<Spot<'_>> = None;
        for k in k0..=k1 {
            previous.clear();
            for i in i0..=i1 {
                current.clear();
                let at = [i.div_euclid(BRICK), k.div_euclid(BRICK)];
                let spot = match here {
                    Some(spot) if spot.at == at => spot,
                    _ => *here.insert(self.spot(at[0], at[1])),
                };
                let (edited, stamped) = (spot.edited, spot.stamped);
                let above = limit((i as f32 + 0.5) * s, (k as f32 + 0.5) * s);
                // A column no higher than the limit has no run over it, and is not read at all:
                // its land's ground is under its brick column's ceiling (`Base::ground_ceiling`),
                // its bricks' matter under the top of the highest (a voxel over it, for rounding);
                // and no run of it is higher than what tops it (`Top::height`, which the top of
                // its highest run is, to the bit: the floor a body stands on is under its limit).
                let over = || {
                    let ceiling = self.base.ground_ceiling(at[0], at[1]);
                    let bricks = (bricks_end(edited, stamped) as f32 + 1.0) * s;
                    let highest = if bricks > ceiling { bricks } else { ceiling };
                    highest > above + EPS
                        && self.top_in(&spot, i, k).and_then(|top| top.height(s)).is_none_or(|top| top > above + EPS)
                };
                if (land || spot.slow()) && over() {
                    runs.clear();
                    self.column_in(i, k, edited, stamped).runs(region.min.y, region.max.y, &mut runs);
                    for &(bottom, top) in &runs {
                        if top <= above + EPS || top < region.min.y || bottom > region.max.y {
                            continue;
                        }
                        let x0 = i as f32 * s;
                        if let Some(&(_, _, at)) =
                            previous.iter().find(|(b, t, _)| (*b - bottom).abs() < EPS && (*t - top).abs() < EPS)
                        {
                            out[at].max.x = x0 + s;
                            current.push((bottom, top, at));
                        } else {
                            out.push(Aabb {
                                min: Vec3::new(x0, bottom, k as f32 * s),
                                max: Vec3::new(x0 + s, top, (k + 1) as f32 * s),
                            });
                            current.push((bottom, top, out.len() - 1));
                        }
                    }
                }
                std::mem::swap(&mut previous, &mut current);
            }
        }
        SCRATCH.set(Scratch { runs, previous, current });
        out
    }

    /// Whether `b` touches solid matter, or `None` if its footprint is all the land's own ground
    /// (ask the heightfield).
    pub fn hit(&self, b: &Aabb) -> Option<bool> {
        if !self.slow_within(b) {
            return None;
        }
        let s = self.base.voxel_size();
        let mut runs = Vec::new();
        for k in floor(b.min.z / s)..=floor(b.max.z / s) {
            for i in floor(b.min.x / s)..=floor(b.max.x / s) {
                let column = self.column(i, k);
                if column.slow {
                    runs.clear();
                    column.runs(b.min.y, b.max.y, &mut runs);
                    if runs.iter().any(|&(lo, hi)| lo < b.max.y && hi > b.min.y) {
                        return Some(true);
                    }
                } else if b.min.y <= column.ground().height {
                    return Some(true);
                }
            }
        }
        Some(false)
    }

    /// Whether a point is inside solid matter (the land's ground included).
    pub fn solid_at(&self, p: Vec3) -> bool {
        let column = self.column_at(p.x, p.z);
        if column.slow { column.solid_at(p.y) } else { p.y < column.ground().height }
    }

    /// Where the ray `origin + t·dir` first enters solid matter, as `t`, within `max_t`; `None`
    /// if it does not (or starts inside: it passes out, [`Start::Passes`]). Marches
    /// ([`integra_terrain::grid::march`]) half a voxel at a time where matter was dug, filled or
    /// stamped and half a metre over the land's own ground, then bisects the crossing.
    pub fn raycast(&self, origin: Vec3, dir: Vec3, max_t: f32) -> Option<f32> {
        let s = self.base.voxel_size();
        let step = |p: Vec3| if self.slow_within(&Aabb::from_center(p, Vec3::ONE * 0.6)) { s * 0.5 } else { 0.5 };
        let above = |p: Vec3| if self.solid_at(p) { -1.0 } else { 1.0 };
        grid::march(origin, dir, max_t, step, Start::Passes, above)
    }

    /// Whether matter that was dug, filled or stamped stands between `from` and `to` (sight
    /// through walls of matter; the land's own ground is left out, as sight always ignored
    /// hills). Within `margin` of either end nothing counts (an eye touching a wall still sees).
    /// Steps a voxel at a time through slow brick columns, grouping samples above their
    /// ceilings and in a brick's cells of air ([`crate::occupancy`]), and skipping untouched
    /// columns whole. Grouped steps keep the same sample points, so every answer is as if each
    /// were tested.
    pub fn blocks_line(&self, from: Vec3, to: Vec3, margin: f32) -> bool {
        if !self.is_edited() && !self.base.has_stamps() {
            return false;
        }
        let delta = to - from;
        let length = delta.length();
        if length <= 2.0 * margin {
            return false;
        }
        let s = self.base.voxel_size();
        let e = s * BRICK as f32;
        let dir = delta * (1.0 / length);
        let step = s * 0.75;
        let ext = &self.base.extent;
        let mut t = margin;
        let end = length - margin;
        // The brick column the last step was in, and the land under the last voxel column the
        // ground was read for: looked up once, not every step.
        let mut here: Option<LineColumn<'_>> = None;
        let mut land: Option<([i32; 2], BaseColumn)> = None;
        while t < end {
            let p = from + dir * t;
            let (bx, bz) = (floor(p.x / e), floor(p.z / e));
            let column = LineColumn::at(self, &mut here, [bx, bz]);
            if column.edited.is_empty() && column.stamped.is_empty() {
                // Out of this brick column in one go: to the nearer of its x and z edges.
                let exit = |pos: f32, d: f32, cell: i32| -> f32 {
                    if d > 1e-6 {
                        ((cell + 1) as f32 * e - pos) / d
                    } else if d < -1e-6 {
                        (cell as f32 * e - pos) / d
                    } else {
                        f32::INFINITY
                    }
                };
                let (ex, ez) = (exit(p.x, dir.x, bx), exit(p.z, dir.z, bz));
                let skip = if ex < ez { ex } else { ez };
                t += if skip > 1e-4 { skip + 1e-4 } else { step };
                continue;
            }
            // `Column::solid_at` of the voxel column the point is over (in its own brick column:
            // at an edge, that can be the next one over), reading the ground only where no brick
            // is, and nothing at all above what the brick column could hold.
            let (i, k) = (floor(p.x / s), floor(p.z / s));
            let column = LineColumn::at(self, &mut here, [i.div_euclid(BRICK), k.div_euclid(BRICK)]);
            let ceiling = column.ceiling(self) + s;
            if p.y >= ceiling {
                t = column.advance_above(from, dir, t, end, s, ceiling);
                continue;
            }
            let j = floor(p.y / s);
            let v = if j < ext.min[1] {
                crate::voxel(BEDROCK, FULL)
            } else if j >= ext.max[1] {
                0
            } else {
                let (by, ly) = split(j);
                let found = find_occupied(column.edited, column.edited_occupied, by)
                    .or_else(|| find_occupied(column.stamped, column.stamped_occupied, by));
                match found {
                    Some((_, occupied))
                        if occupied & cell_bit(i.rem_euclid(BRICK) / CELL, ly / CELL, k.rem_euclid(BRICK) / CELL)
                            == 0 =>
                    {
                        // A cell of air: on past every sample in it.
                        let cell = [i.div_euclid(CELL), j.div_euclid(CELL), k.div_euclid(CELL)];
                        let rows = (ext.min[1], ext.max[1]);
                        let run = AirRun { from, dir, s, step, end, column: (bx, bz), cell, occupied, ceiling, rows };
                        t = run.advance(t);
                        continue;
                    }
                    Some((b, _)) => b[index(i.rem_euclid(BRICK), ly, k.rem_euclid(BRICK))],
                    None => {
                        let ground = match &land {
                            Some((at, g)) if *at == [i, k] => g,
                            _ => &land.insert(([i, k], self.base.column(i, k))).1,
                        };
                        self.base.ground_voxel(ground, j)
                    }
                }
            };
            let f = fill(v);
            if f > 0 && p.y < j as f32 * s + f as f32 * s / FULL as f32 {
                return true;
            }
            t += step;
        }
        false
    }
}

/// Samples of [`Matter::blocks_line`] from one in a cell of air of a brick: `cell` (in cells,
/// of voxel indices) of the brick whose [`Occupancy`] is `occupied`, in brick column `column` (as
/// the line's step finds it, by position), under `ceiling` and within the extent's `rows` of
/// voxels.
struct AirRun {
    from: Vec3,
    dir: Vec3,
    s: f32,
    step: f32,
    end: f32,
    column: (i32, i32),
    cell: [i32; 3],
    occupied: Occupancy,
    ceiling: f32,
    rows: (i32, i32),
}

impl AirRun {
    /// The parameter of the next sample to test after the one at `t` (in the cell): past the run
    /// of samples after it that provably fall in cells of air of the same brick, else the next.
    /// Every coordinate is monotone along the line, so a sample in the same brick and brick
    /// column, under the ceiling and within the rows, with every cell between its own and this
    /// one's (on each axis) air, means every sample before it lies in one of those cells too:
    /// each would have been tested, and found air.
    #[inline(never)]
    fn advance(&self, t: f32) -> f32 {
        let (s, dir) = (self.s, self.dir);
        let p = self.from + dir * t;
        let e = s * BRICK as f32;
        let brick = self.cell.map(|c| c.div_euclid(CELLS));
        let exit = |pos: f32, d: f32, cell: i32| {
            if d > 1e-6 {
                ((cell + 1) as f32 * e - pos) / d
            } else if d < -1e-6 {
                (cell as f32 * e - pos) / d
            } else {
                f32::INFINITY
            }
        };
        let reach = exit(p.x, dir.x, brick[0])
            .min(exit(p.y, dir.y, brick[1]))
            .min(exit(p.z, dir.z, brick[2]))
            .min(self.end - t);
        // As many samples as the brick holds after this one, as estimated, else half as many,
        // until a run is proved.
        let mut count = ((reach / self.step) as usize).min(RUN_MOST);
        for _ in 0..RUN_TRIES {
            if count == 0 {
                break;
            }
            let mut next = t;
            // Multiplying the step by count would round differently and move later samples.
            for _ in 0..count {
                next += self.step;
            }
            if self.air_through(next, brick) {
                return next + self.step;
            }
            count /= 2;
        }
        t + self.step
    }

    /// Whether every sample from this one to the one at `t` is tested in a cell of air of this
    /// brick (see [`AirRun::advance`]).
    #[inline]
    fn air_through(&self, t: f32, brick: [i32; 3]) -> bool {
        let s = self.s;
        let q = self.from + self.dir * t;
        let e = s * BRICK as f32;
        let (i, j, k) = (floor(q.x / s), floor(q.y / s), floor(q.z / s));
        let cell = [i.div_euclid(CELL), j.div_euclid(CELL), k.div_euclid(CELL)];
        if !(t < self.end
            && cell.map(|c| c.div_euclid(CELLS)) == brick
            && (floor(q.x / e), floor(q.z / e)) == self.column
            && j >= self.rows.0
            && j < self.rows.1
            && q.y < self.ceiling)
        {
            return false;
        }
        let local = |a: [i32; 3]| a.map(|c| c.rem_euclid(CELLS));
        let (a, b) = (local(self.cell), local(cell));
        let mut between: Occupancy = 0;
        for cz in a[2].min(b[2])..=a[2].max(b[2]) {
            for cx in a[0].min(b[0])..=a[0].max(b[0]) {
                for cy in a[1].min(b[1])..=a[1].max(b[1]) {
                    between |= cell_bit(cx, cy, cz);
                }
            }
        }
        self.occupied & between == 0
    }
}

/// The most samples [`AirRun::advance`] passes in one stride (more than a brick holds along
/// any line at any voxel size: it only bounds the stepping), and how many shorter strides it
/// tries when a longer one is not proved.
const RUN_MOST: usize = 256;
const RUN_TRIES: usize = 4;

/// A brick column as [`Matter::blocks_line`] walks through it.
#[derive(Clone, Copy)]
struct LineColumn<'a> {
    at: [i32; 2],
    edited: &'a [(i32, Arc<[u8]>)],
    stamped: &'a [(i32, Arc<[u8]>)],
    edited_occupied: &'a [Occupancy],
    stamped_occupied: &'a [Occupancy],
    /// Nothing in it is as high as this (worked out when first asked).
    ceiling: Option<f32>,
}

impl<'a> LineColumn<'a> {
    /// Brick column `at`, from `here` if that is it.
    fn at<'h>(matter: &'a Matter, here: &'h mut Option<LineColumn<'a>>, at: [i32; 2]) -> &'h mut LineColumn<'a> {
        if here.is_none_or(|c| c.at != at) {
            *here = Some(LineColumn {
                at,
                edited: matter.edited_column(at[0], at[1]),
                stamped: matter.base.stamped(at[0], at[1]),
                edited_occupied: matter.edited_occupancy(at[0], at[1]),
                stamped_occupied: matter.base.stamped_occupancy(at[0], at[1]),
                ceiling: None,
            });
        }
        here.as_mut().expect("just set")
    }

    /// Outline speculative air runs so ordinary voxel tests keep their small inner loop.
    #[inline(never)]
    fn advance_above(&self, from: Vec3, dir: Vec3, t: f32, end: f32, s: f32, ceiling: f32) -> f32 {
        let (e, step) = (s * BRICK as f32, s * 0.75);
        let p = from + dir * t;
        let (bx, bz) = (floor(p.x / e), floor(p.z / e));
        // Estimate a run that stays above this column, then prove it with its last
        // sample. Every coordinate is monotone, so equal columns at both ends and
        // both heights above the ceiling mean every intervening sample is air too.
        let exit = |pos: f32, d: f32, cell: i32| {
            if d > 1e-6 {
                ((cell + 1) as f32 * e - pos) / d
            } else if d < -1e-6 {
                (cell as f32 * e - pos) / d
            } else {
                f32::INFINITY
            }
        };
        let down = if dir.y < -1e-6 { (ceiling - p.y) / dir.y } else { f32::INFINITY };
        let reach = exit(p.x, dir.x, bx).min(exit(p.z, dir.z, bz)).min(down).min(end - t);
        let count = ((reach / step) as usize).saturating_sub(1).clamp(1, 128);
        let mut next = t;
        // Multiplying the step by count would round differently and move later samples.
        for _ in 0..count {
            next += step;
        }
        let q = from + dir * next;
        if count > 1
            && next < end
            && floor(q.x / e) == bx
            && floor(q.z / e) == bz
            && [floor(q.x / s).div_euclid(BRICK), floor(q.z / s).div_euclid(BRICK)] == self.at
            && q.y >= ceiling
        {
            next
        } else {
            t + step
        }
    }

    /// The top of its highest brick or its ground's ceiling ([`Base::ground_ceiling`]),
    /// whichever is higher.
    fn ceiling(&mut self, matter: &Matter) -> f32 {
        if let Some(c) = self.ceiling {
            return c;
        }
        let mut ceiling = matter.base.ground_ceiling(self.at[0], self.at[1]);
        for list in [self.edited, self.stamped] {
            if let Some((by, _)) = list.last() {
                let top = ((by + 1) * BRICK) as f32 * matter.base.voxel_size();
                ceiling = if top > ceiling { top } else { ceiling };
            }
        }
        self.ceiling = Some(ceiling);
        ceiling
    }
}
