//! Arithmetic alternatives for the quaternion logarithm arena.
use integra_model::{Quat, V3};

use super::previous;

// First square whose rounded f32 root reaches the old 1e-7 cutoff.
const MIN_SQUARE: f32 = f32::from_bits(0x2834_24dc);

#[inline]
fn from_scale(q: Quat, kernel: impl FnOnce(f64, f64) -> f64) -> V3 {
    let v = V3::new(q.x, q.y, q.z);
    let square = v.dot(v);
    let sign = if q.w < 0.0 { -1.0 } else { 1.0 };
    if square < MIN_SQUARE {
        return v * (sign * 2.0);
    }
    let w = q.w.abs();
    if !square.is_finite() || !w.is_finite() {
        return previous(q);
    }
    v * (sign * kernel(f64::from(square), f64::from(w)) as f32)
}

// Chebyshev interpolant of (2 atan(sqrt(x))/sqrt(x) - 2)/x on [0,1].
#[inline]
fn atan_scale(x: f64) -> f64 {
    let x2 = x * x;
    let x4 = x2 * x2;
    let a = -0.666_666_634_66 + 0.399_994_786_6 * x;
    let b = -0.285_571_374_96 + 0.220_675_282_31 * x;
    let c = -0.173_137_608_62 + 0.125_003_388_95 * x;
    let d = -0.071_743_078_032 + 0.027_015_542_899 * x;
    2.0 + x * ((a + x2 * b) + x4 * ((c + x2 * d) - 0.004_773_994_645_3 * x4))
}

#[inline]
pub fn ratio(q: Quat) -> V3 {
    from_scale(q, |square, w| {
        if square <= w * w {
            let inv = 1.0 / w;
            atan_scale((square * inv) * inv) * inv
        } else {
            let inv = 1.0 / square.sqrt();
            let r = w * inv;
            (std::f64::consts::PI - r * atan_scale(r * r)) * inv
        }
    })
}

// Chebyshev interpolant of (2 acos(1-x)/sqrt(x*(2-x)) - 2)/x on [0,1].
#[inline]
fn acos_scale(x: f64) -> f64 {
    let x2 = x * x;
    let x4 = x2 * x2;
    let a = 0.666_666_656_74 + 0.266_668_646_64 * x;
    let b = 0.114_221_175_83 + 0.051_600_756_433 * x;
    let c = 0.018_029_585_107 + 0.028_550_292_757 * x;
    let d = -0.032_597_987_638 + 0.049_183_701_527 * x;
    let e = -0.031_494_153_471 + 0.010_763_960_393 * x;
    2.0 + x * ((a + x2 * b) + x4 * ((c + x2 * d) + x4 * e))
}

#[inline]
pub fn norm(q: Quat) -> V3 {
    from_scale(q, |square, w| {
        let inv = (square + w * w).sqrt().recip();
        inv * acos_scale(1.0 - w * inv)
    })
}

#[inline]
pub fn near_unit(q: Quat) -> V3 {
    from_scale(q, |square, w| {
        let square = square + w * w;
        let inv = if (square - 1.0).abs() < 1.0 / 8192.0 { 1.5 - 0.5 * square } else { square.sqrt().recip() };
        inv * acos_scale(1.0 - w * inv)
    })
}

#[inline]
pub fn near_unit_f32(q: Quat) -> V3 {
    let v = V3::new(q.x, q.y, q.z);
    let square = v.dot(v);
    let sign = if q.w < 0.0 { -1.0 } else { 1.0 };
    if square < MIN_SQUARE {
        return v * (sign * 2.0);
    }
    let w = q.w.abs();
    let square_norm = square + w * w;
    if (square_norm - 1.0).abs() < 1.0 / 8192.0 {
        let inv = 1.5 - 0.5 * square_norm;
        let x = f64::from(1.0 - w * inv);
        v * ((sign * inv) * acos_scale(x) as f32)
    } else {
        norm(q)
    }
}

