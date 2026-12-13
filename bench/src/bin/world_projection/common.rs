//! Fixtures, kernels and checks shared by the native and SIMD128 world-projection arenas.
//!
//! Every engine answers integra's question: where a world point lands on the picture (uv from
//! the top left, y down) and how far in front of the eye it is, or nothing for a point nearer
//! than `NEAR` along the view or behind the eye. The oracle answers it in f64 from the camera's
//! own parameters, so every side (integra included) is checked against the same picture.

use std::hint::black_box;

use integra_math::random::Rng;
use integra_math::vec::{self as math, UP, dot, sub};
use integra_math::view::{LEAST_ASPECT, LEAST_TAN, NEAR, View};

pub const MAX: usize = 4096;
pub type P = [f32; 3];
pub type Output = Option<([f32; 2], f32)>;

/// `ahead`: points in front of the camera, a third of them off the picture. `mixed`: in front
/// or behind at random (the branch cannot be predicted). `behind`: every point behind the eye.
/// `near`: depths within a few float steps of `NEAR` (and at the eye itself), the cutoff's edge.
/// `far`: `ahead` with the camera and points 2²⁰ m from the origin (the precision contract).
pub const CASES: [&str; 5] = ["ahead", "mixed", "behind", "near", "far"];

/// A camera as the arenas hand it to every engine: where it is, what it looks at, its up, its
/// vertical field of view (radians) and the picture's aspect (width over height).
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct Camera {
    pub eye: P,
    pub target: P,
    pub up: P,
    pub fov: f32,
    pub aspect: f32,
}

impl Camera {
    pub fn view(&self) -> View {
        View::looking(self.eye, self.target, self.up, self.fov, self.aspect)
    }
}

/// The camera of `case` and its points.
pub fn fixture(case: usize, points: &mut [P]) -> Camera {
    let offset = if case == 4 { 1_048_576.0 } else { 0.0 };
    let eye = [20.0 + offset, 5.0, 40.0 - offset];
    let camera = if case == 3 {
        // At the origin looking down -z, so a point's depth is its -z exactly.
        Camera { eye: [0.0; 3], target: [0.0, 0.0, -1.0], up: UP, fov: 1.0, aspect: 16.0 / 9.0 }
    } else {
        Camera { eye, target: [offset, 2.0, -offset], up: [0.1, 1.0, 0.0], fov: 1.0, aspect: 16.0 / 9.0 }
    };
    let (eye, view) = (camera.eye, camera.view());
    let mut rng = Rng::seeded(0x9e0_0000 + case as u64);
    for (i, point) in points.iter_mut().enumerate() {
        let (depth, spread) = match case {
            1 => {
                let d = 5.0 + rng.unit() * 200.0;
                (if rng.below(2) == 0 { d } else { -d }, d)
            }
            2 => {
                let d = 5.0 + rng.unit() * 200.0;
                (-d, d)
            }
            3 => {
                // Within 0.1% of NEAR either side at random, and every eighth point at the eye.
                let d = if i % 8 == 0 { 0.0 } else { NEAR * (1.0 + rng.signed() * 1e-3) };
                (d, 0.02)
            }
            _ => {
                let d = 5.0 + rng.unit() * 200.0;
                (d, d)
            }
        };
        let (a, b) = (rng.signed() * spread, rng.signed() * spread * 0.75);
        let relative =
            math::add(math::scale(view.forward, depth), math::add(math::scale(view.right, a), math::scale(view.up, b)));
        *point = math::add(eye, relative);
    }
    camera
}

#[inline(always)]
pub fn map(points: &[P], out: &mut [Output], runs: usize, mut f: impl FnMut(P) -> Output) {
    // A single call is one call, not a one-trip loop (see vector_math/common.rs).
    if let ([one], [slot]) = (points, &mut *out) {
        for _ in 0..runs {
            *black_box(&mut *slot) = f(*black_box(one));
        }
        return;
    }
    for _ in 0..runs {
        for (&p, o) in black_box(points).iter().zip(black_box(&mut *out)) {
            *o = f(p);
        }
    }
}

/// `View::project` before lucid-anchor-aogb (`cd8078da9`): the basis prepared, the lens not: the
/// half field of view's tangent and both divisions per point.
#[derive(Clone, Copy)]
pub struct Previous {
    view: View,
    fov_y: f32,
    aspect: f32,
}

