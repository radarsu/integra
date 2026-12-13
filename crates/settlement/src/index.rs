//! A spatial index of boxes over the land: a uniform grid of buckets, each listing the boxes (by
//! index) that reach into it, so a question asks only about what is near. A town's pieces are
//! found through one (collision, [`crate::Settlement::pieces_in`]); while it plans, the planner
//! keeps one of the pieces built so far and one of the doorways' ways out, current as they are
//! added, and asks those what is built where ([`crate::planner::Planner::hits_built`]). The
//! first becomes the town's. Besides regions and segments it answers points ([`Index::at`]:
//! what stands over a spot of ground), so a game keeps no second index of the town's own.

use integra_kernel::math::{Aabb, Vec3};
use integra_terrain::Land;
use integra_terrain::num::{max, min};
use serde::{Deserialize, Serialize};

use crate::Piece;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Index {
    origin: [f32; 2],
    size: f32,
    cols: usize,
    rows: usize,
    cells: Vec<Vec<u32>>,
}

impl Index {
    /// Bucket side, metres.
    pub const SIZE: f32 = 8.0;

    /// An index over `land` listing nothing yet.
    pub fn new(land: &Land) -> Index {
        let [x0, z0, x1, z1] = land.frame().bounds();
        let cols = ((x1 - x0) / Self::SIZE).ceil() as usize + 1;
        let rows = ((z1 - z0) / Self::SIZE).ceil() as usize + 1;
        Index { origin: [x0, z0], size: Self::SIZE, cols, rows, cells: vec![Vec::new(); cols * rows] }
    }

    /// An index of `pieces` over `land`.
    pub fn build(pieces: &[Piece], land: &Land) -> Index {
        let mut index = Index::new(land);
        for (i, p) in pieces.iter().enumerate() {
            index.add(i as u32, &p.hull.bounds);
        }
        index
    }

    /// List box `i`, whose bounds are `bounds`, in every bucket it reaches into. Boxes added in
    /// the order of their indices list as [`Index::build`] lists them.
    pub fn add(&mut self, i: u32, bounds: &Aabb) {
        let (c0, r0) = self.cell(bounds.min.x, bounds.min.z);
        let (c1, r1) = self.cell(bounds.max.x, bounds.max.z);
        for r in r0..=r1 {
            for c in c0..=c1 {
                self.cells[r * self.cols + c].push(i);
            }
        }
    }

    fn cell(&self, x: f32, z: f32) -> (usize, usize) {
        let c = ((x - self.origin[0]) / self.size).floor();
        let r = ((z - self.origin[1]) / self.size).floor();
        (c.clamp(0.0, (self.cols - 1) as f32) as usize, r.clamp(0.0, (self.rows - 1) as f32) as usize)
    }

    /// The boxes that may reach over the point `(x, z)`, at any height: every one whose extent on
    /// the ground holds it, and some that do not (callers test them), ascending when they were
    /// added in the order of their indices ([`Index::build`]; a town's always are). A point
    /// beyond the land asks its nearest edge bucket. An index and a borrowed slice: what is asked
    /// of every point a burning roof or a body's feet stand over.
    pub fn at(&self, x: f32, z: f32) -> &[u32] {
        let (c, r) = self.cell(x, z);
        &self.cells[r * self.cols + c]
    }

    /// Whether `hit` holds for any box listed in the buckets `bounds` reaches into, asked bucket
    /// by bucket with no list made (a box in several may be asked again): every box whose bounds
    /// overlap `bounds` across the ground is asked.
    pub fn any_near(&self, bounds: &Aabb, mut hit: impl FnMut(u32) -> bool) -> bool {
        let (c0, r0) = self.cell(bounds.min.x, bounds.min.z);
        let (c1, r1) = self.cell(bounds.max.x, bounds.max.z);
        (r0..=r1).any(|r| (c0..=c1).any(|c| self.cells[r * self.cols + c].iter().any(|&i| hit(i))))
    }

    /// Every box listed in the buckets a horizontal rectangle touches (one in several buckets
    /// as often).
    fn gather(&self, x0: f32, z0: f32, x1: f32, z1: f32, out: &mut Vec<u32>) {
        let (c0, r0) = self.cell(x0, z0);
        let (c1, r1) = self.cell(x1, z1);
        for r in r0..=r1 {
            for c in c0..=c1 {
                out.extend_from_slice(&self.cells[r * self.cols + c]);
            }
        }
    }

    /// The pieces whose boxes overlap `bounds` grown by `margin`, by index, in order.
    pub fn overlapping(&self, pieces: &[Piece], bounds: &Aabb, margin: f32) -> Vec<u32> {
        let m = Vec3::new(margin, margin, margin);
        let grown = Aabb { min: bounds.min - m, max: bounds.max + m };
        let mut found = Vec::new();
        self.gather(grown.min.x, grown.min.z, grown.max.x, grown.max.z, &mut found);
        found.sort_unstable();
        found.dedup();
        found.retain(|&i| pieces[i as usize].hull.bounds.overlaps(&grown));
        found
    }

    /// The pieces a segment from `a` to `b` may meet (boxes within `margin` of the buckets along
    /// it), by index, in order.
    pub fn along(&self, pieces: &[Piece], a: Vec3, b: Vec3, margin: f32) -> Vec<u32> {
        let mut found = Vec::new();
        self.each_along(pieces, a, b, margin, |i| {
            found.push(i);
            false
        });
        found.sort_unstable();
        found.dedup();
        found
    }

    /// Whether `hit` holds for any of the pieces [`Index::along`] lists, asked bucket by bucket
    /// as they are met, with no list made (a piece in several buckets may be asked again):
    /// what a line of sight asks, many times a state.
    pub fn any_along(&self, pieces: &[Piece], a: Vec3, b: Vec3, margin: f32, hit: impl FnMut(u32) -> bool) -> bool {
        self.each_along(pieces, a, b, margin, hit)
    }

    /// Each piece of [`Index::along`] (repeats included) to `f`, until it says to stop; whether
    /// it did.
    fn each_along(&self, pieces: &[Piece], a: Vec3, b: Vec3, margin: f32, mut f: impl FnMut(u32) -> bool) -> bool {
        let (dx, dz) = (b.x - a.x, b.z - a.z);
        let length = (dx * dx + dz * dz).sqrt();
        let steps = ((length / (self.size * 0.5)).ceil() as usize).max(1);
        let (lo, hi) = (a.min(b), a.max(b));
        let m = Vec3::new(margin, margin, margin);
        let span = Aabb { min: lo - m, max: hi + m };
        for k in 0..steps {
            let (t0, t1) = (k as f32 / steps as f32, (k + 1) as f32 / steps as f32);
            let (xa, za) = (a.x + dx * t0, a.z + dz * t0);
            let (xb, zb) = (a.x + dx * t1, a.z + dz * t1);
            let (c0, r0) = self.cell(min(xa, xb) - margin, min(za, zb) - margin);
            let (c1, r1) = self.cell(max(xa, xb) + margin, max(za, zb) + margin);
            for r in r0..=r1 {
                for c in c0..=c1 {
                    for &i in &self.cells[r * self.cols + c] {
                        if pieces[i as usize].hull.bounds.overlaps(&span) && f(i) {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }
}
