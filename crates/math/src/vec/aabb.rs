//! WebAssembly SIMD for boxes stored as six consecutive floats, minimum then maximum.

use core::arch::wasm32::*;

/// Strict overlap on all three axes. The fourth lane is ignored.
#[inline]
pub fn overlaps(bounds: &[f32; 6], other: &[f32; 6]) -> bool {
    let (min, max) = endpoints(bounds);
    let (other_min, other_max) = endpoints(other);
    let hit = v128_and(f32x4_lt(min, other_max), f32x4_lt(other_min, max));
    i32x4_bitmask(hit) & 0b111 == 0b111
}

/// Clamp one point to the box, ignoring a NaN operand as Rust's scalar min and max do.
#[inline]
pub fn closest_point(bounds: &[f32; 6], [x, y, z]: [f32; 3]) -> [f32; 3] {
    let (min, max) = endpoints(bounds);
    let point = f32x4(x, y, z, 0.0);
    // The pseudo operations prefer the first operand on equal or unordered inputs.
    // Prefer the box endpoints on ties, as in the scalar WASM path, unless an endpoint is NaN.
    let lower = v128_bitselect(point, f32x4_pmax(min, point), f32x4_ne(min, min));
    let clamped = v128_bitselect(lower, f32x4_pmin(max, lower), f32x4_ne(max, max));
    [f32x4_extract_lane::<0>(clamped), f32x4_extract_lane::<1>(clamped), f32x4_extract_lane::<2>(clamped)]
}

#[inline]
fn endpoints(bounds: &[f32; 6]) -> (v128, v128) {
    let p = bounds.as_ptr();
    // SAFETY: Both unaligned loads read four floats within the six-float array.
    let (min, tail) = unsafe { (v128_load(p.cast()), v128_load(p.add(2).cast())) };
    (min, i32x4_shuffle::<1, 2, 3, 0>(tail, tail))
}

/// Inclusive containment of the point's X and Z, ignoring Y: (min x, min z, x, z) <= (x, z, max x,
/// max z) as one packed compare (the shape LLVM compiles Bevy's `Vec2` comparisons to). A NaN
/// operand fails its comparison, as in the scalar test.
#[inline]
pub fn contains_xz(bounds: &[f32; 6], [x, _, z]: [f32; 3]) -> bool {
    let p = bounds.as_ptr();
    // SAFETY: Both unaligned loads read four floats within the six-float array.
    let (min, tail) = unsafe { (v128_load(p.cast()), v128_load(p.add(2).cast())) };
    let point = f32x4(x, z, 0.0, 0.0);
    let low = i32x4_shuffle::<0, 2, 4, 5>(min, point);
    let high = i32x4_shuffle::<0, 1, 5, 7>(point, tail);
    i32x4_bitmask(f32x4_le(low, high)) == 0b1111
}
