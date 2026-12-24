//! Regular grids over the map, and the heightfield: how a height is read between samples.
//!
//! The map is centred on the world origin, X and Z horizontal, Y up, metres. Sample `(i, j)` sits
//! at `origin + (i, j) · cell`. Between samples a heightfield is **two triangles per cell**,
//! split along the `(i, j)`–`(i+1, j+1)` diagonal, exactly as [`crate::mesh`] draws it, so what a
//! body stands on is what a player sees.

use integra_kernel::math::Vec3;
use serde::{Deserialize, Serialize};

use crate::num::{clamp, max, min};

/// Values on the sample points of a map, row by row (`index = j · nx + i`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Grid<T> {
    pub nx: usize,
    pub nz: usize,
    pub data: Vec<T>,
}

impl<T: Copy> Grid<T> {
    pub fn new(nx: usize, nz: usize, value: T) -> Self {
        Grid { nx, nz, data: vec![value; nx * nz] }
    }

    #[inline]
    pub fn index(&self, i: usize, j: usize) -> usize {
        j * self.nx + i
    }

    #[inline]
    pub fn get(&self, i: usize, j: usize) -> T {
        self.data[j * self.nx + i]
    }

    #[inline]
    pub fn set(&mut self, i: usize, j: usize, value: T) {
        self.data[j * self.nx + i] = value;
    }

    /// `(i, j)` of a flat index.
    #[inline]
    pub fn coords(&self, index: usize) -> (usize, usize) {
        (index % self.nx, index / self.nx)
    }

    pub fn len(&self) -> usize {
        self.data.len()
    }

    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    /// The up to four edge-sharing neighbours of a sample.
    pub fn neighbours4(&self, index: usize) -> impl Iterator<Item = usize> + use<T> {
        let (i, j) = self.coords(index);
        let (nx, nz) = (self.nx, self.nz);
        [
            (i > 0).then(|| index - 1),
            (i + 1 < nx).then(|| index + 1),
            (j > 0).then(|| index - nx),
            (j + 1 < nz).then(|| index + nx),
        ]
        .into_iter()
        .flatten()
    }

    /// The up to eight neighbours of a sample, with their distance in cells (1 or √2).
    pub fn neighbours8(&self, index: usize) -> impl Iterator<Item = (usize, f32)> + use<T> {
        let (i, j) = (self.coords(index).0 as isize, self.coords(index).1 as isize);
        let (nx, nz) = (self.nx as isize, self.nz as isize);
        const OFFSETS: [(isize, isize, f32); 8] = [
            (-1, 0, 1.0),
            (1, 0, 1.0),
            (0, -1, 1.0),
            (0, 1, 1.0),
            (-1, -1, std::f32::consts::SQRT_2),
            (1, -1, std::f32::consts::SQRT_2),
            (-1, 1, std::f32::consts::SQRT_2),
            (1, 1, std::f32::consts::SQRT_2),
        ];
        OFFSETS.into_iter().filter_map(move |(di, dj, d)| {
            let (a, b) = (i + di, j + dj);
            (a >= 0 && b >= 0 && a < nx && b < nz).then_some(((b * nx + a) as usize, d))
        })
    }
}

/// Where a grid lies in the world.
///
/// Laid out as declared: a lookup may subtract the origin and divide by the cell four lanes at a time,
/// and with the counts beside the origin the lanes nobody reads would divide their bits as subnormal
/// numbers, tens of times slower.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[repr(C)]
pub struct Frame {
    /// World `(x, z)` of sample `(0, 0)`.
    pub origin: [f32; 2],
    /// Metres between samples.
    pub cell: f32,
    pub nx: usize,
    pub nz: usize,
}

impl Frame {
    /// A grid of `size` metres centred on the origin, `cell` metres between samples.
    pub fn centred(size: [f32; 2], cell: f32) -> Frame {
        let nx = (size[0] / cell).round() as usize + 1;
        let nz = (size[1] / cell).round() as usize + 1;
        let origin = [-((nx - 1) as f32 * cell) * 0.5, -((nz - 1) as f32 * cell) * 0.5];
        Frame { origin, cell, nx, nz }
    }