#[inline]
pub fn sophus(q: Quat) -> V3 {
    from_scale(q, |square, w| {
        if square < w * w * (1.0 / 65_536.0) {
            let inv = w.recip();
            let t = (square * inv) * inv;
            (2.0 - t * (2.0 / 3.0)) * inv
        } else {
            let s = (square as f32).sqrt();
            f64::from(2.0 * s.atan2(w as f32) / s)
        }
    })
}

#[inline]
fn with_tiny_shortcut(q: Quat, inverse_length: impl FnOnce(f64) -> f64) -> V3 {
    let v = V3::new(q.x, q.y, q.z);
    let w = q.w.abs();
    let square = v.dot(v);
    let sign = if q.w < 0.0 { -1.0 } else { 1.0 };
    if square < MIN_SQUARE || (w == 1.0 && square <= 1.0 / 16_777_216.0) {
        return v * (sign * 2.0);
    }
    let w = f64::from(w);
    let square = f64::from(square) + w * w;
    if !square.is_finite() {
        return previous(q);
    }
    let inv = inverse_length(square);
    v * (sign * (inv * acos_scale(1.0 - w * inv)) as f32)
}

#[inline]
pub fn tiny_shortcut(q: Quat) -> V3 {
    with_tiny_shortcut(
        q,
        |square| {
            if (square - 1.0).abs() < 1.0 / 8192.0 { 1.5 - 0.5 * square } else { square.sqrt().recip() }
        },
    )
}

#[inline]
pub fn quadratic_norm(q: Quat) -> V3 {
    with_tiny_shortcut(q, |square| {
        let d = square - 1.0;
        if d.abs() < 1.0 / 256.0 { 1.0 + d * (-0.5 + 0.375 * d) } else { square.sqrt().recip() }
    })
}

#[inline]
pub fn integer_cutoff(q: Quat) -> V3 {
    let v = V3::new(q.x, q.y, q.z);
    let w = q.w.abs();
    let square = v.dot(v);
    let square_bits = square.to_bits();
    let sign = ((q.w < 0.0) as u32) << 31;
    let scale = if square_bits < MIN_SQUARE.to_bits()
        || (w.to_bits() == 1.0f32.to_bits() && square_bits <= (1.0f32 / 16_777_216.0).to_bits())
    {
        2.0
    } else {
        let w = f64::from(w);
        let norm = f64::from(square) + w * w;
        if norm < f64::INFINITY {
            let inv = if (norm - 1.0).abs() < 1.0 / 8192.0 { 1.5 - 0.5 * norm } else { norm.sqrt().recip() };
            (inv * acos_scale(1.0 - w * inv)) as f32
        } else {
            return previous(q);
        }
    };
    v * f32::from_bits(scale.to_bits() ^ sign)
}

/// Production with the hemisphere applied as a sign bit on the scale (sub-creek-h2bw).
#[inline]
pub fn sign_bit(q: Quat) -> V3 {
    let v = V3::new(q.x, q.y, q.z);
    let square = v.dot(v);
    let w = q.w.abs();
    let negative = u32::from(q.w < 0.0) << 31;
    let signed = |scale: f32| f32::from_bits(scale.to_bits() ^ negative);
    if square < MIN_SQUARE || (w == 1.0 && square <= 1.0 / 16_777_216.0) {
        return v * signed(2.0);
    }
    let norm_square = f64::from(square) + f64::from(w) * f64::from(w);
    if !norm_square.is_finite() {
        let s = square.sqrt();
        return v * signed(2.0 * s.atan2(w) / s);
    }
    let inv = if (norm_square - 1.0).abs() < 1.0 / 8192.0 { 1.5 - 0.5 * norm_square } else { norm_square.sqrt().recip() };
    v * signed((inv * acos_scale(1.0 - f64::from(w) * inv)) as f32)
}

