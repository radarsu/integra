//! A convex solid as contacts need it: its corners, its faces with the corners round them, and its
//! edges, in place, so making and turning one allocates nothing.

use super::Turn;
use integra_kernel::math::{Aabb, Vec3};
use integra_spatial::{Hull, Plane};

/// The most faces of a hull, and the most corners and edges a solid of so many faces has (Euler).
pub const FACES: usize = 6 + Hull::CUTS;
pub const CORNERS: usize = 2 * FACES - 4;
pub const EDGES: usize = 3 * FACES - 6;
/// Two corners nearer than this are one, metres.
const APART: f32 = 2e-4;
/// Corners are gone over so many at a time.
const LANES: usize = 8;
const ROWS: usize = CORNERS.div_ceil(LANES);

/// A face: its plane, and the corners round it counter-clockwise seen from outside.
#[derive(Clone, Copy, Default)]
pub struct Side {
    pub normal: Vec3,
    pub offset: f32,
    around: [u8; FACES],
    count: u8,
}

impl Side {
    pub fn around(&self) -> &[u8] {
        &self.around[..self.count as usize]
    }
}

/// An edge: its two corners, and which of the block's directions it runs along.
#[derive(Clone, Copy, Default)]
pub struct Edge {
    pub ends: [u8; 2],
    pub way: u8,
}

/// A convex solid somewhere.
#[derive(Clone, Copy)]
pub struct Block {
    /// Its corners' coordinates, by axis, [`LANES`] together: past the last, the first again, so whole rows are
    /// read ([`Block::span`]).
    corners: [[[f32; LANES]; 3]; ROWS],
    sides: [Side; FACES],
    edges: [Edge; EDGES],
    ways: [Vec3; EDGES],
    counts: [u8; 4],
    pub bounds: Aabb,
}

impl Block {
    /// A hull as it stands.
    pub fn of(hull: &Hull) -> Block {
        let mut block = Block {
            corners: [[[0.0; LANES]; 3]; ROWS],
            sides: [Side::default(); FACES],
            edges: [Edge::default(); EDGES],
            ways: [Vec3::ZERO; EDGES],
            counts: [0; 4],
            bounds: hull.bounds,
        };
        if hull.is_box() {
            block.boxed(&hull.bounds);
        } else {
            hull.each_face(|plane, points| block.side(plane, points));
            block.join();
            block.pad();
        }
        block
    }

    /// A box: no cutting out.
    fn boxed(&mut self, b: &Aabb) {
        for (axis, (lo, hi)) in [(b.min.x, b.max.x), (b.min.y, b.max.y), (b.min.z, b.max.z)].into_iter().enumerate() {
            self.corners[0][axis] = std::array::from_fn(|k| if k >> axis & 1 == 1 { hi } else { lo });
        }
        // Corners by their bits (x 1, y 2, z 4), in `integra_spatial::hull::BOX_NORMALS`' order.
        const AROUND: [[u8; 4]; 6] =
            [[0, 4, 6, 2], [1, 3, 7, 5], [0, 1, 5, 4], [2, 6, 7, 3], [0, 2, 3, 1], [4, 5, 7, 6]];
        let hull = Hull::boxed(*b);
        for ((side, plane), around) in self.sides.iter_mut().zip(hull.planes()).zip(AROUND) {
            (side.normal, side.offset, side.count) = (plane.normal, plane.offset, 4);
            side.around[..4].copy_from_slice(&around);
        }
        const X: [u8; 4] = [0, 2, 4, 6];
        const Y: [u8; 4] = [0, 1, 4, 5];
        const Z: [u8; 4] = [0, 1, 2, 3];
        for (way, (starts, bit)) in [(X, 1u8), (Y, 2), (Z, 4)].into_iter().enumerate() {
            for (k, start) in starts.into_iter().enumerate() {
                self.edges[way * 4 + k] = Edge { ends: [start, start | bit], way: way as u8 };
            }
        }
        self.ways[..3].copy_from_slice(&[Vec3::new(1.0, 0.0, 0.0), Vec3::UP, Vec3::new(0.0, 0.0, 1.0)]);
        self.counts = [8, 6, 12, 3];
    }

