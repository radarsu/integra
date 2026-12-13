//! Exact packed intervals with early disjoint-slab rejection.
//! Engines 6-8: plane pairs; EARLY bit 0 checks after x, bit 1 after y.
//! Engines 9-10: x/y axis pairs, then the z plane pair; 10 rejects disjoint x/y early.
//! Rejection is exact: later slabs only raise entry and lower exit, and the scalar fallback's
//! NaN-ignoring min/max cannot undo a disjoint pair of ordered (non-NaN) slabs.
use std::arch::wasm32::*;

#[cold]
fn exceptional(minimum: [f32; 3], maximum: [f32; 3], origin: [f32; 3], dir: [f32; 3]) -> Option<(f32, f32)> {
    super::packed_previous::intersect(minimum, maximum, origin, dir)
}

// Twelve scalar parameters stay in WASM locals. Passing the four arrays by value makes LLVM
// spill all twelve inputs to the shadow stack on every query, before the hot path runs.
// The result returns as one v128 (near, far, hit): an Option return goes through a memory
// slot, which then also carries every inline path's result.
#[cold]
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn exceptional_scalars(
    a: f32,
    b: f32,
    c: f32,
    d: f32,
    e: f32,
    f: f32,
    g: f32,
    h: f32,
    i: f32,
    j: f32,
    k: f32,
    l: f32,
) -> v128 {
    match super::packed_previous::intersect([a, b, c], [d, e, f], [g, h, i], [j, k, l]) {
        Some((near, far)) => f32x4(near, far, 1.0, 0.0),
        None => f32x4_splat(0.0),
    }
}

#[inline(always)]
fn exceptional_lean(minimum: [f32; 3], maximum: [f32; 3], origin: [f32; 3], dir: [f32; 3]) -> Option<(f32, f32)> {
    let r = exceptional_scalars(
        minimum[0], minimum[1], minimum[2], maximum[0], maximum[1], maximum[2], origin[0], origin[1], origin[2],
        dir[0], dir[1], dir[2],
    );
    (f32x4_extract_lane::<2>(r) != 0.0).then_some((f32x4_extract_lane::<0>(r), f32x4_extract_lane::<1>(r)))
}

// The hit flag alone is selected; a select over the whole Option is lowered through memory.
#[inline(always)]
fn finish_lean(enter: f64, exit: f64) -> Option<(f32, f32)> {
    let near = enter as f32;
    let far = exit as f32;
    let endpoints = (if near == 0.0 { 0.0 } else { near }, if far == 0.0 { 0.0 } else { far });
    (enter <= exit && exit >= 0.0).then_some(endpoints)
}

#[inline(always)]
fn finish(enter: f64, exit: f64) -> Option<(f32, f32)> {
    let near = enter as f32;
    let far = exit as f32;
    let endpoints = (if near == 0.0 { 0.0 } else { near }, if far == 0.0 { 0.0 } else { far });
    std::hint::select_unpredictable(enter <= exit && exit >= 0.0, Some(endpoints), None)
}

#[inline(always)]
pub fn engine<const ENGINE: u32>(
    minimum: [f32; 3],
    maximum: [f32; 3],
    origin: [f32; 3],
    dir: [f32; 3],
) -> Option<(f32, f32)> {
    match ENGINE {
        6 => intersect::<1>(minimum, maximum, origin, dir),
        7 => intersect::<2>(minimum, maximum, origin, dir),
        8 => intersect::<3>(minimum, maximum, origin, dir),
        9 => axis_pairs::<false, false>(minimum, maximum, origin, dir),
        10 => axis_pairs::<true, false>(minimum, maximum, origin, dir),
        11 => axis_pairs::<true, true>(minimum, maximum, origin, dir),
        12 => intersect_lean::<false>(minimum, maximum, origin, dir),
        _ => intersect_lean::<true>(minimum, maximum, origin, dir),
    }
}