impl Previous {
    pub fn new(c: &Camera) -> Previous {
        Previous { view: c.view(), fov_y: c.fov, aspect: c.aspect }
    }

    #[inline]
    pub fn project(&self, point: P) -> Output {
        let v = &self.view;
        let d = sub(point, v.eye);
        let depth = dot(d, v.forward);
        if depth.is_nan() || depth < NEAR {
            return None;
        }
        let tan = (self.fov_y * 0.5).tan().max(LEAST_TAN);
        let x = dot(d, v.right) / (depth * tan * self.aspect.max(LEAST_ASPECT));
        let y = dot(d, v.up) / (depth * tan);
        Some(([0.5 + 0.5 * x, 0.5 - 0.5 * y], depth))
    }
}

/// The lens scale `View::looking` prepares (its field is private): half the focal length over
/// the aspect, and minus half of it (y down the picture).
pub fn lens(c: &Camera) -> [f32; 2] {
    let vertical = 0.5 / (c.fov * 0.5).tan().max(LEAST_TAN);
    [vertical / c.aspect.max(LEAST_ASPECT), -vertical]
}

/// `View::project` as this session found it (lucid-anchor-aogb), frozen: scalar, the NaN test
/// and the cutoff as two comparisons.
#[derive(Clone, Copy)]
pub struct Frozen {
    view: View,
    scale: [f32; 2],
}

impl Frozen {
    pub fn new(c: &Camera) -> Frozen {
        Frozen { view: c.view(), scale: lens(c) }
    }

    #[inline]
    pub fn project(&self, point: P) -> Output {
        let v = &self.view;
        let d = sub(point, v.eye);
        let depth = dot(d, v.forward);
        if depth.is_nan() || depth < NEAR {
            return None;
        }
        let inverse_depth = 1.0 / depth;
        let x = dot(d, v.right) * (self.scale[0] * inverse_depth);
        let y = dot(d, v.up) * (self.scale[1] * inverse_depth);
        Some(([0.5 + x, 0.5 + y], depth))
    }

    /// Research: the same with one comparison (`!(depth >= NEAR)`), still scalar.
    #[inline]
    pub fn project_single(&self, point: P) -> Output {
        let v = &self.view;
        let d = sub(point, v.eye);
        let depth = dot(d, v.forward);
        if !(depth >= NEAR) {
            return None;
        }
        let inverse_depth = 1.0 / depth;
        let x = dot(d, v.right) * (self.scale[0] * inverse_depth);
        let y = dot(d, v.up) * (self.scale[1] * inverse_depth);
        Some(([0.5 + x, 0.5 + y], depth))
    }
}

/// Research: all three dot products in four lanes (`[right, up, forward]` as columns of the
/// transposed basis, the offset from the eye packed too), the cutoff on lane 2. The same
/// products and sums as `dot`, so the same bits; but a point behind pays for all three.
#[derive(Clone, Copy)]
pub struct Columns {
    eye: [f32; 4],
    columns: [[f32; 4]; 3],
    scale: [f32; 4],
}

impl Columns {
    pub fn new(c: &Camera) -> Columns {
        let v = c.view();
        let [sx, sy] = lens(c);
        Columns {
            eye: [v.eye[0], v.eye[1], v.eye[2], 0.0],
            columns: std::array::from_fn(|k| [v.right[k], v.up[k], v.forward[k], 0.0]),
            scale: [sx, sy, 0.0, 0.0],
        }
    }

    #[inline]
    pub fn project(&self, p: P) -> Output {
        simd::columns(self, p)
    }
}

/// Research: `Columns` with the lens folded into the basis (`right·sx`, `up·sy`) and one packed
/// division by the depth: a product fewer per coordinate, different rounding (the folded axes
/// round once more), so different bits.
#[derive(Clone, Copy)]
pub struct Folded {
    eye: [f32; 4],
    columns: [[f32; 4]; 3],
}

impl Folded {
    pub fn new(c: &Camera) -> Folded {
        let v = c.view();
        let [sx, sy] = lens(c);
        Folded {
            eye: [v.eye[0], v.eye[1], v.eye[2], 0.0],
            columns: std::array::from_fn(|k| [v.right[k] * sx, v.up[k] * sy, v.forward[k], 0.0]),
        }
    }

    #[inline]
    pub fn project(&self, p: P) -> Output {
        simd::folded(self, p)
    }
}

