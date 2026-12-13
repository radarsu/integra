//! SSE2 queries on packed XYZ endpoints.

use core::arch::x86_64::*;

/// Strict overlap on all three axes. An unordered comparison also rules out overlap.
#[inline]
pub fn overlaps(bounds: &[f32; 6], other: &[f32; 6]) -> bool {
    let (min, max) = endpoints(bounds);
    let (other_min, other_max) = endpoints(other);
    // SAFETY: SSE2 is baseline on x86-64.
    unsafe {
        let outside = _mm_or_ps(_mm_cmpnlt_ps(min, other_max), _mm_cmpnlt_ps(other_min, max));
        _mm_movemask_ps(outside) & 0b111 == 0
    }
}

/// Clamp one point to the box, ignoring a NaN operand as Rust's scalar min and max do.
#[inline]
pub fn closest_point(bounds: &[f32; 6], point: [f32; 3]) -> [f32; 3] {
    let (min, max) = endpoints(bounds);
    // SAFETY: SSE2 is baseline on x86-64. The lane cast preserves every input bit.
    unsafe {
        let xy = core::mem::transmute::<[f32; 2], i64>(*point.first_chunk::<2>().unwrap());
        let point = _mm_movelh_ps(_mm_castsi128_ps(_mm_cvtsi64_si128(xy)), _mm_set_ss(point[2]));
        let lower = _mm_max_ps(point, min);
        let clamped = _mm_min_ps(lower, max);
        let clamped = if _mm_movemask_ps(_mm_cmpunord_ps(min, max)) & 0b111 == 0 {
            clamped
        } else {
            core::hint::cold_path();
            // SSE min/max prefer the second operand on ties and unordered inputs.
            // Only a NaN endpoint needs a correction. A NaN point already selects min.
            let lower = select_nan_endpoint(point, lower, min);
            select_nan_endpoint(lower, _mm_min_ps(lower, max), max)
        };
        let [x, y, z, _] = core::mem::transmute::<__m128, [f32; 4]>(clamped);
        [x, y, z]
    }
}

#[inline]
fn select_nan_endpoint(value: __m128, clamped: __m128, endpoint: __m128) -> __m128 {
    // SAFETY: SSE2 is baseline on x86-64.
    unsafe {
        let nan = _mm_cmpunord_ps(endpoint, endpoint);
        _mm_or_ps(_mm_and_ps(nan, value), _mm_andnot_ps(nan, clamped))
    }
}

#[inline]
fn endpoints(bounds: &[f32; 6]) -> (__m128, __m128) {
    // Overlapping four-float loads keep the box at 24 bytes. Fixed-size array views
    // let optimized dev builds prove the loads in bounds without runtime checks.
    let min = lanes(*bounds.first_chunk::<4>().unwrap());
    let tail = lanes(*bounds.last_chunk::<4>().unwrap());
    // SAFETY: SSE2 is baseline on x86-64.
    let max = unsafe { _mm_shuffle_ps::<0x39>(tail, tail) };
    (min, max)
}

#[inline]
fn lanes(values: [f32; 4]) -> __m128 {
    // SAFETY: Both types have four f32 lanes, in order, and accept all bit patterns.
    unsafe { core::mem::transmute(values) }
}
