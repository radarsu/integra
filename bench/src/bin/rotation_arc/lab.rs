//! sub-napkin-dfwf's lab for exact reversals: production's x86_64 kernel (bit for bit on every
//! input that is not an exact reversal) with the exact-opposition answer chosen by `EXACT`, and the
//! cardinal shortcut placed by `PLACE` (the bench's engine names in brackets):
//!
//! - 0 (`domino`, production before sub-napkin-dfwf, bit for bit): the coordinate perpendicular
//!   (0, -z, y) or (z, 0, -x) of `from`, chosen and normalized in f64, in a call of its own.
//! - 1 (`exact_f64_inline`): the same arithmetic inlined (glass-9xzr's layout for this path).
//! - 2 (`exact_f32_inline`): the same perpendicular chosen and normalized in f32 (its 1/length
//!   multiplied in), from the prelude's `aa`, inlined.
//! - 3 (`exact_f32_called`): 2 in a call of its own.
//! - 4 (`exact_frisvad`): glam's half turn: `from` normalized in f32, then the Frisvad/Duff tangent
//!   (`vec::perpendicular`, glam's `any_orthonormal_vector`), inlined.
//! - 5 (`exact_f32_divided`, production since sub-napkin-dfwf): 2's perpendicular (chosen in f32 from the prelude's
//!   `aa`) divided by its f32 length in one packed division, inlined: a lone nonzero coordinate
//!   divides to exactly ±1, so axis reversals keep the cardinal shortcut's bits. Choosing the axis in
//!   f64 as 0 does instead took 5% longer natively (143 instructions and 33 cycles at
//!   opposite_exact/4,096 on the i9-11900H, against 135 and 32) and 5–9% in V8.
//!
//! `PLACE` puts the x86_64 cardinal shortcut (glass-9xzr; it answers only opposed coordinate
//! directions, and agrees with every path bit for bit): 0 first (production), 1 in the
//! near-opposition branch and the precise fallback (the only places its inputs reach), 2 only where
//! the f64 cross product is nonzero but below 2^-64, the tiny-cross fallback it exists to skip (with
//! `EXACT = 5` the general path answers axis reversals with its bits, so it is not needed before):
//! `cardinal_late` (0, 1), `exact_f32_divided_late` (5, 1), `exact_f32_tail` (5, 2).
//!
//! Then `bevy_checked`: Bevy's own f32 algorithm (glam 0.33.12 `Quat::from_rotation_arc` after
//! normalizing both inputs) brought up to integra's contract at the least cost: integra's validity
//! rule; no near-identity snap (glam returns the identity within 2ε of parallel, which misses `to`
//! by up to 6.9e-4); below a cosine of -0.9 integra's f64 near-opposition answer (at -0.98, where
//! integra switches, glam's normalized cross product and 1 + cos still miss `to` by 2.05e-6), with glam's half
//! turn about `any_orthonormal_vector(from)` where the f64 cross product is exactly zero (glam
//! snaps every pair within 2ε of a half turn, and returns the identity for exact reversals whose
//! normalized cosine rounds above -(1 - 2ε)); and `bevy_f64_lean`, Bevy's f64 algorithm at the
//! contract (its comment says how).
#![cfg(target_arch = "x86_64")]

use integra_math::vec;
use integra_model::{Quat, V3};

