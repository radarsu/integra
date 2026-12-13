//! The body's own surface as a distance field, for parts worn on it (`"skin"`): a top, a vest, a
//! bodice, a breastplate that follow the body exactly, with a real thickness and real hems.
//!
//! A part with `"skin": offset` is the imported meshes' surface pushed out by `offset` metres,
//! kept inside the part's own shape (which then only says *where* it is worn: a box from the
//! collarbones to the waist is a top). Its edges, where the shape cuts the layer, are hems rounded
//! over about the layer's thickness. Being solid down into the body, it covers the skin under it
//! (the mesh is culled there), so nothing shows through however it moves.
//!
//! The field is sampled once per bake on a grid over the region the skin parts cover: in a band
//! around the surface, the distance to the nearest triangle, signed by the surface's (interpolated)
//! normal there; beyond the band, only the sign, carried in from the band (inside the body or out).

use std::collections::VecDeque;

use integra_math::vec::closest_on_triangle;

use crate::math::V3;

/// The thickest a worn layer may be: the field is exact this far out (and a little more).
pub const MAX_OFFSET: f32 = 0.03;

/// The body's signed distance (negative inside), sampled on a grid.
pub struct SkinField {
    origin: V3,
    cell: f32,
    n: [usize; 3],
    /// Distances beyond the band are ±`band`.
    band: f32,
    values: Vec<f32>,
}

impl std::fmt::Debug for SkinField {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SkinField({}×{}×{} at {} m)", self.n[0], self.n[1], self.n[2], self.cell)
    }
}

/// A triangle mesh's surface: positions, smooth vertex normals, triangles.
pub struct Surface {
    pub positions: Vec<V3>,
    pub normals: Vec<V3>,
    pub triangles: Vec<[u32; 3]>,
}

impl SkinField {
    /// The field of `surface` over the box `lo`..`hi`, `cell` metres apart, exact within `band`.
    pub fn new(surface: &Surface, lo: V3, hi: V3, cell: f32, band: f32) -> SkinField {
        let origin = lo - V3::splat(cell);
        let size = hi + V3::splat(cell) - origin;
        let n = [size.x, size.y, size.z].map(|s| (s / cell).ceil().max(1.0) as usize + 1);
        let count = n[0] * n[1] * n[2];
        // Per cell: the nearest facet's squared distance (which facet is nearest), and the squared
        // distance to the curved surface there.
        let mut nearest = vec![f32::INFINITY; count];
        let mut best = vec![f32::INFINITY; count];
        let mut sign = vec![0i8; count];
        let index = |i: usize, j: usize, k: usize| (k * n[1] + j) * n[0] + i;
        let reach = band + cell;
        let wide = |v: V3| v.to_array().map(f64::from);
        for t in &surface.triangles {
            let [a, b, c] = t.map(|i| surface.positions[i as usize]);
            let tlo = a.min(b).min(c) - V3::splat(reach);
            let thi = a.max(b).max(c) + V3::splat(reach);
            let range = |axis: usize, l: f32, h: f32| {
                let o = [origin.x, origin.y, origin.z][axis];
                let from = ((l - o) / cell).floor().max(0.0) as usize;
                let to = (((h - o) / cell).ceil().max(0.0) as usize).min(n[axis] - 1);
                (from, to)
            };
            let (i0, i1) = range(0, tlo.x, thi.x);
            let (j0, j1) = range(1, tlo.y, thi.y);
            let (k0, k1) = range(2, tlo.z, thi.z);
            if i0 > i1
                || j0 > j1
                || k0 > k1
                || tlo.x > origin.x + size.x
                || tlo.y > origin.y + size.y
                || tlo.z > origin.z + size.z
            {
                continue;
            }
            let [na, nb, nc] = t.map(|i| surface.normals[i as usize]);
            let (a64, b64, c64) = (wide(a), wide(b), wide(c));
            for k in k0..=k1 {
                for j in j0..=j1 {
                    for i in i0..=i1 {
                        let p = origin + V3::new(i as f32, j as f32, k as f32) * cell;
                        let (q, w) = closest_on_triangle(wide(p), a64, b64, c64);
                        let (q, w) = (V3::from(q.map(|v| v as f32)), w.map(|v| v as f32));
                        let flat = (p - q).dot(p - q);
                        let at = index(i, j, k);
                        if flat < nearest[at] && flat <= reach * reach {
                            nearest[at] = flat;
                            // The nearest point on the curved surface the mesh stands for (Phong
                            // tessellation over its vertex normals), not on its flat facets: an
                            // offset of flat facets shows the body's polygons on every garment.
                            let project = |v: V3, n: V3| q - n * (q - v).dot(n);
                            let curved = project(a, na) * w[0] + project(b, nb) * w[1] + project(c, nc) * w[2];
                            let q = q + (curved - q) * 0.75;
                            let normal = na * w[0] + nb * w[1] + nc * w[2];
                            best[at] = (p - q).dot(p - q);
                            sign[at] = if (p - q).dot(normal) < 0.0 { -1 } else { 1 };
                        }
                    }
                }
            }
        }
        // Beyond the band, carry the sign in from it: the band separates inside from outside.
        let mut queue: VecDeque<usize> = (0..count).filter(|&i| sign[i] != 0).collect();
        while let Some(at) = queue.pop_front() {
            let (i, j, k) = (at % n[0], (at / n[0]) % n[1], at / (n[0] * n[1]));
            let mut visit = |ii: usize, jj: usize, kk: usize| {
                let next = index(ii, jj, kk);
                if sign[next] == 0 {
                    sign[next] = sign[at];
                    queue.push_back(next);
                }
            };
            if i > 0 {
                visit(i - 1, j, k);
            }
            if i + 1 < n[0] {
                visit(i + 1, j, k);
            }
            if j > 0 {
                visit(i, j - 1, k);
            }
            if j + 1 < n[1] {
                visit(i, j + 1, k);
            }
            if k > 0 {
                visit(i, j, k - 1);
            }
            if k + 1 < n[2] {
                visit(i, j, k + 1);
            }
        }
        let values = best
            .iter()
            .zip(&sign)
            .map(|(&d2, &s)| {
                let s = if s < 0 { -1.0 } else { 1.0 };
                s * if d2.is_finite() { d2.sqrt().min(band) } else { band }
            })
            .collect();
        SkinField { origin, cell, n, band, values }
    }

