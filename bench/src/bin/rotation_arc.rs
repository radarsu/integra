//! Shortest-arc rotation between arbitrary directions. Run from integra/:
//! `cargo run --release --manifest-path bench/Cargo.toml --bin rotation_arc`.
//! Bevy is its pinned native API; three.js and PlayCanvas are f32 Rust algorithm
//! ports, not JavaScript runtime measurements. All include input normalization.
//! Snapshots: Bevy 76295a0d2, three.js 3f7edc3d75, PlayCanvas 8c05b2218.
//! Research: Möller & Hughes (1999), doi:10.1080/10867651.1999.10487509;
//! Eisele (2022), https://raw.org/math/algebra/quaternion-from-two-vectors/.
//! Preallocated identical inputs/outputs, direct calls, release profile, rotating
//! engine order, 15 samples of >= 20 ms thread CPU time on 64-bit Linux (wall
//! time elsewhere); median and median absolute deviation. ARC_ENGINES optionally
//! selects comma-separated engine names; ARC_DATASETS selects workloads.
//! ARC_BEVY_SUBSETS also times preclassified Bevy subsets: `_bevy_endpoint_ok` (the endpoint, norm and
//! scalar checks only), `_bevy_ok` and `_bevy_bad` (the full contract, which also compares the
//! quaternion with the f64 shortest arc). Accuracy failures remain explicitly marked in the CSV and
//! never qualify as same-guarantee comparisons. `glass` is production before sub-domino-eaxz, and
//! `domino` production before sub-napkin-dfwf.
//! An optional output path exports the timed inputs and native output bits for
//! bench/js/rotation_arc.mjs. ARC_VALIDATE_ONLY checks all inputs without timing. ARC_COUNTERS adds a
//! `counters,…` line per engine and row: user-space instructions, cycles and branch misses per query
//! (the minimum of 7 calibrated passes; needs a PMU, see `euler_quaternion/counters.rs`). `exact_*`
//! and `bevy_checked` are sub-napkin-dfwf's lab (`rotation_arc/lab.rs`).

use integra_model::{Quat, V3};
#[path = "euler_quaternion/counters.rs"]
mod counters;
#[cfg(target_arch = "x86_64")]
#[path = "rotation_arc/glass.rs"]
mod glass;
#[cfg(target_arch = "x86_64")]
#[path = "rotation_arc/lab.rs"]
mod lab;
#[path = "rotation_arc/previous.rs"]
mod previous;
#[cfg(target_arch = "x86_64")]
#[path = "rotation_arc/underflow_research.rs"]
mod underflow_research;
use std::{hint::black_box, time::Instant};

#[derive(Clone, Copy, Debug)]
struct Input {
    a: V3,
    b: V3,
}

// Frozen production implementation before this experiment.
#[inline]
fn previous(Input { a, b }: Input) -> Quat {
    let (a, b) = (a.normalize(), b.normalize());
    let d = a.dot(b);
    if d < -0.99999 {
        let axis = if a.x.abs() < 0.9 { V3::X.cross(a) } else { V3::Y.cross(a) };
        return Quat::from_axis_angle(axis.normalize(), std::f32::consts::PI);
    }
    let c = a.cross(b);
    Quat { x: c.x, y: c.y, z: c.z, w: 1.0 + d }.normalize()
}

#[inline(always)]
fn production(i: Input) -> Quat {
    Quat::from_rotation_arc(i.a, i.b)
}

#[inline]
fn bevy(Input { a, b }: Input) -> Quat {
    let a = bevy_math::Vec3::new(a.x, a.y, a.z).normalize();
    let b = bevy_math::Vec3::new(b.x, b.y, b.z).normalize();
    let q = bevy_math::Quat::from_rotation_arc(a, b);
    Quat { x: q.x, y: q.y, z: q.z, w: q.w }
}

#[inline]
fn normalized(q: Quat) -> Quat {
    let inv = 1.0 / q.dot(q).sqrt();
    Quat { x: q.x * inv, y: q.y * inv, z: q.z * inv, w: q.w * inv }
}

#[inline]
fn three(Input { a, b }: Input) -> Quat {
    // refs/three.js/src/math/{Vector3,Quaternion}.js: normalize, setFromUnitVectors.
    let a = a * (1.0 / a.length());
    let b = b * (1.0 / b.length());
    let w = a.dot(b) + 1.0;
    let q = if w < 1e-8 {
        if a.x.abs() > a.z.abs() {
            Quat { x: -a.y, y: a.x, z: 0.0, w: 0.0 }
        } else {
            Quat { x: 0.0, y: -a.z, z: a.y, w: 0.0 }
        }
    } else {
        let c = a.cross(b);
        Quat { x: c.x, y: c.y, z: c.z, w }
    };
    normalized(q)
}

#[inline]
fn playcanvas(Input { a, b }: Input) -> Quat {
    // refs/engine/src/core/math/{vec3,quat}.js: normalize, setFromDirections.
    let a = a * (1.0 / a.length());
    let b = b * (1.0 / b.length());
    let w = 1.0 + a.dot(b);
    let q = if w < f64::EPSILON as f32 {
        if a.x.abs() > a.y.abs() {
            Quat { x: -a.z, y: 0.0, z: a.x, w: 0.0 }
        } else {
            Quat { x: 0.0, y: -a.z, z: a.y, w: 0.0 }
        }
    } else {
        let c = a.cross(b);
        Quat { x: c.x, y: c.y, z: c.z, w }
    };
    normalized(q)
}

// Homogeneous quaternion: normalize(cross(a,b), sqrt(dot(a,a)*dot(b,b))+dot(a,b)).
#[inline]
fn homogeneous(i: Input) -> Quat {
    let Input { a, b } = i;
    let aa = a.dot(a);
    let bb = b.dot(b);
    let product = aa * bb;
    if !(aa > 1e-12 && bb > 1e-12 && product < f32::MAX / 8.0) {
        return previous(i);
    }
    let m = product.sqrt();
    let d = a.dot(b);
    if d < -0.99999 * m {
        return previous(i);
    }
    let c = a.cross(b);
    normalized(Quat { x: c.x, y: c.y, z: c.z, w: m + d })
}

