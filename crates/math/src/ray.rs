//! Full-precision slab intervals. Pair the two planes of each slab, then store an interval as
//! [enter, -exit], making interval intersection one packed maximum. After the y slab, a disjoint
//! interval is rejected without dividing z. Native unbounded rays with zero direction axes use
//! a scalar running interval; native step sweeps with zero axes divide only the active ones;
//! WASM keeps the packed layout. No ray setup is retained.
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
    if (dir[0] == 0.0) | (dir[1] == 0.0) | (dir[2] == 0.0) {
        // Native: skip the unused divisions and the infinite slabs' reductions.
        // WASM stays packed: V8 lowers scalar f64 min/max to branches, which mispredict on
        // large, shuffled batches.
        #[cfg(target_arch = "x86_64")]
        {
            running(minimum, maximum, origin, dir)
        }
        #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
        {
            packed_intersect::<true, false>(minimum, maximum, origin, dir)
        }
    } else {
        packed_intersect::<false, false>(minimum, maximum, origin, dir)
    }
}

/// First contact within a single step of `dir`. Includes entries that round to
/// 1.0 in f32 and returns zero for starting overlaps.
#[inline(always)]
pub fn intersect_step(minimum: [f32; 3], maximum: [f32; 3], origin: [f32; 3], dir: [f32; 3]) -> Option<f32> {
    #[cfg(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128")))]
    {
        #[cfg(target_arch = "x86_64")]
        {
            let idle = packed::zero_axes(dir);
            if idle != 0 {
                return parallel_step(minimum, maximum, origin, dir, idle);
            }
            packed_intersect::<false, true>(minimum, maximum, origin, dir).map(|(enter, _)| enter)
        }
        #[cfg(target_arch = "wasm32")]
        if (dir[0] == 0.0) | (dir[1] == 0.0) | (dir[2] == 0.0) {
            packed_intersect::<true, true>(minimum, maximum, origin, dir).map(|(enter, _)| enter)
        } else {
            packed_intersect::<false, true>(minimum, maximum, origin, dir).map(|(enter, _)| enter)
        }
    }
    #[cfg(not(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128"))))]
    {
        let (enter, _) = intersect(minimum, maximum, origin, dir)?;
        clip_step(enter)
    }
}

#[inline(always)]
fn clip_step(enter: f32) -> Option<f32> {
    (enter <= 1.0).then_some(enter.max(0.0))
}

#[cfg(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128")))]
#[inline(always)]
fn packed_intersect<const PARALLEL: bool, const STEP: bool>(
    minimum: [f32; 3],
    maximum: [f32; 3],
    origin: [f32; 3],
    dir: [f32; 3],
) -> Option<(f32, f32)> {
    use packed::*;
    if PARALLEL {
        let outside =
            |axis: usize| (dir[axis] == 0.0) & !((origin[axis] >= minimum[axis]) & (origin[axis] <= maximum[axis]));
        if outside(0) | outside(1) | outside(2) {
            return None;
        }
    }
    // Straight-line axes: a loop that skips zero axes stays a loop indexing the arrays, and
    // LLVM then keeps all twelve inputs in WASM linear memory on every query.
    // The midpoint to the next f32 value rounds down to 1.0 (ties to even).
    let step_end = 1.0 + f32::EPSILON as f64 * 0.5;
    let mut interval = if STEP { pair(0.0, -step_end) } else { splat(f64::NEG_INFINITY) };
    let mut invalid = splat(0.0);
    if !PARALLEL || dir[0] != 0.0 {
        interval = slab(interval, &mut invalid, minimum[0], maximum[0], origin[0], dir[0]);
    }
    if !PARALLEL || dir[1] != 0.0 {
        interval = slab(interval, &mut invalid, minimum[1], maximum[1], origin[1], dir[1]);
    }
    // Exact early rejection: later slabs only raise entry and lower exit. The ordered
    // comparison is false for NaN, and the scalar retry's NaN-ignoring min/max cannot undo
    // a disjoint pair of ordered slabs, so only quotients already holding NaN must retry.
    let [enter, neg_exit] = unpack(interval);
    if enter > -neg_exit {
        if !any(invalid) {
            return None;
        }
    } else if !PARALLEL || dir[2] != 0.0 {
        interval = slab(interval, &mut invalid, minimum[2], maximum[2], origin[2], dir[2]);
    }
    // Native and WASM min/max have different NaN rules. Retry quotients containing NaN with
    // scalar IEEE min/max, including NaN bounds and infinite origins/directions.
    if any(invalid) {
        interval = exceptional(
            minimum[0], minimum[1], minimum[2], maximum[0], maximum[1], maximum[2], origin[0], origin[1], origin[2],
            dir[0], dir[1], dir[2],
        );
        if STEP {
            let [enter, neg_exit] = unpack(interval);
            let (enter, exit) = finish(enter, -neg_exit)?;
            return clip_step(enter).map(|enter| (enter, exit));
        }
    }
    let [enter, neg_exit] = unpack(interval);
    if STEP {
        let exit = -neg_exit;
        return (enter <= exit).then_some(((enter as f32) + 0.0, (exit as f32) + 0.0));
    }
    finish(enter, -neg_exit)
}