/// Production with the tiny result chosen by a branch on the hemisphere.
#[inline]
pub fn sign_branch(q: Quat) -> V3 {
    let v = V3::new(q.x, q.y, q.z);
    let square = v.dot(v);
    let w = q.w.abs();
    if square < MIN_SQUARE || (w == 1.0 && square <= 1.0 / 16_777_216.0) {
        return if q.w < 0.0 { v * -2.0 } else { v * 2.0 };
    }
    let sign = if q.w < 0.0 { -1.0 } else { 1.0 };
    let norm_square = f64::from(square) + f64::from(w) * f64::from(w);
    if !norm_square.is_finite() {
        let s = square.sqrt();
        return v * (sign * (2.0 * s.atan2(w) / s));
    }
    let inv = if (norm_square - 1.0).abs() < 1.0 / 8192.0 { 1.5 - 0.5 * norm_square } else { norm_square.sqrt().recip() };
    v * (sign * (inv * acos_scale(1.0 - f64::from(w) * inv)) as f32)
}

/// Production with the tiny test on the unit scalar first: exact identities skip the square.
#[inline]
pub fn unit_first(q: Quat) -> V3 {
    let v = V3::new(q.x, q.y, q.z);
    let w = q.w.abs();
    let negative = u32::from(q.w < 0.0) << 31;
    let signed = |scale: f32| f32::from_bits(scale.to_bits() ^ negative);
    let square = v.dot(v);
    if (w == 1.0 && square <= 1.0 / 16_777_216.0) || square < MIN_SQUARE {
        return v * signed(2.0);
    }
    let norm_square = f64::from(square) + f64::from(w) * f64::from(w);
    if !norm_square.is_finite() {
        let s = square.sqrt();
        return v * signed(2.0 * s.atan2(w) / s);
    }
    let inv = if (norm_square - 1.0).abs() < 1.0 / 8192.0 { 1.5 - 0.5 * norm_square } else { norm_square.sqrt().recip() };
    v * signed((inv * acos_scale(1.0 - f64::from(w) * inv)) as f32)
}

/// `sign_branch` in SSE lanes: one load, a packed square and a packed scale.
#[cfg(target_arch = "x86_64")]
#[inline]
pub fn packed(q: Quat) -> V3 {
    use std::arch::x86_64::*;
    // SAFETY: SSE2 is baseline on x86_64.
    unsafe {
        let p = _mm_setr_ps(q.x, q.y, q.z, q.w);
        let sq = _mm_mul_ps(p, p);
        let square = _mm_cvtss_f32(_mm_add_ss(_mm_add_ss(sq, _mm_shuffle_ps::<0x55>(sq, sq)), _mm_movehl_ps(sq, sq)));
        let w = q.w.abs();
        let scale = if square < MIN_SQUARE || (w == 1.0 && square <= 1.0 / 16_777_216.0) {
            if q.w < 0.0 { -2.0 } else { 2.0 }
        } else {
            let sign = if q.w < 0.0 { -1.0 } else { 1.0 };
            let norm_square = f64::from(square) + f64::from(w) * f64::from(w);
            if !norm_square.is_finite() {
                let s = square.sqrt();
                sign * (2.0 * s.atan2(w) / s)
            } else {
                let inv = if (norm_square - 1.0).abs() < 1.0 / 8192.0 {
                    1.5 - 0.5 * norm_square
                } else {
                    norm_square.sqrt().recip()
                };
                sign * (inv * acos_scale(1.0 - f64::from(w) * inv)) as f32
            }
        };
        let out = _mm_mul_ps(p, _mm_set1_ps(scale));
        let mut lanes = [0.0f32; 4];
        _mm_storeu_ps(lanes.as_mut_ptr(), out);
        V3::new(lanes[0], lanes[1], lanes[2])
    }
}

/// The hemisphere applied to the vector first, as Bevy's checked adapter does with `-q`.
#[inline]
pub fn flip_first(q: Quat) -> V3 {
    let v = if q.w < 0.0 { V3::new(-q.x, -q.y, -q.z) } else { V3::new(q.x, q.y, q.z) };
    let square = v.dot(v);
    let w = q.w.abs();
    if square < MIN_SQUARE || (w == 1.0 && square <= 1.0 / 16_777_216.0) {
        return v * 2.0;
    }
    let norm_square = f64::from(square) + f64::from(w) * f64::from(w);
    if !norm_square.is_finite() {
        let s = square.sqrt();
        return v * (2.0 * s.atan2(w) / s);
    }
    let inv = if (norm_square - 1.0).abs() < 1.0 / 8192.0 { 1.5 - 0.5 * norm_square } else { norm_square.sqrt().recip() };
    v * (inv * acos_scale(1.0 - f64::from(w) * inv)) as f32
}