// Lanes by value (`transmute`), not `_mm_loadu_ps` / `_mm_storeu_ps`: those copy through
// `ptr::copy_nonoverlapping`, whose debug-build precondition checks cost more than the kernel.
#[cfg(target_arch = "x86_64")]
mod simd {
    use super::{Columns, Folded, NEAR, Output, P};
    use std::arch::x86_64::*;
    use std::mem::transmute;

    #[inline(always)]
    fn transform(eye: [f32; 4], c: &[[f32; 4]; 3], p: P) -> __m128 {
        // SAFETY: SSE2 is in the x86-64 baseline; the lane casts preserve every bit.
        unsafe {
            let d = _mm_sub_ps(_mm_setr_ps(p[0], p[1], p[2], 0.0), transmute::<[f32; 4], __m128>(eye));
            let x = _mm_mul_ps(_mm_shuffle_ps(d, d, 0x00), transmute::<[f32; 4], __m128>(c[0]));
            let y = _mm_mul_ps(_mm_shuffle_ps(d, d, 0x55), transmute::<[f32; 4], __m128>(c[1]));
            let z = _mm_mul_ps(_mm_shuffle_ps(d, d, 0xaa), transmute::<[f32; 4], __m128>(c[2]));
            _mm_add_ps(_mm_add_ps(x, y), z)
        }
    }

    #[inline(always)]
    pub fn columns(k: &Columns, p: P) -> Output {
        let v = transform(k.eye, &k.columns, p);
        // SAFETY: SSE2 is in the x86-64 baseline; the lane casts preserve every bit.
        unsafe {
            let depth = _mm_cvtss_f32(_mm_movehl_ps(v, v));
            if !(depth >= NEAR) {
                return None;
            }
            let s = _mm_mul_ps(transmute::<[f32; 4], __m128>(k.scale), _mm_set1_ps(1.0 / depth));
            let [u, v, _, _] = transmute::<__m128, [f32; 4]>(_mm_add_ps(_mm_set1_ps(0.5), _mm_mul_ps(v, s)));
            Some(([u, v], depth))
        }
    }