#[inline(always)]
fn axis_pairs<const EARLY: bool, const LEAN: bool>(
    minimum: [f32; 3],
    maximum: [f32; 3],
    origin: [f32; 3],
    dir: [f32; 3],
) -> Option<(f32, f32)> {
    if (dir[0] == 0.0) | (dir[1] == 0.0) | (dir[2] == 0.0) {
        return if LEAN {
            packed_lean::<true, false>(minimum, maximum, origin, dir)
        } else {
            packed::<2, true, false>(minimum, maximum, origin, dir)
        };
    }
    let pair = |v: [f32; 3]| f64x2_promote_low_f32x4(f32x4(v[0], v[1], 0.0, 0.0));
    let o = pair(origin);
    let d = pair(dir);
    let low = f64x2_div(f64x2_sub(pair(minimum), o), d);
    let high = f64x2_div(f64x2_sub(pair(maximum), o), d);
    let near = f64x2_pmin(low, high);
    let far = f64x2_pmax(low, high);
    let mut invalid = v128_or(f64x2_ne(low, low), f64x2_ne(high, high));
    let enter = f64x2_pmax(near, i64x2_shuffle::<1, 0>(near, near));
    let exit = f64x2_pmin(far, i64x2_shuffle::<1, 0>(far, far));
    if EARLY && f64x2_extract_lane::<0>(enter) > f64x2_extract_lane::<0>(exit) {
        if i64x2_bitmask(invalid) != 0 {
            return fallback::<LEAN>(minimum, maximum, origin, dir);
        }
        return None;
    }
    let mut interval = i64x2_shuffle::<0, 2>(enter, f64x2_neg(exit));
    let delta = f64x2_sub(f64x2(minimum[2] as f64, maximum[2] as f64), f64x2_splat(origin[2] as f64));
    let t = f64x2_div(delta, f64x2(dir[2] as f64, -(dir[2] as f64)));
    invalid = v128_or(invalid, f64x2_ne(t, t));
    interval = f64x2_pmax(interval, f64x2_pmin(t, f64x2_neg(i64x2_shuffle::<1, 0>(t, t))));
    if i64x2_bitmask(invalid) != 0 {
        return fallback::<LEAN>(minimum, maximum, origin, dir);
    }
    end::<LEAN>(f64x2_extract_lane::<0>(interval), -f64x2_extract_lane::<1>(interval))
}

#[inline(always)]
fn intersect<const EARLY: u8>(
    minimum: [f32; 3],
    maximum: [f32; 3],
    origin: [f32; 3],
    dir: [f32; 3],
) -> Option<(f32, f32)> {
    if (dir[0] == 0.0) | (dir[1] == 0.0) | (dir[2] == 0.0) {
        packed::<EARLY, true, false>(minimum, maximum, origin, dir)
    } else {
        packed::<EARLY, false, false>(minimum, maximum, origin, dir)
    }
}

#[inline(always)]
fn intersect_lean<const PAIR: bool>(
    minimum: [f32; 3],
    maximum: [f32; 3],
    origin: [f32; 3],
    dir: [f32; 3],
) -> Option<(f32, f32)> {
    if (dir[0] == 0.0) | (dir[1] == 0.0) | (dir[2] == 0.0) {
        packed_lean::<true, PAIR>(minimum, maximum, origin, dir)
    } else {
        packed_lean::<false, PAIR>(minimum, maximum, origin, dir)
    }
}

// One plane pair as [enter, -exit], folded into the running interval.
#[inline(always)]
fn slab(interval: v128, invalid: &mut v128, low: f32, high: f32, origin: f32, dir: f32) -> v128 {
    let delta = f64x2_sub(f64x2(low as f64, high as f64), f64x2_splat(origin as f64));
    let t = f64x2_div(delta, f64x2(dir as f64, -(dir as f64)));
    *invalid = v128_or(*invalid, f64x2_ne(t, t));
    f64x2_pmax(interval, f64x2_pmin(t, f64x2_neg(i64x2_shuffle::<1, 0>(t, t))))
}