    /// World `(x, z)` of a sample.
    #[inline]
    pub fn position(&self, i: usize, j: usize) -> [f32; 2] {
        [self.origin[0] + i as f32 * self.cell, self.origin[1] + j as f32 * self.cell]
    }

    /// Continuous grid coordinates of a world point (not clamped).
    #[inline]
    pub fn to_grid(&self, x: f32, z: f32) -> (f32, f32) {
        ((x - self.origin[0]) / self.cell, (z - self.origin[1]) / self.cell)
    }

    /// The nearest sample to a world point, clamped to the grid.
    pub fn nearest(&self, x: f32, z: f32) -> (usize, usize) {
        let (gx, gz) = self.to_grid(x, z);
        (sample(gx + 0.5, self.nx - 1), sample(gz + 0.5, self.nz - 1))
    }

    /// The world rectangle the grid covers: `(min x, min z, max x, max z)`.
    pub fn bounds(&self) -> [f32; 4] {
        let far = self.position(self.nx - 1, self.nz - 1);
        [self.origin[0], self.origin[1], far[0], far[1]]
    }

    pub fn contains(&self, x: f32, z: f32) -> bool {
        let [x0, z0, x1, z1] = self.bounds();
        x >= x0 && x <= x1 && z >= z0 && z <= z1
    }

    /// The cell containing a world point (clamped), and the position inside it, each 0..1.
    #[inline]
    pub fn cell_at(&self, x: f32, z: f32) -> (usize, usize, f32, f32) {
        let (gx, gz) = self.to_grid(x, z);
        let gx = clamp(gx, 0.0, (self.nx - 1) as f32);
        let gz = clamp(gz, 0.0, (self.nz - 1) as f32);
        // Clamped, neither is negative: cut short is rounded down (and not a number is sample 0,
        // as a float cast to an index always was), with no call to `floorf`.
        let i = (gx as usize).min(self.nx - 2);
        let j = (gz as usize).min(self.nz - 2);
        (i, j, gx - i as f32, gz - j as f32)
    }
}

/// `v` rounded down as a sample index no higher than `last`: `clamp(v.floor(), 0, last)` exactly
/// (anything under 1, or not a number, is sample 0), without calling `floorf`, which a target
/// without SSE4.1 does for `f32::floor` in every lookup.
#[inline]
fn sample(v: f32, last: usize) -> usize {
    if v >= 1.0 { (v as usize).min(last) } else { 0 }
}

/// Heights in metres on a [`Frame`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Heightfield {
    pub frame: Frame,
    pub heights: Grid<f32>,
}

impl Heightfield {
    pub fn flat(frame: Frame, height: f32) -> Self {
        Heightfield { frame, heights: Grid::new(frame.nx, frame.nz, height) }
    }

    /// The height at a world point, on the mesh's triangles (clamped to the map's edge).
    pub fn height_at(&self, x: f32, z: f32) -> f32 {
        let (i, j, fx, fz) = self.frame.cell_at(x, z);
        self.height_in(i, j, fx, fz)
    }

    /// [`Heightfield::height_at`] of the point `(fx, fz)` (each 0..1) of cell `(i, j)`, as
    /// [`Frame::cell_at`] places it: for who has the cell already.
    #[inline]
    pub fn height_in(&self, i: usize, j: usize, fx: f32, fz: f32) -> f32 {
        let h = &self.heights;
        let h00 = h.get(i, j);
        let h11 = h.get(i + 1, j + 1);
        if fx >= fz || integra_kernel::fault!("terrain.height_ignores_upper_triangle") {
            let h10 = h.get(i + 1, j);
            h00 + fx * (h10 - h00) + fz * (h11 - h10)
        } else {
            let h01 = h.get(i, j + 1);
            h00 + fz * (h01 - h00) + fx * (h11 - h01)
        }
    }