    #[inline(always)]
    pub fn folded(k: &Folded, p: P) -> Output {
        let v = transform(k.eye, &k.columns, p);
        // SAFETY: SSE2 is in the x86-64 baseline; the lane casts preserve every bit.
        unsafe {
            let depth = _mm_cvtss_f32(_mm_movehl_ps(v, v));
            if !(depth >= NEAR) {
                return None;
            }
            let [u, v, _, _] =
                transmute::<__m128, [f32; 4]>(_mm_add_ps(_mm_set1_ps(0.5), _mm_div_ps(v, _mm_set1_ps(depth))));
            Some(([u, v], depth))
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod simd {
    use super::{Columns, Folded, NEAR, Output, P};
    use std::arch::wasm32::*;

    #[inline(always)]
    fn lanes(a: [f32; 4]) -> v128 {
        // SAFETY: the lane cast preserves every bit.
        unsafe { std::mem::transmute(a) }
    }

    #[inline(always)]
    fn transform(eye: [f32; 4], c: &[[f32; 4]; 3], p: P) -> v128 {
        let d = f32x4_sub(f32x4(p[0], p[1], p[2], 0.0), lanes(eye));
        let x = f32x4_mul(i32x4_shuffle::<0, 0, 0, 0>(d, d), lanes(c[0]));
        let y = f32x4_mul(i32x4_shuffle::<1, 1, 1, 1>(d, d), lanes(c[1]));
        let z = f32x4_mul(i32x4_shuffle::<2, 2, 2, 2>(d, d), lanes(c[2]));
        f32x4_add(f32x4_add(x, y), z)
    }

    #[inline(always)]
    pub fn columns(k: &Columns, p: P) -> Output {
        let v = transform(k.eye, &k.columns, p);
        let depth = f32x4_extract_lane::<2>(v);
        if !(depth >= NEAR) {
            return None;
        }
        let uv = f32x4_add(f32x4_splat(0.5), f32x4_mul(v, f32x4_mul(lanes(k.scale), f32x4_splat(1.0 / depth))));
        Some(([f32x4_extract_lane::<0>(uv), f32x4_extract_lane::<1>(uv)], depth))
    }

    #[inline(always)]
    pub fn folded(k: &Folded, p: P) -> Output {
        let v = transform(k.eye, &k.columns, p);
        let depth = f32x4_extract_lane::<2>(v);
        if !(depth >= NEAR) {
            return None;
        }
        let uv = f32x4_add(f32x4_splat(0.5), f32x4_div(v, f32x4_splat(depth)));
        Some(([f32x4_extract_lane::<0>(uv), f32x4_extract_lane::<1>(uv)], depth))
    }
}

pub type Runner = fn(&Camera, &[P], &mut [Output], usize);

#[inline(never)]
pub fn production(c: &Camera, points: &[P], out: &mut [Output], runs: usize) {
    let view = c.view();
    map(points, out, runs, |p| view.project(p));
}

#[inline(never)]
pub fn frozen(c: &Camera, points: &[P], out: &mut [Output], runs: usize) {
    let view = Frozen::new(c);
    map(points, out, runs, |p| view.project(p));
}

#[inline(never)]
pub fn previous(c: &Camera, points: &[P], out: &mut [Output], runs: usize) {
    let view = Previous::new(c);
    map(points, out, runs, |p| view.project(p));
}

#[inline(never)]
pub fn single(c: &Camera, points: &[P], out: &mut [Output], runs: usize) {
    let view = Frozen::new(c);
    map(points, out, runs, |p| view.project_single(p));
}

#[inline(never)]
pub fn columns(c: &Camera, points: &[P], out: &mut [Output], runs: usize) {
    let view = Columns::new(c);
    map(points, out, runs, |p| view.project(p));
}

#[inline(never)]
pub fn folded(c: &Camera, points: &[P], out: &mut [Output], runs: usize) {
    let view = Folded::new(c);
    map(points, out, runs, |p| view.project(p));
}

/// Each run prepares the view from the camera, then projects every point: a frame's labels.
pub type FrameRunner = fn(&Camera, &[P], &mut [Output], usize);

#[inline(never)]
pub fn production_frame(c: &Camera, points: &[P], out: &mut [Output], runs: usize) {
    for _ in 0..runs {
        let c = black_box(c);
        let view = c.view();
        for (&p, o) in black_box(points).iter().zip(black_box(&mut *out)) {
            *o = view.project(p);
        }
    }
}

#[inline(never)]
pub fn frozen_frame(c: &Camera, points: &[P], out: &mut [Output], runs: usize) {
    for _ in 0..runs {
        let view = Frozen::new(black_box(c));
        for (&p, o) in black_box(points).iter().zip(black_box(&mut *out)) {
            *o = view.project(p);
        }
    }
}

#[inline(never)]
pub fn previous_frame(c: &Camera, points: &[P], out: &mut [Output], runs: usize) {
    for _ in 0..runs {
        let view = Previous::new(black_box(c));
        for (&p, o) in black_box(points).iter().zip(black_box(&mut *out)) {
            *o = view.project(p);
        }
    }
}

/// The ideal picture in f64: the basis `View::looking` builds (same fallbacks), from the f32
/// camera, and the point's offset from the eye, both exact in f64.
pub struct Oracle {
    eye: [f64; 3],
    axes: [[f64; 3]; 3],
    scale: [f64; 2],
}

impl Oracle {
    pub fn new(c: &Camera) -> Oracle {
        let f64s = |v: P| v.map(f64::from);
        let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
        let cross = |a: [f64; 3], b: [f64; 3]| {
            [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
        };
        let unit = |a: [f64; 3]| {
            let l = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
            a.map(|x| x / l)
        };
        let (eye, target) = (f64s(c.eye), f64s(c.target));
        let forward = unit(sub(target, eye));
        let wanted = unit(f64s(c.up));
        assert!(cross(forward, wanted).iter().map(|x| x * x).sum::<f64>() > 1e-3, "the fixtures look away from up");
        let right = unit(cross(forward, wanted));
        let up = cross(right, forward);
        let tan = (f64::from(c.fov) * 0.5).tan().max(f64::from(LEAST_TAN));
        let vertical = 0.5 / tan;
        Oracle { eye, axes: [right, up, forward], scale: [vertical / f64::from(c.aspect.max(LEAST_ASPECT)), -vertical] }
    }

    /// `None` where either answer is right (depth within 2·10⁻⁶ of `NEAR`, relatively), else the
    /// expected answer: nothing, or uv and depth with their tolerances.
    pub fn expect(&self, p: P) -> Option<Option<([f64; 2], f64, [f64; 2])>> {
        let d = [f64::from(p[0]) - self.eye[0], f64::from(p[1]) - self.eye[1], f64::from(p[2]) - self.eye[2]];
        let dot = |a: [f64; 3]| a[0] * d[0] + a[1] * d[1] + a[2] * d[2];
        let depth = dot(self.axes[2]);
        let near = f64::from(NEAR);
        if (depth - near).abs() <= near * 2e-6 {
            return None;
        }
        if depth < near {
            return Some(None);
        }
        let length = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        let uv = [0.5 + dot(self.axes[0]) * self.scale[0] / depth, 0.5 + dot(self.axes[1]) * self.scale[1] / depth];
        // 0.02 px across a 1920-pixel picture, plus the rounding of f32 axes along the offset.
        let tolerance = 1e-5 + 2e-6 * length / depth;
        Some(Some((uv, depth, [tolerance, 1e-6 + 2e-6 * length])))
    }

    /// Whether `got` is a right answer for `p`; `depth` NaN where an engine's own contract gives
    /// no linear depth (its uv and its rejection are still checked).
    pub fn agrees(&self, p: P, got: Output) -> bool {
        match (self.expect(p), got) {
            (None, _) | (Some(None), None) => true,
            (Some(Some((uv, depth, [t, td]))), Some((g, z))) => {
                (0..2).all(|k| (f64::from(g[k]) - uv[k]).abs() <= t)
                    && (z.is_nan() || (f64::from(z) - depth).abs() <= td)
            }
            _ => false,
        }
    }
}

fn digest(checksum: &mut u64, out: Output) {
    let words = match out {
        None => [u32::MAX; 3],
        Some(([u, v], d)) => [u.to_bits(), v.to_bits(), d.to_bits()],
    };
    for word in words {
        *checksum = (*checksum ^ u64::from(word)).wrapping_mul(0x100_0000_01b3);
    }
}

/// Production against the frozen kernel (and the same-bits candidates) bit for bit, on random cameras
/// (degenerate lenses, far eyes, rolled ups) and points (behind, at the cutoff, NaN).
pub fn verify() -> u64 {
    let mut rng = Rng::seeded(0x7e1e);
    let mut checksum = 0u64;
    let edges = [0.0, -0.0, NEAR, f32::from_bits(NEAR.to_bits() - 1), 1e30, f32::INFINITY, f32::NAN];
    for i in 0..20_000 {
        let offset = [0.0, 1e3, 1_048_576.0, 1e7][i % 4];
        let eye = [offset + rng.signed() * 100.0, rng.signed() * 100.0, -offset + rng.signed() * 100.0];
        let target = math::add(eye, [rng.signed() * 10.0, rng.signed() * 10.0, rng.signed() * 10.0]);
        let up = if i % 13 == 0 { UP } else { [rng.signed(), rng.signed(), rng.signed()] };
        let (fov, aspect) = match i % 9 {
            0 => (0.0, 0.0),
            1 => (f32::NAN, f32::NAN),
            2 => (-1.0, -2.0),
            3 => (3.2, 50.0),
            _ => (0.2 + rng.unit() * 2.4, 0.1 + rng.unit() * 4.0),
        };
        let c = Camera { eye, target: if i % 211 == 0 { eye } else { target }, up, fov, aspect };
        let (view, frozen, columns) = (c.view(), Frozen::new(&c), Columns::new(&c));
        for j in 0..48 {
            let mut p = math::add(eye, [rng.signed() * 100.0, rng.signed() * 100.0, rng.signed() * 100.0]);
            if j % 8 == 0 {
                p[j / 8 % 3] = edges[rng.below(edges.len() as u32) as usize];
            }
            if j % 8 == 1 {
                // On the near plane, give or take a float step.
                let step = f32::from_bits((NEAR.to_bits() as i32 + rng.below(3) as i32 - 1) as u32);
                p = math::add(eye, math::scale(view.forward, step));
            }
            let out = view.project(p);
            let bits = |o: Output| o.map(|(uv, d)| (uv.map(f32::to_bits), d.to_bits()));
            assert_eq!(bits(frozen.project(p)), bits(out), "{c:?} {p:?}");
            assert_eq!(bits(frozen.project_single(p)), bits(out), "{c:?} {p:?}");
            assert_eq!(bits(columns.project(p)), bits(out), "{c:?} {p:?}");
            digest(&mut checksum, out);
        }
    }
    checksum
}
