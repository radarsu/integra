//! Single-query research alternatives. All setup and distance reconstruction are timed.
//! Friederichs et al. (2025), https://doi.org/10.1111/cgf.70041;
//! Mahovsky & Wyvill (2004), https://cspages.ucalgary.ca/~blob/ps/jgt04.pdf.
//! These alternatives are experimental, not interchangeable numerical contracts:
//! float_slabs loses precision; normalized changes rounding; reciprocal adds rounding;
//! rational_filtered preserves the quotient ordering but costs more comparisons.
use integra_kernel::math::{Aabb, Vec3};

#[inline]
pub fn reciprocal(b: &Aabb, o: Vec3, d: Vec3) -> Option<(f32, f32)> {
    let mut lo = f64::NEG_INFINITY;
    let mut hi = f64::INFINITY;
    for a in 0..3 {
        let (o, d, l, h) = (o.axis(a), d.axis(a), b.min.axis(a), b.max.axis(a));
        if d == 0.0 {
            if !(o >= l && o <= h) {
                return None;
            }
        } else {
            let inv = 1.0 / d as f64;
            let x = (l as f64 - o as f64) * inv;
            let y = (h as f64 - o as f64) * inv;
            lo = lo.max(x.min(y));
            hi = hi.min(x.max(y));
        }
    }
    (lo <= hi && hi >= 0.0).then_some((lo as f32, hi as f32))
}

#[inline]
pub fn float_slabs(b: &Aabb, o: Vec3, d: Vec3) -> Option<(f32, f32)> {
    let mut lo = f32::NEG_INFINITY;
    let mut hi = f32::INFINITY;
    for a in 0..3 {
        let inv = 1.0 / d.axis(a);
        let x = (b.min.axis(a) - o.axis(a)) * inv;
        let y = (b.max.axis(a) - o.axis(a)) * inv;
        lo = lo.max(x.min(y));
        hi = hi.min(x.max(y));
    }
    (lo <= hi && hi >= 0.0).then_some((lo, hi))
}

#[inline]
pub fn normalized(b: &Aabb, o: Vec3, d: Vec3) -> Option<(f32, f32)> {
    if d.x == 0.0 || d.y == 0.0 || d.z == 0.0 {
        return super::previous::ray(b, o, d);
    }
    let i = if d.x.abs() > d.y.abs() { 0 } else { 1 };
    let i = if d.axis(i).abs() > d.z.abs() { i } else { 2 };
    let mut lo = b.min.axis(i) as f64;
    let mut hi = b.max.axis(i) as f64;
    for k in [(i + 1) % 3, (i + 2) % 3] {
        let s = d.axis(i) as f64 / d.axis(k) as f64;
        let offset = o.axis(i) as f64 - o.axis(k) as f64 * s;
        let x = b.min.axis(k) as f64 * s + offset;
        let y = b.max.axis(k) as f64 * s + offset;
        lo = lo.max(x.min(y));
        hi = hi.min(x.max(y));
    }
    if lo > hi {
        return None;
    }
    let x = (lo - o.axis(i) as f64) / d.axis(i) as f64;
    let y = (hi - o.axis(i) as f64) / d.axis(i) as f64;
    let near = x.min(y);
    let far = x.max(y);
    (far >= 0.0).then_some((near as f32, far as f32))
}

#[inline]
fn greater(a: (f64, f64), b: (f64, f64)) -> bool {
    let p = a.0 * b.1;
    let q = b.0 * a.1;
    if (p - q).abs() <= (p.abs() + q.abs()) * (4.0 * f64::EPSILON) { a.0 / a.1 > b.0 / b.1 } else { p > q }
}

#[inline]
pub fn rational_filtered(b: &Aabb, o: Vec3, d: Vec3) -> Option<(f32, f32)> {
    let mut lo = (f64::NEG_INFINITY, 1.0);
    let mut hi = (f64::INFINITY, 1.0);
    for k in 0..3 {
        let (dir, origin, l, h) = (d.axis(k), o.axis(k), b.min.axis(k), b.max.axis(k));
        if !dir.is_finite() || !origin.is_finite() || !l.is_finite() || !h.is_finite() {
            return super::previous::ray(b, o, d);
        }
        if dir == 0.0 {
            if !(origin >= l && origin <= h) {
                return None;
            }
            continue;
        }
        let (a, z) = if dir < 0.0 {
            (-(h as f64 - origin as f64), -(l as f64 - origin as f64))
        } else {
            (l as f64 - origin as f64, h as f64 - origin as f64)
        };
        let near = (a, (dir as f64).abs());
        let far = (z, (dir as f64).abs());
        if greater(near, lo) {
            lo = near;
        }
        if greater(hi, far) {
            hi = far;
        }
    }
    if greater(lo, hi) || hi.0 < 0.0 { None } else { Some(((lo.0 / lo.1) as f32, (hi.0 / hi.1) as f32)) }
}