/// Bevy-checked's shape in SSE lanes: flip the packed quaternion into the w ≥ 0 hemisphere,
/// square it packed, and double the tiny vector with one packed add.
#[cfg(target_arch = "x86_64")]
#[inline]
pub fn packed_flip(q: Quat) -> V3 {
    use std::arch::x86_64::*;
    // SAFETY: SSE2 is baseline on x86_64.
    unsafe {
        let mut p = _mm_setr_ps(q.x, q.y, q.z, q.w);
        if q.w < 0.0 {
            p = _mm_xor_ps(p, _mm_set1_ps(-0.0));
        }
        let sq = _mm_mul_ps(p, p);
        let square = _mm_cvtss_f32(_mm_add_ss(_mm_add_ss(sq, _mm_shuffle_ps::<0x55>(sq, sq)), _mm_movehl_ps(sq, sq)));
        let w = q.w.abs();
        let out = if square < MIN_SQUARE || (w == 1.0 && square <= 1.0 / 16_777_216.0) {
            _mm_add_ps(p, p)
        } else {
            let norm_square = f64::from(square) + f64::from(w) * f64::from(w);
            let scale = if !norm_square.is_finite() {
                let s = square.sqrt();
                2.0 * s.atan2(w) / s
            } else {
                let inv = if (norm_square - 1.0).abs() < 1.0 / 8192.0 {
                    1.5 - 0.5 * norm_square
                } else {
                    norm_square.sqrt().recip()
                };
                (inv * acos_scale(1.0 - f64::from(w) * inv)) as f32
            };
            _mm_mul_ps(p, _mm_set1_ps(scale))
        };
        let mut lanes = [0.0f32; 4];
        _mm_storeu_ps(lanes.as_mut_ptr(), out);
        V3::new(lanes[0], lanes[1], lanes[2])
    }
}

/// `Quat::to_scaled_axis` as walrus-dphs left it, for the baseline column.
#[inline]
pub fn walrus_dphs(q: Quat) -> V3 {
    let v = V3::new(q.x, q.y, q.z);
    let square = v.dot(v);
    let w = q.w.abs();
    let sign = if q.w < 0.0 { -1.0 } else { 1.0 };
    if square < MIN_SQUARE || (w == 1.0 && square <= 1.0 / 16_777_216.0) {
        return v * (sign * 2.0);
    }
    let norm_square = f64::from(square) + f64::from(w) * f64::from(w);
    if !norm_square.is_finite() {
        let s = square.sqrt();
        return v * (sign * (2.0 * s.atan2(w) / s));
    }
    let inv = if (norm_square - 1.0).abs() < 1.0 / 8192.0 { 1.5 - 0.5 * norm_square } else { norm_square.sqrt().recip() };
    v * (sign * (inv * acos_scale(1.0 - f64::from(w) * inv)) as f32)
}

#[cold]
#[inline(never)]
fn doubled_negated(v: V3) -> V3 {
    v * -2.0
}

/// Production with the lower-hemisphere tiny result out of line: the upper-hemisphere tiny
/// path is a predicted branch and one doubling, with no select of the factor.
#[inline]
pub fn cold_negative(q: Quat) -> V3 {
    let v = V3::new(q.x, q.y, q.z);
    let square = v.dot(v);
    let w = q.w.abs();
    if square < MIN_SQUARE || (w == 1.0 && square <= 1.0 / 16_777_216.0) {
        if q.w < 0.0 {
            return doubled_negated(v);
        }
        return v + v;
    }
    let sign = if q.w < 0.0 { -1.0 } else { 1.0 };
    let norm_square = f64::from(square) + f64::from(w) * f64::from(w);
    if !norm_square.is_finite() {
        let s = square.sqrt();
        return v * (sign * (2.0 * s.atan2(w) / s));
    }
    let inv = if (norm_square - 1.0).abs() < 1.0 / 8192.0 { 1.5 - 0.5 * norm_square } else { norm_square.sqrt().recip() };
    v * (sign * (inv * acos_scale(1.0 - f64::from(w) * inv)) as f32)
}

