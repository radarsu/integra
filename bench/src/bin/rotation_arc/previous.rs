// Frozen production before the tiny-cross follow-up on WASM, and the older
// baseline from before the native exact-opposition shortcut otherwise.
use integra_math::vec;
use integra_model::{Quat, V3};

#[inline]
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
        let (x, y, z) = (ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx);
        let c = V3::new(x as f32, y as f32, z as f32);
        let cc = c.dot(c);
        if cc < f32::MIN_POSITIVE {
            #[cfg(target_arch = "wasm32")]
            if x == 0.0 && y == 0.0 && z == 0.0 {
                return opposite(ax, ay, az, ax * ax + ay * ay + az * az);
            }
            // Exact opposition, or cross-product squares that underflow in f32.
            return rotation_arc_precise(from, to);
        }
        (c, cc / (m - d))
    };
    let r = 1.0 / (c.dot(c) + w * w).sqrt();
    Quat { x: c.x * r, y: c.y * r, z: c.z * r, w: w * r }
}

// Frozen x86_64 baseline with the exact-opposition shortcut and f32 cross squares.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
pub fn native(from: V3, to: V3) -> Quat {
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
        let [ax, ay, az] = from.to_array().map(f64::from);
        let [bx, by, bz] = to.to_array().map(f64::from);
        let (x, y, z) = (ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx);
        if x == 0.0 && y == 0.0 && z == 0.0 {
            let q = opposite(ax, ay, az, ax * ax + ay * ay + az * az);
            // SAFETY: SSE is baseline on x86_64.
            let packed = unsafe { std::arch::x86_64::_mm_set_ps(q.w, q.z, q.y, q.x) };
            let [x, y, z, w]: [f32; 4] = unsafe { std::mem::transmute(packed) };
            return Quat { x, y, z, w };
        }
        let c = V3::new(x as f32, y as f32, z as f32);
        let cc = c.dot(c);
        if cc < f32::MIN_POSITIVE {
            return rotation_arc_precise(from, to);
        }
        (c, cc / (m - d))
    };
    let r = 1.0 / (c.dot(c) + w * w).sqrt();
    Quat { x: c.x * r, y: c.y * r, z: c.z * r, w: w * r }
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
        return opposite(ax, ay, az, aa);
    }
    let w = if d < 0.0 { cc / (m - d) } else { m + d };
    let r = 1.0 / (cc + w * w).sqrt();
    Quat { x: (x * r) as f32, y: (y * r) as f32, z: (z * r) as f32, w: (w * r) as f32 }
}

#[inline]
fn opposite(ax: f64, ay: f64, az: f64, aa: f64) -> Quat {
    let (x, y, z) = if ax * ax < 0.81 * aa { (0.0, -az, ay) } else { (az, 0.0, -ax) };
    let r = 1.0 / (x * x + y * y + z * z).sqrt();
    Quat { x: (x * r) as f32, y: (y * r) as f32, z: (z * r) as f32, w: 0.0 }
}

// Frozen native kernel before the cardinal-axis shortcut.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
pub fn tiny_cross(from: V3, to: V3) -> Quat {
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
        let (x, y, z) = (ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx);
        const SMALL_CROSS: f64 = 1.0 / (1u128 << 64) as f64;
        let magnitude = (x.to_bits() | y.to_bits() | z.to_bits()) & i64::MAX as u64;
        if magnitude < SMALL_CROSS.to_bits() {
            if magnitude == 0 {
                let q = opposite(ax, ay, az, ax * ax + ay * ay + az * az);
                // SAFETY: SSE is baseline on x86_64.
                return unsafe {
                    let packed = std::arch::x86_64::_mm_set_ps(q.w, q.z, q.y, q.x);
                    let [x, y, z, w]: [f32; 4] = std::mem::transmute(packed);
                    Quat { x, y, z, w }
                };
            }
            core::hint::cold_path();
            return tiny_cross_precise([ax, ay, az], [bx, by, bz], [x, y, z]);
        }
        let c = V3::new(x as f32, y as f32, z as f32);
        let cc = c.dot(c);
        if cc < f32::MIN_POSITIVE {
            return tiny_cross_precise([ax, ay, az], [bx, by, bz], [x, y, z]);
        }
        (c, cc, cc / (m - d))
    };
    let r = 1.0 / (cc + w * w).sqrt();
    Quat { x: c.x * r, y: c.y * r, z: c.z * r, w: w * r }
}

#[cfg(target_arch = "x86_64")]
#[inline(always)]
fn tiny_cross_precise([ax, ay, az]: [f64; 3], [bx, by, bz]: [f64; 3], [x, y, z]: [f64; 3]) -> Quat {
    let aa = ax * ax + ay * ay + az * az;
    let bb = bx * bx + by * by + bz * bz;
    let d = ax * bx + ay * by + az * bz;
    let cc = x * x + y * y + z * z;
    let w = cc / ((aa * bb).sqrt() - d);
    let r = 1.0 / (cc + w * w).sqrt();
    Quat { x: (x * r) as f32, y: (y * r) as f32, z: (z * r) as f32, w: (w * r) as f32 }
}