    fn side(&mut self, plane: Plane, points: &[Vec3]) {
        if self.counts[1] as usize == FACES {
            return;
        }
        let mut side = Side { normal: plane.normal, offset: plane.offset, ..Side::default() };
        for p in points {
            let known = self.corners().position(|q| (q - *p).length_squared() < APART * APART);
            let index = match known {
                Some(index) => index as u8,
                None if (self.counts[0] as usize) < CORNERS => {
                    self.place(self.counts[0], *p);
                    self.counts[0] += 1;
                    self.counts[0] - 1
                }
                None => continue,
            };
            if !side.around().contains(&index) && (side.count as usize) < FACES {
                side.around[side.count as usize] = index;
                side.count += 1;
            }
        }
        if side.count >= 3 {
            self.sides[self.counts[1] as usize] = side;
            self.counts[1] += 1;
        }
    }

    /// Its edges, once each, from the corners round its sides.
    fn join(&mut self) {
        for s in 0..self.counts[1] as usize {
            let side = self.sides[s];
            for k in 0..side.around().len() {
                let (a, b) = (side.around[k], side.around()[(k + 1) % side.around().len()]);
                let known = self.edges().iter().any(|e| e.ends == [b, a] || e.ends == [a, b]);
                if known || self.counts[2] as usize == EDGES {
                    continue;
                }
                let along = (self.corner(b) - self.corner(a)).normalize_or_zero();
                let way = self.ways().iter().position(|w| w.cross(along).length_squared() < 1e-6);
                let way = way.unwrap_or_else(|| {
                    self.ways[self.counts[3] as usize] = along;
                    self.counts[3] += 1;
                    self.counts[3] as usize - 1
                });
                self.edges[self.counts[2] as usize] = Edge { ends: [a, b], way: way as u8 };
                self.counts[2] += 1;
            }
        }
    }

    /// Repeat the first corner past the last, to the end of its row.
    fn pad(&mut self) {
        for k in self.counts[0]..self.counts[0].next_multiple_of(LANES as u8) {
            self.place(k, self.corner(0));
        }
    }

    fn place(&mut self, k: u8, at: Vec3) {
        let (row, lane) = (k as usize / LANES, k as usize % LANES);
        for axis in 0..3 {
            self.corners[row][axis][lane] = at.axis(axis);
        }
    }

    pub fn corners(&self) -> impl ExactSizeIterator<Item = Vec3> {
        (0..self.counts[0]).map(|k| self.corner(k))
    }

    /// Those rows of corners that hold any.
    fn rows(&self) -> usize {
        (self.counts[0] as usize).div_ceil(LANES)
    }

    /// Its faces: none for a sliver so thin that its corners across are one.
    pub fn sides(&self) -> &[Side] {
        &self.sides[..self.counts[1] as usize]
    }

    pub fn edges(&self) -> &[Edge] {
        &self.edges[..self.counts[2] as usize]
    }

    /// Every direction its edges run in, once each.
    pub fn ways(&self) -> &[Vec3] {
        &self.ways[..self.counts[3] as usize]
    }

    pub fn corner(&self, k: u8) -> Vec3 {
        let ([x, y, z], lane) = (&self.corners[k as usize / LANES], k as usize % LANES);
        Vec3::new(x[lane], y[lane], z[lane])
    }

    /// The same block turned about the origin, then moved to `at`.
    pub fn placed(&self, turn: Turn, at: Vec3) -> Block {
        let mut out = *self;
        let (mut lo, mut hi) = ([[f32::MAX; LANES]; 3], [[f32::MIN; LANES]; 3]);
        let Turn { x: qx, y: qy, z: qz, w } = turn;
        for [xs, ys, zs] in &mut out.corners[..self.rows()] {
            for l in 0..LANES {
                // [`Turn::of`], a row at a time.
                let (x, y, z) = (xs[l], ys[l], zs[l]);
                let (tx, ty, tz) = ((qy * z - qz * y) * 2.0, (qz * x - qx * z) * 2.0, (qx * y - qy * x) * 2.0);
                xs[l] = x + tx * w + (qy * tz - qz * ty) + at.x;
                ys[l] = y + ty * w + (qz * tx - qx * tz) + at.y;
                zs[l] = z + tz * w + (qx * ty - qy * tx) + at.z;
            }
            for ((row, lo), hi) in [&*xs, ys, zs].into_iter().zip(&mut lo).zip(&mut hi) {
                widen(row, lo, hi);
            }
        }
        for side in &mut out.sides[..self.counts[1] as usize] {
            side.normal = turn.of(side.normal);
            side.offset += side.normal.dot(at);
        }
        for way in &mut out.ways[..self.counts[3] as usize] {
            *way = turn.of(*way);
        }
        let ends = [0, 1, 2].map(|axis| ends(&lo[axis], &hi[axis]));
        let corner = |end: fn((f32, f32)) -> f32| Vec3::new(end(ends[0]), end(ends[1]), end(ends[2]));
        out.bounds = Aabb { min: corner(|e| e.0), max: corner(|e| e.1) };
        out
    }

