//! Bevy's `Aabb3d` layout transplanted into integra, for the trade-off in aabb-helpers.md: each
//! endpoint in 16 aligned bytes (the box 32 bytes, aligned to 16), under integra's contract
//! (strict overlap with unordered lanes ruled out, the scalar clamp's NaN handling, inclusive XZ
//! bounds). Containment takes the shape LLVM compiles Bevy's `Vec2` comparisons to, one packed
//! compare of (min x, min z, x, z) against (x, z, max x, max z), on this layout (`bevy_layout`)
//! and on integra's 24-byte box (`packed`).

use integra_kernel::math::{Aabb, Vec3};

#[derive(Clone, Copy, Default, PartialEq, Debug)]
#[repr(C, align(16))]
pub struct Box32 {
    pub min: Vec3,
    pad0: f32,
    pub max: Vec3,
    pad1: f32,
}

impl From<Aabb> for Box32 {
    fn from(b: Aabb) -> Self {
        Self { min: b.min, pad0: 0.0, max: b.max, pad1: 0.0 }
    }
}

/// [`super::Query`] on the padded box: 80 bytes, the point in the last 16.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Query32 {
    pub bounds: Box32,
    pub other: Box32,
    pub point: Vec3,
}

pub fn fixture(queries: &[super::Query]) -> Vec<Query32> {
    queries.iter().map(|q| Query32 { bounds: q.bounds.into(), other: q.other.into(), point: q.point }).collect()
}

pub fn run(op: usize, queries: &[Query32], output: &mut [u32], repeat: usize) {
    use super::measure;
    match op {
        0 => measure(queries, output, repeat, |q| [lanes::overlaps(&q.bounds, &q.other) as u32]),
        1 => measure(queries, output, repeat, |q| {
            lanes::closest_point(&q.bounds, q.point.into_array()).map(f32::to_bits)
        }),
        _ => measure(queries, output, repeat, |q| [lanes::contains_xz(&q.bounds, q.point.into_array()) as u32]),
    }
}

/// Containment in Bevy's compiled shape on integra's own 24-byte box.
pub fn run_packed(queries: &[super::Query], output: &mut [u32], repeat: usize) {
    super::measure(queries, output, repeat, |q| {
        // SAFETY: `Aabb` is six f32s, `repr(C)`.
        let bounds = unsafe { &*(&q.bounds as *const Aabb).cast::<[f32; 6]>() };
        [lanes::contains_xz_packed(bounds, q.point.into_array()) as u32]
    })
}

#[cfg(target_arch = "x86_64")]
mod lanes {
    use super::Box32;
    use core::arch::x86_64::*;

    #[inline(always)]
    fn ends(b: &Box32) -> (__m128, __m128) {
        // SAFETY: `Box32` is aligned to 16 with each endpoint padded to 16 bytes.
        unsafe { (_mm_load_ps(&b.min.x), _mm_load_ps(&b.max.x)) }
    }

    #[inline]
    pub fn overlaps(a: &Box32, o: &Box32) -> bool {
        let (min, max) = ends(a);
        let (omin, omax) = ends(o);
        // SAFETY: SSE2 is baseline on x86-64.
        unsafe { _mm_movemask_ps(_mm_or_ps(_mm_cmpnlt_ps(min, omax), _mm_cmpnlt_ps(omin, max))) & 0b111 == 0 }
    }

    #[inline]
    pub fn closest_point(b: &Box32, [x, y, z]: [f32; 3]) -> [f32; 3] {
        let (min, max) = ends(b);
        // SAFETY: SSE2 is baseline on x86-64; the lane cast keeps every bit.
        unsafe {
            // (x, y, z, z): no lane is asked to be zero, so a padded point loads in one.
            let xy = _mm_castsi128_ps(_mm_cvtsi64_si128(core::mem::transmute::<[f32; 2], i64>([x, y])));
            let point = _mm_shuffle_ps::<0b00_00_01_00>(xy, _mm_set_ss(z));
            let lower = _mm_max_ps(point, min);
            let clamped = _mm_min_ps(lower, max);
            let clamped = if _mm_movemask_ps(_mm_cmpunord_ps(min, max)) & 0b111 == 0 {
                clamped
            } else {
                core::hint::cold_path();
                let pick = |v: __m128, c: __m128, e: __m128| {
                    let nan = _mm_cmpunord_ps(e, e);
                    _mm_or_ps(_mm_and_ps(nan, v), _mm_andnot_ps(nan, c))
                };
                let lower = pick(point, lower, min);
                pick(lower, _mm_min_ps(lower, max), max)
            };
            let [x, y, z, _] = core::mem::transmute::<__m128, [f32; 4]>(clamped);
            [x, y, z]
        }
    }