#[inline(always)]
pub fn arc<const EXACT: u8, const PLACE: u8>(from: V3, to: V3) -> Quat {
    if PLACE == 0
        && let Some(q) = rotation_arc_cardinal(from, to)
    {
        return q;
    }
    let aa = from.dot(from);
    let bb = to.dot(to);
    let product = aa * bb;
    if !(aa > vec::MIN_LENGTH * vec::MIN_LENGTH && bb > vec::MIN_LENGTH * vec::MIN_LENGTH && product < f32::MAX / 8.0) {
        if PLACE == 1
            && let Some(q) = rotation_arc_cardinal(from, to)
        {
            return q;
        }
        return rotation_arc_precise(from, to);
    }
    let m = product.sqrt();
    let d = from.dot(to);
    let w = m + d;
    let (c, cc, w) = if w > 0.02 * m {
        let c = from.cross(to);
        (c, c.dot(c), w)
    } else {
        if PLACE == 1
            && let Some(q) = rotation_arc_cardinal(from, to)
        {
            return q;
        }
        let [ax, ay, az] = from.to_array().map(f64::from);
        let [bx, by, bz] = to.to_array().map(f64::from);
        let (x, y, z) = (ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx);
        const SMALL_CROSS: f64 = 1.0 / (1u128 << 64) as f64;
        let magnitude = (x.to_bits() | y.to_bits() | z.to_bits()) & i64::MAX as u64;
        if magnitude < SMALL_CROSS.to_bits() {
            if magnitude == 0 {
                let q = match EXACT {
                    0 => opposite_f64_called(ax, ay, az, ax * ax + ay * ay + az * az),
                    1 => opposite_f64(ax, ay, az, ax * ax + ay * ay + az * az),
                    2 => opposite_f32(from, aa),
                    3 => opposite_f32_called(from, aa),
                    4 => opposite_frisvad(from, aa),
                    _ => return opposite_f32_divided(from, aa),
                };
                return packed(q);
            }
            core::hint::cold_path();
            if PLACE == 2
                && let Some(q) = rotation_arc_cardinal(from, to)
            {
                return q;
            }
            return rotation_arc_precise_opposed([ax, ay, az], [bx, by, bz], [x, y, z]);
        }
        let c = V3::new(x as f32, y as f32, z as f32);
        let cc = c.dot(c);
        if cc < f32::MIN_POSITIVE {
            return rotation_arc_precise_opposed([ax, ay, az], [bx, by, bz], [x, y, z]);
        }
        (c, cc, cc / (m - d))
    };
    let r = 1.0 / (cc + w * w).sqrt();
    Quat { x: c.x * r, y: c.y * r, z: c.z * r, w: w * r }
}

/// Production's packing of the exact answer (it keeps LLVM's ordinary path in SIMD).
#[inline(always)]
fn packed(q: Quat) -> Quat {
    // SAFETY: SSE is baseline on x86_64.
    unsafe {
        let packed = std::arch::x86_64::_mm_set_ps(q.w, q.z, q.y, q.x);
        let [x, y, z, w]: [f32; 4] = std::mem::transmute(packed);
        Quat { x, y, z, w }
    }
}

#[inline(always)]
fn opposite_f64(ax: f64, ay: f64, az: f64, aa: f64) -> Quat {
    let (x, y, z) = if ax * ax < 0.81 * aa { (0.0, -az, ay) } else { (az, 0.0, -ax) };
    let r = 1.0 / (x * x + y * y + z * z).sqrt();
    Quat { x: (x * r) as f32, y: (y * r) as f32, z: (z * r) as f32, w: 0.0 }
}

#[inline(never)]
fn opposite_f64_called(ax: f64, ay: f64, az: f64, aa: f64) -> Quat {
    opposite_f64(ax, ay, az, aa)
}

/// The coordinate perpendicular in f32: |p|² is aa − x² ≥ 0.19 aa or at least 0.81 aa, so with
/// aa in (1e-12, f32::MAX / 8) it neither overflows nor leaves the normal range. Each component
/// within 2.5 f32 rounding steps of the unit axis.
#[inline(always)]
fn opposite_f32(from: V3, aa: f32) -> Quat {
    let V3 { x, y, z } = from;
    let (p, q, s) = if x * x < 0.81 * aa { (0.0, -z, y) } else { (z, 0.0, -x) };
    let r = 1.0 / (p * p + q * q + s * s).sqrt();
    Quat { x: p * r, y: q * r, z: s * r, w: 0.0 }
}