// Direct quotients with a running interval, for finite, ordered boxes.
#[inline]
pub fn direct(b: &Aabb, o: Vec3, d: Vec3) -> Option<(f32, f32)> {
    if d.x.is_nan() || d.y.is_nan() || d.z.is_nan() || o.x.is_nan() || o.y.is_nan() || o.z.is_nan() {
        return None;
    }
    let mut lo = f64::NEG_INFINITY;
    let mut hi = f64::INFINITY;
    for a in 0..3 {
        let (o, d, l, h) = (o.axis(a), d.axis(a), b.min.axis(a), b.max.axis(a));
        if d == 0.0 {
            if !(o >= l && o <= h) {
                return None;
            }
        } else {
            let x = (l as f64 - o as f64) / d as f64;
            let y = (h as f64 - o as f64) / d as f64;
            lo = lo.max(x.min(y));
            hi = hi.min(x.max(y));
        }
    }
    let canonical = |v: f64| {
        let v = v as f32;
        if v == 0.0 { 0.0 } else { v }
    };
    (lo <= hi && hi >= 0.0).then_some((canonical(lo), canonical(hi)))
}

// Rejected SSE2 layout: faster in an isolated probe, slower in the actual AoS arena.
#[cfg(target_arch = "x86_64")]
#[inline]
pub fn axis_pairs(b: &Aabb, o: Vec3, d: Vec3) -> Option<(f32, f32)> {
    if d.x == 0.0 || d.y == 0.0 || d.z == 0.0 {
        return super::previous::ray(b, o, d);
    }
    // SAFETY: SSE2 is guaranteed on x86-64; all operations use registers only.
    unsafe {
        use std::arch::x86_64::*;
        let origin = _mm_set_pd(o.y as f64, o.x as f64);
        let dir = _mm_set_pd(d.y as f64, d.x as f64);
        let a = _mm_div_pd(_mm_sub_pd(_mm_set_pd(b.min.y as f64, b.min.x as f64), origin), dir);
        let z = _mm_div_pd(_mm_sub_pd(_mm_set_pd(b.max.y as f64, b.max.x as f64), origin), dir);
        let z0 = (b.min.z as f64 - o.z as f64) / d.z as f64;
        let z1 = (b.max.z as f64 - o.z as f64) / d.z as f64;
        if _mm_movemask_pd(_mm_or_pd(_mm_cmpunord_pd(a, a), _mm_cmpunord_pd(z, z))) != 0 || z0.is_nan() || z1.is_nan() {
            return super::previous::ray(b, o, d);
        }
        let near = _mm_min_pd(a, z);
        let far = _mm_max_pd(a, z);
        let enter = _mm_cvtsd_f64(_mm_max_pd(near, _mm_shuffle_pd(near, near, 1))).max(z0.min(z1));
        let exit = _mm_cvtsd_f64(_mm_min_pd(far, _mm_shuffle_pd(far, far, 1))).min(z0.max(z1));
        (enter <= exit && exit >= 0.0).then_some((enter as f32, exit as f32))
    }
}

#[cfg(not(target_arch = "x86_64"))]
#[inline]
pub fn axis_pairs(b: &Aabb, o: Vec3, d: Vec3) -> Option<(f32, f32)> {
    super::previous::ray(b, o, d)
}

// Specialize the active axes instead of reducing through infinite slabs. A NaN interval
// needs the original operation order: an inactive slab after it can replace NaN with an
// infinity under Rust's IEEE-minimum/maximum semantics.
#[inline(always)]
fn finish(enter: f64, exit: f64) -> Option<(f32, f32)> {
    let near = enter as f32;
    let far = exit as f32;
    let endpoints = (if near == 0.0 { 0.0 } else { near }, if far == 0.0 { 0.0 } else { far });
    std::hint::select_unpredictable(enter <= exit && exit >= 0.0, Some(endpoints), None)
}