/// [`intersect_step`] for a direction with zero axes (`idle`, a bit per axis). One branch
/// separates one active axis (motion along an axis: one slab) from two (motion in a plane);
/// a table on the mask then picks the two, so which axis is idle (it varies from query to
/// query: a box grazing along any face) costs no branch, and no division is spent on an idle
/// axis. Same quotients and the same reduction as [`packed_intersect`], so the same bits.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
fn parallel_step(minimum: [f32; 3], maximum: [f32; 3], origin: [f32; 3], dir: [f32; 3], idle: i32) -> Option<f32> {
    use packed::*;
    let outside =
        |axis: usize| (dir[axis] == 0.0) & !((origin[axis] >= minimum[axis]) & (origin[axis] <= maximum[axis]));
    if outside(0) | outside(1) | outside(2) {
        return None;
    }
    if idle == 7 {
        return Some(0.0);
    }
    let step_end = 1.0 + f32::EPSILON as f64 * 0.5;
    let mut interval = pair(0.0, -step_end);
    let mut invalid = splat(0.0);
    let mut active = |k: usize| interval = slab(interval, &mut invalid, minimum[k], maximum[k], origin[k], dir[k]);
    if idle & (idle - 1) != 0 {
        active((7 ^ idle).trailing_zeros() as usize);
    } else {
        // Single zero axis (mask 1, 2 or 4): the other two.
        const PAIR: [[u8; 2]; 5] = [[0, 0], [1, 2], [0, 2], [0, 0], [0, 1]];
        let [a, b] = PAIR[idle as usize];
        active(a as usize);
        active(b as usize);
    }
    if any(invalid) {
        interval = exceptional(
            minimum[0], minimum[1], minimum[2], maximum[0], maximum[1], maximum[2], origin[0], origin[1], origin[2],
            dir[0], dir[1], dir[2],
        );
        let [enter, neg_exit] = unpack(interval);
        let (enter, _) = finish(enter, -neg_exit)?;
        return clip_step(enter);
    }
    let [enter, neg_exit] = unpack(interval);
    (enter <= -neg_exit).then_some((enter as f32) + 0.0)
}

/// One slab's plane pair as [t_low, -t_high], intersected with the running [enter, -exit].
#[cfg(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128")))]
#[inline(always)]
fn slab(
    interval: packed::Pair,
    invalid: &mut packed::Pair,
    low: f32,
    high: f32,
    origin: f32,
    dir: f32,
) -> packed::Pair {
    use packed::*;
    // Convert before subtracting: finite f32 coordinates cannot overflow in f64, and even
    // the smallest subnormal direction has a finite double-precision quotient.
    // Opposite denominator signs encode the plane pair directly as [t_low, -t_high].
    let t = divide(subtract(pair(low as f64, high as f64), splat(origin as f64)), pair(dir as f64, -(dir as f64)));
    *invalid = or(*invalid, unordered(t));
    // min([a, -b], [b, -a]) = [min(a, b), -max(a, b)]. Intersect slabs with
    // one packed maximum; no direction-sign branches or separate near/far reductions.
    max(interval, min(t, negate(swap(t))))
}

#[cfg(not(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128"))))]
/// The ray parameter interval inside a box, or no hit ahead of the origin. Entry may be
/// negative. Zero direction axes contain the whole interval when the origin is in the slab;
/// NaN origins or directions are rejected. Distances are evaluated in f64 before rounding to f32.
#[inline]
pub fn intersect(minimum: [f32; 3], maximum: [f32; 3], origin: [f32; 3], dir: [f32; 3]) -> Option<(f32, f32)> {
    scalar(minimum, maximum, origin, dir)
}

