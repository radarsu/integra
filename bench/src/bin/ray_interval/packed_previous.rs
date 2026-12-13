//! Frozen plane-pair production before the parallel-ray specialization (hazel-s3hh).
//! Full-precision slab intervals. Pair the two planes of each slab, then store an interval as
//! [enter, -exit], making interval intersection one packed maximum. No ray setup is retained.
//! Williams et al. (2005), https://people.csail.mit.edu/amy/papers/box-jgt.pdf;
//! Ize (2013, revised 2015), https://www.sci.utah.edu/~thiago/papers/robustBVH-correction-draft.pdf.
//! Unlike a conservative BVH test, this leaf test must preserve both distances and hit decisions.
//! Friederichs et al. (2025), https://doi.org/10.1111/cgf.70041, removes one slab by normalizing
//! the ray. Here each query pays setup and returns the original parameter interval, so direct
//! packed quotients avoid its setup/reconstruction costs and changed rounding.

#[cfg(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128")))]
/// The ray parameter interval inside a box, or no hit ahead of the origin. Entry may be
/// negative. Zero direction axes contain the whole interval when the origin is in the slab;
/// NaN origins or directions are rejected. Distances are evaluated in f64 before rounding to f32.
#[inline(always)]
pub fn intersect(minimum: [f32; 3], maximum: [f32; 3], origin: [f32; 3], dir: [f32; 3]) -> Option<(f32, f32)> {
    // One dispatch leaves the ordinary packed path free of per-axis direction branches.
    if (dir[0] == 0.0) | (dir[1] == 0.0) | (dir[2] == 0.0) {
        packed_intersect::<true>(minimum, maximum, origin, dir)
    } else {
        packed_intersect::<false>(minimum, maximum, origin, dir)
    }
}

#[cfg(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128")))]
#[inline(always)]
fn packed_intersect<const PARALLEL: bool>(
    minimum: [f32; 3],
    maximum: [f32; 3],
    origin: [f32; 3],
    dir: [f32; 3],
) -> Option<(f32, f32)> {
    use packed::*;
    // Reject parallel slabs before computing any quotients. A ray outside one of these slabs
    // needs no divisions, even when an earlier nonparallel axis would intersect its slab.
    if PARALLEL {
        let outside =
            |axis: usize| (dir[axis] == 0.0) & !((origin[axis] >= minimum[axis]) & (origin[axis] <= maximum[axis]));
        if outside(0) | outside(1) | outside(2) {
            return None;
        }
    }

    let mut interval = splat(f64::NEG_INFINITY);
    let mut invalid = splat(0.0);
    for axis in 0..3 {
        if PARALLEL && dir[axis] == 0.0 {
            continue;
        }

        // Convert before subtracting: finite f32 coordinates cannot overflow in f64, and even
        // the smallest subnormal direction has a finite double-precision quotient.
        // Opposite denominator signs encode the plane pair directly as [t_low, -t_high].
        let delta = subtract(pair(minimum[axis] as f64, maximum[axis] as f64), splat(origin[axis] as f64));
        let t = divide(delta, pair(dir[axis] as f64, -(dir[axis] as f64)));
        invalid = or(invalid, unordered(t));
        // min([a, -b], [b, -a]) = [min(a, b), -max(a, b)]. Intersect slabs with
        // one packed maximum; no direction-sign branches or separate near/far reductions.
        interval = max(interval, min(t, negate(swap(t))));
    }
    // Native and WASM min/max have different NaN rules. Retry quotients containing NaN with
    // scalar IEEE min/max, including NaN bounds and infinite origins/directions.
    if any(invalid) {
        return exceptional(minimum, maximum, origin, dir);
    }
    let [enter, neg_exit] = unpack(interval);
    finish(enter, -neg_exit)
}

#[cfg(not(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128"))))]
/// The ray parameter interval inside a box, or no hit ahead of the origin. Entry may be
/// negative. Zero direction axes contain the whole interval when the origin is in the slab;
/// NaN origins or directions are rejected. Distances are evaluated in f64 before rounding to f32.
#[inline]
pub fn intersect(minimum: [f32; 3], maximum: [f32; 3], origin: [f32; 3], dir: [f32; 3]) -> Option<(f32, f32)> {
    scalar(minimum, maximum, origin, dir)
}

#[cfg(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128")))]
#[cold]
fn exceptional(minimum: [f32; 3], maximum: [f32; 3], origin: [f32; 3], dir: [f32; 3]) -> Option<(f32, f32)> {
    scalar(minimum, maximum, origin, dir)
}