/// Production specialized per hemisphere: one predicted branch on the scalar's sign selects a
/// copy of the kernel with the sign folded into its constants, so no path selects a factor.
#[inline]
pub fn hemisphere_split(q: Quat) -> V3 {
    #[inline(always)]
    fn body<const NEGATIVE: bool>(v: V3, w: f32) -> V3 {
        let sign = if NEGATIVE { -1.0 } else { 1.0 };
        let square = v.dot(v);
        if square < MIN_SQUARE || (w == 1.0 && square <= 1.0 / 16_777_216.0) {
            return v * (sign * 2.0);
        }
        let norm_square = f64::from(square) + f64::from(w) * f64::from(w);
        if !norm_square.is_finite() {
            let s = square.sqrt();
            return v * (sign * (2.0 * s.atan2(w) / s));
        }
        let inv = if (norm_square - 1.0).abs() < 1.0 / 8192.0 { 1.5 - 0.5 * norm_square } else { norm_square.sqrt().recip() };
        v * (sign * (inv * acos_scale(1.0 - f64::from(w) * inv)) as f32)
    }
    let v = V3::new(q.x, q.y, q.z);
    if q.w < 0.0 { body::<true>(v, -q.w) } else { body::<false>(v, q.w.abs()) }
}

/// Production with the tiny path's hemisphere factor built from the comparison's bit, so
/// neither target can lower it to a branch (V8 mispredicts a branch on random hemispheres).
#[inline]
pub fn tiny_xor(q: Quat) -> V3 {
    let v = V3::new(q.x, q.y, q.z);
    let square = v.dot(v);
    let w = q.w.abs();
    if square < MIN_SQUARE || (w == 1.0 && square <= 1.0 / 16_777_216.0) {
        return v * f32::from_bits(2.0f32.to_bits() ^ (u32::from(q.w < 0.0) << 31));
    }
    let sign = if q.w < 0.0 { -1.0 } else { 1.0 };
    let norm_square = f64::from(square) + f64::from(w) * f64::from(w);
    if !norm_square.is_finite() {
        let s = square.sqrt();
        return v * (sign * (2.0 * s.atan2(w) / s));
    }
    let inv = if (norm_square - 1.0).abs() < 1.0 / 8192.0 { 1.5 - 0.5 * norm_square } else { norm_square.sqrt().recip() };
    v * (sign * (inv * acos_scale(1.0 - f64::from(w) * inv)) as f32)
}

/// Production with the two tiny tests combined without short-circuiting, so the tiny path is
/// one branch: in a batch mixing both tiny cases the first test alone is unpredictable.
#[inline]
pub fn tiny_or(q: Quat) -> V3 {
    let v = V3::new(q.x, q.y, q.z);
    let square = v.dot(v);
    let w = q.w.abs();
    if (square < MIN_SQUARE) | ((w == 1.0) & (square <= 1.0 / 16_777_216.0)) {
        return if q.w < 0.0 { v * -2.0 } else { v * 2.0 };
    }
    let sign = if q.w < 0.0 { -1.0 } else { 1.0 };
    let norm_square = f64::from(square) + f64::from(w) * f64::from(w);
    if !norm_square.is_finite() {
        let s = square.sqrt();
        return v * (sign * (2.0 * s.atan2(w) / s));
    }
    let inv = if (norm_square - 1.0).abs() < 1.0 / 8192.0 { 1.5 - 0.5 * norm_square } else { norm_square.sqrt().recip() };
    v * (sign * (inv * acos_scale(1.0 - f64::from(w) * inv)) as f32)
}