/// The scalar interval as packed [enter, -exit]; a rejection becomes the empty [+inf, -inf].
/// Twelve scalars and a vector result stay in registers (WASM locals): passing the arrays by
/// value or returning an `Option` puts them in linear memory on every query, not only here.
#[cfg(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128")))]
#[cold]
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn exceptional(
    min_x: f32,
    min_y: f32,
    min_z: f32,
    max_x: f32,
    max_y: f32,
    max_z: f32,
    origin_x: f32,
    origin_y: f32,
    origin_z: f32,
    dir_x: f32,
    dir_y: f32,
    dir_z: f32,
) -> packed::Pair {
    let interval =
        slabs([min_x, min_y, min_z], [max_x, max_y, max_z], [origin_x, origin_y, origin_z], [dir_x, dir_y, dir_z]);
    let (enter, exit) = interval.unwrap_or((f64::INFINITY, f64::NEG_INFINITY));
    packed::pair(enter, -exit)
}

/// Zero-direction rays as one running interval. Bit-identical to [`scalar`]: Rust's min/max
/// ignore NaN, so with at least one unused slab (-inf, +inf) in the scalar reduction, it
/// equals this reduction started at (-inf, +inf). With no zero axis the two can differ.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
fn running(minimum: [f32; 3], maximum: [f32; 3], origin: [f32; 3], dir: [f32; 3]) -> Option<(f32, f32)> {
    if dir.iter().chain(origin.iter()).any(|v| v.is_nan()) {
        return None;
    }
    let mut enter = f64::NEG_INFINITY;
    let mut exit = f64::INFINITY;
    for axis in 0..3 {
        if dir[axis] == 0.0 {
            if !(origin[axis] >= minimum[axis] && origin[axis] <= maximum[axis]) {
                return None;
            }
        } else {
            let o = origin[axis] as f64;
            let low = (minimum[axis] as f64 - o) / dir[axis] as f64;
            let high = (maximum[axis] as f64 - o) / dir[axis] as f64;
            enter = enter.max(low.min(high));
            exit = exit.min(low.max(high));
        }
    }
    finish(enter, exit)
}

// The SIMD targets only need the scalar contract as the tests' reference.
#[cfg(any(test, not(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128")))))]
#[inline]
fn scalar(minimum: [f32; 3], maximum: [f32; 3], origin: [f32; 3], dir: [f32; 3]) -> Option<(f32, f32)> {
    let (enter, exit) = slabs(minimum, maximum, origin, dir)?;
    finish(enter, exit)
}

/// The original scalar slab reduction, before rounding: the reference contract.
#[inline(always)]
fn slabs(minimum: [f32; 3], maximum: [f32; 3], origin: [f32; 3], dir: [f32; 3]) -> Option<(f64, f64)> {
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
    Some((enter, exit))
}

#[inline(always)]
fn finish(enter: f64, exit: f64) -> Option<(f32, f32)> {
    // Equal signed zeros may be selected differently by native and WebAssembly min/max.
    // Canonicalize returned zeros so the simulation sees identical endpoint bits on both.
    let near = enter as f32;
    let far = exit as f32;
    let endpoints = (if near == 0.0 { 0.0 } else { near }, if far == 0.0 { 0.0 } else { far });
    // Select the hit flag, not the whole Option: a select over the Option is lowered through
    // two stack slots and a pointer select, which costs coherent batches more than it saves
    // on unpredictable ones.
    ((enter <= exit) & (exit >= 0.0)).then_some(endpoints)
}