// f64 homogeneous construction with cancellation-free scalar near opposition.
#[inline]
fn double(i: Input) -> Quat {
    let [ax, ay, az] = i.a.to_array().map(f64::from);
    let [bx, by, bz] = i.b.to_array().map(f64::from);
    let aa = ax * ax + ay * ay + az * az;
    let bb = bx * bx + by * by + bz * bz;
    if aa <= 1e-12 || bb <= 1e-12 || !aa.is_finite() || !bb.is_finite() {
        return Quat::IDENTITY;
    }
    let d = ax * bx + ay * by + az * bz;
    let m = (aa * bb).sqrt();
    let [x, y, z] = [ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx];
    let cc = x * x + y * y + z * z;
    if d < 0.0 && cc == 0.0 {
        let a = i.a.normalize();
        let c = if a.x.abs() < 0.9 { V3::X.cross(a) } else { V3::Y.cross(a) }.normalize();
        return Quat { x: c.x, y: c.y, z: c.z, w: 0.0 };
    }
    let w = if d < 0.0 { cc / (m - d) } else { m + d };
    let r = 1.0 / (cc + w * w).sqrt();
    Quat { x: (x * r) as f32, y: (y * r) as f32, z: (z * r) as f32, w: (w * r) as f32 }
}

// Half-angle normalization from the Gram determinant, with no input normalization.
#[inline]
fn closed(i: Input) -> Quat {
    let Input { a, b } = i;
    let aa = a.dot(a);
    let bb = b.dot(b);
    let m = (aa * bb).sqrt();
    let w = m + a.dot(b);
    let r = 1.0 / (2.0 * m * w).sqrt();
    let c = a.cross(b) * r;
    Quat { x: c.x, y: c.y, z: c.z, w: w * r }
}

// Melax (2000), half-angle construction on unit directions, plus normalization
// of both arbitrary inputs. Unlike the previous algorithm, no quaternion normalization.
#[inline]
fn melax(i: Input) -> Quat {
    let a = i.a.normalize();
    let b = i.b.normalize();
    let s = (2.0 * (1.0 + a.dot(b))).sqrt();
    let c = a.cross(b) * (1.0 / s);
    Quat { x: c.x, y: c.y, z: c.z, w: s * 0.5 }
}