#[inline(always)]
fn slab<const AXIS: usize>(min: &[f32; 3], max: &[f32; 3], origin: &[f32; 3], dir: &[f32; 3]) -> (f64, f64) {
    let d = dir[AXIS] as f64;
    let o = origin[AXIS] as f64;
    ((min[AXIS] as f64 - o) / d, (max[AXIS] as f64 - o) / d)
}

#[inline(always)]
fn one_axis<const AXIS: usize>(
    b: &Aabb,
    o: Vec3,
    d: Vec3,
    min: &[f32; 3],
    max: &[f32; 3],
    origin: &[f32; 3],
    dir: &[f32; 3],
) -> Option<(f32, f32)> {
    let (a, z) = slab::<AXIS>(min, max, origin, dir);
    let (enter, exit) = (a.min(z), a.max(z));
    if enter.is_nan() || exit.is_nan() { super::previous::ray(b, o, d) } else { finish(enter, exit) }
}

#[inline(always)]
fn two_axes<const A: usize, const B: usize>(
    b: &Aabb,
    o: Vec3,
    d: Vec3,
    min: &[f32; 3],
    max: &[f32; 3],
    origin: &[f32; 3],
    dir: &[f32; 3],
) -> Option<(f32, f32)> {
    let (a, z) = slab::<A>(min, max, origin, dir);
    let (u, y) = slab::<B>(min, max, origin, dir);
    let enter = a.min(z).max(u.min(y));
    let exit = a.max(z).min(u.max(y));
    if enter.is_nan() || exit.is_nan() { super::previous::ray(b, o, d) } else { finish(enter, exit) }
}

#[inline(always)]
pub fn zero_axes(b: &Aabb, o: Vec3, d: Vec3) -> Option<(f32, f32)> {
    let min = b.min.into_array();
    let max = b.max.into_array();
    let origin = o.into_array();
    let dir = d.into_array();
    if dir.iter().chain(origin.iter()).any(|v| v.is_nan()) {
        return None;
    }
    let mask = (dir[0] == 0.0) as u8 | ((dir[1] == 0.0) as u8) << 1 | ((dir[2] == 0.0) as u8) << 2;
    if mask == 0 {
        return integra_math::ray::intersect(min, max, origin, dir);
    }
    for axis in 0..3 {
        if mask & (1 << axis) != 0 && !(origin[axis] >= min[axis] && origin[axis] <= max[axis]) {
            return None;
        }
    }
    match mask {
        7 => Some((f32::NEG_INFINITY, f32::INFINITY)),
        6 => one_axis::<0>(b, o, d, &min, &max, &origin, &dir),
        5 => one_axis::<1>(b, o, d, &min, &max, &origin, &dir),
        3 => one_axis::<2>(b, o, d, &min, &max, &origin, &dir),
        4 => two_axes::<0, 1>(b, o, d, &min, &max, &origin, &dir),
        2 => two_axes::<0, 2>(b, o, d, &min, &max, &origin, &dir),
        1 => two_axes::<1, 2>(b, o, d, &min, &max, &origin, &dir),
        _ => unreachable!(),
    }
}

#[cfg(target_arch = "x86_64")]
#[inline(always)]
fn paired_planar<const A: usize, const B: usize, const Z: usize>(b: &Aabb, o: Vec3, d: Vec3) -> Option<(f32, f32)> {
    if !(o.axis(Z) >= b.min.axis(Z) && o.axis(Z) <= b.max.axis(Z)) {
        return None;
    }
    // SAFETY: SSE2 is guaranteed on x86-64. These operations only use registers.
    unsafe {
        use std::arch::x86_64::*;
        let origin = _mm_set_pd(o.axis(B) as f64, o.axis(A) as f64);
        let dir = _mm_set_pd(d.axis(B) as f64, d.axis(A) as f64);
        let a = _mm_div_pd(_mm_sub_pd(_mm_set_pd(b.min.axis(B) as f64, b.min.axis(A) as f64), origin), dir);
        let z = _mm_div_pd(_mm_sub_pd(_mm_set_pd(b.max.axis(B) as f64, b.max.axis(A) as f64), origin), dir);
        if _mm_movemask_pd(_mm_or_pd(_mm_cmpunord_pd(a, a), _mm_cmpunord_pd(z, z))) != 0 {
            return super::previous::ray(b, o, d);
        }
        let near = _mm_min_pd(a, z);
        let far = _mm_max_pd(a, z);
        let enter = _mm_cvtsd_f64(_mm_max_pd(near, _mm_shuffle_pd(near, near, 1)));
        let exit = _mm_cvtsd_f64(_mm_min_pd(far, _mm_shuffle_pd(far, far, 1)));
        finish(enter, exit)
    }
}