#[cfg(target_arch = "x86_64")]
mod packed {
    use std::arch::x86_64::*;
    pub(super) type Pair = __m128d;
    // SAFETY: SSE2 is guaranteed on x86-64. All operations stay in registers and access no pointers.
    #[inline]
    pub(super) fn zero_axes(dir: [f32; 3]) -> i32 {
        // Keep dispatch to one comparison and branch, including either sign of zero.
        unsafe {
            let xyz = _mm_setr_ps(dir[0], dir[1], dir[2], dir[2]);
            _mm_movemask_ps(_mm_cmpeq_ps(xyz, _mm_setzero_ps())) & 7
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::random::Rng;
    fn check(lo: [f32; 3], hi: [f32; 3], o: [f32; 3], d: [f32; 3]) {
        let expected = scalar(lo, hi, o, d);
        assert_eq!(intersect(lo, hi, o, d), expected, "{lo:?}, {hi:?}, {o:?}, {d:?}");
        let step = expected.and_then(|(enter, _)| clip_step(enter)).map(f32::to_bits);
        assert_eq!(intersect_step(lo, hi, o, d).map(f32::to_bits), step, "{lo:?}, {hi:?}, {o:?}, {d:?}");
    }
    #[test]
    fn packed_matches_scalar_across_the_finite_float_range() {
        let mut rng = Rng::seeded(0x25ab_66cd);
        for sample in 0..80_000 {
            let mut finite = || {
                let b = rng.next_u64() as u32;
                f32::from_bits(if b & 0x7f800000 == 0x7f800000 { b ^ 0x00800000 } else { b })
            };
            let a: [f32; 3] = std::array::from_fn(|_| finite());
            let b: [f32; 3] = std::array::from_fn(|_| finite());
            let o = std::array::from_fn(|_| finite());
            let mut d = std::array::from_fn(|_| finite());
            // Every zero-axis mask, including signed zero and stationary rays. Uniform
            // random bit patterns almost never enter the parallel specialization.
            for (axis, d) in d.iter_mut().enumerate() {
                if sample & (1 << axis) != 0 {
                    *d = if sample & 8 == 0 { 0.0 } else { -0.0 };
                }
            }
            check(std::array::from_fn(|k| a[k].min(b[k])), std::array::from_fn(|k| a[k].max(b[k])), o, d);
        }
    }
    #[test]
    fn disjoint_large_slabs_survive_f32_subtraction_overflow() {
        // In f32 every subtraction below overflows to infinity. The x/y intervals
        // would then appear to overlap even though they are separated in f64.
        let h = f32::MAX;
        let lo = [h * 0.5, h * 0.9, -1.0];
        let hi = [h * 0.6, h, 1.0];
        assert_eq!(intersect(lo, hi, [-h, -h, 0.0], [1.0, 1.0, 0.0]), None);
    }

    #[test]
    fn early_rejection_matches_scalar_around_nan_quotients() {
        let inf = f32::INFINITY;
        // x/y disjoint: x needs t in [1, 2], y needs t in [3, 4].
        let lo = [1.0, 3.0, -1.0];
        let hi = [2.0, 4.0, 1.0];
        // NaN after the rejection point (inf - inf on z) must still miss.
        check([lo[0], lo[1], -inf], [hi[0], hi[1], inf], [0.0, 0.0, inf], [1.0, 1.0, 1.0]);
        check([lo[0], lo[1], -inf], [hi[0], hi[1], inf], [0.0, 0.0, -inf], [1.0, 1.0, -1.0]);
        // NaN before it: the scalar retry ignores the NaN slab, so x/y can no longer be
        // disjoint, and the packed comparison must not decide alone.
        for (o, d) in [([inf, 0.0, 0.0], [1.0, 1.0, 1.0]), ([0.0, -inf, 0.0], [1.0, -1.0, 1.0])] {
            check([-inf, lo[1], lo[2]], [inf, hi[1], hi[2]], o, d);
            check([lo[0], -inf, lo[2]], [hi[0], inf, hi[2]], o, d);
            check(lo, hi, o, d);
        }
        // Infinite directions with infinite deltas, on each axis and with zero axes present.
        for axis in 0..3 {
            for zero in 0..3 {
                let mut d = [1.0, 1.0, 1.0];
                d[axis] = inf;
                if zero != axis {
                    d[zero] = 0.0;
                }
                let mut l = lo;
                let mut h = hi;
                l[axis] = -inf;
                h[axis] = inf;
                check(l, h, [0.5; 3], d);
                check(lo, hi, [0.5; 3], d);
            }
        }
    }

    #[test]
    fn corner_endpoint_zero_bits_are_canonical() {
        for dx in [-1.0, 1.0] {
            for dy in [-1.0, 1.0] {
                for dz in [-1.0, 1.0] {
                    if let Some((a, b)) = intersect([-1.0; 3], [1.0; 3], [1.0; 3], [dx, dy, dz]) {
                        if a == 0.0 {
                            assert_eq!(a.to_bits(), 0);
                        }
                        if b == 0.0 {
                            assert_eq!(b.to_bits(), 0);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn grazing_parallel_and_exceptional_inputs_preserve_scalar_intervals() {
        let values = [f32::NEG_INFINITY, -2.0, -1.0, -0.0, 0.0, f32::from_bits(1), 1.0, 2.0, f32::INFINITY, f32::NAN];
        for axis in 0..3 {
            for &a in &values {
                for &b in &values {
                    for base in [-1.0, 0.0, 1.0] {
                        let mut o = [base; 3];
                        let mut d = o;
                        o[axis] = a;
                        d[axis] = b;
                        check([-1.0; 3], [1.0; 3], o, d);
                        let mut lo = [-1.0; 3];
                        let mut hi = [1.0; 3];
                        lo[axis] = a;
                        hi[axis] = b;
                        check(lo, hi, [base; 3], [base; 3]);
                    }
                }
            }
        }
        for sign in [-1.0, 1.0] {
            for bits in [1.0f32.to_bits() - 1, 1.0f32.to_bits(), 1.0f32.to_bits() + 1] {
                check([-1.0; 3], [1.0; 3], [2.0 * sign, f32::from_bits(bits) * sign, 0.0], [-sign, 0.0, 0.0]);
            }
        }
    }
}
