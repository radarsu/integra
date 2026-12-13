//! Native underflow research: faster tiny-cross cases, rejected ordinary-case regressions.
use integra_math::vec;
use integra_model::{Quat, V3};
#[cfg_attr(target_arch = "x86_64", inline(always))]
#[cfg_attr(not(target_arch = "x86_64"), inline)]
pub fn previous(from: V3, to: V3) -> Quat {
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
    let (c, w) = if w > 0.02 * m {
        (from.cross(to), w)
    } else {
        // Near opposition, both the cross product and m+d suffer cancellation.
        // f64 products preserve the small cross product; rationalize the scalar
        // with Lagrange's identity: m+d = |from×to|²/(m-d).
        let [ax, ay, az] = from.to_array().map(f64::from);
        let [bx, by, bz] = to.to_array().map(f64::from);
        #[cfg(any(target_arch = "wasm32", target_arch = "x86_64"))]
        let (x, y, z) = (ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx);
        // Check before rounding to f32: a tiny nonzero cross product must keep
        // its axis. Packing the native result lets LLVM retain SIMD code for
        // the ordinary path while eliminating the repeated precise fallback.
        #[cfg(target_arch = "x86_64")]
        if x == 0.0 && y == 0.0 && z == 0.0 {
            let q = rotation_arc_opposite(ax, ay, az, ax * ax + ay * ay + az * az);
            // SAFETY: SSE is guaranteed on x86_64; the register and four f32
            // fields have the same size/layout and no memory is accessed.
            let packed = unsafe { std::arch::x86_64::_mm_set_ps(q.w, q.z, q.y, q.x) };
            let [x, y, z, w]: [f32; 4] = unsafe { std::mem::transmute(packed) };
            return Quat { x, y, z, w };
        }
        #[cfg(any(target_arch = "wasm32", target_arch = "x86_64"))]
        let c = V3::new(x as f32, y as f32, z as f32);
        #[cfg(not(any(target_arch = "wasm32", target_arch = "x86_64")))]
        let c = V3::new((ay * bz - az * by) as f32, (az * bx - ax * bz) as f32, (ax * by - ay * bx) as f32);
        // Every component below 2^-64 guarantees cc < MIN_POSITIVE. Classify
        // with integer bits to avoid producing subnormal squared lengths on x86.
        #[cfg(target_arch = "x86_64")]
        let cc =
            if (c.x.to_bits() | c.y.to_bits() | c.z.to_bits()) & 0x7fff_ffff < 0x1f80_0000 { 0.0 } else { c.dot(c) };
        #[cfg(not(target_arch = "x86_64"))]
        let cc = c.dot(c);
        if cc < f32::MIN_POSITIVE {
            // The inputs are valid and their dot is negative on this branch.
            // Exact opposition already has its answer: avoid redoing the f64
            // dot/cross products and length product in the general fallback.
            #[cfg(target_arch = "wasm32")]
            if x == 0.0 && y == 0.0 && z == 0.0 {
                return rotation_arc_opposite(ax, ay, az, ax * ax + ay * ay + az * az);
            }
            #[cfg(target_arch = "x86_64")]
            if let Some(q) = rotation_arc_underflow(x, y, z, ax * bx + ay * by + az * bz) {
                return q;
            }
            // Nonzero cross-product squares can still underflow in f32.
            return rotation_arc_precise(from, to);
        }
        (c, cc / (m - d))
    };
    let r = 1.0 / (c.dot(c) + w * w).sqrt();
    Quat { x: c.x * r, y: c.y * r, z: c.z * r, w: w * r }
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

/// Exactly opposite: keep the deterministic perpendicular axis and its f64 normalization.
#[cfg(any(target_arch = "wasm32", target_arch = "x86_64"))]
#[inline]
fn rotation_arc_opposite(ax: f64, ay: f64, az: f64, aa: f64) -> Quat {
    let (x, y, z) = if ax * ax < 0.81 * aa { (0.0, -az, ay) } else { (az, 0.0, -ax) };
    let r = 1.0 / (x * x + y * y + z * z).sqrt();
    Quat { x: (x * r) as f32, y: (y * r) as f32, z: (z * r) as f32, w: 0.0 }
}

/// Reuse the precise cross product when its f32 squared length underflows.
/// Write s = |cross|/(-2 dot). For s < 2^-24, replacing |a||b|-dot with -2 dot
/// and omitting the scalar square from normalization each changes the result by O(s²).
/// Including the f64 dot/length rounding, relative error versus the precise path is
/// below 2^-44. Accept only components farther than 4096 f64 ULPs (at least 2^-41
/// relatively) from an f32 midpoint; otherwise retain the full precise calculation.
#[cfg(target_arch = "x86_64")]
#[cold]
#[inline(always)]
fn rotation_arc_underflow(x: f64, y: f64, z: f64, dot: f64) -> Option<Quat> {
    const MAX_SCALAR: f64 = 1.0 / 16_777_216.0;
    let single = if x == 0.0 && y == 0.0 {
        Some(z.abs())
    } else if x == 0.0 && z == 0.0 {
        Some(y.abs())
    } else if y == 0.0 && z == 0.0 {
        Some(x.abs())
    } else {
        None
    };
    if let Some(magnitude) = single {
        let scalar = magnitude / (-2.0 * dot);
        if scalar < MAX_SCALAR && rotation_arc_rounding_is_stable(scalar) {
            // The nonzero axis rounds to +/-1 throughout this scalar bound. Keep
            // the precise cross product's zero signs on the other two components.
            let unit = |v: f64| if v == 0.0 { v as f32 } else { v.signum() as f32 };
            return Some(Quat { x: unit(x), y: unit(y), z: unit(z), w: scalar as f32 });
        }
        return None;
    }
    let cc = x * x + y * y + z * z;
    let w = cc / (-2.0 * dot);
    let r = 1.0 / cc.sqrt();
    let result = [x * r, y * r, z * r, w * r];
    if !(result[3] < MAX_SCALAR) {
        return None;
    }
    for value in result {
        if !rotation_arc_rounding_is_stable(value) {
            return None;
        }
    }
    Some(Quat { x: result[0] as f32, y: result[1] as f32, z: result[2] as f32, w: result[3] as f32 })
}

#[cfg(target_arch = "x86_64")]
#[inline(always)]
fn rotation_arc_rounding_is_stable(value: f64) -> bool {
    if value == 0.0 {
        return true;
    }
    let bits = value.to_bits() & 0x7fff_ffff_ffff_ffff;
    let exponent = (bits >> 52) as u32;
    if exponent >= 897 {
        // A normal f32 retains 24 of the f64 significand's 53 bits.
        return (bits & ((1u64 << 29) - 1)).abs_diff(1u64 << 28) > 4096;
    }
    // Gradual f32 underflow retains fewer bits. Include the implicit leading bit.
    let shift = 926 - exponent;
    if shift >= 55 {
        // Less than one quarter of the smallest f32 subnormal.
        return true;
    }
    let mantissa = (bits & ((1u64 << 52) - 1)) | (1u64 << 52);
    let remainder = mantissa & ((1u64 << shift) - 1);
    remainder.abs_diff(1u64 << (shift - 1)) > 4096
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_arch = "x86_64")]
    #[test]
    fn rotation_arc_underflow_matches_precise_bits() {
        let mut state = 0x41c6_73a9u32;
        let mut next = || {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            state
        };
        let bits = |q: Quat| [q.x, q.y, q.z, q.w].map(f32::to_bits);
        for j in 0..100_000 {
            let sign = next();
            let exponent = [-18, -8, 0, 8, 16][j / 6 % 5];
            let magnitude = (1.0 + (next() >> 8) as f32 / 16777216.0) * 2.0f32.powi(exponent);
            let mut a = std::array::from_fn(|k| f32::from_bits((sign >> k & 1) << 31));
            let mut b = a;
            let axis = j % 3;
            a[axis] = magnitude.copysign(if sign & 8 == 0 { 1.0 } else { -1.0 });
            b[axis] = -a[axis] * [0.5, 1.0, 2.0][j / 3 % 3];
            // Include gradual underflow of the quaternion's scalar, independent
            // input scales, all axis permutations, and both signs of zero.
            b[(axis + 1 + j / 3 % 2) % 3] = f32::from_bits(next() & 0x807f_ffff | ((j as u32 % 32) << 23));
            let (a, b) = (V3::from(a), V3::from(b));
            assert_eq!(bits(previous(a, b)), bits(rotation_arc_precise(a, b)), "{a:?} {b:?}");

            // A two-component cross whose f32 squares are nonzero subnormals.
            let a = V3::from(std::array::from_fn(|k| {
                let value = (1.0 + (next() >> 8) as f32 / 167772160.0) * 6e-7;
                value.copysign(if sign & (1 << k) == 0 { 1.0 } else { -1.0 })
            }));
            let mut b = (-a).to_array();
            b[axis] = f32::from_bits(b[axis].to_bits() + 1);
            let b = V3::from(b);
            assert_eq!(bits(previous(a, b)), bits(rotation_arc_precise(a, b)), "dense {a:?} {b:?}");
        }
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn rotation_arc_underflow_retries_at_rounding_midpoints() {
        for lower in [0, 1, 0x007f_ffff, 0x0080_0000, 0x3000_0000, 0x3eaa_aaab, 0x3f00_0000] {
            let a = f64::from(f32::from_bits(lower));
            let b = f64::from(f32::from_bits(lower + 1));
            for sign in [-1.0, 1.0] {
                assert!(rotation_arc_rounding_is_stable(sign * a));
                assert!(rotation_arc_rounding_is_stable(sign * b));
                assert!(!rotation_arc_rounding_is_stable(sign * ((a + b) * 0.5)));
            }
        }
        let midpoint = (f64::from(f32::from_bits(0x3000_0000)) + f64::from(f32::from_bits(0x3000_0001))) * 0.5;
        assert!(rotation_arc_underflow(0.0, 0.0, midpoint, -0.5).is_none());
        assert!(rotation_arc_underflow(0.0, 0.0, 1.0 / 16_777_216.0, -0.5).is_none());
    }
}
