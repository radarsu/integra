//! Small presentation math: vectors, quaternions, column-major matrices. Models are presentation,
//! not simulation, so `sin`/`cos` are fine here (see `integra_kernel::math` for the rules side).

use std::ops::{Add, AddAssign, Div, Mul, Neg, Sub};

use bytemuck::{Pod, Zeroable};
use integra_math::vec;
use serde::{Deserialize, Serialize};

// First nonnegative f32 square whose rounded square root reaches the twist cutoff of 1e-9.
const MIN_TWIST_SQUARE: f32 = f32::from_bits(0x2193_92ed);

#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable, Serialize, Deserialize)]
#[serde(from = "[f32; 3]", into = "[f32; 3]")]
#[repr(C)]
pub struct V3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl From<[f32; 3]> for V3 {
    #[inline]
    fn from(a: [f32; 3]) -> V3 {
        V3::new(a[0], a[1], a[2])
    }
}

impl From<V3> for [f32; 3] {
    fn from(v: V3) -> [f32; 3] {
        v.to_array()
    }
}

impl V3 {
    pub const ZERO: V3 = V3::new(0.0, 0.0, 0.0);
    pub const X: V3 = V3::new(1.0, 0.0, 0.0);
    pub const Y: V3 = V3::new(0.0, 1.0, 0.0);
    pub const Z: V3 = V3::new(0.0, 0.0, 1.0);

    #[inline]
    pub const fn new(x: f32, y: f32, z: f32) -> V3 {
        V3 { x, y, z }
    }

    pub const fn splat(v: f32) -> V3 {
        V3::new(v, v, v)
    }

    #[inline]
    pub const fn to_array(self) -> [f32; 3] {
        [self.x, self.y, self.z]
    }

    #[inline]
    pub fn dot(self, o: V3) -> f32 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }

    #[inline]
    pub fn cross(self, o: V3) -> V3 {
        V3::new(self.y * o.z - self.z * o.y, self.z * o.x - self.x * o.z, self.x * o.y - self.y * o.x)
    }

    #[inline]
    pub fn length(self) -> f32 {
        self.dot(self).sqrt()
    }

    /// The unit vector in this direction, or `fallback` when it has none
    /// ([`integra_math::vec::normalize_or`], the one rule).
    #[inline]
    pub fn normalize_or(self, fallback: V3) -> V3 {
        V3::from(vec::normalize_or(self.to_array(), fallback.to_array()))
    }

    /// [`V3::normalize_or`] falling back to zero.
    #[inline]
    pub fn normalize(self) -> V3 {
        self.normalize_or(V3::ZERO)
    }

    pub fn abs(self) -> V3 {
        V3::new(self.x.abs(), self.y.abs(), self.z.abs())
    }

    pub fn max(self, o: V3) -> V3 {
        V3::new(self.x.max(o.x), self.y.max(o.y), self.z.max(o.z))
    }

    pub fn min(self, o: V3) -> V3 {
        V3::new(self.x.min(o.x), self.y.min(o.y), self.z.min(o.z))
    }

    pub fn max_element(self) -> f32 {
        self.x.max(self.y).max(self.z)
    }

    pub fn mul_elem(self, o: V3) -> V3 {
        V3::new(self.x * o.x, self.y * o.y, self.z * o.z)
    }

    pub fn div_elem(self, o: V3) -> V3 {
        V3::new(self.x / o.x, self.y / o.y, self.z / o.z)
    }

    pub fn lerp(self, o: V3, t: f32) -> V3 {
        self + (o - self) * t
    }

    /// Mirrored through the YZ plane (character left ↔ right).
    pub fn mirror_x(self) -> V3 {
        V3::new(-self.x, self.y, self.z)
    }
}

impl Add for V3 {
    type Output = V3;
    #[inline]
    fn add(self, o: V3) -> V3 {
        V3::new(self.x + o.x, self.y + o.y, self.z + o.z)
    }
}

impl AddAssign for V3 {
    fn add_assign(&mut self, o: V3) {
        *self = *self + o;
    }
}

impl Sub for V3 {
    type Output = V3;
    fn sub(self, o: V3) -> V3 {
        V3::new(self.x - o.x, self.y - o.y, self.z - o.z)
    }
}

impl Mul<f32> for V3 {
    type Output = V3;
    #[inline]
    fn mul(self, s: f32) -> V3 {
        V3::new(self.x * s, self.y * s, self.z * s)
    }
}

impl Div<f32> for V3 {
    type Output = V3;
    fn div(self, s: f32) -> V3 {
        V3::new(self.x / s, self.y / s, self.z / s)
    }
}

impl Neg for V3 {
    type Output = V3;
    fn neg(self) -> V3 {
        V3::new(-self.x, -self.y, -self.z)
    }
}

/// A unit quaternion: a rotation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quat {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub w: f32,
}

/// Whether a squared length passes [`Quat::normalize`]'s rule, `MIN_LENGTH < sqrt(square) < ∞`,
/// as one unsigned compare of its bits: positive floats order like their bits, and NaN and
/// negative bits fall outside the range.
#[inline(always)]
pub(crate) fn normalizable(square: u32) -> bool {
    // The smallest square whose f32 root exceeds `MIN_LENGTH`; pinned by a test.
    const LOW: u32 = 0x2b8c_bcce;
    square.wrapping_sub(LOW) < f32::INFINITY.to_bits() - LOW
}

/// The sine and cosine of half of `angle` (radians), each within one ULP. Bit for bit the results
/// of `integra_math::trig`'s paired polynomial and split reduction below 2^19 radians, and of
/// glibc's `sincosf` from there to 2^29, where a three-part reduction replaces the library call
/// (both checked on every binary32 angle by `bench/src/bin/rotation_vector.rs --exhaustive`).
/// The same IEEE operations in the same order on every target, so native and WASM agree on every
/// angle below 2^29; beyond it, and for non-finite angles, the platform's `sin_cos`.
#[inline]
fn half_angle_sin_cos(angle: f32) -> (f32, f32) {
    let magnitude = angle.to_bits() & 0x7fff_ffff;
    if magnitude <= std::f32::consts::FRAC_PI_2.to_bits() {
        // Up through a half-angle of 2^-12, the sine rounds to it and the cosine to one.
        if magnitude <= (1.0f32 / 2048.0).to_bits() {
            return (angle * 0.5, 1.0);
        }
        return half_angle::first_octant(f64::from(angle) * 0.5);
    }
    // Quadrant k of the half-angle from x/π, rounded by the bias, and the remainder
    // x/2 - k·π/2. The parts of π/2 are short enough that every product with k and every
    // subtraction but the last is exact: with the 33-bit part while |k| < 2^18, and with
    // 25 + 25 bits (each difference then a multiple of 2^-24 and 2^-50 below 8) while |k| < 2^28.
    const BIAS: f64 = (3u64 << 51) as f64;
    let x = f64::from(angle);
    let biased = x * std::f64::consts::FRAC_1_PI + BIAS;
    let quadrant = (biased.to_bits() & 3) as usize;
    let k = biased - BIAS;
    let r = if magnitude < 524_288.0f32.to_bits() {
        (x * 0.5 - k * 1.570_796_326_734_125_6) - k * 6.077_100_506_506_192e-11
    } else if magnitude < 536_870_912.0f32.to_bits() {
        const C1: f64 = f64::from_bits(0x3ff9_21fb_5000_0000); // 0x1.921fb5p0
        const C2: f64 = f64::from_bits(0x3e51_10b4_6000_0000); // 0x1.110b46p-26
        const C3: f64 = f64::from_bits(0x3c91_a626_3314_5c07); // 0x1.1a62633145c07p-54
        ((x * 0.5 - k * C1) - k * C2) - k * C3
    } else {
        return (angle * 0.5).sin_cos();
    };
    half_angle::in_quadrant(r, quadrant)
}

/// The degree-7/8 sine and cosine pair of `half_angle_sin_cos`, evaluated in f64 (no fused
/// multiply-add) and rounded once, and its quadrant restore from a table of swap masks and signs.
mod half_angle {
    // Arm optimized-routines' sincosf coefficients (MIT; the notice is in integra_math::trig).
    const S1: f64 = f64::from_bits(0xbfc5_5554_5995_a603);
    const S2: f64 = f64::from_bits(0x3f81_1076_0523_0bc4);
    const S3: f64 = f64::from_bits(0xbf29_94eb_3774_cf24);
    const C1: f64 = f64::from_bits(0xbfdf_ffff_fd0c_621c);
    const C2: f64 = f64::from_bits(0x3fa5_5553_e106_8f19);
    const C3: f64 = f64::from_bits(0xbf56_c087_e89a_359d);
    const C4: f64 = f64::from_bits(0x3ef9_9343_027b_f8c3);

    /// Per quadrant: which lanes trade places (odd quadrants), then the signs of the sine and
    /// the cosine. One table lookup replaces building both masks from the quadrant's bits.
    #[cfg(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128")))]
    #[repr(C, align(16))]
    struct Restore([[u32; 4]; 8]);

    #[cfg(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128")))]
    static RESTORE: Restore = {
        const S: u32 = 0x8000_0000;
        const M: u32 = u32::MAX;
        Restore([[0; 4], [0; 4], [M, M, 0, 0], [0, S, 0, 0], [0; 4], [S, S, 0, 0], [M, M, 0, 0], [S, 0, 0, 0]])
    };

    #[cfg(target_arch = "x86_64")]
    #[inline(always)]
    fn pair(r: f64) -> std::arch::x86_64::__m128 {
        use std::arch::x86_64::*;
        let t = r * r;
        // SAFETY: SSE2 is baseline on x86_64; register operands only.
        unsafe {
            let squared = _mm_set1_pd(t);
            let mut p = _mm_set_pd(C4, S3);
            for [s, c] in [[S2, C3], [S1, C2], [1.0, C1]] {
                p = _mm_add_pd(_mm_set_pd(c, s), _mm_mul_pd(squared, p));
            }
            _mm_cvtpd_ps(_mm_add_pd(_mm_mul_pd(_mm_set_pd(t, r), p), _mm_set_pd(1.0, -0.0)))
        }
    }

    #[cfg(target_arch = "x86_64")]
    #[inline(always)]
    fn lanes(p: std::arch::x86_64::__m128) -> (f32, f32) {
        use std::arch::x86_64::*;
        // SAFETY: SSE is baseline on x86_64.
        unsafe { (_mm_cvtss_f32(p), _mm_cvtss_f32(_mm_shuffle_ps::<0x55>(p, p))) }
    }

    #[cfg(target_arch = "x86_64")]
    #[inline(always)]
    pub(super) fn first_octant(r: f64) -> (f32, f32) {
        lanes(pair(r))
    }

    #[cfg(target_arch = "x86_64")]
    #[inline(always)]
    pub(super) fn in_quadrant(r: f64, quadrant: usize) -> (f32, f32) {
        use std::arch::x86_64::*;
        // SAFETY: SSE2 is baseline on x86_64; `quadrant < 4` indexes two aligned rows of RESTORE.
        unsafe {
            let p = pair(r);
            let row = RESTORE.0.as_ptr().add(2 * quadrant).cast::<__m128>();
            let swapped = _mm_shuffle_ps::<0xe1>(p, p);
            let p = _mm_xor_ps(p, _mm_and_ps(_mm_xor_ps(p, swapped), *row));
            lanes(_mm_xor_ps(p, *row.add(1)))
        }
    }