    /// The slope at a sample as rise over run (central differences): 0 flat, 1 at 45°.
    pub fn slope(&self, i: usize, j: usize) -> f32 {
        let (dx, dz) = self.gradient(i, j);
        (dx * dx + dz * dz).sqrt()
    }

    /// `(∂h/∂x, ∂h/∂z)` at a sample.
    pub fn gradient(&self, i: usize, j: usize) -> (f32, f32) {
        let h = &self.heights;
        let (i0, i1) = (i.saturating_sub(1), (i + 1).min(h.nx - 1));
        let (j0, j1) = (j.saturating_sub(1), (j + 1).min(h.nz - 1));
        let dx = (h.get(i1, j) - h.get(i0, j)) / ((i1 - i0) as f32 * self.frame.cell);
        let dz = (h.get(i, j1) - h.get(i, j0)) / ((j1 - j0) as f32 * self.frame.cell);
        (dx, dz)
    }

    /// The unit surface normal at a sample.
    pub fn normal(&self, i: usize, j: usize) -> Vec3 {
        let (dx, dz) = self.gradient(i, j);
        Vec3::new(-dx, 1.0, -dz).normalize_or_zero()
    }

    /// The lowest and highest sample.
    pub fn range(&self) -> (f32, f32) {
        self.heights.data.iter().fold((f32::MAX, f32::MIN), |(lo, hi), &h| (min(lo, h), max(hi, h)))
    }
}

/// What a ray that starts under a surface meets ([`march`]): every ray along the ground says
/// which it wants.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Start {
    /// The surface it starts under, at once (`Some(0)`): whether a way from there is open (a body
    /// buried in the ground sees out of it nowhere; a camera in it is in the ground).
    Meets,
    /// Nothing (`None`): it passes out of what it starts in (a blade drawn out of the ground).
    Passes,
}

/// Where the ray `origin + t·dir` first goes into a surface, as `t`, within `max_t`; `None` if it
/// does not, and what `start` says if it starts under it. `above(p)` is how far the point `p` of
/// the ray is above the surface, negative under it: for a heightfield, `p.y` less the height
/// under `p` (or, where ground overhangs: a tunnel, a bridge, the floor under `p` itself);
/// for a solid that is there or not, any positive value outside it and any negative one in it.
/// Marches along the ray in steps of `step(p)` metres (positive) from each point `p` it reaches
/// (finer where the surface changes faster), then bisects the crossing. The one march along
/// the ground: what a heightfield, the ground through its matter and a camera ask.
pub fn march(
    origin: Vec3,
    dir: Vec3,
    max_t: f32,
    step: impl Fn(Vec3) -> f32,
    start: Start,
    above: impl Fn(Vec3) -> f32,
) -> Option<f32> {
    let at = |t: f32| origin + dir * t;
    if above(at(0.0)) < 0.0 {
        return match start {
            Start::Meets => Some(0.0),
            Start::Passes => None,
        };
    }
    let length = dir.length();
    if length == 0.0 || max_t <= 0.0 {
        return None;
    }
    let mut t0 = 0.0;
    loop {
        let t1 = min(t0 + step(at(t0)) / length, max_t);
        if above(at(t1)) <= 0.0 {
            return Some(crossing(t0, t1, |t| above(at(t))));
        }
        if t1 >= max_t {
            return None;
        }
        t0 = t1;
    }
}

/// Where between `lo`, over a surface, and `hi`, on or under it, a ray crosses it: bisected to a
/// millionth of the step between them, from the side under it. `above(t)` is how far over the
/// surface the ray is at `t`.
pub(crate) fn crossing(mut lo: f32, mut hi: f32, above: impl Fn(f32) -> f32) -> f32 {
    for _ in 0..20 {
        let mid = (lo + hi) * 0.5;
        if above(mid) > 0.0 {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    hi
}
