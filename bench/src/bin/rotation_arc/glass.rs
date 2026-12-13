//! Frozen production before sub-domino-eaxz: glass-9xzr's x86_64 kernel (cardinal-axis shortcut, tiny-cross
//! bit test, exact opposition inline in the caller). Kept as the timing baseline; bit-identical to it.
use integra_math::vec;
use integra_model::{Quat, V3};

#[inline(always)]
pub fn arc(from: V3, to: V3) -> Quat {
    #[cfg(target_arch = "x86_64")]
    if let Some(q) = rotation_arc_cardinal(from, to) {
        return q;
    }
    // A homogeneous shortest-arc quaternion: (from × to, |from||to| + from·to).
    // Normalize only the result, avoiding two input normalizations and one square root.
    // Eisele, https://raw.org/math/algebra/quaternion-from-two-vectors/ (2022).
    let aa = from.dot(from);
    let bb = to.dot(to);
    let product = aa * bb;
    if !(aa > vec::MIN_LENGTH * vec::MIN_LENGTH && bb > vec::MIN_LENGTH * vec::MIN_LENGTH && product < f32::MAX / 8.0) {
        return rotation_arc_precise(from, to);
    }
    let m = product.sqrt();
    let d = from.dot(to);
    let w = m + d;
    let (c, cc, w) = if w > 0.02 * m {
        let c = from.cross(to);
        (c, c.dot(c), w)
    } else {
        // Near opposition, both the cross product and m+d suffer cancellation.
        // f64 products preserve the small cross product; rationalize the scalar
        // with Lagrange's identity: m+d = |from×to|²/(m-d).
        let [ax, ay, az] = from.to_array().map(f64::from);
        let [bx, by, bz] = to.to_array().map(f64::from);
        #[cfg(any(target_arch = "wasm32", target_arch = "x86_64"))]
        let (x, y, z) = (ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx);
        #[cfg(any(target_arch = "wasm32", target_arch = "x86_64"))]
        {
            const SMALL_CROSS: f64 = 1.0 / (1u128 << 64) as f64;
            // The OR can only increase the magnitude bits. If it is zero,
            // the cross is exactly zero. If it is below 2^-64, the f32
            // squared length falls below the normal range after rounding.
            let magnitude = (x.to_bits() | y.to_bits() | z.to_bits()) & i64::MAX as u64;
            if magnitude < SMALL_CROSS.to_bits() {
                if magnitude == 0 {
                    let q = rotation_arc_opposite(ax, ay, az, ax * ax + ay * ay + az * az);
                    // SAFETY: SSE is baseline on x86_64. Packing the return
                    // value lets LLVM retain SIMD code for the ordinary path.
                    #[cfg(target_arch = "x86_64")]
                    let q = unsafe {
                        let packed = std::arch::x86_64::_mm_set_ps(q.w, q.z, q.y, q.x);
                        let [x, y, z, w]: [f32; 4] = std::mem::transmute(packed);
                        Quat { x, y, z, w }
                    };
                    return q;
                }
                core::hint::cold_path();
                return rotation_arc_precise_opposed([ax, ay, az], [bx, by, bz], [x, y, z]);
            }
        }
        #[cfg(any(target_arch = "wasm32", target_arch = "x86_64"))]
        let c = V3::new(x as f32, y as f32, z as f32);
        #[cfg(not(any(target_arch = "wasm32", target_arch = "x86_64")))]
        let c = V3::new((ay * bz - az * by) as f32, (az * bx - ax * bz) as f32, (ax * by - ay * bx) as f32);
        let cc = c.dot(c);
        if cc < f32::MIN_POSITIVE {
            #[cfg(any(target_arch = "wasm32", target_arch = "x86_64"))]
            return rotation_arc_precise_opposed([ax, ay, az], [bx, by, bz], [x, y, z]);
            #[cfg(not(any(target_arch = "wasm32", target_arch = "x86_64")))]
            return rotation_arc_precise(from, to);
        }
        (c, cc, cc / (m - d))
    };
    let r = 1.0 / (cc + w * w).sqrt();
    Quat { x: c.x * r, y: c.y * r, z: c.z * r, w: w * r }
}
#[cfg(target_arch = "x86_64")]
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