    #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
    #[inline(always)]
    fn pair(r: f64) -> std::arch::wasm32::v128 {
        use std::arch::wasm32::*;
        let t = r * r;
        let squared = f64x2_splat(t);
        let mut p = f64x2(S3, C4);
        for [s, c] in [[S2, C3], [S1, C2], [1.0, C1]] {
            p = f64x2_add(f64x2(s, c), f64x2_mul(squared, p));
        }
        f32x4_demote_f64x2_zero(f64x2_add(f64x2_mul(f64x2(r, t), p), f64x2(-0.0, 1.0)))
    }

    #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
    #[inline(always)]
    pub(super) fn first_octant(r: f64) -> (f32, f32) {
        use std::arch::wasm32::*;
        let p = pair(r);
        (f32x4_extract_lane::<0>(p), f32x4_extract_lane::<1>(p))
    }

    #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
    #[inline(always)]
    pub(super) fn in_quadrant(r: f64, quadrant: usize) -> (f32, f32) {
        use std::arch::wasm32::*;
        let p = pair(r);
        // SAFETY: `quadrant < 4` indexes two aligned rows of RESTORE.
        let (swap, signs) = unsafe {
            let row = RESTORE.0.as_ptr().add(2 * quadrant).cast::<v128>();
            (v128_load(row), v128_load(row.add(1)))
        };
        let p = v128_xor(v128_bitselect(i32x4_shuffle::<1, 0, 2, 3>(p, p), p, swap), signs);
        (f32x4_extract_lane::<0>(p), f32x4_extract_lane::<1>(p))
    }

    #[cfg(not(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128"))))]
    #[inline(always)]
    pub(super) fn first_octant(r: f64) -> (f32, f32) {
        let t = r * r;
        ((r * (1.0 + t * (S1 + t * (S2 + t * S3)))) as f32, (1.0 + t * (C1 + t * (C2 + t * (C3 + t * C4)))) as f32)
    }

    #[cfg(not(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128"))))]
    #[inline(always)]
    pub(super) fn in_quadrant(r: f64, quadrant: usize) -> (f32, f32) {
        let (s, c) = first_octant(r);
        let (s, c) = if quadrant & 1 == 0 { (s, c) } else { (c, s) };
        let quadrant = quadrant as u32;
        (f32::from_bits(s.to_bits() ^ ((quadrant & 2) << 30)), f32::from_bits(c.to_bits() ^ (((quadrant + 1) & 2) << 30)))
    }
}

/// `2 acos(1-x) / sqrt(x*(2-x))` on `[0, 1]`, evaluated without a singularity at zero.
#[inline]
fn rotation_vector_factor(x: f64) -> f64 {
    // Chebyshev interpolation of (factor(x) - 2) / x. Keep the exact limit at x = 0.
    let x2 = x * x;
    let x4 = x2 * x2;
    let a = 0.666_666_656_74 + 0.266_668_646_64 * x;
    let b = 0.114_221_175_83 + 0.051_600_756_433 * x;
    let c = 0.018_029_585_107 + 0.028_550_292_757 * x;
    let d = -0.032_597_987_638 + 0.049_183_701_527 * x;
    let e = -0.031_494_153_471 + 0.010_763_960_393 * x;
    2.0 + x * ((a + x2 * b) + x4 * ((c + x2 * d) + x4 * e))
}

impl Default for Quat {
    fn default() -> Quat {
        Quat::IDENTITY
    }
}

impl Quat {
    pub const IDENTITY: Quat = Quat { x: 0.0, y: 0.0, z: 0.0, w: 1.0 };

    /// Rotation by `angle` radians about the unit `axis` (right-handed).
    #[inline]
    pub fn from_axis_angle(axis: V3, angle: f32) -> Quat {
        let (s, c) = half_angle_sin_cos(angle);
        Quat { x: axis.x * s, y: axis.y * s, z: axis.z * s, w: c }
    }

    /// Rotation by `angle` radians about +X (right-handed: +Y towards +Z).
    pub fn from_rotation_x(angle: f32) -> Quat {
        Quat::from_axis_angle(V3::X, angle)
    }

    /// Rotation by `angle` radians about +Y (right-handed: +Z towards +X).
    pub fn from_rotation_y(angle: f32) -> Quat {
        Quat::from_axis_angle(V3::Y, angle)
    }

    /// Rotation by `angle` radians about +Z (right-handed: +X towards +Y).
    pub fn from_rotation_z(angle: f32) -> Quat {
        Quat::from_axis_angle(V3::Z, angle)
    }

    /// Rotation about the fixed X, then Y, then Z axes (radians): `Rz * Ry * Rx`. The half-angle
    /// pairs come from `half_angle_sin_cos`, so native and WASM agree on every bit for angles
    /// below 2^29 radians. See bench/src/bin/euler_quaternion.rs (`paired`).
    ///
    /// Always inlined (sub-napkin-dfwf): with `#[inline]` LLVM kept it a call of its own, about 25
    /// cycles a rotation more in a caller's loop (`creek` in the bench).
    #[inline(always)]
    pub fn from_euler(x: f32, y: f32, z: f32) -> Quat {
        let (sx, cx) = half_angle_sin_cos(x);
        let (sy, cy) = half_angle_sin_cos(y);
        let (sz, cz) = half_angle_sin_cos(z);
        Quat {
            x: sx * cy * cz - cx * sy * sz,
            y: cx * sy * cz + sx * cy * sz,
            z: cx * cy * sz - sx * sy * cz,
            w: cx * cy * cz + sx * sy * sz,
        }
    }

    #[inline]
    pub fn rotate(self, v: V3) -> V3 {
        #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
        {
            use std::arch::wasm32::*;

            let q = f32x4(self.x, self.y, self.z, self.w);
            let v = f32x4(v.x, v.y, v.z, 0.0);
            // Jolt's vector rotation uses just one cyclic permutation of q for
            // both cross products. Keep the original additions in their order.
            let yzx = |a| i32x4_shuffle::<1, 2, 0, 3>(a, a);
            let q_yzx = yzx(q);
            let cross = |a| yzx(f32x4_sub(f32x4_mul(q, yzx(a)), f32x4_mul(q_yzx, a)));
            let t = cross(v);
            let t = f32x4_add(t, t);
            let w = i32x4_shuffle::<3, 3, 3, 3>(q, q);
            let out = f32x4_add(f32x4_add(v, f32x4_mul(t, w)), cross(t));
            return V3::new(f32x4_extract_lane::<0>(out), f32x4_extract_lane::<1>(out), f32x4_extract_lane::<2>(out));
        }
        #[cfg(not(all(target_arch = "wasm32", target_feature = "simd128")))]
        {
            self.rotate_scalar(v)
        }
    }

    #[inline]
    fn rotate_scalar(self, v: V3) -> V3 {
        let q = V3::new(self.x, self.y, self.z);
        let t = q.cross(v) * 2.0;
        v + t * self.w + q.cross(t)
    }

    pub fn conjugate(self) -> Quat {
        Quat { x: -self.x, y: -self.y, z: -self.z, w: self.w }
    }

    /// The unit quaternion of this one; the identity for one of no length (or none finite),
    /// which has no rotation to keep.
    pub fn normalize(self) -> Quat {
        let l = self.dot(self).sqrt();
        if l > vec::MIN_LENGTH && l.is_finite() {
            Quat { x: self.x / l, y: self.y / l, z: self.z / l, w: self.w / l }
        } else {
            Quat::IDENTITY
        }
    }

    pub fn dot(self, o: Quat) -> f32 {
        self.x * o.x + self.y * o.y + self.z * o.z + self.w * o.w
    }