    /// The least and the most of its corners along `n`.
    #[inline]
    pub fn span(&self, n: Vec3) -> (f32, f32) {
        let (mut lo, mut hi) = ([f32::MAX; LANES], [f32::MIN; LANES]);
        for [x, y, z] in &self.corners[..self.rows()] {
            widen(&std::array::from_fn(|l| x[l] * n.x + y[l] * n.y + z[l] * n.z), &mut lo, &mut hi);
        }
        ends(&lo, &hi)
    }

    /// Its volume, the middle of its mass, and per kilogram how hard it is to turn about its own
    /// axes through that middle (the products of inertia, small for what is near symmetric, left
    /// out).
    pub fn mass(&self) -> (f32, Vec3, Vec3) {
        let o = self.bounds.center();
        if self.sides().is_empty() {
            // A sliver without a face: as if spread evenly through its box, so that it turns as the
            // rod it is.
            let size = self.bounds.max - self.bounds.min;
            let through = Vec3::new(size.x * size.x, size.y * size.y, size.z * size.z) * (1.0 / 12.0);
            return (1e-9, o, Vec3::new(through.y + through.z, through.x + through.z, through.x + through.y));
        }
        let (mut volume, mut first, mut second) = (0.0f32, Vec3::ZERO, Vec3::ZERO);
        // A tetrahedron from the middle to each triangle of each face.
        for side in self.sides() {
            let around = side.around();
            let a = self.corner(around[0]) - o;
            for k in 1..around.len() - 1 {
                let (b, c) = (self.corner(around[k]) - o, self.corner(around[k + 1]) - o);
                let six = a.dot(b.cross(c));
                volume += six / 6.0;
                first += (a + b + c) * (six / 24.0);
                let square = |p: fn(Vec3) -> f32| {
                    let (a, b, c) = (p(a), p(b), p(c));
                    (a * a + b * b + c * c + a * b + b * c + c * a) * (six / 60.0)
                };
                second += Vec3::new(square(|v| v.x), square(|v| v.y), square(|v| v.z));
            }
        }
        let volume = if volume > 1e-9 { volume } else { 1e-9 };
        let middle = first * (1.0 / volume);
        let own = |second: f32, m: f32| {
            let s =
                second / volume - if integra_kernel::fault!("physics.mass_spread_about_the_box") { 0.0 } else { m * m };
            if s > 0.0 { s } else { 0.0 }
        };
        let (x, y, z) = (own(second.x, middle.x), own(second.y, middle.y), own(second.z, middle.z));
        (volume, middle + o, Vec3::new(y + z, x + z, x + y))
    }
}

/// Have `lo` and `hi` hold the least and the most met in each lane, `row`'s among them.
#[inline(always)]
fn widen(row: &[f32; LANES], lo: &mut [f32; LANES], hi: &mut [f32; LANES]) {
    for l in 0..LANES {
        lo[l] = if row[l] < lo[l] { row[l] } else { lo[l] };
        hi[l] = if row[l] > hi[l] { row[l] } else { hi[l] };
    }
}

/// The least of `lo` and the most of `hi`, by halves.
#[inline(always)]
fn ends(lo: &[f32; LANES], hi: &[f32; LANES]) -> (f32, f32) {
    let (mut lo, mut hi) = (*lo, *hi);
    for half in [4, 2, 1] {
        for l in 0..half {
            lo[l] = if lo[l + half] < lo[l] { lo[l + half] } else { lo[l] };
            hi[l] = if hi[l + half] > hi[l] { hi[l + half] } else { hi[l] };
        }
    }
    (lo[0], hi[0])
}