    #[inline]
    pub fn contains_xz(b: &Box32, [x, _, z]: [f32; 3]) -> bool {
        let (lo, hi) = ends(b);
        // SAFETY: SSE2 is baseline on x86-64.
        unsafe {
            let q = _mm_unpacklo_ps(_mm_set_ss(x), _mm_set_ss(z));
            let l = _mm_shuffle_ps::<0b01_00_10_00>(lo, q);
            let r = _mm_shuffle_ps::<0b10_00_01_00>(q, hi);
            _mm_movemask_ps(_mm_cmpnle_ps(l, r)) == 0
        }
    }

    #[inline]
    pub fn contains_xz_packed(b: &[f32; 6], [x, _, z]: [f32; 3]) -> bool {
        // SAFETY: SSE2 is baseline on x86-64; both loads read four floats inside the six.
        unsafe {
            let lo: __m128 = core::mem::transmute(*b.first_chunk::<4>().unwrap());
            let hi: __m128 = core::mem::transmute(*b.last_chunk::<4>().unwrap());
            let q = _mm_unpacklo_ps(_mm_set_ss(x), _mm_set_ss(z));
            // (min x, min z, x, z) <= (x, z, max x, max z)
            let l = _mm_shuffle_ps::<0b01_00_10_00>(lo, q);
            let r = _mm_shuffle_ps::<0b11_01_01_00>(q, hi);
            _mm_movemask_ps(_mm_cmpnle_ps(l, r)) == 0
        }
    }
}

#[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
mod lanes {
    use super::Box32;
    use core::arch::wasm32::*;

    #[inline(always)]
    fn ends(b: &Box32) -> (v128, v128) {
        // SAFETY: each endpoint is padded to 16 readable bytes.
        unsafe { (v128_load((&b.min.x as *const f32).cast()), v128_load((&b.max.x as *const f32).cast())) }
    }

    #[inline]
    pub fn overlaps(a: &Box32, o: &Box32) -> bool {
        let (min, max) = ends(a);
        let (omin, omax) = ends(o);
        i32x4_bitmask(v128_and(f32x4_lt(min, omax), f32x4_lt(omin, max))) & 0b111 == 0b111
    }

    #[inline]
    pub fn closest_point(b: &Box32, [x, y, z]: [f32; 3]) -> [f32; 3] {
        let (min, max) = ends(b);
        let point = f32x4(x, y, z, z);
        let lower = v128_bitselect(point, f32x4_pmax(min, point), f32x4_ne(min, min));
        let clamped = v128_bitselect(lower, f32x4_pmin(max, lower), f32x4_ne(max, max));
        [f32x4_extract_lane::<0>(clamped), f32x4_extract_lane::<1>(clamped), f32x4_extract_lane::<2>(clamped)]
    }

    #[inline]
    pub fn contains_xz(b: &Box32, [x, _, z]: [f32; 3]) -> bool {
        let (lo, hi) = ends(b);
        let l = i32x4_shuffle::<0, 2, 4, 5>(lo, f32x4(x, z, 0.0, 0.0));
        let r = i32x4_shuffle::<4, 5, 0, 2>(hi, f32x4(x, z, 0.0, 0.0));
        i32x4_bitmask(f32x4_le(l, r)) == 0b1111
    }

    #[inline]
    pub fn contains_xz_packed(b: &[f32; 6], [x, _, z]: [f32; 3]) -> bool {
        let p = b.as_ptr();
        // SAFETY: both loads read four floats inside the six.
        let (lo, hi) = unsafe { (v128_load(p.cast()), v128_load(p.add(2).cast())) };
        let q = f32x4(x, z, 0.0, 0.0);
        let l = i32x4_shuffle::<0, 2, 4, 5>(lo, q);
        let r = i32x4_shuffle::<0, 1, 5, 7>(q, hi);
        i32x4_bitmask(f32x4_le(l, r)) == 0b1111
    }
}