    /// The shortest rotation taking direction `from` onto direction `to` (neither need be unit).
    /// The identity when either direction has no finite length (see [`V3::normalize`]). For exactly
    /// opposite directions, a half turn about the coordinate perpendicular (0, −z, y) of `from`, or
    /// (z, 0, −x) where x² ≥ 0.81·|from|²; the same bits natively and in WASM.
    #[cfg_attr(target_arch = "x86_64", inline(always))]
    #[cfg_attr(not(target_arch = "x86_64"), inline)]
    pub fn from_rotation_arc(from: V3, to: V3) -> Quat {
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
        if !(aa > vec::MIN_LENGTH * vec::MIN_LENGTH
            && bb > vec::MIN_LENGTH * vec::MIN_LENGTH
            && product < f32::MAX / 8.0)
        {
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
                        return rotation_arc_reversed(from, aa);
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

    /// The rotation's angle, radians (0..π).
    #[inline]
    pub fn angle(self) -> f32 {
        // acos(w) = sqrt(1-w) P(w) on [0,1]. Degree-8 minimax coefficients from
        // Eberly's ACosEstimate (GeometricTools/GTE/Mathematics/ACosEstimate.h),
        // doubled here for the full rotation angle. Estrin evaluation exposes independent
        // products instead of a serial Horner chain (SLEEF, https://arxiv.org/abs/2001.09258, §5).
        // f64 intermediates retain f32 accuracy; evaluating this in f32 amplifies rounding.
        // Keep the original clamp, including its NaN -> identity convention, by returning its
        // exact result (+0 for |w| >= 1 and for NaN) early: a lone call on an identity skips the
        // polynomial. The arm is cold so that batched calls still vectorize. Without branch
        // weights LLVM's loop vectorizer prices a predicated block at half its cost, finds the
        // scalar loop cheaper and keeps the branch; with the arm cold the polynomial's block
        // counts in full, and a batch computes both arms and selects (bench/src/bin/
        // quaternion_angle.rs: early_one, early_cold).
        let w = self.w.abs();
        if !(w < 1.0) {
            core::hint::cold_path();
            return 0.0;
        }
        let w = f64::from(w);
        let w2 = w * w;
        let w4 = w2 * w2;
        let a = std::f64::consts::PI - 0.429_202_872_973_760_7 * w;
        let b = 0.178_069_400_215_868_26 - 0.101_250_559_924_778_83 * w;
        let c = 0.065_367_525_886_358_64 - 0.041_898_557_532_476_84 * w;
        let d = 0.022_545_801_833_985_024 - 0.008_232_196_211_793_053 * w;
        let high = (c + d * w2) + 0.001_435_929_866_829_610_5 * w4;
        (((a + b * w2) + high * w4) * (1.0 - w).sqrt()) as f32
    }

    /// Rotation vector (axis × angle), the short way round.
    #[inline]
    pub fn to_scaled_axis(self) -> V3 {
        // First square whose rounded f32 root reaches 1e-7.
        const MIN_SQUARE: f32 = f32::from_bits(0x2834_24dc);
        // On x86_64 the quaternion stays in one SSE register (sub-phone-xvnq; `lanes_signed` in
        // bench/src/bin/quaternion_log.rs): the square from packed products in `V3::dot`'s order,
        // (x² + y²) + z², and the result one packed product read back lane by lane. The tiny path
        // returns the vector doubled, negated first by a branch on the hemisphere; elsewhere the
        // hemisphere's sign rides on the reciprocal norm, which is ready long before the
        // polynomial, keeping it off the critical path. (−v) + (−v) rounds as v·(−2) and
        // (−inv)·p as −(inv·p): the bits of the scalar form below.
        #[cfg(target_arch = "x86_64")]
        {
            use std::arch::x86_64::*;
            // SAFETY: SSE2 is baseline on x86_64.
            unsafe {
                let p = _mm_setr_ps(self.x, self.y, self.z, self.w);
                let vector = |q: __m128| {
                    V3::new(
                        _mm_cvtss_f32(q),
                        _mm_cvtss_f32(_mm_shuffle_ps::<0x55>(q, q)),
                        _mm_cvtss_f32(_mm_movehl_ps(q, q)),
                    )
                };
                let products = _mm_mul_ps(p, p);
                let square = _mm_cvtss_f32(_mm_add_ss(
                    _mm_add_ss(products, _mm_shuffle_ps::<0x55>(products, products)),
                    _mm_movehl_ps(products, products),
                ));
                let w = self.w.abs();
                if square < MIN_SQUARE || (w == 1.0 && square <= 1.0 / 16_777_216.0) {
                    // At w = 1 and |v| <= 2^-12, 2 atan(|v|) / |v| rounds to 2 as well.
                    let p = if self.w < 0.0 { _mm_xor_ps(p, _mm_set1_ps(-0.0)) } else { p };
                    return vector(_mm_add_ps(p, p));
                }
                let norm_square = f64::from(square) + f64::from(w) * f64::from(w);
                let factor = if !norm_square.is_finite() {
                    let s = square.sqrt();
                    let sign = if self.w < 0.0 { -1.0 } else { 1.0 };
                    sign * (2.0 * s.atan2(w) / s)
                } else {
                    let inv = if (norm_square - 1.0).abs() < 1.0 / 8192.0 {
                        // Linearize the reciprocal norm around 1, with error below 6e-9.
                        1.5 - 0.5 * norm_square
                    } else {
                        norm_square.sqrt().recip()
                    };
                    let signed = if self.w < 0.0 { -inv } else { inv };
                    // With u = |w| / |q|, sqrt(1 - u²) = |v| / |q|. Evaluate the
                    // ratio together to retain tiny rotations even when u rounds to 1.
                    (signed * rotation_vector_factor(1.0 - f64::from(w) * inv)) as f32
                };
                vector(_mm_mul_ps(p, _mm_set1_ps(factor)))
            }
        }
        #[cfg(not(target_arch = "x86_64"))]
        self.to_scaled_axis_scalar(MIN_SQUARE)
    }

    /// [`Quat::to_scaled_axis`] in scalar code, for every target but x86_64.
    #[cfg(not(target_arch = "x86_64"))]
    #[inline(always)]
    fn to_scaled_axis_scalar(self, min_square: f32) -> V3 {
        let v = V3::new(self.x, self.y, self.z);
        let square = v.dot(v);
        let w = self.w.abs();
        // Elsewhere the hemisphere's sign is chosen after the tiny test: the compiler then keeps
        // it out of the tiny path and off the scale's dependency chain. In WASM it is chosen
        // first, so the tiny path multiplies by the selected sign instead of branching on it, a
        // branch that mispredicts on long batches of mixed hemispheres. Both orders round the
        // same (bench/src/bin/quaternion_log.rs: sign_branch, walrus_dphs in WASM).
        #[cfg(target_arch = "wasm32")]
        let sign = if self.w < 0.0 { -1.0 } else { 1.0 };
        if square < min_square || (w == 1.0 && square <= 1.0 / 16_777_216.0) {
            // At w = 1 and |v| <= 2^-12, 2 atan(|v|) / |v| rounds to 2 as well.
            #[cfg(target_arch = "wasm32")]
            return v * (sign * 2.0);
            #[cfg(not(target_arch = "wasm32"))]
            return if self.w < 0.0 { v * -2.0 } else { v * 2.0 };
        }
        #[cfg(not(target_arch = "wasm32"))]
        let sign = if self.w < 0.0 { -1.0 } else { 1.0 };
        let norm_square = f64::from(square) + f64::from(w) * f64::from(w);
        if !norm_square.is_finite() {
            let s = square.sqrt();
            return v * (sign * (2.0 * s.atan2(w) / s));
        }
        let inv = if (norm_square - 1.0).abs() < 1.0 / 8192.0 {
            // Linearize the reciprocal norm around 1, with error below 6e-9.
            1.5 - 0.5 * norm_square
        } else {
            norm_square.sqrt().recip()
        };
        // With u = |w| / |q|, sqrt(1 - u²) = |v| / |q|. Evaluate the
        // ratio together to retain tiny rotations even when u rounds to 1.
        let scale = (inv * rotation_vector_factor(1.0 - f64::from(w) * inv)) as f32;
        v * (sign * scale)
    }

    /// Inverse of [`Quat::to_scaled_axis`]. Vectors up to 2^-12 long give exactly (v/2, 1),
    /// signed zeros included.
    #[inline]
    pub fn from_scaled_axis(v: V3) -> Quat {
        let square = v.dot(v);
        let (scale, w) = if square <= 1.0 / 16_777_216.0 {
            // Through a vector length of 2^-12, both factors round to their constant terms. On
            // x86_64 one packed product, (x, y, z, 1)·(1/2, 1/2, 1/2, 1), returned at once
            // (sub-phone-xvnq; `tiny_lanes` in bench/src/bin/rotation_vector.rs): a batch of
            // still bones stores each result whole instead of lane by lane.
            #[cfg(target_arch = "x86_64")]
            {
                use std::arch::x86_64::*;
                // SAFETY: SSE is baseline on x86_64.
                unsafe {
                    let q = _mm_mul_ps(_mm_setr_ps(v.x, v.y, v.z, 1.0), _mm_setr_ps(0.5, 0.5, 0.5, 1.0));
                    return Quat {
                        x: _mm_cvtss_f32(q),
                        y: _mm_cvtss_f32(_mm_shuffle_ps::<0x55>(q, q)),
                        z: _mm_cvtss_f32(_mm_movehl_ps(q, q)),
                        w: _mm_cvtss_f32(_mm_shuffle_ps::<0xff>(q, q)),
                    };
                }
            }
            #[cfg(not(target_arch = "x86_64"))]
            (0.5, 1.0)
        } else if square <= 0.25 {
            // sin(sqrt(t))/(2 sqrt(t)) and cos(sqrt(t)) are polynomials in
            // the squared half-angle t. The omitted terms are below 4e-10.
            let t = square * 0.25;
            let t2 = t * t;
            let scale = 0.5 + t * (-1.0 / 12.0 + t * (1.0 / 240.0 - t * (1.0 / 10080.0)));
            let w = (1.0 - t * 0.5) + t2 * (1.0 / 24.0 - t * (1.0 / 720.0));
            (scale, w)
        } else {
            let angle = square.sqrt();
            let (s, c) = half_angle_sin_cos(angle);
            (s / angle, c)
        };
        Quat { x: v.x * scale, y: v.y * scale, z: v.z * scale, w }
    }

    /// The same rotation scaled by `t` (0: identity, 1: itself), the short way round.
    /// See bench/src/bin/quaternion_scale.rs (`proposal_unit`, `sub_moose`).
    ///
    /// Always inlined (sub-phone-xvnq): with `#[inline]` alone LLVM kept it whole out of line, so
    /// every caller passed the quaternion and took the result through memory (a store-forwarding
    /// stall on the identity path). Only the extrapolation beyond |t| = 2 is a call.
    #[inline(always)]
    pub fn scale(self, t: f32) -> Quat {
        // Beyond |t| = 2 and for non-finite t (one unordered compare): exact angle scaling,
        // including tiny rotations extrapolated through arbitrarily many turns.
        let m = t.abs();
        if !(m <= 2.0) {
            return scale_extrapolated(self.x, self.y, self.z, self.w, t);
        }
        let d = self.w.abs();
        if d == 1.0 {
            // w rounds to one (the identity, and every rotation below about 4.9e-4 radians):
            // the series below at y = 0 is exactly (±t·v, 1). With w = ±1, t·w is ±t exactly:
            // the hemisphere's sign applied by one multiply, in the vector registers.
            return scaled_lanes(self, t * self.w, 1.0);
        }
        // On the near path |w| > 0.9995, so w's sign bit is the hemisphere's.
        let sign = self.w.to_bits() & 0x8000_0000;
        if d > 0.9995 {
            // y = 1 - |w| <= 5e-4: two terms of each power series, no root or division, for
            // any |t| <= 2: sin(tθ)/sin θ = t(1 + (1 - t²)y/3 + …) and cos(tθ) = 1 - t²y(1 +
            // (1 - t²)y/6 + …). The dropped terms stay below 7.5e-8 of the weight.
            let y = 1.0 - d;
            let t2 = t * t;
            let one_minus = 1.0 - t2;
            let b = t + t * one_minus * (y * (1.0 / 3.0));
            let w = 1.0 - t2 * y * (1.0 + one_minus * (y * (1.0 / 6.0)));
            return scaled(self, f32::from_bits(b.to_bits() ^ sign), w);
        }
        // q^s = slerp(identity, q, s) for s = |t|, or |t| - 1 then q^(1+s) = q·q^s about the
        // same axis. The identity start makes the dot just |w|. Eberly's weights are chosen by
        // arithmetic: k·x + (1 - k)·y is x or y bit for bit, and SSE2 has no float select (a
        // branch on s > 1/2 mispredicts half the time on uniform t).
        let over = m > 1.0;
        let s = if over { m - 1.0 } else { m };
        let (short, long) = interpolation_pair(d, s);
        let k = f32::from(u8::from(s > 0.5));
        let j = 1.0 - k;
        let (a, b) = (k * short + j * long, k * long + j * short);
        let (b, w) = if over {
            let sin2 = (1.0 - d) * (1.0 + d);
            (a + 2.0 * d * b, d * (a + d * b) - sin2 * b)
        } else {
            (b, a + d * b)
        };
        // The hemisphere's sign times t's: q^-t is the conjugate of q^t.
        let flip = (u32::from(self.w < 0.0) << 31) ^ (t.to_bits() & 0x8000_0000);
        scaled(self, f32::from_bits(b.to_bits() ^ flip), w)
    }

    /// Normalised linear interpolation, the short way round: cheaper than [`Quat::slerp`] and as
    /// good for the small steps between animation frames. Falls back to [`Quat::IDENTITY`] under
    /// the same rule as [`Quat::normalize`].
    ///
    /// The lerp is split as `(self − self·t) + ±(o·t)`: both products start with the loads, beside
    /// the hemisphere dot, so only the sign flip and one add wait for it (and the interpolant at
    /// `t = 1` is exactly `±o`). x86_64 runs it packed in SSE2 and WASM in simd128; every other
    /// target runs [`Quat::nlerp_portable`]: the same operations in the same order, so a native
    /// server and a WASM client agree on every bit. See bench/src/bin/nlerp.rs and
    /// bench/src/bin/nlerp/wasm.rs for the forms measured against it.
    #[inline]
    pub fn nlerp(self, o: Quat, t: f32) -> Quat {
        #[cfg(target_arch = "x86_64")]
        {
            use std::arch::x86_64::*;
            // SAFETY: SSE2 is baseline on x86_64; loads and stores go through local arrays.
            unsafe {
                // Pairwise sum, (x + z) + (y + w), broadcast to every lane.
                let sum = |v: __m128| {
                    let s = _mm_add_ps(v, _mm_shuffle_ps::<0x4e>(v, v));
                    _mm_add_ps(s, _mm_shuffle_ps::<0xb1>(s, s))
                };
                let a = _mm_loadu_ps([self.x, self.y, self.z, self.w].as_ptr());
                let b = _mm_loadu_ps([o.x, o.y, o.z, o.w].as_ptr());
                let t = _mm_set1_ps(t);
                let near = _mm_sub_ps(a, _mm_mul_ps(a, t));
                // The dot's sign bit flips `o·t` into `self`'s hemisphere.
                let far = _mm_xor_ps(_mm_mul_ps(b, t), _mm_and_ps(sum(_mm_mul_ps(a, b)), _mm_set1_ps(-0.0)));
                let q = _mm_add_ps(near, far);
                let square = sum(_mm_mul_ps(q, q));
                // Divide before testing the guard: the identity then stays out of line, and the
                // common path is the test alone (with the guard first, the compiler selects
                // between two registers on every call).
                let mut out = [0.0f32; 4];
                _mm_storeu_ps(out.as_mut_ptr(), _mm_div_ps(q, _mm_sqrt_ps(square)));
                if !normalizable(_mm_cvtsi128_si32(_mm_castps_si128(square)) as u32) {
                    core::hint::cold_path();
                    return Quat::IDENTITY;
                }
                Quat { x: out[0], y: out[1], z: out[2], w: out[3] }
            }
        }
        // The x86_64 kernel, lane for lane (simd128's basic arithmetic is IEEE-exact too).
        #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
        {
            use core::arch::wasm32::*;
            // Pairwise sum, (x + z) + (y + w), in every lane.
            let sum = |v: v128| {
                let s = f32x4_add(v, i32x4_shuffle::<2, 3, 0, 1>(v, v));
                f32x4_add(s, i32x4_shuffle::<1, 0, 3, 2>(s, s))
            };
            let a = f32x4(self.x, self.y, self.z, self.w);
            let b = f32x4(o.x, o.y, o.z, o.w);
            let t = f32x4_splat(t);
            let near = f32x4_sub(a, f32x4_mul(a, t));
            let far = v128_xor(f32x4_mul(b, t), v128_and(sum(f32x4_mul(a, b)), f32x4_splat(-0.0)));
            let q = f32x4_add(near, far);
            let square = sum(f32x4_mul(q, q));
            let out = f32x4_div(q, f32x4_sqrt(square));
            if !normalizable(i32x4_extract_lane::<0>(square) as u32) {
                core::hint::cold_path();
                return Quat::IDENTITY;
            }
            Quat {
                x: f32x4_extract_lane::<0>(out),
                y: f32x4_extract_lane::<1>(out),
                z: f32x4_extract_lane::<2>(out),
                w: f32x4_extract_lane::<3>(out),
            }
        }
        #[cfg(not(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128"))))]
        self.nlerp_portable(o, t)
    }

    /// [`Quat::nlerp`] in scalar code, bit for bit: the split lerp, pairwise sums and a sign-bit
    /// hemisphere flip.
    #[cfg(any(test, not(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128")))))]
    #[inline]
    fn nlerp_portable(self, o: Quat, t: f32) -> Quat {
        let sign = ((self.x * o.x + self.z * o.z) + (self.y * o.y + self.w * o.w)).to_bits() & 0x8000_0000;
        let lerp = |a: f32, b: f32| (a - a * t) + f32::from_bits((b * t).to_bits() ^ sign);
        let [x, y, z, w] = [lerp(self.x, o.x), lerp(self.y, o.y), lerp(self.z, o.z), lerp(self.w, o.w)];
        let square = (x * x + z * z) + (y * y + w * w);
        if !normalizable(square.to_bits()) {
            return Quat::IDENTITY;
        }
        let l = square.sqrt();
        Quat { x: x / l, y: y / l, z: z / l, w: w / l }
    }

    /// Swing-twist split about `axis` (unit): `self == swing * twist`, `twist` about `axis`.
    #[inline]
    pub fn twist(self, axis: V3) -> Quat {
        let v = V3::new(self.x, self.y, self.z);
        let p = axis * v.dot(axis);
        let t = Quat { x: p.x, y: p.y, z: p.z, w: self.w };
        let square = t.dot(t);
        if square < MIN_TWIST_SQUARE {
            return Quat::IDENTITY;
        }
        let l = square.sqrt();
        Quat { x: t.x / l, y: t.y / l, z: t.z / l, w: t.w / l }
    }

    /// [`Quat::twist`] for a signed unit coordinate axis.
    #[inline]
    pub(crate) fn twist_cardinal(self, axis: V3) -> Quat {
        let dot = V3::new(self.x, self.y, self.z).dot(axis);
        // Two components of the projection are zero for finite dots. Retain their NaN
        // contribution when the dot is infinite, so all four output lanes still agree.
        let square = dot * dot + dot * 0.0 + self.w * self.w;
        if square < MIN_TWIST_SQUARE {
            return Quat::IDENTITY;
        }
        let length = square.sqrt();
        let p = axis * (dot / length);
        Quat { x: p.x, y: p.y, z: p.z, w: self.w / length }
    }

    /// Spherical interpolation between unit quaternions, the short way round. For `t` in
    /// 0..=1, an angle-reduced polynomial approximates the weights; extrapolation uses trig.
    #[inline]
    pub fn slerp(self, o: Quat, t: f32) -> Quat {
        let dot = self.dot(o);
        let d = dot.abs();
        if d > 0.9995 {
            let o = if dot < 0.0 { Quat { x: -o.x, y: -o.y, z: -o.z, w: -o.w } } else { o };
            return Quat {
                x: self.x + (o.x - self.x) * t,
                y: self.y + (o.y - self.y) * t,
                z: self.z + (o.z - self.z) * t,
                w: self.w + (o.w - self.w) * t,
            }
            .normalize();
        }
        let (a, b) = if (0.0..=1.0).contains(&t) { interpolation_weights(d, t) } else { extrapolation_weights(d, t) };
        // Flip the weight rather than four components. Comparing with zero preserves the
        // choice of arc for a negative-zero dot, where either arc is equally short.
        let flip = u32::from(dot < 0.0) << 31;
        let b = f32::from_bits(b.to_bits() ^ flip);
        Quat { x: self.x * a + o.x * b, y: self.y * a + o.y * b, z: self.z * a + o.z * b, w: self.w * a + o.w * b }
    }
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
        return rotation_arc_opposite(ax, ay, az, aa);
    }
    let w = if d < 0.0 { cc / (m - d) } else { m + d };
    let r = 1.0 / (cc + w * w).sqrt();
    Quat { x: (x * r) as f32, y: (y * r) as f32, z: (z * r) as f32, w: (w * r) as f32 }
}

/// Exactly opposite on the fast path (the f64 cross product is zero): a half turn about the
/// coordinate perpendicular (0, −z, y) or (z, 0, −x) of `from`, chosen from the fast path's own
/// aa = |from|² in f32 (|p|² is aa − x² ≥ 0.19 aa or at least 0.81 aa: a normal f32 for every aa the
/// fast path admits), divided by its f32 length. Each component is within two f32 steps of the unit
/// axis, and a lone nonzero coordinate divides to exactly ±1: the bits of the x86_64 cardinal
/// shortcut, which WASM lacks. Natively one packed division (sub-napkin-dfwf; `exact_f32_divided` in
/// bench/src/bin/rotation_arc/lab.rs): the f64 normalization it replaces ran out of line, because
/// inlined into a caller's loop it slowed the near-opposition path from about 5.4 to 9 ns a query.
/// Choosing the axis in f64 instead (as the precise path does) took 5% longer natively and 5–9% in V8.
#[cfg(any(target_arch = "wasm32", target_arch = "x86_64"))]
#[inline(always)]
fn rotation_arc_reversed(from: V3, aa: f32) -> Quat {
    let V3 { x, y, z } = from;
    let (p, q, s) = if x * x < 0.81 * aa { (0.0, -z, y) } else { (z, 0.0, -x) };
    let length = (p * p + q * q + s * s).sqrt();
    #[cfg(target_arch = "x86_64")]
    // SAFETY: SSE is baseline on x86_64; [f32; 4] and __m128 have the same size.
    unsafe {
        use std::arch::x86_64::*;
        let [x, y, z, w]: [f32; 4] = std::mem::transmute(_mm_div_ps(_mm_setr_ps(p, q, s, 0.0), _mm_set1_ps(length)));
        Quat { x, y, z, w }
    }
    #[cfg(target_arch = "wasm32")]
    Quat { x: p / length, y: q / length, z: s / length, w: 0.0 }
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

/// Exactly opposite in the precise fallback (lengths beyond the fast path's f32 range): a half
/// turn about the coordinate perpendicular (0, −z, y) or (z, 0, −x), normalized in f64.
#[inline]
fn rotation_arc_opposite(ax: f64, ay: f64, az: f64, aa: f64) -> Quat {
    let (x, y, z) = if ax * ax < 0.81 * aa { (0.0, -az, ay) } else { (az, 0.0, -ax) };
    let r = 1.0 / (x * x + y * y + z * z).sqrt();
    Quat { x: (x * r) as f32, y: (y * r) as f32, z: (z * r) as f32, w: 0.0 }
}

/// SLERP weights for a nonnegative dot and an interpolation parameter in 0..=1.
#[inline]
fn interpolation_weights(d: f32, t: f32) -> (f32, f32) {
    let (short, long) = interpolation_pair(d, t);
    if t > 0.5 { (short, long) } else { (long, short) }
}

/// [`interpolation_weights`] before the choice: (sin(u·θ)/sin θ, the other weight) for
/// u = min(t, 1 - t).
#[inline(always)]
fn interpolation_pair(d: f32, t: f32) -> (f32, f32) {
    // Eberly, https://www.geometrictools.com/Documentation/FastAndAccurateSlerp.pdf
    // sections 7–8: reduce to <= pi/4, where five terms have exact-arithmetic ratio error
    // <= 7.18e-8 (before float rounding and recovering the other weight).
    // The modulator is from ChebyshevRatioEstimate.h's corrected 2025 coefficients.
    let one_plus_d = 1.0 + d;
    let inv_length = 1.0 / (2.0 * one_plus_d).sqrt();
    let y = 1.0 - one_plus_d * inv_length;
    let u = 2.0 * t.min(1.0 - t);
    let u2 = u * u;
    const MU: f32 = 1.146_802;
    let mut ratio = 1.0 + (25.0 - u2) * (MU / 55.0) * y;
    ratio = 1.0 + (16.0 - u2) * (1.0 / 36.0) * y * ratio;
    ratio = 1.0 + (9.0 - u2) * (1.0 / 21.0) * y * ratio;
    ratio = 1.0 + (4.0 - u2) * (1.0 / 10.0) * y * ratio;
    ratio = 1.0 + (1.0 - u2) * (1.0 / 3.0) * y * ratio;
    let short = u * ratio * inv_length;
    // short = sin(min(t, 1-t)*theta)/sin(theta). Recover cos(min(t, 1-t)*theta)
    // from the unit circle (its square is >= 1/2), then the other spherical weight.
    let long = (1.0 - (1.0 - d) * one_plus_d * short * short).sqrt() - d * short;
    (short, long)
}

/// [`Quat::scale`] beyond |t| = 2 and for non-finite t, out of line and taking scalars: with a
/// `Quat` argument the caller stores every input to the stack on the hot path too.
#[cold]
#[inline(never)]
fn scale_extrapolated(x: f32, y: f32, z: f32, w: f32, t: f32) -> Quat {
    Quat::from_scaled_axis(Quat { x, y, z, w }.to_scaled_axis() * t)
}

/// (x·b, y·b, z·b, w) as one packed product with `w` written into the last lane: the same IEEE
/// products as the scalar form.
#[inline(always)]
fn scaled_lanes(q: Quat, b: f32, w: f32) -> Quat {
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::x86_64::*;
        // SAFETY: SSE2 is baseline on x86_64; loads and stores go through local arrays.
        unsafe {
            let v = _mm_mul_ps(_mm_loadu_ps([q.x, q.y, q.z, q.w].as_ptr()), _mm_set1_ps(b));
            // (v2, v2, w, w), then (v0, v1, v2, w).
            let high = _mm_shuffle_ps::<0b00_00_10_10>(v, _mm_set1_ps(w));
            let mut out = [0.0f32; 4];
            _mm_storeu_ps(out.as_mut_ptr(), _mm_shuffle_ps::<0b10_00_01_00>(v, high));
            Quat { x: out[0], y: out[1], z: out[2], w: out[3] }
        }
    }
    #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
    {
        use std::arch::wasm32::*;
        let out = f32x4_replace_lane::<3>(f32x4_mul(f32x4(q.x, q.y, q.z, q.w), f32x4_splat(b)), w);
        Quat {
            x: f32x4_extract_lane::<0>(out),
            y: f32x4_extract_lane::<1>(out),
            z: f32x4_extract_lane::<2>(out),
            w: f32x4_extract_lane::<3>(out),
        }
    }
    #[cfg(not(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128"))))]
    Quat { x: q.x * b, y: q.y * b, z: q.z * b, w }
}

/// Scalar products natively (what x86 schedules best), [`scaled_lanes`] in WASM. The same bits.
#[inline(always)]
fn scaled(q: Quat, b: f32, w: f32) -> Quat {
    #[cfg(target_arch = "wasm32")]
    {
        scaled_lanes(q, b, w)
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        Quat { x: q.x * b, y: q.y * b, z: q.z * b, w }
    }
}

/// The polynomial's error bound is for interpolation; unbounded parameters need range reduction
/// from the math library. Keep that work out of the usual interpolation path.
#[cold]
fn extrapolation_weights(d: f32, t: f32) -> (f32, f32) {
    let theta = d.acos();
    (((1.0 - t) * theta).sin() / theta.sin(), (t * theta).sin() / theta.sin())
}

impl Mul for Quat {
    type Output = Quat;
    #[cfg_attr(target_arch = "wasm32", inline(always))]
    #[cfg_attr(not(target_arch = "wasm32"), inline)]
    fn mul(self, o: Quat) -> Quat {
        // Evaluate four Hamilton components together, with two independent pair sums.
        // Sign masks are exact; the balanced tree bounds component error by
        // gamma(3) * sum(abs(a_i*b_j)), gamma(3) = 3u/(1-3u), u = 2^-24,
        // when intermediates stay normal and finite. For unit inputs this is < 1.79e-7.
        // SIMD scheduling background: Williams-Young & Li, https://arxiv.org/abs/1903.05575, §4.1.
        // Eight-product Hadamard factorizations add more work for variable operands
        // on these CPUs; see bench/src/bin/quaternion_multiply.rs.
        #[cfg(target_arch = "x86_64")]
        {
            use std::arch::x86_64::*;
            // SAFETY: SSE2 is part of the x86_64 baseline. Construct/extract lanes
            // explicitly: Quat does not promise SIMD alignment or a field layout.
            unsafe {
                let a = _mm_setr_ps(self.x, self.y, self.z, self.w);
                let b = _mm_setr_ps(o.x, o.y, o.z, o.w);
                let w = _mm_mul_ps(_mm_shuffle_ps::<0xff>(a, a), b);
                let bx = _mm_xor_ps(_mm_shuffle_ps::<0x1b>(b, b), _mm_setr_ps(0.0, -0.0, 0.0, -0.0));
                let by = _mm_xor_ps(_mm_shuffle_ps::<0x4e>(b, b), _mm_setr_ps(0.0, 0.0, -0.0, -0.0));
                let bz = _mm_xor_ps(_mm_shuffle_ps::<0xb1>(b, b), _mm_setr_ps(-0.0, 0.0, 0.0, -0.0));
                let x = _mm_mul_ps(_mm_shuffle_ps::<0x00>(a, a), bx);
                let y = _mm_mul_ps(_mm_shuffle_ps::<0x55>(a, a), by);
                let z = _mm_mul_ps(_mm_shuffle_ps::<0xaa>(a, a), bz);
                let result = _mm_add_ps(_mm_add_ps(w, x), _mm_add_ps(y, z));
                let mut lanes = [0.0; 4];
                _mm_storeu_ps(lanes.as_mut_ptr(), result);
                Quat { x: lanes[0], y: lanes[1], z: lanes[2], w: lanes[3] }
            }
        }
        #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
        {
            use std::arch::wasm32::*;
            let a = f32x4(self.x, self.y, self.z, self.w);
            let b = f32x4(o.x, o.y, o.z, o.w);
            // Wasm/V8 favors masking the products; native SSE2 favors masking the
            // inputs. Keep the two-input splats: they also affect Wasm code generation.
            let bx = i32x4_shuffle::<3, 2, 5, 4>(b, b);
            let by = i32x4_shuffle::<2, 3, 0, 1>(b, b);
            let bz = i32x4_shuffle::<1, 0, 3, 2>(b, b);
            let ax = i32x4_shuffle::<0, 0, 4, 4>(a, a);
            let ay = i32x4_shuffle::<1, 1, 5, 5>(a, a);
            let az = i32x4_shuffle::<2, 2, 6, 6>(a, a);
            let aw = i32x4_shuffle::<3, 3, 7, 7>(a, a);
            let w = f32x4_mul(aw, b);
            let x = v128_xor(f32x4_mul(ax, bx), i32x4(0, i32::MIN, 0, i32::MIN));
            let y = v128_xor(f32x4_mul(ay, by), i32x4(0, 0, i32::MIN, i32::MIN));
            let z = v128_xor(f32x4_mul(az, bz), i32x4(i32::MIN, 0, 0, i32::MIN));
            let result = f32x4_add(f32x4_add(w, x), f32x4_add(y, z));
            Quat {
                x: f32x4_extract_lane::<0>(result),
                y: f32x4_extract_lane::<1>(result),
                z: f32x4_extract_lane::<2>(result),
                w: f32x4_extract_lane::<3>(result),
            }
        }
        #[cfg(not(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128"))))]
        {
            Quat {
                x: (self.w * o.x + self.x * o.w) + (self.y * o.z - self.z * o.y),
                y: (self.w * o.y - self.x * o.z) + (self.y * o.w + self.z * o.x),
                z: (self.w * o.z + self.x * o.y) + (self.z * o.w - self.y * o.x),
                w: (self.w * o.w - self.x * o.x) - (self.y * o.y + self.z * o.z),
            }
        }
    }
}

/// Four rotations component by component (structure of arrays, as ozz keeps a skeleton's tracks):
/// what clip keys are stored and blended as, four tracks to a group.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SoaQuat {
    pub x: [f32; 4],
    pub y: [f32; 4],
    pub z: [f32; 4],
    pub w: [f32; 4],
}