/// Production with the tiny path returning one product with a selected factor.
#[inline]
pub fn tiny_factor(q: Quat) -> V3 {
    let v = V3::new(q.x, q.y, q.z);
    let square = v.dot(v);
    let w = q.w.abs();
    if square < MIN_SQUARE || (w == 1.0 && square <= 1.0 / 16_777_216.0) {
        return v * if q.w < 0.0 { -2.0 } else { 2.0 };
    }
    let sign = if q.w < 0.0 { -1.0 } else { 1.0 };
    let norm_square = f64::from(square) + f64::from(w) * f64::from(w);
    if !norm_square.is_finite() {
        let s = square.sqrt();
        return v * (sign * (2.0 * s.atan2(w) / s));
    }
    let inv = if (norm_square - 1.0).abs() < 1.0 / 8192.0 { 1.5 - 0.5 * norm_square } else { norm_square.sqrt().recip() };
    v * (sign * (inv * acos_scale(1.0 - f64::from(w) * inv)) as f32)
}

/// `sign_branch` with the quaternion in one SSE register (sub-phone-xvnq): the square from
/// packed products in production's order, (x² + y²) + z², and the factor, ±2 or the signed
/// scale, applied as one packed product read back lane by lane (no stack array).
#[cfg(target_arch = "x86_64")]
#[inline]
pub fn lanes(q: Quat) -> V3 {
    use std::arch::x86_64::*;
    // SAFETY: SSE2 is baseline on x86_64.
    unsafe {
        let p = _mm_setr_ps(q.x, q.y, q.z, q.w);
        let sq = _mm_mul_ps(p, p);
        let square = _mm_cvtss_f32(_mm_add_ss(_mm_add_ss(sq, _mm_shuffle_ps::<0x55>(sq, sq)), _mm_movehl_ps(sq, sq)));
        let w = q.w.abs();
        let factor = if square < MIN_SQUARE || (w == 1.0 && square <= 1.0 / 16_777_216.0) {
            if q.w < 0.0 { -2.0 } else { 2.0 }
        } else {
            let sign = if q.w < 0.0 { -1.0 } else { 1.0 };
            let norm_square = f64::from(square) + f64::from(w) * f64::from(w);
            if !norm_square.is_finite() {
                let s = square.sqrt();
                sign * (2.0 * s.atan2(w) / s)
            } else {
                let inv =
                    if (norm_square - 1.0).abs() < 1.0 / 8192.0 { 1.5 - 0.5 * norm_square } else { norm_square.sqrt().recip() };
                sign * (inv * acos_scale(1.0 - f64::from(w) * inv)) as f32
            }
        };
        let out = _mm_mul_ps(p, _mm_set1_ps(factor));
        V3::new(_mm_cvtss_f32(out), _mm_cvtss_f32(_mm_shuffle_ps::<0x55>(out, out)), _mm_cvtss_f32(_mm_movehl_ps(out, out)))
    }
}

/// `lanes` with the tiny result returned early, the hemisphere by a branch as checked Bevy has it.
#[cfg(target_arch = "x86_64")]
#[inline]
pub fn lanes_early(q: Quat) -> V3 {
    use std::arch::x86_64::*;
    // SAFETY: SSE2 is baseline on x86_64.
    unsafe {
        let p = _mm_setr_ps(q.x, q.y, q.z, q.w);
        let sq = _mm_mul_ps(p, p);
        let square = _mm_cvtss_f32(_mm_add_ss(_mm_add_ss(sq, _mm_shuffle_ps::<0x55>(sq, sq)), _mm_movehl_ps(sq, sq)));
        let w = q.w.abs();
        let read = |v: __m128| V3::new(_mm_cvtss_f32(v), _mm_cvtss_f32(_mm_shuffle_ps::<0x55>(v, v)), _mm_cvtss_f32(_mm_movehl_ps(v, v)));
        if square < MIN_SQUARE || (w == 1.0 && square <= 1.0 / 16_777_216.0) {
            let p = if q.w < 0.0 { _mm_xor_ps(p, _mm_set1_ps(-0.0)) } else { p };
            return read(_mm_add_ps(p, p));
        }
        sign_branch(q)
    }
}