    /// Signed distance to the surface at `p` (`band` outside the grid). Cubic B-spline
    /// interpolation: smooth to the second derivative, so the normals of what is worn on it (taken
    /// from its gradient) shade smoothly instead of in flat squares one cell wide, and the grid's
    /// own steps are smoothed away.
    pub fn distance(&self, p: V3) -> f32 {
        let g = (p - self.origin) / self.cell;
        let [nx, ny, nz] = self.n;
        if g.x < 0.0
            || g.y < 0.0
            || g.z < 0.0
            || g.x > (nx - 1) as f32
            || g.y > (ny - 1) as f32
            || g.z > (nz - 1) as f32
        {
            return self.band;
        }
        // Deep inside or far out (most of what a region holds): the band's value, as it is.
        let near = self.values[((g.z.round() as usize) * ny + g.y.round() as usize) * nx + g.x.round() as usize];
        if near.abs() >= self.band * 0.999 {
            return near;
        }
        let weights = |t: f32| {
            let t2 = t * t;
            let t3 = t2 * t;
            [
                (1.0 - t).powi(3) / 6.0,
                (3.0 * t3 - 6.0 * t2 + 4.0) / 6.0,
                (-3.0 * t3 + 3.0 * t2 + 3.0 * t + 1.0) / 6.0,
                t3 / 6.0,
            ]
        };
        let (i, j, k) = (g.x.floor() as isize, g.y.floor() as isize, g.z.floor() as isize);
        let (wx, wy, wz) = (weights(g.x - i as f32), weights(g.y - j as f32), weights(g.z - k as f32));
        let clamp = |v: isize, n: usize| v.clamp(0, n as isize - 1) as usize;
        let mut sum = 0.0;
        for (c, &w3) in wz.iter().enumerate() {
            let kk = clamp(k + c as isize - 1, nz);
            for (b, &w2) in wy.iter().enumerate() {
                let jj = clamp(j + b as isize - 1, ny);
                let row = (kk * ny + jj) * nx;
                let mut line = 0.0;
                for (a, &w1) in wx.iter().enumerate() {
                    line += w1 * self.values[row + clamp(i + a as isize - 1, nx)];
                }
                sum += line * w2 * w3;
            }
        }
        sum
    }
}