// Möller--Hughes (1999), eq. (1), h simplified to 1/(1+e), then conversion
// to the required quaternion. Retain the old antiparallel policy for this candidate.
#[inline]
fn matrix(i: Input) -> Quat {
    let a = i.a.normalize();
    let b = i.b.normalize();
    let e = a.dot(b);
    if e < -0.99999 {
        return previous(i);
    }
    let v = a.cross(b);
    let h = 1.0 / (1.0 + e);
    let m = [
        [e + h * v.x * v.x, h * v.x * v.y + v.z, h * v.x * v.z - v.y, 0.0],
        [h * v.x * v.y - v.z, e + h * v.y * v.y, h * v.y * v.z + v.x, 0.0],
        [h * v.x * v.z + v.y, h * v.y * v.z - v.x, e + h * v.z * v.z, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    from_cols(&m)
}

/// Day's matrix → quaternion (the sign bits of m22 and m00 ± m11 choose the row of 4·q·qᵀ whose
/// component is at least ½), the row divided by its length.
#[inline(always)]
fn from_cols(m: &[[f32; 4]; 4]) -> Quat {
    let (m00, m01, m02) = (m[0][0], m[0][1], m[0][2]);
    let (m10, m11, m12) = (m[1][0], m[1][1], m[1][2]);
    let (m20, m21, m22) = (m[2][0], m[2][1], m[2][2]);
    let [x, y, z, w] = if m22.is_sign_negative() {
        let (a, one) = (m00 - m11, 1.0 - m22);
        if a.is_sign_negative() {
            [m01 + m10, one - a, m12 + m21, m20 - m02]
        } else {
            [one + a, m01 + m10, m20 + m02, m12 - m21]
        }
    } else {
        let (a, one) = (m00 + m11, 1.0 + m22);
        if a.is_sign_negative() {
            [m20 + m02, m12 + m21, one - a, m01 - m10]
        } else {
            [m12 - m21, m20 - m02, m01 - m10, one + a]
        }
    };
    let length = ((x * x + z * z) + (y * y + w * w)).sqrt();
    Quat { x: x / length, y: y / length, z: z / length, w: w / length }
}

// Hardware seed plus Newton refinement (Walczyk et al., Entropy 23(1):86, 2021,
// https://doi.org/10.3390/e23010086). Use a hardware seed, not the paper's software
// bit approximation. x is normal and positive on the guarded regular path.
#[cfg(target_arch = "x86_64")]
#[inline]
fn reciprocal_sqrt(x: f32, double_correction: bool) -> f32 {
    use std::arch::x86_64::{_mm_cvtss_f32, _mm_rsqrt_ss, _mm_set_ss};
    // SSE is guaranteed on x86_64; scalar instructions access no memory.
    let y = unsafe { _mm_cvtss_f32(_mm_rsqrt_ss(_mm_set_ss(x))) };
    if double_correction {
        let y = f64::from(y);
        (y * (1.5 - (0.5 * f64::from(x) * y) * y)) as f32
    } else {
        y * (1.5 - (0.5 * x * y) * y)
    }
}

#[cfg(not(target_arch = "x86_64"))]
#[inline]
fn reciprocal_sqrt(x: f32, _: bool) -> f32 {
    1.0 / x.sqrt()
}

#[inline]
fn hardware(i: Input, double_correction: bool) -> Quat {
    let aa = i.a.dot(i.a);
    let bb = i.b.dot(i.b);
    let product = aa * bb;
    let m = product.sqrt();
    let w = m + i.a.dot(i.b);
    if aa > 1e-12 && bb > 1e-12 && product < f32::MAX / 8.0 && w > 0.02 * m {
        let c = i.a.cross(i.b);
        let r = reciprocal_sqrt(c.dot(c) + w * w, double_correction);
        Quat { x: c.x * r, y: c.y * r, z: c.z * r, w: w * r }
    } else {
        double(i)
    }
}

#[inline]
fn gram(i: Input, analytic_norm: bool) -> Quat {
    let aa = i.a.dot(i.a);
    let bb = i.b.dot(i.b);
    let product = aa * bb;
    let d = i.a.dot(i.b);
    if !(aa > 1e-12 && bb > 1e-12 && product < f32::MAX / 8.0) {
        return double(i);
    }
    let c = if d < 0.0 && d * d > 0.9604 * product {
        let [ax, ay, az] = i.a.to_array().map(f64::from);
        let [bx, by, bz] = i.b.to_array().map(f64::from);
        V3::new((ay * bz - az * by) as f32, (az * bx - ax * bz) as f32, (ax * by - ay * bx) as f32)
    } else {
        i.a.cross(i.b)
    };
    let cc = c.dot(c);
    if d < 0.0 && cc < f32::MIN_POSITIVE {
        return double(i);
    }
    // Lagrange's identity evaluated with the same dot/cross values used by q.
    let m = (d * d + cc).sqrt();
    let w = if d < 0.0 { cc / (m - d) } else { m + d };
    let r = 1.0 / (if analytic_norm { 2.0 * m * w } else { cc + w * w }).sqrt();
    Quat { x: c.x * r, y: c.y * r, z: c.z * r, w: w * r }
}

// The actual Bevy double-precision API, converted back to the required f32 result.
// Its tighter singularity threshold resolves the opposed fixture rather than snapping it.
#[inline]
fn bevy_f64(i: Input) -> Quat {
    let a = bevy_math::DVec3::from_array(i.a.to_array().map(f64::from)).normalize();
    let b = bevy_math::DVec3::from_array(i.b.to_array().map(f64::from)).normalize();
    let q = bevy_math::DQuat::from_rotation_arc(a, b);
    Quat { x: q.x as f32, y: q.y as f32, z: q.z as f32, w: q.w as f32 }
}

// Bevy's double API plus the f32 input-validity contract and an exact-opposition
// repair. Strict dot thresholds in glam can leave a zero cross product on its
// ordinary path, normalizing (0,0,0,epsilon) to the identity instead of a half turn.
#[inline(always)]
fn bevy_f64_checked(i: Input) -> Quat {
    let valid = |v: V3| {
        let n = v.dot(v);
        n > integra_math::vec::MIN_LENGTH * integra_math::vec::MIN_LENGTH && n.is_finite()
    };
    if !valid(i.a) || !valid(i.b) {
        return Quat::IDENTITY;
    }
    let a = bevy_math::DVec3::from_array(i.a.to_array().map(f64::from)).normalize();
    let b = bevy_math::DVec3::from_array(i.b.to_array().map(f64::from)).normalize();
    let q = if a.dot(b) < 0.0 && a.cross(b) == bevy_math::DVec3::ZERO {
        bevy_math::DQuat::from_axis_angle(a.any_orthonormal_vector(), std::f64::consts::PI)
    } else {
        bevy_math::DQuat::from_rotation_arc(a, b)
    };
    Quat { x: q.x as f32, y: q.y as f32, z: q.z as f32, w: q.w as f32 }
}

// Rationalize sqrt(d²+cc)+d for d<0, then expand 2/(sqrt(1+u)+1).
// u=cc/d² <= (1-0.98²)/0.98² < 0.04124. The alternating-series
// remainder after u³ is <= 7u⁴/128 < 1.59e-7 in the scalar factor.
// TINY uses only the leading term at u < 1.01e-5: its angular error
// from dropping the correction is < u^(3/2)/4 < 8.1e-9 radians.
#[inline(always)]
fn rational_series<const TINY: bool>(i: Input) -> Quat {
    let a = i.a;
    let b = i.b;
    let aa = a.dot(a);
    let bb = b.dot(b);
    let product = aa * bb;
    if !(aa > 1e-12 && bb > 1e-12 && product < f32::MAX / 8.0) {
        return previous::previous(a, b);
    }
    let d = a.dot(b);
    if !(d < 0.0 && d * d > (if TINY { 0.99999 } else { 0.9604 }) * product) {
        return previous::previous(a, b);
    }
    let [ax, ay, az] = a.to_array().map(f64::from);
    let [bx, by, bz] = b.to_array().map(f64::from);
    let c = V3::new((ay * bz - az * by) as f32, (az * bx - ax * bz) as f32, (ax * by - ay * bx) as f32);
    let cc = c.dot(c);
    if cc < f32::MIN_POSITIVE {
        return previous::previous(a, b);
    }
    let inv_d = 1.0 / d;
    let p = if TINY {
        1.0
    } else {
        let u = (cc * inv_d) * inv_d;
        (1.0 - 0.25 * u) + u * u * (0.125 - 0.078125 * u)
    };
    let w = (-0.5 * cc * inv_d) * p;
    normalized(Quat { x: c.x, y: c.y, z: c.z, w })
}

struct Random(u64);
impl Random {
    fn unit(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1);
        (self.0 >> 40) as f32 / 16777216.0
    }
    fn direction(&mut self) -> V3 {
        V3::new(2.0 * self.unit() - 1.0, 2.0 * self.unit() - 1.0, 2.0 * self.unit() - 1.0).normalize()
    }
}

fn fixture(n: usize, kind: usize, seed: u64) -> Vec<Input> {
    let mut r = Random(seed);
    (0..n)
        .map(|j| {
            let a = r.direction();
            let b = match kind {
                0 => r.direction(),
                1 => (a + r.direction() * 0.005).normalize(),
                2 => (-a + r.direction() * 0.0001).normalize(),
                _ => -a,
            };
            let a = a * (0.05 + r.unit() * 20.0);
            let b = b * (0.05 + r.unit() * 20.0);
            // Scaling the two inputs independently leaves rounding-sized residuals.
            // Keep that fixture, and exercise bit-exact opposition separately.
            match kind {
                4 => Input { a, b: -a },
                // Binary scale factors retain exact opposition with unequal lengths.
                5 => Input { a, b: -a * 2.0f32.powi(j as i32 % 9 - 4) },
                6 => {
                    let value = (if j % 2 == 0 { 1.0 } else { -1.0 }) * (0.05 + r.unit() * 20.0);
                    let a = match j % 3 {
                        0 => V3::new(value, 0.0, 0.0),
                        1 => V3::new(0.0, value, 0.0),
                        _ => V3::new(0.0, 0.0, value),
                    };
                    Input { a, b: -a * 2.0f32.powi(j as i32 % 9 - 4) }
                }
                7 => {
                    let a = V3::new(2e-6, 0.0, 0.0);
                    let b = V3::new(-2e-6, if j % 2 == 0 { 1e-30 } else { -1e-30 }, 0.0);
                    Input { a, b }
                }
                10 => {
                    let a = V3::new(
                        (1.0 + 0.1 * r.unit()) * 6.0e-7,
                        (1.0 + 0.1 * r.unit()) * 6.0e-7,
                        (1.0 + 0.1 * r.unit()) * 6.0e-7,
                    );
                    let mut b = (-a).to_array();
                    let axis = j % 3;
                    b[axis] = f32::from_bits(b[axis].to_bits().wrapping_add(1));
                    Input { a, b: b.into() }
                }
                9 => {
                    let axis = j % 3;
                    let side = (axis + 1 + j / 3 % 2) % 3;
                    let exponent = [-18, -8, 0, 8, 16][j / 6 % 5];
                    let mut a = [0.0; 3];
                    let mut b = [0.0; 3];
                    let value = (1.0 + r.unit()) * 2.0f32.powi(exponent) * if j & 1 == 0 { 1.0 } else { -1.0 };
                    a[axis] = value;
                    b[axis] = -value * (0.5 + r.unit() * 3.0);
                    b[side] = (1.0 + r.unit()) * 2.0f32.powi(-100 - exponent) * if j & 2 == 0 { 1.0 } else { -1.0 };
                    Input { a: a.into(), b: b.into() }
                }
                8 => {
                    // Unpredictable mixture of precision branches and singularities.
                    let pick = (r.unit() * 4.0) as usize;
                    let b = match pick {
                        0 => r.direction() * 7.0,
                        1 => -a + r.direction() * 1e-4,
                        2 => -a,
                        _ => -a * 2.0,
                    };
                    Input { a, b }
                }
                _ => Input { a, b },
            }
        })
        .collect()
}

// Validity limits, signed zeros, axis-choice/precision thresholds, and tiny
// nonzero cross products. These cases validate behavior; none are timed.
fn edge_cases() -> Vec<Input> {
    let mut cases = Vec::new();
    for sign in [-1.0, 1.0] {
        for mask in 0..8 {
            let zero = |k| if mask & (1 << k) == 0 { 0.0 } else { -0.0 };
            for a in [V3::new(sign, zero(1), zero(2)), V3::new(zero(0), sign, zero(2)), V3::new(zero(0), zero(1), sign)]
            {
                for exponent in [-20, -19, -16, 0, 16, 59, 63, 64] {
                    for scale in [0.0625, 1.0, 16.0] {
                        let a = a * 2.0f32.powi(exponent);
                        cases.push(Input { a, b: -a * scale });
                    }
                }
            }
        }
    }
    let a = V3::new(0.3, -0.5, 0.8).normalize();
    let side = a.cross(V3::X).normalize();
    for exponent in -20..=64 {
        for offset in [0.0, 1e-7, 1e-4, 0.199, 0.2, 0.201, 2.0] {
            for scale in [0.0625, 1.0, 16.0] {
                let a = a * 2.0f32.powi(exponent);
                cases.push(Input { a, b: (-a + side * (offset * 2.0f32.powi(exponent))) * scale });
            }
        }
    }
    for x in [0.9f32.next_down(), 0.9, 0.9f32.next_up()] {
        let a = V3::new(x, 0.0, (1.0 - x * x).sqrt());
        for scale in [0.0625, 1.0, 16.0] {
            cases.push(Input { a, b: -a * scale });
        }
    }
    for y in [-1e-30, -f32::from_bits(1), f32::from_bits(1), 1e-30] {
        cases.push(Input { a: V3::new(2e-6, 0.0, 0.0), b: V3::new(-2e-6, y, 0.0) });
    }
    let scale = 2.0f32.powi(-18);
    for exponent in [-65, -64, -63] {
        let side = 2.0f32.powi(exponent + 18);
        for y in [side.next_down(), side, side.next_up()] {
            for z in [-y, -0.0, 0.0, y] {
                cases.push(Input { a: V3::new(scale, 0.0, 0.0), b: V3::new(-scale, y, z) });
            }
        }
    }
    // Cardinal axes with subnormal half-angles, including exact half-integer rounding ties.
    for axis in 0..3 {
        for side in [(axis + 1) % 3, (axis + 2) % 3] {
            for sign in [-1.0, 1.0] {
                for main in [2.0f32.powi(30), 2.0f32.powi(30).next_up(), 2.0f32.powi(61)] {
                    for units in [1, 2, 3, 255, 65535, 0x7fffff, 0x800000, 0x800001] {
                        let mut from = [-0.0; 3];
                        let mut to = [0.0; 3];
                        from[axis] = sign;
                        to[axis] = -sign * main;
                        to[side] = sign * f32::from_bits(units) * main;
                        cases.push(Input { a: from.into(), b: to.into() });
                    }
                }
            }
        }
    }
    for a in [V3::ZERO, V3::new(f32::NAN, 1.0, 0.0), V3::new(f32::INFINITY, 1.0, 0.0), V3::splat(f32::MAX)] {
        cases.extend([Input { a, b: V3::Y }, Input { a: V3::Y, b: a }, Input { a, b: -a }]);
    }
    cases
}

#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
fn thread_cpu_ns() -> Option<u64> {
    #[repr(C)]
    struct Timespec {
        seconds: i64,
        nanos: i64,
    }
    unsafe extern "C" {
        fn clock_gettime(clock: i32, time: *mut Timespec) -> i32;
    }
    let mut time = Timespec { seconds: 0, nanos: 0 };
    // SAFETY: 3 is CLOCK_THREAD_CPUTIME_ID; the structure matches the 64-bit Linux ABI.
    assert_eq!(unsafe { clock_gettime(3, &mut time) }, 0, "thread CPU clock");
    Some(time.seconds as u64 * 1_000_000_000 + time.nanos as u64)
}

#[cfg(not(all(target_os = "linux", target_pointer_width = "64")))]
fn thread_cpu_ns() -> Option<u64> {
    None
}

// Each engine gets an independent compiled loop; keep the dispatch outside timing.
#[inline(never)]
fn measure(input: &[Input], output: &mut [Quat], f: impl Fn(Input) -> Quat, runs: usize) -> f64 {
    let start = Instant::now();
    let cpu = thread_cpu_ns();
    for _ in 0..runs {
        for (&i, out) in black_box(input).iter().zip(black_box(&mut *output)) {
            *out = f(i);
        }
        black_box(&*output);
    }
    let ns = cpu.map_or_else(|| start.elapsed().as_nanos() as u64, |v| thread_cpu_ns().unwrap() - v);
    ns as f64 / runs as f64
}

fn sample(engine: usize, input: &[Input], output: &mut [Quat], runs: usize) -> f64 {
    match engine {
        0 => measure(input, output, previous, runs),
        1 => measure(input, output, bevy, runs),
        2 => measure(input, output, three, runs),
        3 => measure(input, output, playcanvas, runs),
        4 => measure(input, output, homogeneous, runs),
        5 => measure(input, output, double, runs),
        6 => measure(input, output, production, runs),
        7 => measure(input, output, closed, runs),
        8 => measure(input, output, melax, runs),
        9 => measure(input, output, matrix, runs),
        10 => measure(input, output, |i| hardware(i, false), runs),
        11 => measure(input, output, |i| hardware(i, true), runs),
        12 => measure(input, output, |i| gram(i, false), runs),
        13 => measure(input, output, |i| gram(i, true), runs),
        14 => measure(input, output, |i| previous::previous(i.a, i.b), runs),
        15 => measure(input, output, bevy_f64, runs),
        16 => measure(input, output, rational_series::<false>, runs),
        17 => measure(input, output, rational_series::<true>, runs),
        18 => measure(input, output, bevy_f64_checked, runs),
        #[cfg(target_arch = "x86_64")]
        19 => measure(input, output, |i| underflow_research::previous(i.a, i.b), runs),
        #[cfg(target_arch = "x86_64")]
        20 => measure(input, output, |i| previous::native(i.a, i.b), runs),
        #[cfg(target_arch = "x86_64")]
        21 => measure(input, output, |i| previous::tiny_cross(i.a, i.b), runs),
        #[cfg(target_arch = "x86_64")]
        22 => measure(input, output, |i| glass::arc(i.a, i.b), runs),
        #[cfg(target_arch = "x86_64")]
        23 => measure(input, output, |i| lab::arc::<0, 0>(i.a, i.b), runs),
        #[cfg(target_arch = "x86_64")]
        24 => measure(input, output, |i| lab::arc::<1, 0>(i.a, i.b), runs),
        #[cfg(target_arch = "x86_64")]
        25 => measure(input, output, |i| lab::arc::<2, 0>(i.a, i.b), runs),
        #[cfg(target_arch = "x86_64")]
        26 => measure(input, output, |i| lab::arc::<3, 0>(i.a, i.b), runs),
        #[cfg(target_arch = "x86_64")]
        27 => measure(input, output, |i| lab::arc::<4, 0>(i.a, i.b), runs),
        #[cfg(target_arch = "x86_64")]
        28 => measure(input, output, |i| lab::bevy_checked(i.a, i.b), runs),
        #[cfg(target_arch = "x86_64")]
        29 => measure(input, output, |i| lab::arc::<5, 0>(i.a, i.b), runs),
        #[cfg(target_arch = "x86_64")]
        30 => measure(input, output, |i| lab::arc::<5, 1>(i.a, i.b), runs),
        #[cfg(target_arch = "x86_64")]
        31 => measure(input, output, |i| lab::arc::<0, 1>(i.a, i.b), runs),
        #[cfg(target_arch = "x86_64")]
        32 => measure(input, output, |i| lab::arc::<5, 2>(i.a, i.b), runs),
        #[cfg(target_arch = "x86_64")]
        33 => measure(input, output, |i| lab::bevy_f64_lean(i.a, i.b), runs),
        _ => unreachable!(),
    }
}

fn median(v: &mut [f64]) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

// Shared oracle for validation and classification outside the timed loop: the endpoint (`from`
// rotated onto `to`), the norm, the half-angle scalar and the rotation itself. Away from exact
// opposition the shortest rotation is unique, so a half turn about another axis that happens to
// land on `to` (glam's snapping, within the endpoint tolerance) is a different rotation: it turns
// everything else about `from` the wrong way. The last error is the quaternion's largest component
// error against the f64 shortest arc (up to sign); exact opposition (no unique axis) skips it.
fn errors(i: Input, q: Quat) -> [f64; 4] {
    let valid = |v: V3| {
        let n = v.dot(v);
        n > integra_math::vec::MIN_LENGTH * integra_math::vec::MIN_LENGTH && n.is_finite()
    };
    if !valid(i.a) || !valid(i.b) {
        return if q == Quat::IDENTITY { [0.0; 4] } else { [f64::INFINITY; 4] };
    }
    // Independent f64 vector rotation, so normalization drift is not hidden.
    let a = i.a.to_array().map(f64::from);
    let b = i.b.to_array().map(f64::from);
    let al = a.iter().map(|x| x * x).sum::<f64>().sqrt();
    let bl = b.iter().map(|x| x * x).sum::<f64>().sqrt();
    let a = a.map(|x| x / al);
    let b = b.map(|x| x / bl);
    let v = [q.x, q.y, q.z].map(f64::from);
    let cross =
        |a: [f64; 3], b: [f64; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let t = cross(v, a).map(|x| 2.0 * x);
    let c = cross(v, t);
    let direction = (0..3).map(|k| (a[k] + f64::from(q.w) * t[k] + c[k] - b[k]).powi(2)).sum::<f64>().sqrt();
    let norm = (v.iter().map(|x| x * x).sum::<f64>() + f64::from(q.w).powi(2) - 1.0).abs();
    let c = cross(a, b);
    let sine = c.iter().map(|x| x * x).sum::<f64>().sqrt();
    let cosine = a.iter().zip(b).map(|(x, y)| x * y).sum::<f64>();
    let expected_w = (0.5 * sine.atan2(cosine)).cos();
    let scalar = (f64::from(q.w).abs() - expected_w).abs();
    let rotation = rotation_error(i, q);
    [direction, norm, scalar, rotation].map(|e| if e.is_finite() { e } else { f64::INFINITY })
}

fn accurate(e: [f64; 4]) -> bool {
    endpoint_accurate(e) && e[3] < 2e-6
}

/// The earlier sessions' contract: endpoint, norm and scalar only (blind to the axis).
fn endpoint_accurate(e: [f64; 4]) -> bool {
    e[0] < 2e-6 && e[1] < 5e-7 && e[2] < 1e-6
}

/// Largest component error of `q` against the f64 shortest arc of the unrounded inputs (products
/// of f32 values are exact in f64; Lagrange's identity near opposition), up to sign; 0 where the
/// cross product is exactly zero.
fn rotation_error(i: Input, q: Quat) -> f64 {
    let [ax, ay, az] = i.a.to_array().map(f64::from);
    let [bx, by, bz] = i.b.to_array().map(f64::from);
    let (x, y, z) = (ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx);
    let cc = x * x + y * y + z * z;
    if cc == 0.0 {
        return 0.0;
    }
    let d = ax * bx + ay * by + az * bz;
    let m = ((ax * ax + ay * ay + az * az) * (bx * bx + by * by + bz * bz)).sqrt();
    let w = if d < 0.0 { cc / (m - d) } else { m + d };
    let r = 1.0 / (cc + w * w).sqrt();
    let reference = [x * r, y * r, z * r, w * r];
    let q = [q.x, q.y, q.z, q.w].map(f64::from);
    let error = |sign: f64| (0..4).map(|k| (q[k] - sign * reference[k]).abs()).fold(0.0, f64::max);
    error(1.0).min(error(-1.0))
}

/// Engines that keep production's exact-reversal answer from before sub-napkin-dfwf (f64
/// normalization), and so `previous::previous`'s bits on every input.
fn f64_reversal_bits(engine: usize) -> bool {
    matches!(engine, 14 | 19..=24 | 31)
}

/// Engines with production's bits: the lab's f32 exact answer under each cardinal placement.
fn production_bits(engine: usize) -> bool {
    matches!(engine, 6 | 29 | 30 | 32)
}

/// Exactly opposite inputs: the f64 cross product (exact for f32 inputs) is zero and the dot negative.
fn exact_reversal(i: Input) -> bool {
    let [ax, ay, az] = i.a.to_array().map(f64::from);
    let [bx, by, bz] = i.b.to_array().map(f64::from);
    (ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx) == (0.0, 0.0, 0.0) && ax * bx + ay * by + az * bz < 0.0
}

fn same_half_turn_axis(expected: Quat, measured: Quat) -> bool {
    let expected = [expected.x, expected.y, expected.z].map(f64::from);
    let measured = [measured.x, measured.y, measured.z].map(f64::from);
    [1.0, -1.0]
        .into_iter()
        .any(|sign| expected.iter().zip(measured).map(|(a, b)| (a - sign * b).powi(2)).sum::<f64>() < 4e-12)
}

fn main() {
    const NAMES: &[&str] = &[
        "previous",
        "bevy",
        "three_f32",
        "playcanvas_f32",
        "homogeneous",
        "double",
        "integra",
        "closed",
        "melax",
        "matrix",
        "rsqrt_nr32",
        "rsqrt_nr64",
        "gram",
        "gram_closed",
        "previous_precise",
        "bevy_f64",
        "rational_series",
        "rational_tiny",
        "bevy_f64_checked",
        #[cfg(target_arch = "x86_64")]
        "underflow_bounded",
        #[cfg(target_arch = "x86_64")]
        "previous_native",
        #[cfg(target_arch = "x86_64")]
        "before_cardinal",
        #[cfg(target_arch = "x86_64")]
        "glass",
        #[cfg(target_arch = "x86_64")]
        "domino",
        #[cfg(target_arch = "x86_64")]
        "exact_f64_inline",
        #[cfg(target_arch = "x86_64")]
        "exact_f32_inline",
        #[cfg(target_arch = "x86_64")]
        "exact_f32_called",
        #[cfg(target_arch = "x86_64")]
        "exact_frisvad",
        #[cfg(target_arch = "x86_64")]
        "bevy_checked",
        #[cfg(target_arch = "x86_64")]
        "exact_f32_divided",
        #[cfg(target_arch = "x86_64")]
        "exact_f32_divided_late",
        #[cfg(target_arch = "x86_64")]
        "cardinal_late",
        #[cfg(target_arch = "x86_64")]
        "exact_f32_tail",
        #[cfg(target_arch = "x86_64")]
        "bevy_f64_lean",
    ];
    let selection = std::env::var("ARC_ENGINES").ok();
    if let Some(names) = &selection {
        for name in names.split(',') {
            assert!(NAMES.contains(&name), "unknown ARC_ENGINES name {name}");
        }
    }
    let selected: Vec<usize> =
        (0..NAMES.len()).filter(|&e| selection.as_ref().is_none_or(|s| s.split(',').any(|n| n == NAMES[e]))).collect();
    assert!(!selected.is_empty(), "ARC_ENGINES selected no engines");
    let counters = std::env::var_os("ARC_COUNTERS").map(|spec| counters::Counters::open(&spec));
    let edges = edge_cases();
    let mut output = vec![Quat::IDENTITY; edges.len()];
    for &engine in &selected {
        if ![6, 14, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33].contains(&engine) {
            continue;
        }
        sample(engine, &edges, &mut output, 1);
        for (&i, &q) in edges.iter().zip(&output) {
            // Bevy's checked double API snaps tiny crosses to a half turn about another axis: it meets
            // the endpoint contract there, not the rotation one.
            let e = errors(i, q);
            assert!(
                if engine == 18 { endpoint_accurate(e) } else { accurate(e) },
                "{} edge {i:?}: {q:?}",
                NAMES[engine]
            );
            let bits = |q: Quat| [q.x, q.y, q.z, q.w].map(f32::to_bits);
            if f64_reversal_bits(engine)
                || (!exact_reversal(i) && (production_bits(engine) || matches!(engine, 25..=27)))
            {
                assert_eq!(bits(q), bits(previous::previous(i.a, i.b)), "{} edge bits {i:?}", NAMES[engine]);
            }
            #[cfg(target_arch = "x86_64")]
            if production_bits(engine) {
                assert_eq!(bits(q), bits(lab::arc::<5, 0>(i.a, i.b)), "{} edge bits {i:?}", NAMES[engine]);
            }
        }
    }
    eprintln!("{} validity/threshold/signed-zero edge cases checked", edges.len());
    #[cfg(target_arch = "x86_64")]
    if selected.iter().any(|e| matches!(e, 29 | 30 | 32)) {
        eprintln!(
            "{} axis reversals: the f32 exact answer agrees with the cardinal shortcut",
            lab::axis_reversals_agree()
        );
    }
    let mut exported = Vec::new();
    println!(
        "dataset,count,engine,median_ns,mad_ns,max_direction_error,max_norm_error,max_scalar_error,max_rotation_error,meets_accuracy"
    );
    const DATASETS: [&str; 11] = [
        "wide",
        "near",
        "opposed",
        "antiparallel",
        "opposite_exact",
        "opposite_scaled",
        "opposite_axes",
        "underflow",
        "shuffled",
        "underflow_varied",
        "underflow_dense",
    ];
    let datasets = std::env::var("ARC_DATASETS").ok();
    if let Some(names) = &datasets {
        for name in names.split(',') {
            assert!(DATASETS.contains(&name), "unknown ARC_DATASETS name {name}");
        }
    }
    for (kind, name) in DATASETS.into_iter().enumerate() {
        if datasets.as_ref().is_some_and(|s| !s.split(',').any(|n| n == name)) {
            continue;
        }
        let subsets = std::env::var_os("ARC_BEVY_SUBSETS").is_some();
        let timed = fixture(if subsets { 100_000 } else { 4096 }, kind, 0x12345678);
        let mut validation = fixture(100_000, kind, 0x7fedcba9);
        validation.extend_from_slice(&timed);
        let mut groups = vec![(name.to_owned(), validation.clone(), timed[..4096].to_vec())];
        if std::env::var_os("ARC_AXIS_CENSUS").is_some() {
            let mut total = 0;
            let mut endpoints = [0; 3];
            let mut axes = [0; 3];
            for &i in &validation {
                let expected = production(i);
                if expected.w > 0.1 {
                    continue;
                }
                total += 1;
                for (index, actual) in [bevy(i), bevy_f64(i), bevy_f64_checked(i)].into_iter().enumerate() {
                    if endpoint_accurate(errors(i, actual)) {
                        endpoints[index] += 1;
                        axes[index] += usize::from(same_half_turn_axis(expected, actual));
                    }
                }
            }
            eprintln!("{name}: {total} near half turns; Bevy endpoint passes {endpoints:?}; also same axis {axes:?}");
        }
        if subsets {
            let endpoint = validation.iter().filter(|&&i| endpoint_accurate(errors(i, bevy(i)))).count();
            let passing = validation.iter().filter(|&&i| accurate(errors(i, bevy(i)))).count();
            let identities = validation.iter().filter(|&&i| bevy(i) == Quat::IDENTITY).count();
            eprintln!(
                "{name}: Bevy f32 meets the endpoint checks on {endpoint}/{} inputs, the rotation check too on {passing}; {identities} identities",
                validation.len()
            );
            // One failing input of each raw Bevy API, with both answers, for the write-ups.
            for (api, engine) in [("f32", bevy as fn(Input) -> Quat), ("f64", bevy_f64)] {
                if let Some(&i) = validation.iter().find(|&&i| !accurate(errors(i, engine(i)))) {
                    eprintln!(
                        "{name}: Bevy {api} fails on {i:?}: {:?} (errors {:?}); integra {:?}",
                        engine(i),
                        errors(i, engine(i)),
                        production(i)
                    );
                }
            }
            // The earlier sessions' subset (endpoint, norm and scalar only), then the full contract's
            // passing and failing inputs.
            type Keep = fn(Input) -> bool;
            let classes: [(&str, Keep); 3] = [
                ("endpoint_ok", |i| endpoint_accurate(errors(i, bevy(i)))),
                ("ok", |i| accurate(errors(i, bevy(i)))),
                ("bad", |i| !accurate(errors(i, bevy(i)))),
            ];
            for (class, keep) in classes {
                let inputs: Vec<_> = timed.iter().copied().filter(|&i| keep(i)).take(4096).collect();
                let validation: Vec<_> = validation.iter().copied().filter(|&i| keep(i)).collect();
                if !inputs.is_empty() {
                    groups.push((format!("{name}_bevy_{class}"), validation, inputs));
                }
            }
        }
        for (name, validation, timed) in groups {
            for &i in &validation {
                // Production keeps every bit off exact reversals; on them it takes the f32 answer
                // (sub-napkin-dfwf), which the lab's `exact_f32_divided` reproduces.
                let bits = |q: Quat| [q.x, q.y, q.z, q.w].map(f32::to_bits);
                if !exact_reversal(i) {
                    assert_eq!(bits(production(i)), bits(previous::previous(i.a, i.b)), "production bits changed");
                }
                #[cfg(target_arch = "x86_64")]
                assert_eq!(bits(production(i)), bits(lab::arc::<5, 0>(i.a, i.b)), "production bits changed");
            }
            if std::env::args_os().nth(1).is_some() && !name.contains("_bevy_") {
                let input = &timed;
                exported.push(serde_json::json!({
                    "dataset": name,
                    "input": input.iter().map(|i| [i.a.x, i.a.y, i.a.z, i.b.x, i.b.y, i.b.z]).collect::<Vec<_>>(),
                    "expected_bits": input.iter().map(|&i| {
                        let q = production(i);
                        [q.x, q.y, q.z, q.w].map(f32::to_bits)
                    }).collect::<Vec<_>>()
                }));
            }
            let mut error = [[0.0f64; 4]; NAMES.len()];
            for &engine in &selected {
                let mut output = vec![Quat::IDENTITY; validation.len()];
                sample(engine, &validation, &mut output, 1);
                for (&i, &q) in validation.iter().zip(&output) {
                    let bits = |q: Quat| [q.x, q.y, q.z, q.w].map(f32::to_bits);
                    if matches!(engine, 21..=24 | 31) {
                        assert_eq!(bits(q), bits(previous::previous(i.a, i.b)), "{} {name} {i:?}", NAMES[engine]);
                    }
                    if production_bits(engine) || (matches!(engine, 25..=27) && !exact_reversal(i)) {
                        assert_eq!(bits(q), bits(production(i)), "{} {name} {i:?}", NAMES[engine]);
                    }
                    for (k, e) in errors(i, q).into_iter().enumerate() {
                        error[engine][k] = error[engine][k].max(e);
                    }
                }
                if [6, 14, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33].contains(&engine) {
                    assert!(error[engine][0] < 2e-6, "production {name}: direction error {}", error[engine][0]);
                    assert!(error[engine][1] < 5e-7, "production {name}: norm error {}", error[engine][1]);
                    assert!(
                        error[engine][2] < 1e-6,
                        "engine {} {name}: scalar error {}",
                        NAMES[engine],
                        error[engine][2]
                    );
                    if engine != 18 {
                        assert!(
                            error[engine][3] < 2e-6,
                            "engine {} {name}: rotation error {}",
                            NAMES[engine],
                            error[engine][3]
                        );
                    }
                }
            }
            if std::env::var_os("ARC_VALIDATE_ONLY").is_some() {
                eprintln!("{name}: {} directions checked for {} engines", validation.len(), selected.len());
                continue;
            }
            let mut counts = vec![1, 32.min(timed.len()), 4096.min(timed.len())];
            counts.sort_unstable();
            counts.dedup();
            for n in counts {
                let input = &timed[..n];
                let mut output = vec![Quat::IDENTITY; n];
                let runs: Vec<_> = (0..NAMES.len())
                    .map(|engine| {
                        if !selected.contains(&engine) {
                            return 1;
                        }
                        let mut runs = 1;
                        while sample(engine, &input, &mut output, runs) * (runs as f64) < 20e6 {
                            runs *= 2;
                        }
                        runs
                    })
                    .collect();
                let mut times: [Vec<f64>; NAMES.len()] = std::array::from_fn(|_| Vec::new());
                for round in 0..15 {
                    for k in 0..selected.len() {
                        let engine = selected[(round + k) % selected.len()];
                        times[engine].push(sample(engine, &input, &mut output, runs[engine]) / n as f64);
                    }
                }
                for &engine in &selected {
                    let med = median(&mut times[engine]);
                    let mad = median(&mut times[engine].iter().map(|t| (t - med).abs()).collect::<Vec<_>>());
                    println!(
                        "{name},{n},{},{med:.3},{mad:.3},{:.9e},{:.9e},{:.9e},{:.9e},{}",
                        NAMES[engine],
                        error[engine][0],
                        error[engine][1],
                        error[engine][2],
                        error[engine][3],
                        accurate(error[engine])
                    );
                }
                if let Some(counters) = &counters {
                    for &engine in &selected {
                        let runs = runs[engine];
                        let [instructions, cycles, misses] = counters.per_element(7, runs * n, || {
                            sample(engine, input, &mut output, runs);
                        });
                        println!("counters,{name},{n},{},{instructions:.2},{cycles:.2},{misses:.3}", NAMES[engine]);
                    }
                }
            }
        }
    }
    if let Some(path) = std::env::args_os().nth(1) {
        std::fs::write(path, serde_json::to_vec(&exported).unwrap()).unwrap();
    }
}