#[cfg(target_arch = "x86_64")]
#[inline(always)]
fn rotation_arc_on_axis<const I: usize, const J: usize, const K: usize>(from: V3, to: V3) -> Option<Quat> {
    let a = from.to_array()[I];
    let b = to.to_array();
    let main = b[I];
    let side = b[J];
    let other = b[K];
    // Inside these bounds, both f32 squared lengths are finite and above MIN_LENGTH².
    const MIN: f32 = 1.0 / (1 << 19) as f32;
    const MAX: f32 = (1u64 << 62) as f32;
    if (a.to_bits() ^ main.to_bits()) >> 31 == 0 || !(MIN..MAX).contains(&a.abs()) || !(MIN..MAX).contains(&main.abs())
    {
        return None;
    }
    let unit = |v: f32| if v == 0.0 { v } else { 1.0f32.copysign(v) };
    if side == 0.0 && other == 0.0 {
        // As in glam's antiparallel branch, construct the unit axis directly.
        // Use the existing perpendicular and keep its signed zeros.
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
    // The exponent sum bounds the cross below 2^-64, so the original path
    // uses f64. The exponent difference bounds the half-angle below 2^-30,
    // so the offset squares vanish in both f64 length calculations.
    if offset_exp == 0 || offset_exp + a_exp > 2 * 127 - 66 || exp_difference > -30 {
        return None;
    }
    // The precise scalar reduces to |offset|/(2*|main|). A normal quotient
    // of two f32 significands cannot be an f32 midpoint. The rounding error
    // of the original four f64 operations is smaller than the distance to one.
    let w = if exp_difference >= -124 {
        offset / (2.0 * main)
    } else {
        // In units of 2^-149 the encoding is linear up to 2^24, the upper
        // bound here. Round directly to the encoding to avoid subnormal f32
        // arithmetic. Exact halfway cases still use the original f64 path.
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

/// Large magnitudes and the ill-conditioned neighborhood of the antiparallel singularity.
/// f64 products avoid f32 cross-product cancellation near opposition. Lagrange's identity gives
/// |a||b| + a·b = |a×b|² / (|a||b| - a·b), avoiding cancellation near 180 degrees.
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
        #[cfg(target_arch = "wasm32")]
        return rotation_arc_opposite(ax, ay, az, aa);
        #[cfg(not(target_arch = "wasm32"))]
        {
            let (x, y, z) = if ax * ax < 0.81 * aa { (0.0, -az, ay) } else { (az, 0.0, -ax) };
            let r = 1.0 / (x * x + y * y + z * z).sqrt();
            return Quat { x: (x * r) as f32, y: (y * r) as f32, z: (z * r) as f32, w: 0.0 };
        }
    }
    let w = if d < 0.0 { cc / (m - d) } else { m + d };
    let r = 1.0 / (cc + w * w).sqrt();
    Quat { x: (x * r) as f32, y: (y * r) as f32, z: (z * r) as f32, w: (w * r) as f32 }
}

/// Reuse the cross product when the f32 check already established valid and opposed inputs.
#[cfg(any(target_arch = "wasm32", target_arch = "x86_64"))]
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

/// Exactly opposite: keep the deterministic perpendicular axis and its f64 normalization.
#[cfg(any(target_arch = "wasm32", target_arch = "x86_64"))]
#[inline]
fn rotation_arc_opposite(ax: f64, ay: f64, az: f64, aa: f64) -> Quat {
    let (x, y, z) = if ax * ax < 0.81 * aa { (0.0, -az, ay) } else { (az, 0.0, -ax) };
    let r = 1.0 / (x * x + y * y + z * z).sqrt();
    Quat { x: (x * r) as f32, y: (y * r) as f32, z: (z * r) as f32, w: 0.0 }
}