impl SoaQuat {
    /// Every lane the identity.
    pub const IDENTITY: SoaQuat = SoaQuat { x: [0.0; 4], y: [0.0; 4], z: [0.0; 4], w: [1.0; 4] };

    /// Lane `i` as a rotation.
    #[inline]
    pub fn get(&self, i: usize) -> Quat {
        Quat { x: self.x[i], y: self.y[i], z: self.z[i], w: self.w[i] }
    }

    #[inline]
    pub fn set(&mut self, i: usize, q: Quat) {
        (self.x[i], self.y[i], self.z[i], self.w[i]) = (q.x, q.y, q.z, q.w);
    }

    /// [`Quat::nlerp`] lane by lane, bit for bit (its portable form, written over the lanes so the
    /// compiler runs the four at once).
    #[inline]
    pub fn nlerp(&self, o: &SoaQuat, t: f32) -> SoaQuat {
        let mut out = SoaQuat::IDENTITY;
        for i in 0..4 {
            let (ax, ay, az, aw) = (self.x[i], self.y[i], self.z[i], self.w[i]);
            let (bx, by, bz, bw) = (o.x[i], o.y[i], o.z[i], o.w[i]);
            let sign = ((ax * bx + az * bz) + (ay * by + aw * bw)).to_bits() & 0x8000_0000;
            let lerp = |a: f32, b: f32| (a - a * t) + f32::from_bits((b * t).to_bits() ^ sign);
            let (x, y, z, w) = (lerp(ax, bx), lerp(ay, by), lerp(az, bz), lerp(aw, bw));
            let square = (x * x + z * z) + (y * y + w * w);
            if normalizable(square.to_bits()) {
                let l = square.sqrt();
                (out.x[i], out.y[i], out.z[i], out.w[i]) = (x / l, y / l, z / l, w / l);
            }
        }
        out
    }
}