// Straight-line axes: a `for axis` loop with `continue` stays a loop indexing the arrays,
// which LLVM then keeps in linear memory (twelve stores per query).
#[inline(always)]
fn packed_lean<const PARALLEL: bool, const PAIR: bool>(
    minimum: [f32; 3],
    maximum: [f32; 3],
    origin: [f32; 3],
    dir: [f32; 3],
) -> Option<(f32, f32)> {
    if PARALLEL {
        let outside =
            |axis: usize| (dir[axis] == 0.0) & !((origin[axis] >= minimum[axis]) & (origin[axis] <= maximum[axis]));
        if outside(0) | outside(1) | outside(2) {
            return None;
        }
    }
    let mut interval = f64x2_splat(f64::NEG_INFINITY);
    let mut invalid = f64x2_splat(0.0);
    if !PARALLEL || dir[0] != 0.0 {
        interval = slab(interval, &mut invalid, minimum[0], maximum[0], origin[0], dir[0]);
    }
    if !PARALLEL || dir[1] != 0.0 {
        interval = slab(interval, &mut invalid, minimum[1], maximum[1], origin[1], dir[1]);
    }
    // [enter, -exit] is disjoint when enter > exit. Ordered comparison is false for NaN;
    // an earlier NaN takes the precise fallback.
    if f64x2_extract_lane::<0>(interval) > -f64x2_extract_lane::<1>(interval) {
        return if i64x2_bitmask(invalid) != 0 { exceptional_lean(minimum, maximum, origin, dir) } else { None };
    }
    if !PARALLEL || dir[2] != 0.0 {
        interval = slab(interval, &mut invalid, minimum[2], maximum[2], origin[2], dir[2]);
    }
    if i64x2_bitmask(invalid) != 0 {
        return exceptional_lean(minimum, maximum, origin, dir);
    }
    let (enter, exit) = (f64x2_extract_lane::<0>(interval), -f64x2_extract_lane::<1>(interval));
    if PAIR { finish_pair(enter, exit) } else { finish_lean(enter, exit) }
}

// Select an Option<u64> of both endpoint bit patterns: a scalar pair, kept out of memory.
#[inline(always)]
fn finish_pair(enter: f64, exit: f64) -> Option<(f32, f32)> {
    let (near, far) = (enter as f32, exit as f32);
    let (near, far) = (if near == 0.0 { 0.0 } else { near }, if far == 0.0 { 0.0 } else { far });
    std::hint::select_unpredictable(
        (enter <= exit) & (exit >= 0.0),
        Some(near.to_bits() as u64 | (far.to_bits() as u64) << 32),
        None,
    )
    .map(|bits| (f32::from_bits(bits as u32), f32::from_bits((bits >> 32) as u32)))
}

#[inline(always)]
fn fallback<const LEAN: bool>(
    minimum: [f32; 3],
    maximum: [f32; 3],
    origin: [f32; 3],
    dir: [f32; 3],
) -> Option<(f32, f32)> {
    if LEAN { exceptional_lean(minimum, maximum, origin, dir) } else { exceptional(minimum, maximum, origin, dir) }
}

#[inline(always)]
fn end<const LEAN: bool>(enter: f64, exit: f64) -> Option<(f32, f32)> {
    if LEAN { finish_lean(enter, exit) } else { finish(enter, exit) }
}

#[inline(always)]
fn packed<const EARLY: u8, const PARALLEL: bool, const LEAN: bool>(
    minimum: [f32; 3],
    maximum: [f32; 3],
    origin: [f32; 3],
    dir: [f32; 3],
) -> Option<(f32, f32)> {
    if PARALLEL {
        let outside =
            |axis: usize| (dir[axis] == 0.0) & !((origin[axis] >= minimum[axis]) & (origin[axis] <= maximum[axis]));
        if outside(0) | outside(1) | outside(2) {
            return None;
        }
    }
    let mut interval = f64x2_splat(f64::NEG_INFINITY);
    let mut invalid = f64x2_splat(0.0);
    for axis in 0..3 {
        if PARALLEL && dir[axis] == 0.0 {
            continue;
        }
        let delta = f64x2_sub(f64x2(minimum[axis] as f64, maximum[axis] as f64), f64x2_splat(origin[axis] as f64));
        let t = f64x2_div(delta, f64x2(dir[axis] as f64, -(dir[axis] as f64)));
        invalid = v128_or(invalid, f64x2_ne(t, t));
        interval = f64x2_pmax(interval, f64x2_pmin(t, f64x2_neg(i64x2_shuffle::<1, 0>(t, t))));
        if (axis == 0 && EARLY & 1 != 0) || (axis == 1 && EARLY & 2 != 0) {
            // [enter, -exit] is disjoint when enter > exit. The reflected lane is exit.
            // Ordered comparison is false for NaN; an earlier NaN must use the precise fallback.
            let reflected = f64x2_neg(i64x2_shuffle::<1, 0>(interval, interval));
            if i64x2_bitmask(f64x2_gt(interval, reflected)) & 1 != 0 {
                if i64x2_bitmask(invalid) != 0 {
                    return fallback::<LEAN>(minimum, maximum, origin, dir);
                }
                return None;
            }
        }
    }
    if i64x2_bitmask(invalid) != 0 {
        return fallback::<LEAN>(minimum, maximum, origin, dir);
    }
    end::<LEAN>(f64x2_extract_lane::<0>(interval), -f64x2_extract_lane::<1>(interval))
}