#[inline(never)]
fn opposite_f32_called(from: V3, aa: f32) -> Quat {
    opposite_f32(from, aa)
}

/// 2's perpendicular over its f32 length: (p, 0) / |p| in one packed division (each component
/// within two f32 rounding steps of the unit axis; a lone nonzero coordinate gives exactly ±1).
#[inline(always)]
fn opposite_f32_divided(from: V3, aa: f32) -> Quat {
    use std::arch::x86_64::*;
    let V3 { x, y, z } = from;
    let (p, q, s) = if x * x < 0.81 * aa { (0.0, -z, y) } else { (z, 0.0, -x) };
    let length = (p * p + q * q + s * s).sqrt();
    // SAFETY: SSE is baseline on x86_64.
    unsafe {
        let [x, y, z, w]: [f32; 4] = std::mem::transmute(_mm_div_ps(_mm_setr_ps(p, q, s, 0.0), _mm_set1_ps(length)));
        Quat { x, y, z, w }
    }
}

#[inline(always)]
fn opposite_frisvad(from: V3, aa: f32) -> Quat {
    let unit = from * (1.0 / aa.sqrt());
    let [x, y, z] = vec::perpendicular(unit.to_array());
    Quat { x, y, z, w: 0.0 }
}

/// Bevy's f32 algorithm at integra's contract (see the module comment).
#[inline(always)]
pub fn bevy_checked(from: V3, to: V3) -> Quat {
    let valid = |v: V3| {
        let n = v.dot(v);
        n > vec::MIN_LENGTH * vec::MIN_LENGTH && n.is_finite()
    };
    if !valid(from) || !valid(to) {
        return Quat::IDENTITY;
    }
    let a = bevy_math::Vec3::new(from.x, from.y, from.z).normalize();
    let b = bevy_math::Vec3::new(to.x, to.y, to.z).normalize();
    let dot = a.dot(b);
    if dot < -0.9 {
        let [ax, ay, az] = from.to_array().map(f64::from);
        let [bx, by, bz] = to.to_array().map(f64::from);
        let (x, y, z) = (ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx);
        if (x.to_bits() | y.to_bits() | z.to_bits()) & i64::MAX as u64 == 0 {
            let q = bevy_math::Quat::from_axis_angle(a.any_orthonormal_vector(), std::f32::consts::PI);
            return Quat { x: q.x, y: q.y, z: q.z, w: q.w };
        }
        return rotation_arc_precise_opposed([ax, ay, az], [bx, by, bz], [x, y, z]);
    }
    let c = a.cross(b);
    let q = bevy_math::Quat::from_xyzw(c.x, c.y, c.z, 1.0 + dot).normalize();
    Quat { x: q.x, y: q.y, z: q.z, w: q.w }
}