/// A rigid transform: rotate, then translate.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rigid {
    pub rotation: Quat,
    pub translation: V3,
}

impl Rigid {
    pub const IDENTITY: Rigid = Rigid { rotation: Quat::IDENTITY, translation: V3::ZERO };

    pub fn new(rotation: Quat, translation: V3) -> Rigid {
        Rigid { rotation, translation }
    }

    #[inline]
    pub fn apply(&self, p: V3) -> V3 {
        self.rotation.rotate(p) + self.translation
    }

    /// The transform undoing this one: `self.inverse().apply(self.apply(p)) == p`.
    pub fn inverse(&self) -> Rigid {
        let turn = self.rotation.conjugate();
        Rigid { rotation: turn, translation: -turn.rotate(self.translation) }
    }

    /// `self` after `inner`: `(self * inner).apply(p) == self.apply(inner.apply(p))`.
    #[inline]
    pub fn then(&self, inner: &Rigid) -> Rigid {
        // While the Hamilton product uses packed lanes, rotating the offset with scalar arithmetic
        // avoids a second pack/unpack in WASM composition. See the rigid_transform arena.
        let translation = self.rotation.rotate_scalar(inner.translation) + self.translation;
        Rigid { rotation: self.rotation * inner.rotation, translation }
    }

    /// Its seven numbers: rotation (x, y, z, w), then translation (x, y, z).
    pub fn to_array(&self) -> [f32; 7] {
        let (q, t) = (self.rotation, self.translation);
        [q.x, q.y, q.z, q.w, t.x, t.y, t.z]
    }