#[inline(always)]
fn single_axis<const A: usize, const B: usize, const C: usize>(b: &Aabb, o: Vec3, d: Vec3) -> Option<(f32, f32)> {
    if !(o.axis(B) >= b.min.axis(B) && o.axis(B) <= b.max.axis(B))
        || !(o.axis(C) >= b.min.axis(C) && o.axis(C) <= b.max.axis(C))
    {
        return None;
    }
    let direction = d.axis(A) as f64;
    let origin = o.axis(A) as f64;
    let a = (b.min.axis(A) as f64 - origin) / direction;
    let z = (b.max.axis(A) as f64 - origin) / direction;
    let (enter, exit) = (a.min(z), a.max(z));
    if enter.is_nan() || exit.is_nan() { super::previous::ray(b, o, d) } else { finish(enter, exit) }
}

#[inline(always)]
pub fn active_axes(b: &Aabb, o: Vec3, d: Vec3) -> Option<(f32, f32)> {
    let mask = (d.x == 0.0) as u8 | ((d.y == 0.0) as u8) << 1 | ((d.z == 0.0) as u8) << 2;
    if mask == 0 {
        return integra_math::ray::intersect(b.min.into_array(), b.max.into_array(), o.into_array(), d.into_array());
    }
    if d.x.is_nan() || d.y.is_nan() || d.z.is_nan() || o.x.is_nan() || o.y.is_nan() || o.z.is_nan() {
        return None;
    }
    #[cfg(target_arch = "x86_64")]
    match mask {
        1 => return paired_planar::<1, 2, 0>(b, o, d),
        2 => return paired_planar::<0, 2, 1>(b, o, d),
        4 => return paired_planar::<0, 1, 2>(b, o, d),
        _ => {}
    }
    match mask {
        7 => {
            let inside = (o.x >= b.min.x && o.x <= b.max.x)
                && (o.y >= b.min.y && o.y <= b.max.y)
                && (o.z >= b.min.z && o.z <= b.max.z);
            if inside { Some((f32::NEG_INFINITY, f32::INFINITY)) } else { None }
        }
        6 => single_axis::<0, 1, 2>(b, o, d),
        5 => single_axis::<1, 0, 2>(b, o, d),
        3 => single_axis::<2, 0, 1>(b, o, d),
        _ => super::previous::ray(b, o, d),
    }
}

// Zero-axis rays as one running interval: the inactive slabs' ±infinity reductions are skipped.
// Bit-identical to the scalar slabs: Rust's min/max ignore NaN, so with at least one inactive
// slab (−∞, +∞) the scalar reduction equals the running one started at (−∞, +∞).
#[inline(always)]
pub fn zero_direct(b: &Aabb, o: Vec3, d: Vec3) -> Option<(f32, f32)> {
    let (min, max, origin, dir) = (b.min.into_array(), b.max.into_array(), o.into_array(), d.into_array());
    if !((dir[0] == 0.0) | (dir[1] == 0.0) | (dir[2] == 0.0)) {
        return integra_math::ray::intersect(min, max, origin, dir);
    }
    running::<0>(min, max, origin, dir)
}

#[inline(always)]
fn running<const MODE: u8>(min: [f32; 3], max: [f32; 3], origin: [f32; 3], dir: [f32; 3]) -> Option<(f32, f32)> {
    if dir.iter().chain(origin.iter()).any(|v| v.is_nan()) {
        return None;
    }
    let mut enter = f64::NEG_INFINITY;
    let mut exit = f64::INFINITY;
    for axis in 0..3 {
        if dir[axis] == 0.0 {
            if !(origin[axis] >= min[axis] && origin[axis] <= max[axis]) {
                return None;
            }
        } else {
            let o = origin[axis] as f64;
            let low = (min[axis] as f64 - o) / dir[axis] as f64;
            let high = (max[axis] as f64 - o) / dir[axis] as f64;
            enter = enter.max(low.min(high));
            exit = exit.min(low.max(high));
        }
    }
    finish_mode::<MODE>(enter, exit)
}