/// Bevy's f64 algorithm (glam 0.33.12 `DQuat::from_rotation_arc` after normalizing both inputs in
/// f64) brought up to integra's contract at the least cost: integra's validity rule (raw Bevy
/// returns NaN for a zero or non-finite direction), and its antiparallel snap narrowed to an exactly
/// zero cross product, which also repairs the exact reversals that miss the snap (raw Bevy returns
/// the identity for them, and snaps antiparallel inputs within 2ε of a half turn to another axis,
/// rotation error up to 1.28); and Lagrange's identity, 1 + cos = |c|² / (1 − cos), for glam's
/// 1 + cos where that cancels: within about 1e-8 rad of a half turn (on `antiparallel` glam's w came
/// out 1.2e-6 where the shortest arc has 1e-12, missing `to` by 2.4e-6). 1 + cos is off by at most
/// about 5e-16, so the normalized w by 5e-16/|c|: only |c|² < 1e-16 takes the division (w then within
/// 5e-8). Its near-identity snap stays: within 2ε of parallel the identity is within 1.5e-8 of the
/// shortest arc.
#[inline(always)]
pub fn bevy_f64_lean(from: V3, to: V3) -> Quat {
    let valid = |v: V3| {
        let n = v.dot(v);
        n > vec::MIN_LENGTH * vec::MIN_LENGTH && n.is_finite()
    };
    if !valid(from) || !valid(to) {
        core::hint::cold_path();
        return Quat::IDENTITY;
    }
    let a = bevy_math::DVec3::from_array(from.to_array().map(f64::from)).normalize();
    let b = bevy_math::DVec3::from_array(to.to_array().map(f64::from)).normalize();
    const ONE_MINUS_EPS: f64 = 1.0 - 2.0 * f64::EPSILON;
    let dot = a.dot(b);
    let q = if dot > ONE_MINUS_EPS {
        bevy_math::DQuat::IDENTITY
    } else {
        let c = a.cross(b);
        if c == bevy_math::DVec3::ZERO {
            core::hint::cold_path();
            bevy_math::DQuat::from_axis_angle(a.any_orthonormal_vector(), std::f64::consts::PI)
        } else {
            let cc = c.dot(c);
            // The rare repairs as branches (cold), so the common path is glam's.
            let w = if dot < 0.0 && cc < 1e-16 {
                core::hint::cold_path();
                cc / (1.0 - dot)
            } else {
                1.0 + dot
            };
            bevy_math::DQuat::from_xyzw(c.x, c.y, c.z, w).normalize()
        }
    };
    Quat { x: q.x as f32, y: q.y as f32, z: q.z as f32, w: q.w as f32 }
}

#[inline(always)]
fn rotation_arc_cardinal(from: V3, to: V3) -> Option<Quat> {
    use std::arch::x86_64::*;
    // SAFETY: SSE is baseline on x86_64. Positive and negative zero compare equal.
    let zeros = unsafe { _mm_movemask_ps(_mm_cmpeq_ps(_mm_set_ps(0.0, from.z, from.y, from.x), _mm_setzero_ps())) & 7 };
    match zeros {
        6 => rotation_arc_on_axis::<0, 1, 2>(from, to),
        5 => rotation_arc_on_axis::<1, 2, 0>(from, to),
        3 => rotation_arc_on_axis::<2, 0, 1>(from, to),
        _ => None,
    }
}

#[inline(always)]
fn rotation_arc_on_axis<const I: usize, const J: usize, const K: usize>(from: V3, to: V3) -> Option<Quat> {
    let a = from.to_array()[I];
    let b = to.to_array();
    let main = b[I];
    let side = b[J];
    let other = b[K];
    const MIN: f32 = 1.0 / (1 << 19) as f32;
    const MAX: f32 = (1u64 << 62) as f32;
    if (a.to_bits() ^ main.to_bits()) >> 31 == 0 || !(MIN..MAX).contains(&a.abs()) || !(MIN..MAX).contains(&main.abs())
    {
        return None;
    }
    let unit = |v: f32| if v == 0.0 { v } else { 1.0f32.copysign(v) };
    if side == 0.0 && other == 0.0 {
        return Some(if I == 0 {
            Quat { x: from.z, y: 0.0, z: unit(-from.x), w: 0.0 }
        } else {
            Quat { x: 0.0, y: unit(-from.z), z: unit(from.y), w: 0.0 }
        });
    }
    if side != 0.0 && other != 0.0 {
        return None;
    }
    let offset = if side == 0.0 { other.abs() } else { side.abs() };
    let main = main.abs();
    let offset_exp = (offset.to_bits() >> 23) as i32;
    let main_exp = (main.to_bits() >> 23) as i32;
    let a_exp = (a.abs().to_bits() >> 23) as i32;
    let exp_difference = offset_exp - main_exp;
    if offset_exp == 0 || offset_exp + a_exp > 2 * 127 - 66 || exp_difference > -30 {
        return None;
    }
    let w = if exp_difference >= -124 {
        offset / (2.0 * main)
    } else {
        const HALF_UNITS: f64 = ((1u128 << 74) as f64) * ((1u128 << 74) as f64);
        let units = f64::from(offset) * HALF_UNITS / f64::from(main);
        // SAFETY: SSE2 is baseline on x86_64; units is in [0, 2^24).
        let bits = unsafe { std::arch::x86_64::_mm_cvtsd_si32(std::arch::x86_64::_mm_set_sd(units)) };
        if (units - f64::from(bits)).abs() == 0.5 {
            return None;
        }
        f32::from_bits(bits as u32)
    };
    let mut a = from.to_array();
    a[I] = 1.0f32.copysign(a[I]);
    let c = V3::from(a).cross(V3::new(unit(to.x), unit(to.y), unit(to.z)));
    Some(Quat { x: c.x, y: c.y, z: c.z, w })
}