    /// Column-major 4×4 matrix, as GPUs (and WGSL `mat4x4`) expect.
    pub fn to_cols(&self) -> [[f32; 4]; 4] {
        // Expand the three rotated basis vectors together, sharing their nine products.
        // The reduced diagonal assumes a unit quaternion, as `Quat` represents.
        let Quat { x, y, z, w } = self.rotation;
        let (x2, y2, z2) = (x + x, y + y, z + z);
        let (xx, xy, xz) = (x * x2, x * y2, x * z2);
        let (yy, yz, zz) = (y * y2, y * z2, z * z2);
        let (wx, wy, wz) = (w * x2, w * y2, w * z2);
        let t = self.translation;
        // In WASM the columns are built as vectors and stored whole (four stores instead of
        // sixteen): the same products and sums, so the same bits (bench/src/bin/rigid_matrix.rs).
        #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
        {
            use core::arch::wasm32::*;
            let columns = [
                f32x4(1.0 - (yy + zz), xy + wz, xz - wy, 0.0),
                f32x4(xy - wz, 1.0 - (xx + zz), yz + wx, 0.0),
                f32x4(xz + wy, yz - wx, 1.0 - (xx + yy), 0.0),
                f32x4(t.x, t.y, t.z, 1.0),
            ];
            // SAFETY: [v128; 4] and [[f32; 4]; 4] have the same size, and every bit pattern is valid.
            return unsafe { core::mem::transmute::<[v128; 4], [[f32; 4]; 4]>(columns) };
        }
        #[cfg(not(all(target_arch = "wasm32", target_feature = "simd128")))]
        [
            [1.0 - (yy + zz), xy + wz, xz - wy, 0.0],
            [xy - wz, 1.0 - (xx + zz), yz + wx, 0.0],
            [xz + wy, yz - wx, 1.0 - (xx + yy), 0.0],
            [t.x, t.y, t.z, 1.0],
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check_rotation_arc(from: V3, to: V3) {
        let unit = |v: V3| {
            let v = v.to_array().map(f64::from);
            let l = v.iter().map(|x| x * x).sum::<f64>().sqrt();
            v.map(|x| x / l)
        };
        let cross = |a: [f64; 3], b: [f64; 3]| {
            [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
        };
        let a = unit(from);
        let b = unit(to);
        let q = Quat::from_rotation_arc(from, to);
        let v = [q.x, q.y, q.z].map(f64::from);
        let w = f64::from(q.w);
        let t = cross(v, a).map(|x| 2.0 * x);
        let c = cross(v, t);
        let error = (0..3).map(|k| (a[k] + w * t[k] + c[k] - b[k]).powi(2)).sum::<f64>().sqrt();
        assert!(error < 2e-6, "{from:?} -> {to:?}: {q:?}, error {error}");
        let norm = w * w + v.iter().map(|x| x * x).sum::<f64>();
        assert!((norm - 1.0).abs() < 5e-7, "{q:?}, norm {norm}");
        // An independent atan2 reference for the angle, including near 0 and near pi.
        let c = cross(a, b);
        let sine = c.iter().map(|x| x * x).sum::<f64>().sqrt();
        let cosine = a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
        let expected_w = (0.5 * sine.atan2(cosine)).cos();
        assert!((w - expected_w).abs() < 1e-6, "{q:?}, expected w {expected_w}");
    }

    #[test]
    fn rotation_arc_handles_parallel_opposite_and_extreme_magnitudes() {
        for a in [V3::X, V3::Y, V3::Z, V3::new(1.0, -2.0, 3.0).normalize()] {
            for b in [a, -a, V3::X, V3::Y, V3::Z] {
                for (sa, sb) in [(1.0, 1.0), (1e-5, 1e-5), (1e18, 1e18), (1e-5, 1e18), (1e18, 1e-5)] {
                    check_rotation_arc(a * sa, b * sb);
                }
            }
        }
        let a = V3::new(0.3, -0.5, 0.8).normalize();
        // Straddle the fast/precise boundary (cos(theta) = -0.98), the old snapping
        // threshold, and the antiparallel singularity down to distinct adjacent f32s.
        let side = V3::X.cross(a).normalize();
        for offset in [0.21, 0.2, 0.199, 0.005, 0.004, 1e-3, 1e-4, 1e-5, 1e-6, 1e-7, 0.0] {
            check_rotation_arc(a * 7.0, (-a + side * offset) * 0.3);
        }
        assert_eq!(Quat::from_rotation_arc(V3::X, -V3::X).w, 0.0);
    }

    #[test]
    fn rotation_arc_matches_independent_direction_and_angle_reference() {
        let mut seed = 43u32;
        let mut random = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0
        };
        for i in 0..200_000 {
            let a = V3::new(random(), random(), random()).normalize();
            let b = V3::new(random(), random(), random()).normalize();
            let b = match i % 5 {
                0 => b,
                1 => a + b * 1e-4,
                2 => -a + b * 1e-4,
                3 => -a,
                // Concentrate samples around the precision-switch boundary.
                _ => -a + a.cross(b).normalize() * (0.18 + random().abs() * 0.25),
            };
            let sa = 2.0f32.powi(i % 76 - 18) * (1.0 + random().abs());
            let sb = 2.0f32.powi((i * 17) % 76 - 18) * (1.0 + random().abs());
            check_rotation_arc(a * sa, b * sb);
        }
    }

    #[test]
    fn twist_keeps_the_rounded_length_cutoff() {
        assert!(f32::from_bits(MIN_TWIST_SQUARE.to_bits() - 1).sqrt() < 1e-9);
        assert_eq!(MIN_TWIST_SQUARE.sqrt(), 1e-9);

        let cutoff = 1e-9_f32;
        let q = Quat { x: f32::from_bits(cutoff.to_bits() - 1), y: 1.0, z: 0.0, w: -0.0 };
        assert_eq!(q.twist(V3::X), Quat::IDENTITY);
        assert_eq!(Quat { x: cutoff, ..q }.twist(V3::X), Quat { x: 1.0, y: 0.0, z: 0.0, w: -0.0 });
    }

    #[test]
    fn twist_cardinal_keeps_the_general_projection_bits() {
        let same = |a: Quat, b: Quat| {
            [a.x, a.y, a.z, a.w]
                .into_iter()
                .zip([b.x, b.y, b.z, b.w])
                .all(|(a, b)| a.to_bits() == b.to_bits() || a.is_nan() && b.is_nan())
        };
        let mut state = 0x55a6_5fe7_ffd7_089au64;
        let mut sample = || {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            f32::from_bits((state >> 32) as u32)
        };
        let check = |q: Quat| {
            for coordinate in 0..3 {
                for mask in 0..8 {
                    let axis = V3::from(std::array::from_fn(|i| {
                        let magnitude: f32 = if i == coordinate { 1.0 } else { 0.0 };
                        if mask & (1 << i) == 0 { magnitude } else { -magnitude }
                    }));
                    assert!(same(q.twist_cardinal(axis), q.twist(axis)), "{q:?} about {axis:?}");
                }
            }
        };
        for _ in 0..8192 {
            check(Quat { x: sample(), y: sample(), z: sample(), w: sample() });
        }
        for offset in -64..=64 {
            let x = f32::from_bits(1e-9f32.to_bits().wrapping_add_signed(offset));
            check(Quat { x, y: -x, z: -0.0, w: 0.0 });
            check(Quat { x: 0.0, y: -0.0, z: 0.0, w: -x });
        }
    }

    #[test]
    fn nlerp_is_portable_bit_for_bit() {
        let bits = |q: Quat| [q.x, q.y, q.z, q.w].map(f32::to_bits);
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        let mut random = || {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (state >> 40) as f32 / (1u64 << 23) as f32 - 1.0
        };
        let quat = |random: &mut dyn FnMut() -> f32, scale: f32| Quat {
            x: random() * scale,
            y: random() * scale,
            z: random() * scale,
            w: random() * scale,
        };
        for i in 0..200_000 {
            let a = quat(&mut random, 1.0).normalize();
            let b = match i % 4 {
                0 => quat(&mut random, 1.0).normalize(),
                1 => Quat { x: -a.x, y: -a.y, z: -a.z, w: -a.w },
                2 => Quat { x: a.w, y: -a.z, z: a.y, w: -a.x }, // perpendicular: dot is ±0
                _ => quat(&mut random, 2.0f32.powi(i % 200 - 100)),
            };
            let t = random() * 1.5;
            assert_eq!(bits(a.nlerp(b, t)), bits(a.nlerp_portable(b, t)), "{a:?} {b:?} {t}");
        }
    }

    #[test]
    fn normalizable_is_the_normalize_rule() {
        let rule = |square: f32| {
            let l = square.sqrt();
            l > vec::MIN_LENGTH && l.is_finite()
        };
        let low = (vec::MIN_LENGTH * vec::MIN_LENGTH).to_bits();
        let edges = (low - 100_000..low + 100_000)
            .chain(f32::MAX.to_bits() - 1000..=f32::INFINITY.to_bits() + 1000)
            .chain([0, 1, (-0.0f32).to_bits(), (-1.0f32).to_bits(), 1.0f32.to_bits(), f32::NAN.to_bits(), u32::MAX]);
        for bits in edges {
            assert_eq!(normalizable(bits), rule(f32::from_bits(bits)), "{:e}", f32::from_bits(bits));
        }
    }

    #[test]
    fn nlerp_without_a_length_is_identity() {
        let q = Quat::from_axis_angle(V3::Y, 1.0);
        let degenerate = [
            (Quat { x: 0.0, y: 0.0, z: 0.0, w: 0.0 }, Quat { x: 0.0, y: 0.0, z: 0.0, w: 0.0 }, 0.5),
            (Quat { x: 1e-20, y: 0.0, z: 0.0, w: 0.0 }, Quat { x: 1e-20, y: 0.0, z: 0.0, w: 0.0 }, 0.5),
            (Quat { x: 3e38, y: 3e38, z: 0.0, w: 0.0 }, Quat { x: 3e38, y: 3e38, z: 0.0, w: 0.0 }, 0.5),
            (Quat { x: f32::INFINITY, y: 0.0, z: 0.0, w: 0.0 }, q, 0.5),
            (Quat { x: f32::NAN, y: 0.0, z: 0.0, w: 1.0 }, q, 0.5),
            (q, q, f32::NAN),
        ];
        for (a, b, t) in degenerate {
            assert_eq!(a.nlerp(b, t), Quat::IDENTITY, "{a:?} {b:?} {t}");
            assert_eq!(a.nlerp_portable(b, t), Quat::IDENTITY, "{a:?} {b:?} {t}");
        }
    }

    #[test]
    fn rotation_arc_without_a_direction_is_identity() {
        for a in [
            V3::ZERO,
            V3::new(vec::MIN_LENGTH, 0.0, 0.0),
            V3::new(1e-20, 0.0, 0.0),
            V3::new(f32::NAN, 1.0, 0.0),
            V3::new(f32::INFINITY, 1.0, 0.0),
            V3::new(f32::MAX, 0.0, 0.0),
        ] {
            assert_eq!(Quat::from_rotation_arc(a, V3::Y), Quat::IDENTITY);
            assert_eq!(Quat::from_rotation_arc(V3::Y, a), Quat::IDENTITY);
            assert_eq!(Quat::from_rotation_arc(a, -a), Quat::IDENTITY);
        }
    }

    #[test]
    fn rotation_arc_exact_opposition_preserves_axis_and_signed_zeros() {
        for (from, expected) in [
            (V3::new(1.0, 0.0, -0.0), [-0.0, 0.0, -1.0, 0.0]),
            (V3::Y, [0.0, -0.0, 1.0, 0.0]),
            (V3::new(0.0, -0.0, -1.0), [0.0, 1.0, -0.0, 0.0]),
        ] {
            // Keep both lengths above MIN_LENGTH even at the smallest ratio.
            for magnitude in [2e-5, 1.0, 1e18] {
                for scale in [0.0625, 1.0, 16.0] {
                    let from = from * magnitude;
                    let q = Quat::from_rotation_arc(from, -from * scale);
                    assert_eq!([q.x, q.y, q.z, q.w].map(f32::to_bits), expected.map(f32::to_bits));
                }
            }
        }
    }

    #[test]
    fn rotation_arc_keeps_the_axis_when_cross_product_squares_underflow() {
        for y in [-1e-30, 1e-30] {
            let from = V3::new(2e-6, 0.0, 0.0);
            let to = V3::new(-2e-6, y, 0.0);
            let q = Quat::from_rotation_arc(from, to);
            assert_eq!(q.x, 0.0);
            assert_eq!(q.y, 0.0);
            assert_eq!(q.z, y.signum());
            assert!(q.w > 0.0 && q.w < 1e-20);
            check_rotation_arc(from, to);
        }
    }

    fn check_quaternion_product(a: Quat, b: Quat) {
        let [x, y, z, w] = [a.x, a.y, a.z, a.w].map(f64::from);
        let [i, j, k, v] = [b.x, b.y, b.z, b.w].map(f64::from);
        let terms = [
            [w * i, x * v, y * k, -z * j],
            [w * j, -x * k, y * v, z * i],
            [w * k, x * j, -y * i, z * v],
            [w * v, -x * i, -y * j, -z * k],
        ];
        let result = a * b;
        let u = 1.0 / (1u64 << 24) as f64;
        let gamma3 = 3.0 * u / (1.0 - 3.0 * u);
        for (actual, terms) in [result.x, result.y, result.z, result.w].map(f64::from).into_iter().zip(terms) {
            let expected = terms.iter().sum::<f64>();
            let magnitude = terms.iter().map(|v| v.abs()).sum::<f64>();
            // Three rounding stages along each path. Allow absolute underflow error
            // for subnormal products/sums and the oracle's own f64 summation error.
            let bound = (gamma3 + 4.0 * f64::EPSILON) * magnitude + 8.0 * f64::from(f32::from_bits(1));
            assert!((actual - expected).abs() <= bound, "{a:?} * {b:?}: {actual} != {expected}, bound={bound}");
        }
    }

    #[test]
    fn quaternion_product_obeys_rounding_error_bound() {
        let mut seed = 0xc873_fa29u32;
        let mut random = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0
        };
        for _ in 0..50_000 {
            let a = Quat { x: random(), y: random(), z: random(), w: random() }.normalize();
            let b = Quat { x: random(), y: random(), z: random(), w: random() }.normalize();
            check_quaternion_product(a, b);
            check_quaternion_product(a, a.conjugate());
            check_quaternion_product(a, Quat { x: -b.x, y: -b.y, z: -b.z, w: -b.w });
        }
        // General finite products too: underflow, cancellation, mixed scales and
        // large magnitudes whose products remain finite. Relative output error
        // would be misleading at cancellation, so bound absolute product sums.
        for scale_a in [1e-20, 1e-10, 1.0, 1e10, 1e18] {
            for scale_b in [1e-20, 1e-10, 1.0, 1e10, 1e18] {
                for _ in 0..1000 {
                    let a = Quat {
                        x: random() * scale_a,
                        y: random() * scale_a,
                        z: random() * scale_a,
                        w: random() * scale_a,
                    };
                    let b = Quat {
                        x: random() * scale_b,
                        y: random() * scale_b,
                        z: random() * scale_b,
                        w: random() * scale_b,
                    };
                    check_quaternion_product(a, b);
                }
            }
        }
    }

    #[test]
    fn quaternion_product_preserves_hamilton_order_and_identity() {
        let i = Quat { x: 1.0, y: 0.0, z: 0.0, w: 0.0 };
        let j = Quat { x: 0.0, y: 1.0, z: 0.0, w: 0.0 };
        let k = Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 };
        let negative = |q: Quat| Quat { x: -q.x, y: -q.y, z: -q.z, w: -q.w };
        assert_eq!(i * j, k);
        assert_eq!(j * k, i);
        assert_eq!(k * i, j);
        assert_eq!(j * i, negative(k));
        for q in [Quat::IDENTITY, i, j, k, Quat::from_euler(0.7, -0.3, 1.2)] {
            assert_eq!(q * Quat::IDENTITY, q);
            assert_eq!(Quat::IDENTITY * q, q);
            check_quaternion_product(q, q.conjugate());
        }
        for a in [Quat::from_euler(0.7, -0.3, 1.2), Quat::from_euler(-1.1, 0.9, -0.4)] {
            for b in [i, j, k, Quat::from_euler(0.2, -1.7, 0.4)] {
                for v in [V3::X, V3::Y, V3::Z, V3::new(-0.3, 0.5, -0.7)] {
                    assert!(((a * b).rotate(v) - a.rotate(b.rotate(v))).abs().max_element() < 1e-6);
                }
            }
        }
    }

