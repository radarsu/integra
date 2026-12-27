//! Detail baked into an imported mesh's own textures (its `occlusion` and `grain`), so a sculpted
//! body reads as skin rather than smooth plastic:
//!
//! - **Ambient occlusion** from the mesh itself: per vertex, rays over the hemisphere around its
//!   normal find the mesh within a few centimetres (an armpit, under the bust, the navel, between
//!   the fingers, behind the knee), interpolated over its triangles into the occlusion channel of
//!   its ORM map. The renderer's screen-space occlusion adds what other surfaces cast (clothes).
//! - **Grain**: fine bumps (skin's own texture, a few millimetres across) into its normal map,
//!   from noise over the surface in model space, so they are the same size everywhere however
//!   the texture is laid out, and break up highlights the way real skin does. What is finer than the
//!   texels goes on in the renderer ([`grainy`]).
//!
//! Both run after morphs, on the whole mesh as it is before parts cull it, so what clothes cover
//! still occludes what is beside it.

use crate::detail::Layer;
use crate::math::V3;
use crate::texture::Region;

/// How far a crease may be from the surface and still shade it (metres).
const REACH: f32 = 0.07;
/// Rays per vertex.
const RAYS: usize = 40;
/// Side of the grid cells rays march through (metres).
const CELL: f32 = 0.02;

/// What a mesh bakes into its textures.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Settings {
    /// 0..1: how much of the occlusion shows (0: none baked).
    pub occlusion: f32,
    /// Grain: bump size and height (metres); `None`: none.
    pub grain: Option<(f32, f32)>,
}

/// Whether a surface with the detail `layers` has a grain that goes on below its maps' texels
/// ([`crate::bake::FINE`]): skin, hide, leather, stone. Not what has a pattern of its own (a weave, a
/// knit, a brushed metal): bumps in no order would break it up, and cloth would read as crumpled paper.
pub(crate) fn grainy(layers: &[Layer]) -> bool {
    layers.iter().any(|l| matches!(l, Layer::Grain { .. }))
        && !layers.iter().any(|l| matches!(l, Layer::Weave { .. } | Layer::Knit { .. } | Layer::Brushed { .. }))
}

/// One vertex of the mesh being baked.
#[derive(Clone, Copy, Debug)]
pub struct Point {
    pub p: V3,
    pub n: V3,
    pub uv: [f32; 2],
    /// The texture region it samples (an index into the regions), if textured.
    pub region: Option<u32>,
}

/// How occluded each vertex `first + k` (for `k` in `which`) of the surface `points`/`tris` is by
/// that surface, 0..1 (as an `occlusion` of 1 bakes it): for detail baked on a mesh's untextured
/// surface, which has no textures of its own to carry it.
pub(crate) fn occlusion(points: &[Point], tris: &[[u32; 3]], first: usize, which: &[usize]) -> Vec<f32> {
    let grid = Grid::new(points, tris);
    crate::detail::run_parallel(which, |k| grid.occlusion(points, tris, first + k))
}