#[inline]
fn scalar(minimum: [f32; 3], maximum: [f32; 3], origin: [f32; 3], dir: [f32; 3]) -> Option<(f32, f32)> {
    if dir[0].is_nan()
        || dir[1].is_nan()
        || dir[2].is_nan()
        || origin[0].is_nan()
        || origin[1].is_nan()
        || origin[2].is_nan()
    {
        return None;
    }

    let (tmin_x, tmax_x) = if dir[0] == 0.0 {
        if !(origin[0] >= minimum[0] && origin[0] <= maximum[0]) {
            return None;
        }
        (f64::NEG_INFINITY, f64::INFINITY)
    } else {
        let dx = dir[0] as f64;
        let ox = origin[0] as f64;
        ((minimum[0] as f64 - ox) / dx, (maximum[0] as f64 - ox) / dx)
    };

    let (tmin_y, tmax_y) = if dir[1] == 0.0 {
        if !(origin[1] >= minimum[1] && origin[1] <= maximum[1]) {
            return None;
        }
        (f64::NEG_INFINITY, f64::INFINITY)
    } else {
        let dy = dir[1] as f64;
        let oy = origin[1] as f64;
        ((minimum[1] as f64 - oy) / dy, (maximum[1] as f64 - oy) / dy)
    };

    let (tmin_z, tmax_z) = if dir[2] == 0.0 {
        if !(origin[2] >= minimum[2] && origin[2] <= maximum[2]) {
            return None;
        }
        (f64::NEG_INFINITY, f64::INFINITY)
    } else {
        let dz = dir[2] as f64;
        let oz = origin[2] as f64;
        ((minimum[2] as f64 - oz) / dz, (maximum[2] as f64 - oz) / dz)
    };

    let enter = tmin_x.min(tmax_x).max(tmin_y.min(tmax_y)).max(tmin_z.min(tmax_z));
    let exit = tmin_x.max(tmax_x).min(tmin_y.max(tmax_y)).min(tmin_z.max(tmax_z));

    finish(enter, exit)
}

#[inline]
fn finish(enter: f64, exit: f64) -> Option<(f32, f32)> {
    // Equal signed zeros may be selected differently by native and WebAssembly min/max.
    // Canonicalize returned zeros so the simulation sees identical endpoint bits on both.
    let near = enter as f32;
    let far = exit as f32;
    let endpoints = (if near == 0.0 { 0.0 } else { near }, if far == 0.0 { 0.0 } else { far });
    std::hint::select_unpredictable(enter <= exit && exit >= 0.0, Some(endpoints), None)
}

#[cfg(target_arch = "x86_64")]
mod packed {
    use std::arch::x86_64::*;
    pub(super) type Pair = __m128d;
    // SAFETY: SSE2 is guaranteed on x86-64. All operations stay in registers and access no pointers.
    #[inline]
    pub(super) fn pair(a: f64, b: f64) -> Pair {
        unsafe { _mm_set_pd(b, a) }
    }
    #[inline]
    pub(super) fn splat(v: f64) -> Pair {
        unsafe { _mm_set1_pd(v) }
    }
    #[inline]
    pub(super) fn subtract(a: Pair, b: Pair) -> Pair {
        unsafe { _mm_sub_pd(a, b) }
    }
    #[inline]
    pub(super) fn divide(a: Pair, b: Pair) -> Pair {
        unsafe { _mm_div_pd(a, b) }
    }
    #[inline]
    pub(super) fn min(a: Pair, b: Pair) -> Pair {
        unsafe { _mm_min_pd(a, b) }
    }
    #[inline]
    pub(super) fn max(a: Pair, b: Pair) -> Pair {
        unsafe { _mm_max_pd(a, b) }
    }
    #[inline]
    pub(super) fn or(a: Pair, b: Pair) -> Pair {
        unsafe { _mm_or_pd(a, b) }
    }
    #[inline]
    pub(super) fn unordered(a: Pair) -> Pair {
        unsafe { _mm_cmpunord_pd(a, a) }
    }
    #[inline]
    pub(super) fn any(a: Pair) -> bool {
        unsafe { _mm_movemask_pd(a) != 0 }
    }
    #[inline]
    pub(super) fn swap(a: Pair) -> Pair {
        unsafe { _mm_shuffle_pd(a, a, 1) }
    }
    #[inline]
    pub(super) fn negate(a: Pair) -> Pair {
        unsafe { _mm_xor_pd(a, _mm_set1_pd(-0.0)) }
    }
    #[inline]
    pub(super) fn unpack(a: Pair) -> [f64; 2] {
        unsafe { [_mm_cvtsd_f64(a), _mm_cvtsd_f64(_mm_unpackhi_pd(a, a))] }
    }
}

#[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
mod packed {
    use std::arch::wasm32::*;
    pub(super) type Pair = v128;
    #[inline]
    pub(super) fn pair(a: f64, b: f64) -> Pair {
        f64x2(a, b)
    }
    #[inline]
    pub(super) fn splat(v: f64) -> Pair {
        f64x2_splat(v)
    }
    #[inline]
    pub(super) fn subtract(a: Pair, b: Pair) -> Pair {
        f64x2_sub(a, b)
    }
    #[inline]
    pub(super) fn divide(a: Pair, b: Pair) -> Pair {
        f64x2_div(a, b)
    }
    #[inline]
    pub(super) fn min(a: Pair, b: Pair) -> Pair {
        f64x2_pmin(a, b)
    }
    #[inline]
    pub(super) fn max(a: Pair, b: Pair) -> Pair {
        f64x2_pmax(a, b)
    }
    #[inline]
    pub(super) fn or(a: Pair, b: Pair) -> Pair {
        v128_or(a, b)
    }
    #[inline]
    pub(super) fn unordered(a: Pair) -> Pair {
        f64x2_ne(a, a)
    }
    #[inline]
    pub(super) fn any(a: Pair) -> bool {
        i64x2_bitmask(a) != 0
    }
    #[inline]
    pub(super) fn swap(a: Pair) -> Pair {
        i64x2_shuffle::<1, 0>(a, a)
    }
    #[inline]
    pub(super) fn negate(a: Pair) -> Pair {
        f64x2_neg(a)
    }
    #[inline]
    pub(super) fn unpack(a: Pair) -> [f64; 2] {
        [f64x2_extract_lane::<0>(a), f64x2_extract_lane::<1>(a)]
    }
}