    #[test]
    fn quaternion_angle_matches_double_precision() {
        let check = |w: f32| {
            let q = Quat { x: ((1.0 - w) * (1.0 + w)).sqrt(), y: 0.0, z: 0.0, w };
            let actual = q.angle();
            let expected = 2.0 * f64::from(w).acos();
            let rounded = expected as f32;
            assert!(actual.to_bits().abs_diff(rounded.to_bits()) <= 1, "w={w}: {actual} != {expected}");
            assert!((f64::from(actual) - expected).abs() < 1.3e-7, "w={w}: {actual} != {expected}");
            assert!((0.0..=std::f32::consts::PI).contains(&actual));
            assert_eq!(actual, Quat { x: -q.x, y: -q.y, z: -q.z, w: -q.w }.angle());
        };
        // Uniform coverage and every f32 within 65,536 ULPs of identity. Test the
        // exponent boundaries too: a uniform angle grid misses most small scalars.
        for i in 0..=100_000 {
            check(i as f32 / 100_000.0);
        }
        for bits in 1.0f32.to_bits() - 65_536..=1.0f32.to_bits() {
            check(f32::from_bits(bits));
        }
        for exponent in 0..=126 {
            let bits = (exponent as u32) << 23;
            for bits in bits.saturating_sub(2)..=bits + 2 {
                check(f32::from_bits(bits));
            }
        }
        // A held-out distribution over the complete f32 encoding, including subnormals.
        let mut seed = 123_456_789u32;
        for _ in 0..100_000 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            check(f32::from_bits(seed % (1.0f32.to_bits() + 1)));
        }
    }

    #[test]
    fn quaternion_angle_preserves_endpoints_and_clamping() {
        assert_eq!(Quat::IDENTITY.angle(), 0.0);
        for w in [0.0, -0.0] {
            assert_eq!(Quat { x: 1.0, y: 0.0, z: 0.0, w }.angle(), std::f32::consts::PI);
        }
        for w in [1.0, -1.0, 1.0f32.next_up(), -1.0f32.next_up(), f32::MAX, f32::INFINITY, f32::NEG_INFINITY, f32::NAN]
        {
            assert_eq!(Quat { w, ..Quat::IDENTITY }.angle().to_bits(), 0.0f32.to_bits());
        }
    }

    #[test]
    fn euler_rotations_match_sequential_fixed_axes() {
        let check = |angles: [f32; 3]| {
            let q = Quat::from_euler(angles[0], angles[1], angles[2]);
            let [x, y, z] = angles.map(f64::from);
            let (sx, cx) = x.sin_cos();
            let (sy, cy) = y.sin_cos();
            let (sz, cz) = z.sin_cos();
            for p in [V3::X, V3::Y, V3::Z, V3::new(0.25, -0.5, 0.75)] {
                let [px, py, pz] = p.to_array().map(f64::from);
                let (py, pz) = (py * cx - pz * sx, py * sx + pz * cx);
                let (px, pz) = (px * cy + pz * sy, -px * sy + pz * cy);
                let expected = [px * cz - py * sz, px * sz + py * cz, pz];
                for (a, e) in q.rotate(p).to_array().into_iter().map(f64::from).zip(expected) {
                    assert!((a - e).abs() < 6e-7, "{angles:?}, {p:?}: {a} != {e}");
                }
            }
            assert!((q.dot(q) - 1.0).abs() < 5e-7, "{angles:?}: {q:?}");
        };
        let half_pi = std::f32::consts::FRAC_PI_2;
        for y in [0.0, -0.0, half_pi.next_down(), half_pi, half_pi.next_up(), -half_pi] {
            for x in [0.0, -0.7, half_pi, std::f32::consts::PI] {
                for z in [0.0, 0.3, -std::f32::consts::PI] {
                    check([x, y, z]);
                }
            }
        }
        let mut seed = 42u32;
        let mut random = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0
        };
        for scale in [1e-6, std::f32::consts::PI, 1e6, f32::MAX] {
            for _ in 0..5000 {
                check([random() * scale, random() * scale, random() * scale]);
            }
        }
        assert_eq!(Quat::from_euler(0.0, 0.0, 0.0), Quat::IDENTITY);
        for angle in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            for angles in [[angle, 0.0, 0.0], [0.0, angle, 0.0], [0.0, 0.0, angle]] {
                let q = Quat::from_euler(angles[0], angles[1], angles[2]);
                assert!([q.x, q.y, q.z, q.w].into_iter().all(f32::is_nan));
            }
        }
    }

    fn matrix_point(m: [[f32; 4]; 4], p: V3) -> V3 {
        V3::new(
            m[0][0] * p.x + m[1][0] * p.y + m[2][0] * p.z + m[3][0],
            m[0][1] * p.x + m[1][1] * p.y + m[2][1] * p.z + m[3][1],
            m[0][2] * p.x + m[1][2] * p.y + m[2][2] * p.z + m[3][2],
        )
    }

    #[test]
    fn rigid_matrix_matches_rotation_and_translation() {
        let t = V3::new(2.0, -3.0, 4.0);
        assert_eq!(
            Rigid::new(Quat::IDENTITY, t).to_cols(),
            [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [2.0, -3.0, 4.0, 1.0]]
        );
        for axis in [V3::X, V3::Y, V3::Z, V3::new(1.0, -2.0, 3.0).normalize()] {
            for angle in [0.0, 1e-6, -0.7, std::f32::consts::FRAC_PI_2, std::f32::consts::PI] {
                let rotation = Quat::from_axis_angle(axis, angle);
                let rigid = Rigid::new(rotation, t);
                let matrix = rigid.to_cols();
                for p in [V3::ZERO, V3::X, V3::Y, V3::Z, V3::new(-1.0, 2.0, -3.0)] {
                    assert!((matrix_point(matrix, p) - rigid.apply(p)).abs().max_element() < 2e-6);
                }
                assert_eq!([matrix[0][3], matrix[1][3], matrix[2][3], matrix[3][3]], [0.0, 0.0, 0.0, 1.0]);
                let negative = Quat { x: -rotation.x, y: -rotation.y, z: -rotation.z, w: -rotation.w };
                assert_eq!(matrix, Rigid::new(negative, t).to_cols());
            }
        }
    }

    // An independent double-precision oracle. Normalize the promoted inputs to remove f32
    // construction error, and retain the API's normalized-lerp convention for small angles.
    fn slerp_reference(a: Quat, b: Quat, t: f32) -> [f64; 4] {
        fn unit(q: Quat) -> [f64; 4] {
            let q = [q.x, q.y, q.z, q.w].map(f64::from);
            let length = q.iter().map(|v| v * v).sum::<f64>().sqrt();
            q.map(|v| v / length)
        }
        let near = a.dot(b).abs() > 0.9995;
        let a = unit(a);
        let mut b = unit(b);
        let mut dot = a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
        if dot < 0.0 {
            dot = -dot;
            b = b.map(|v| -v);
        }
        let t = f64::from(t);
        if near {
            let q = std::array::from_fn::<_, 4, _>(|i| a[i] + (b[i] - a[i]) * t);
            let length = q.iter().map(|v| v * v).sum::<f64>().sqrt();
            q.map(|v| v / length)
        } else {
            let theta = dot.clamp(0.0, 1.0).acos();
            let x = ((1.0 - t) * theta).sin() / theta.sin();
            let y = (t * theta).sin() / theta.sin();
            std::array::from_fn(|i| a[i] * x + b[i] * y)
        }
    }

    fn check_slerp(a: Quat, b: Quat, t: f32) {
        let q = a.slerp(b, t);
        let values = [q.x, q.y, q.z, q.w].map(f64::from);
        for (actual, expected) in values.into_iter().zip(slerp_reference(a, b, t)) {
            assert!((actual - expected).abs() < 1e-6, "{a:?}, {b:?}, t={t}: {actual} != {expected}");
        }
        let norm2 = values.iter().map(|v| v * v).sum::<f64>();
        assert!((norm2 - 1.0).abs() < 1e-6, "{a:?}, {b:?}, t={t}: norm²={norm2}");
    }

    #[test]
    fn slerp_matches_double_precision_across_angles_and_hemispheres() {
        for axis in [V3::X, V3::Y, V3::Z, V3::new(1.0, -2.0, 3.0).normalize()] {
            for angle in 0..=256 {
                let b = Quat::from_axis_angle(axis, std::f32::consts::PI * angle as f32 / 256.0);
                for sign in [-1.0, 1.0] {
                    let b = Quat { x: b.x * sign, y: b.y * sign, z: b.z * sign, w: b.w * sign };
                    for step in 0..=128 {
                        check_slerp(Quat::IDENTITY, b, step as f32 / 128.0);
                    }
                }
            }
        }
        let mut seed = 42u32;
        let mut random = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0
        };
        for _ in 0..20_000 {
            let a = Quat { x: random(), y: random(), z: random(), w: random() }.normalize();
            let b = Quat { x: random(), y: random(), z: random(), w: random() }.normalize();
            check_slerp(a, b, (random() + 1.0) * 0.5);
        }
    }

    #[test]
    fn slerp_threshold_endpoints_and_extrapolation() {
        let threshold = 0.9995f32.to_bits();
        for bits in threshold - 2..=threshold + 2 {
            let w = f32::from_bits(bits);
            let b = Quat { x: (1.0 - w * w).sqrt(), y: 0.0, z: 0.0, w };
            for t in [-2.0, -0.25, 0.0, 0.25, 0.5, 0.75, 1.0, 1.25, 3.0] {
                check_slerp(Quat::IDENTITY, b, t);
            }
        }
        let a = Quat::from_euler(0.7, -0.3, 1.2);
        for b in [a, Quat { x: -a.x, y: -a.y, z: -a.z, w: -a.w }, Quat::from_euler(-1.7, 0.9, -0.4)] {
            for t in [-2.0, -0.25, 0.0, 0.25, 0.5, 0.75, 1.0, 1.25, 3.0] {
                check_slerp(a, b, t);
            }
        }
        let half_turn = Quat { x: 1.0, y: 0.0, z: 0.0, w: 0.0 };
        assert_eq!(Quat::IDENTITY.slerp(half_turn, 0.0), Quat::IDENTITY);
        assert_eq!(Quat::IDENTITY.slerp(half_turn, 1.0), half_turn);
        // A negative zero dot does not select the opposite of the two equally short arcs.
        let b = Quat { x: -1.0, y: -0.0, z: -0.0, w: -0.0 };
        assert_eq!(Quat::IDENTITY.dot(b).to_bits(), (-0.0f32).to_bits());
        assert!(Quat::IDENTITY.slerp(b, 0.25).x < 0.0);
        assert_eq!(a.slerp(a, f32::NAN), Quat::IDENTITY);
        let q = Quat::IDENTITY.slerp(half_turn, f32::NAN);
        assert!([q.x, q.y, q.z, q.w].into_iter().all(f32::is_nan));
    }

    #[test]
    fn rotation_vector_preserves_the_tiny_cutoff_and_half_turn_sign() {
        let cutoff = 1e-7f32;
        let tiny = f32::from_bits(cutoff.to_bits() - 1);
        let mut q = Quat { x: tiny, y: -0.0, z: 0.0, w: -0.0 };
        assert_eq!(q.to_scaled_axis().to_array().map(f32::to_bits), [2.0 * tiny, -0.0, 0.0].map(f32::to_bits));
        q.x = cutoff;
        assert!((q.to_scaled_axis().x - std::f32::consts::PI).abs() < 5e-7);
        assert_eq!(q.to_scaled_axis().y.to_bits(), (-0.0f32).to_bits());

        q.w = -1.0;
        assert_eq!(q.to_scaled_axis().to_array().map(f32::to_bits), [-2.0 * cutoff, 0.0, -0.0].map(f32::to_bits));
    }

    // Quaternion power in f64, independently of SLERP and its small-angle nlerp shortcut.
    fn scale_reference(q: Quat, t: f32) -> [f64; 4] {
        let flip = if q.w < 0.0 { -1.0 } else { 1.0 };
        let v = [q.x, q.y, q.z].map(|v| f64::from(v) * flip);
        let length = v.iter().map(|v| v * v).sum::<f64>().sqrt();
        if length == 0.0 {
            return [0.0, 0.0, 0.0, 1.0];
        }
        let angle = length.atan2(f64::from(q.w).abs()) * f64::from(t);
        let (sin, cos) = angle.sin_cos();
        [v[0] * sin / length, v[1] * sin / length, v[2] * sin / length, cos]
    }

    #[test]
    fn scaling_matches_quaternion_power_across_angles_and_hemispheres() {
        for axis in [V3::X, V3::Y, V3::Z, V3::new(1.0, -2.0, 3.0).normalize()] {
            // Include both sides of SLERP's small-angle threshold and subnormal rotations.
            let angles =
                (0..=256).map(|i| std::f32::consts::PI * i as f32 / 256.0).chain([1e-30, 1e-8, 1e-5, 0.0632, 0.0633]);
            for angle in angles {
                let q = Quat::from_axis_angle(axis, angle);
                for sign in [-1.0, 1.0] {
                    let q = Quat { x: q.x * sign, y: q.y * sign, z: q.z * sign, w: q.w * sign };
                    for i in 0..=128 {
                        let t = i as f32 / 128.0;
                        let actual = q.scale(t);
                        for (actual, expected) in [actual.x, actual.y, actual.z, actual.w]
                            .map(f64::from)
                            .into_iter()
                            .zip(scale_reference(q, t))
                        {
                            assert!((actual - expected).abs() < 1e-6, "{q:?}, {t}: {actual} != {expected}");
                        }
                        assert!((actual.dot(actual) - 1.0).abs() < 1e-6);
                    }
                }
            }
        }
    }

    #[test]
    fn scaling_extrapolates_tiny_rotations_without_the_nlerp_shortcut() {
        let axis = V3::new(1.0, -2.0, 3.0).normalize();
        for angle in [1e-8, 1e-5, 0.001, 0.05, 0.7, 2.8] {
            let q = Quat::from_axis_angle(axis, angle);
            for t in [-3.0, -0.25, 1.25, 3.0, 10_000.0] {
                let actual = q.scale(t);
                // Beyond |t| = 2, preserve the full angle-scaling path exactly, however far
                // outside the interval on which the polynomial is bounded; within it, the power
                // series and the coaxial step q^(1+s) = q·q^s. Nlerp would take a different arc.
                if t.abs() > 2.0 {
                    assert_eq!(actual, Quat::from_scaled_axis(q.to_scaled_axis() * t));
                }
                if angle <= 0.001 || t < 10_000.0 {
                    for (actual, expected) in
                        [actual.x, actual.y, actual.z, actual.w].map(f64::from).into_iter().zip(scale_reference(q, t))
                    {
                        assert!((actual - expected).abs() < 2e-6, "{q:?}, {t}: {actual} != {expected}");
                    }
                }
            }
        }
    }

    #[test]
    fn normalising_nothing_is_defined() {
        // A quaternion of no length (or none finite) has no rotation: the identity, never NaN.
        let zero = Quat { x: 0.0, y: 0.0, z: 0.0, w: 0.0 };
        assert_eq!(zero.normalize(), Quat::IDENTITY);
        assert_eq!(Quat { x: f32::NAN, ..Quat::IDENTITY }.normalize(), Quat::IDENTITY);
        let q = Quat { x: 0.0, y: 0.0, z: 2.0, w: 0.0 }.normalize();
        assert_eq!(q, Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 });
        // A vector names what it falls back to.
        assert_eq!(V3::ZERO.normalize(), V3::ZERO);
        assert_eq!(V3::ZERO.normalize_or(V3::Y), V3::Y);
        assert_eq!(V3::new(0.0, 3.0, 0.0).normalize_or(V3::X), V3::Y);
    }
}