/// Bake `settings` into the regions the mesh's textured triangles sample.
pub fn bake(settings: Settings, points: &[Point], tris: &[[u32; 3]], regions: &mut [Region]) {
    if settings.occlusion <= 0.0 && settings.grain.is_none() {
        return;
    }
    let occlusion = if settings.occlusion > 0.0 {
        let grid = Grid::new(points, tris);
        let items: Vec<usize> = (0..points.len()).collect();
        crate::detail::run_parallel(&items, |i| {
            1.0 - settings.occlusion.clamp(0.0, 1.0) * grid.occlusion(points, tris, i)
        })
    } else {
        vec![1.0; points.len()]
    };
    // Texels per triangle, worked out in parallel, written after.
    let textured: Vec<usize> = tris
        .iter()
        .enumerate()
        .filter(|(_, t)| {
            let r = points[t[0] as usize].region;
            r.is_some() && t.iter().all(|&i| points[i as usize].region == r)
        })
        .map(|(k, _)| k)
        .collect();
    let chunks: Vec<usize> = (0..textured.len().div_ceil(256)).collect();
    let writes = crate::detail::run_parallel(&chunks, |c| {
        let mut out = Vec::new();
        for &k in &textured[c * 256..((c + 1) * 256).min(textured.len())] {
            texels(settings, points, tris[k], &occlusion, regions, &mut out);
        }
        out
    });
    for (region, at, ao, bump) in writes.into_iter().flatten() {
        let r = &mut regions[region as usize];
        let i = at as usize * 4;
        r.orm.rgba[i] = r.orm.rgba[i].min((ao * 255.0).round() as u8);
        if let Some([x, y]) = bump {
            let n = &mut r.normal.rgba[i..i + 3];
            let old = [n[0] as f32 / 127.5 - 1.0, n[1] as f32 / 127.5 - 1.0, n[2] as f32 / 127.5 - 1.0];
            let v = V3::new(old[0] + x, old[1] + y, old[2].max(0.05)).normalize();
            n.copy_from_slice(&[v.x, v.y, v.z].map(|c| ((c * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8));
        }
    }
}

/// Region, texel, occlusion and tangent-space bump of every texel triangle `t` covers.
type Write = (u32, u32, f32, Option<[f32; 2]>);

fn texels(settings: Settings, points: &[Point], t: [u32; 3], ao: &[f32], regions: &[Region], out: &mut Vec<Write>) {
    let [a, b, c] = t.map(|i| points[i as usize]);
    let region = a.region.unwrap();
    let image = &regions[region as usize].orm;
    let (w, h) = (image.width as f32, image.height as f32);
    let q = [a, b, c].map(|v| [v.uv[0] * w, v.uv[1] * h]);
    let area = (q[1][0] - q[0][0]) * (q[2][1] - q[0][1]) - (q[2][0] - q[0][0]) * (q[1][1] - q[0][1]);
    if area.abs() < 1e-9 {
        return;
    }
    // The triangle's tangent frame, as the renderer's tangents are made (along +u, and up the
    // image: `integra_mesh::tangents`).
    let (e1, e2) = (b.p - a.p, c.p - a.p);
    let (du1, dv1) = (b.uv[0] - a.uv[0], b.uv[1] - a.uv[1]);
    let (du2, dv2) = (c.uv[0] - a.uv[0], c.uv[1] - a.uv[1]);
    let det = du1 * dv2 - du2 * dv1;
    let (tt, bb) = if det.abs() > 1e-12 {
        ((e1 * dv2 - e2 * dv1) * (1.0 / det), (e1 * du2 - e2 * du1) * (1.0 / det))
    } else {
        (V3::ZERO, V3::ZERO)
    };
    let [ta, tb, tc] = t.map(|i| ao[i as usize]);
    // A texel and a half of margin, so the texels along UV seams are covered from each side.
    let grow = 1.5;
    let x0 = (q.iter().map(|p| p[0]).fold(f32::INFINITY, f32::min) - grow).floor().max(0.0) as u32;
    let x1 =
        ((q.iter().map(|p| p[0]).fold(f32::NEG_INFINITY, f32::max) + grow).ceil().max(0.0) as u32).min(image.width);
    let y0 = (q.iter().map(|p| p[1]).fold(f32::INFINITY, f32::min) - grow).floor().max(0.0) as u32;
    let y1 =
        ((q.iter().map(|p| p[1]).fold(f32::NEG_INFINITY, f32::max) + grow).ceil().max(0.0) as u32).min(image.height);
    let edge =
        |p: [f32; 2], u: [f32; 2], v: [f32; 2]| ((v[0] - u[0]) * (p[1] - u[1]) - (v[1] - u[1]) * (p[0] - u[0])) / area;
    // How far outside an edge (in texels) still counts, as a fraction of the barycentric range.
    let lengths = [0, 1, 2].map(|k| {
        let (u, v) = (q[(k + 1) % 3], q[(k + 2) % 3]);
        ((v[0] - u[0]).powi(2) + (v[1] - u[1]).powi(2)).sqrt().max(1e-6)
    });
    for y in y0..y1 {
        for x in x0..x1 {
            let p = [x as f32 + 0.5, y as f32 + 0.5];
            let mut l = [edge(p, q[1], q[2]), edge(p, q[2], q[0]), edge(p, q[0], q[1])];
            // Inside, or within the margin of an edge (its barycentric over its height).
            if (0..3).any(|k| l[k] * area.abs() / lengths[k] < -grow) {
                continue;
            }
            for v in &mut l {
                *v = v.max(0.0);
            }
            let s = l[0] + l[1] + l[2];
            if s <= 0.0 {
                continue;
            }
            let l = l.map(|v| v / s);
            let occlusion = ta * l[0] + tb * l[1] + tc * l[2];
            let bump = settings.grain.and_then(|(scale, depth)| {
                let pos = a.p * l[0] + b.p * l[1] + c.p * l[2];
                let n = (a.n * l[0] + b.n * l[1] + c.n * l[2]).normalize();
                let t = (tt - n * n.dot(tt)).normalize();
                if t == V3::ZERO || n == V3::ZERO {
                    return None;
                }
                let sign = if n.cross(t).dot(bb) < 0.0 { -1.0 } else { 1.0 };
                let bt = n.cross(t) * sign;
                let height = |p: V3| depth * grain(p * (1.0 / scale));
                let e = scale * 0.25;
                let here = height(pos);
                let dt = (height(pos + t * e) - here) / e;
                let db = (height(pos + bt * e) - here) / e;
                Some([-dt, -db])
            });
            out.push((region, y * image.width + x, occlusion, bump));
        }
    }
}

/// Skin's grain at `p` (in bump sizes), -1..1: soft rounded cells and finer pitting.
fn grain(p: V3) -> f32 {
    let cells = crate::detail::noise3(p);
    let fine = crate::detail::noise3(p * 2.7 + V3::splat(17.3));
    let pits = crate::detail::noise3(p * 6.1 + V3::splat(5.1));
    cells * 0.55 + fine * 0.3 + pits.abs() * -0.3
}

/// The mesh's triangles by grid cell, for marching rays.
struct Grid {
    lo: V3,
    dims: [usize; 3],
    cells: Vec<Vec<u32>>,
}

impl Grid {
    fn new(points: &[Point], tris: &[[u32; 3]]) -> Grid {
        let (mut lo, mut hi) = (V3::splat(f32::INFINITY), V3::splat(f32::NEG_INFINITY));
        for p in points {
            lo = lo.min(p.p);
            hi = hi.max(p.p);
        }
        let dims = [hi.x - lo.x, hi.y - lo.y, hi.z - lo.z].map(|d| ((d / CELL).ceil() as usize).max(1));
        let mut cells = vec![Vec::new(); dims[0] * dims[1] * dims[2]];
        for (k, t) in tris.iter().enumerate() {
            let [a, b, c] = t.map(|i| points[i as usize].p);
            let (l, h) = (a.min(b).min(c), a.max(b).max(c));
            let (cl, ch) = (Self::cell_of(lo, dims, l), Self::cell_of(lo, dims, h));
            for z in cl[2]..=ch[2] {
                for y in cl[1]..=ch[1] {
                    for x in cl[0]..=ch[0] {
                        cells[(z * dims[1] + y) * dims[0] + x].push(k as u32);
                    }
                }
            }
        }
        Grid { lo, dims, cells }
    }

    fn cell_of(lo: V3, dims: [usize; 3], p: V3) -> [usize; 3] {
        let d = (p - lo) * (1.0 / CELL);
        [d.x, d.y, d.z]
            .iter()
            .zip(dims)
            .map(|(&v, n)| (v.max(0.0) as usize).min(n - 1))
            .collect::<Vec<_>>()
            .try_into()
            .unwrap()
    }

    /// How occluded vertex `i` is, 0..1: the share of its hemisphere (cosine weighted) that
    /// meets the mesh within [`REACH`], nearer hits counting more.
    fn occlusion(&self, points: &[Point], tris: &[[u32; 3]], i: usize) -> f32 {
        let Point { p, n, .. } = points[i];
        if n == V3::ZERO {
            return 0.0;
        }
        let other = if n.x.abs() < 0.9 { V3::X } else { V3::Y };
        let u = (other - n * n.dot(other)).normalize();
        let v = n.cross(u);
        let origin = p + n * 0.0008;
        // Each vertex turns the pattern by its own angle, so neighbours' samples interleave.
        let turn = (i as f32 * 0.618_034).fract() * std::f32::consts::TAU;
        let mut sum = 0.0;
        for k in 0..RAYS {
            let r1 = (k as f32 + 0.5) / RAYS as f32;
            let phi = k as f32 * 2.399_963 + turn;
            let r = r1.sqrt();
            let d = (u * (r * phi.cos()) + v * (r * phi.sin()) + n * (1.0 - r1).sqrt()).normalize();
            if let Some(t) = self.nearest(points, tris, origin, d) {
                let f = 1.0 - t / REACH;
                sum += f * f;
            }
        }
        sum / RAYS as f32
    }

    /// The nearest triangle along the ray within [`REACH`], marching cell by cell.
    fn nearest(&self, points: &[Point], tris: &[[u32; 3]], o: V3, d: V3) -> Option<f32> {
        let rel = (o - self.lo) * (1.0 / CELL);
        let mut cell = [rel.x, rel.y, rel.z].map(|v| v.floor() as i64);
        let dir = [d.x, d.y, d.z];
        let step = dir.map(|c| if c >= 0.0 { 1i64 } else { -1 });
        let pos = [rel.x, rel.y, rel.z];
        // Distance along the ray (metres) to the next boundary on each axis, and per cell.
        let mut next = [0.0f32; 3];
        let mut delta = [f32::INFINITY; 3];
        for k in 0..3 {
            if dir[k].abs() > 1e-9 {
                let boundary = if step[k] > 0 { cell[k] as f32 + 1.0 } else { cell[k] as f32 };
                next[k] = (boundary - pos[k]) * CELL / dir[k];
                delta[k] = CELL / dir[k].abs();
            } else {
                next[k] = f32::INFINITY;
            }
        }
        let mut best: Option<f32> = None;
        let mut travelled = 0.0;
        while travelled <= REACH {
            let inside = (0..3).all(|k| cell[k] >= 0 && (cell[k] as usize) < self.dims[k]);
            if inside {
                let at = (cell[2] as usize * self.dims[1] + cell[1] as usize) * self.dims[0] + cell[0] as usize;
                for &t in &self.cells[at] {
                    let [a, b, c] = tris[t as usize].map(|i| points[i as usize].p);
                    if let Some(h) = intersect(o, d, a, b, c)
                        && h > 1e-4
                        && h < REACH
                        && best.is_none_or(|x| h < x)
                    {
                        best = Some(h);
                    }
                }
            }
            let k = if next[0] < next[1] {
                if next[0] < next[2] { 0 } else { 2 }
            } else if next[1] < next[2] {
                1
            } else {
                2
            };
            travelled = next[k];
            // A hit nearer than where the next cell starts cannot be beaten.
            if best.is_some_and(|x| x <= travelled) {
                break;
            }
            cell[k] += step[k];
            next[k] += delta[k];
        }
        best
    }
}

/// Möller–Trumbore: the distance along the ray to the triangle, if it is hit.
fn intersect(o: V3, d: V3, a: V3, b: V3, c: V3) -> Option<f32> {
    let (e1, e2) = (b - a, c - a);
    let p = d.cross(e2);
    let det = e1.dot(p);
    if det.abs() < 1e-12 {
        return None;
    }
    let inv = 1.0 / det;
    let s = o - a;
    let u = s.dot(p) * inv;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = s.cross(e1);
    let v = d.dot(q) * inv;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    Some(e2.dot(q) * inv)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_grain_goes_on_below_the_texel_but_never_over_a_pattern() {
        let grain = Layer::Grain { scale: 0.004, depth: 0.0003 };
        let weave = Layer::Weave { scale: 0.002, depth: 0.0002, angle: 0.0, twill: true };
        assert!(grainy(&[grain.clone()]));
        assert!(!grainy(&[]) && !grainy(&[weave.clone()]) && !grainy(&[weave, grain]));
    }
}