#[inline]
fn rotation_arc_precise(from: V3, to: V3) -> Quat {
    let valid = |v: V3| {
        let squared = v.dot(v);
        squared > vec::MIN_LENGTH * vec::MIN_LENGTH && squared.is_finite()
    };
    if !valid(from) || !valid(to) {
        return Quat::IDENTITY;
    }
    let [ax, ay, az] = from.to_array().map(f64::from);
    let [bx, by, bz] = to.to_array().map(f64::from);
    let aa = ax * ax + ay * ay + az * az;
    let bb = bx * bx + by * by + bz * bz;
    let d = ax * bx + ay * by + az * bz;
    let m = (aa * bb).sqrt();
    let (x, y, z) = (ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx);
    let cc = x * x + y * y + z * z;
    if d < 0.0 && cc == 0.0 {
        return opposite_f64(ax, ay, az, aa);
    }
    let w = if d < 0.0 { cc / (m - d) } else { m + d };
    let r = 1.0 / (cc + w * w).sqrt();
    Quat { x: (x * r) as f32, y: (y * r) as f32, z: (z * r) as f32, w: (w * r) as f32 }
}

#[inline(always)]
fn rotation_arc_precise_opposed([ax, ay, az]: [f64; 3], [bx, by, bz]: [f64; 3], [x, y, z]: [f64; 3]) -> Quat {
    let aa = ax * ax + ay * ay + az * az;
    let bb = bx * bx + by * by + bz * bz;
    let d = ax * bx + ay * by + az * bz;
    let cc = x * x + y * y + z * z;
    let w = cc / ((aa * bb).sqrt() - d);
    let r = 1.0 / (cc + w * w).sqrt();
    Quat { x: (x * r) as f32, y: (y * r) as f32, z: (z * r) as f32, w: (w * r) as f32 }
}

/// `EXACT = 5` on every axis reversal the cardinal shortcut answers (each axis, sign and signed-zero
/// pattern, magnitudes 2^-19 to 2^61 and binary scales of the reversal): the bits must agree, since
/// WASM has no shortcut. Returns the count checked.
pub fn axis_reversals_agree() -> usize {
    let mut checked = 0;
    let mut state = 0x9e37_79b9u32;
    for axis in 0..3 {
        for signs in 0..16u32 {
            for exponent in -19..=61 {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                let magnitude = f32::from_bits((state >> 9) | 0x3f80_0000) * 2.0f32.powi(exponent);
                let zero = |k: u32| if signs & (1 << k) == 0 { 0.0 } else { -0.0 };
                let mut from = [zero(0), zero(1), zero(2)];
                from[axis] = if signs & 8 == 0 { magnitude } else { -magnitude };
                let from = V3::from(from);
                for scale in [0.25f32, 1.0, 2.0] {
                    let to = -from * scale;
                    let Some(expected) = rotation_arc_cardinal(from, to) else { continue };
                    let q = opposite_f32_divided(from, from.dot(from));
                    let bits = |q: Quat| [q.x, q.y, q.z, q.w].map(f32::to_bits);
                    assert_eq!(bits(q), bits(expected), "axis reversal {from:?} -> {to:?}");
                    checked += 1;
                }
            }
        }
    }
    checked
}