// 0: select over the whole Option (memory slots); 1: hit flag only (`then_some`);
// 2: select an `Option<u64>` holding both endpoint bit patterns, a register scalar pair.
#[inline(always)]
fn finish_mode<const MODE: u8>(enter: f64, exit: f64) -> Option<(f32, f32)> {
    let (near, far) = (enter as f32, exit as f32);
    let (near, far) = (if near == 0.0 { 0.0 } else { near }, if far == 0.0 { 0.0 } else { far });
    let hit = (enter <= exit) & (exit >= 0.0);
    match MODE {
        0 => finish(enter, exit),
        1 => hit.then_some((near, far)),
        _ => std::hint::select_unpredictable(hit, Some(near.to_bits() as u64 | (far.to_bits() as u64) << 32), None)
            .map(|bits| (f32::from_bits(bits as u32), f32::from_bits((bits >> 32) as u32))),
    }
}

// Production plane pairs with the flag-only result select (a select over the whole Option
// picks between two stack slots), zero-axis running intervals, and optional exact early
// rejection after the y slab.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
pub fn lean<const EARLY: bool, const MODE: u8>(b: &Aabb, o: Vec3, d: Vec3) -> Option<(f32, f32)> {
    lean_split::<EARLY, MODE, MODE>(b, o, d)
}

// ZERO selects the zero-axis path's result mode separately.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
pub fn lean_split<const EARLY: bool, const MODE: u8, const ZERO: u8>(b: &Aabb, o: Vec3, d: Vec3) -> Option<(f32, f32)> {
    use std::arch::x86_64::*;
    let (min, max, origin, dir) = (b.min.into_array(), b.max.into_array(), o.into_array(), d.into_array());
    if (dir[0] == 0.0) | (dir[1] == 0.0) | (dir[2] == 0.0) {
        return running::<ZERO>(min, max, origin, dir);
    }
    // SAFETY: SSE2 is guaranteed on x86-64. All operations stay in registers.
    unsafe {
        let slab = |interval: __m128d, invalid: &mut __m128d, axis: usize| {
            let delta = _mm_sub_pd(_mm_set_pd(max[axis] as f64, min[axis] as f64), _mm_set1_pd(origin[axis] as f64));
            let t = _mm_div_pd(delta, _mm_set_pd(-(dir[axis] as f64), dir[axis] as f64));
            *invalid = _mm_or_pd(*invalid, _mm_cmpunord_pd(t, t));
            _mm_max_pd(interval, _mm_min_pd(t, _mm_xor_pd(_mm_shuffle_pd(t, t, 1), _mm_set1_pd(-0.0))))
        };
        let mut invalid = _mm_setzero_pd();
        let mut interval = slab(_mm_set1_pd(f64::NEG_INFINITY), &mut invalid, 0);
        interval = slab(interval, &mut invalid, 1);
        if EARLY && _mm_cvtsd_f64(interval) > -_mm_cvtsd_f64(_mm_unpackhi_pd(interval, interval)) {
            return if _mm_movemask_pd(invalid) != 0 { super::previous::ray(b, o, d) } else { None };
        }
        interval = slab(interval, &mut invalid, 2);
        if _mm_movemask_pd(invalid) != 0 {
            return super::previous::ray(b, o, d);
        }
        finish_mode::<MODE>(_mm_cvtsd_f64(interval), -_mm_cvtsd_f64(_mm_unpackhi_pd(interval, interval)))
    }
}

#[cfg(not(target_arch = "x86_64"))]
#[inline(always)]
pub fn lean_split<const EARLY: bool, const MODE: u8, const ZERO: u8>(b: &Aabb, o: Vec3, d: Vec3) -> Option<(f32, f32)> {
    zero_direct(b, o, d)
}

#[cfg(not(target_arch = "x86_64"))]
#[inline(always)]
pub fn lean<const EARLY: bool, const MODE: u8>(b: &Aabb, o: Vec3, d: Vec3) -> Option<(f32, f32)> {
    zero_direct(b, o, d)
}