/// `lanes` with `lanes_early`'s tiny path (sub-phone-xvnq): the tiny result returned at once as
/// the packed vector doubled, negated first by a branch on the hemisphere; every other path
/// `lanes`'s packed factor. The same products: (−v) + (−v) and v + v round as v·(∓2).
#[cfg(target_arch = "x86_64")]
#[inline]
pub fn lanes_both(q: Quat) -> V3 {
    use std::arch::x86_64::*;
    // SAFETY: SSE2 is baseline on x86_64.
    unsafe {
        let p = _mm_setr_ps(q.x, q.y, q.z, q.w);
        let read = |v: __m128| V3::new(_mm_cvtss_f32(v), _mm_cvtss_f32(_mm_shuffle_ps::<0x55>(v, v)), _mm_cvtss_f32(_mm_movehl_ps(v, v)));
        let sq = _mm_mul_ps(p, p);
        let square = _mm_cvtss_f32(_mm_add_ss(_mm_add_ss(sq, _mm_shuffle_ps::<0x55>(sq, sq)), _mm_movehl_ps(sq, sq)));
        let w = q.w.abs();
        if square < MIN_SQUARE || (w == 1.0 && square <= 1.0 / 16_777_216.0) {
            let p = if q.w < 0.0 { _mm_xor_ps(p, _mm_set1_ps(-0.0)) } else { p };
            return read(_mm_add_ps(p, p));
        }
        let sign = if q.w < 0.0 { -1.0 } else { 1.0 };
        let norm_square = f64::from(square) + f64::from(w) * f64::from(w);
        let factor = if !norm_square.is_finite() {
            let s = square.sqrt();
            sign * (2.0 * s.atan2(w) / s)
        } else {
            let inv = if (norm_square - 1.0).abs() < 1.0 / 8192.0 { 1.5 - 0.5 * norm_square } else { norm_square.sqrt().recip() };
            sign * (inv * acos_scale(1.0 - f64::from(w) * inv)) as f32
        };
        read(_mm_mul_ps(p, _mm_set1_ps(factor)))
    }
}

/// `lanes_both` with the hemisphere's sign folded into the reciprocal norm (sub-phone-xvnq): ±inv
/// is ready long before the polynomial, so the sign leaves the critical path (as a select on the
/// final f32 it sat after the polynomial). (−inv)·p rounds as −(inv·p), so the bits are the same.
#[cfg(target_arch = "x86_64")]
#[inline]
pub fn lanes_signed(q: Quat) -> V3 {
    use std::arch::x86_64::*;
    // SAFETY: SSE2 is baseline on x86_64.
    unsafe {
        let p = _mm_setr_ps(q.x, q.y, q.z, q.w);
        let read = |v: __m128| V3::new(_mm_cvtss_f32(v), _mm_cvtss_f32(_mm_shuffle_ps::<0x55>(v, v)), _mm_cvtss_f32(_mm_movehl_ps(v, v)));
        let sq = _mm_mul_ps(p, p);
        let square = _mm_cvtss_f32(_mm_add_ss(_mm_add_ss(sq, _mm_shuffle_ps::<0x55>(sq, sq)), _mm_movehl_ps(sq, sq)));
        let w = q.w.abs();
        if square < MIN_SQUARE || (w == 1.0 && square <= 1.0 / 16_777_216.0) {
            let p = if q.w < 0.0 { _mm_xor_ps(p, _mm_set1_ps(-0.0)) } else { p };
            return read(_mm_add_ps(p, p));
        }
        let norm_square = f64::from(square) + f64::from(w) * f64::from(w);
        let factor = if !norm_square.is_finite() {
            let s = square.sqrt();
            let sign = if q.w < 0.0 { -1.0 } else { 1.0 };
            sign * (2.0 * s.atan2(w) / s)
        } else {
            let inv = if (norm_square - 1.0).abs() < 1.0 / 8192.0 { 1.5 - 0.5 * norm_square } else { norm_square.sqrt().recip() };
            let signed = if q.w < 0.0 { -inv } else { inv };
            (signed * acos_scale(1.0 - f64::from(w) * inv)) as f32
        };
        read(_mm_mul_ps(p, _mm_set1_ps(factor)))
    }
}
