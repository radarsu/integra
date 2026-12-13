//! Fixtures, kernels and checks shared by the native and SIMD128 octahedral arenas.
//!
//! Sources: Meyer et al., "On Floating-Point Normal Vectors", EGSR 2010; Cigolle et al., "A
//! Survey of Efficient Representations for Independent Unit Vectors", JCGT 3(2), 2014,
//! <https://jcgt.org/published/0003/02/01/>; Narkowicz, "Octahedron normal vector encoding",
//! 2014 (Bevy's `octahedral_encode_signed`); Stubbe's branch-free fold with `t = max(-z, 0)`
//! (2017; integra's, Bevy's and three.js's decode); meshoptimizer `meshopt_encodeFilterOct`.

use std::hint::black_box;

use integra_math::random::Rng;
use integra_math::vec as math;

pub type V3 = [f32; 3];
pub type V2 = [f32; 2];
pub const MAX: usize = 4096;
pub type EncodeRunner = fn(&[V3], &mut [V2], usize);
pub type DecodeRunner = fn(&[V2], &mut [V3], usize);

/// Directions to encode. `sphere`: unit vectors, uniform (half of them folded). `upper`: the
/// upper half only (`z ≥ 0`: no fold, as an impostor's hemi-octahedral grid). `scaled`: any
/// direction at lengths 2⁻⁶⁰..2⁶⁰ (the contract takes any length). `edges`: axes, seams, signed
/// zeros, zero and non-finite vectors (the fallback), and lengths whose L1 norm overflows.
pub const ENCODE_CASES: [&str; 4] = ["sphere", "upper", "scaled", "edges"];
/// Points to decode. `square`: uniform over `[-1, 1]²` (half folded). `snorm16`: the values
/// a stored snorm16 normal decodes from. `edges`: corners, seams, signed zeros, out of range
/// (clamped) and NaN (the fallback).
pub const DECODE_CASES: [&str; 3] = ["square", "snorm16", "edges"];

fn unit(rng: &mut Rng) -> V3 {
    loop {
        let v = [rng.signed(), rng.signed(), rng.signed()];
        let s = math::length_squared(v);
        if s > 1e-4 && s <= 1.0 {
            return math::scale(v, 1.0 / s.sqrt());
        }
    }
}

const ENCODE_EDGES: [f32; 12] =
    [0.0, -0.0, 1.0, -1.0, 0.5, -0.5, 1e-20, 3e38, -3e38, f32::INFINITY, f32::NEG_INFINITY, f32::NAN];

pub fn encode_fixture(case: usize, out: &mut [V3]) {
    let mut rng = Rng::seeded(0x0c7a_0000 + case as u64);
    for (i, v) in out.iter_mut().enumerate() {
        *v = match case {
            0 => unit(&mut rng),
            1 => {
                let [x, y, z] = unit(&mut rng);
                [x, y, z.abs()]
            }
            2 => math::scale(unit(&mut rng), f32::from_bits((127 + rng.below(121) - 60) << 23)),
            _ => {
                if i % 4 == 3 {
                    unit(&mut rng)
                } else {
                    std::array::from_fn(|_| ENCODE_EDGES[rng.below(ENCODE_EDGES.len() as u32) as usize])
                }
            }
        };
    }
}

const DECODE_EDGES: [f32; 10] = [0.0, -0.0, 1.0, -1.0, 0.5, -0.5, 1.5, -7.0, f32::INFINITY, f32::NAN];

pub fn decode_fixture(case: usize, out: &mut [V2]) {
    let mut rng = Rng::seeded(0x0dec_0000 + case as u64);
    for (i, e) in out.iter_mut().enumerate() {
        *e = match case {
            0 => [rng.signed(), rng.signed()],
            // packed.rs's snorm16 as the shaders read it back: i16 / 32767.
            1 => std::array::from_fn(|_| (rng.below(65535) as i32 - 32767) as f32 / 32767.0),
            _ => {
                if i % 4 == 3 {
                    [rng.signed(), rng.signed()]
                } else {
                    std::array::from_fn(|_| DECODE_EDGES[rng.below(DECODE_EDGES.len() as u32) as usize])
                }
            }
        };
    }
}

#[inline(always)]
pub fn map<I: Copy, O>(input: &[I], out: &mut [O], runs: usize, mut f: impl FnMut(I) -> O) {
    // A single call is one call, not a one-trip loop (see vector_math/common.rs).
    if let ([one], [slot]) = (input, &mut *out) {
        for _ in 0..runs {
            *black_box(&mut *slot) = f(*black_box(one));
        }
        return;
    }
    for _ in 0..runs {
        for (&i, o) in black_box(input).iter().zip(black_box(&mut *out)) {
            *o = f(i);
        }
    }
}

// Production as sub-dawn-bbub found it (warm-fjord-frpr), frozen: the `previous` engine.

#[inline]
pub fn frozen_encode(v: V3) -> V2 {
    let l1 = v[0].abs() + v[1].abs() + v[2].abs();
    if l1.to_bits().wrapping_sub(1) >= 0x7f7fffff {
        return [0.0; 2];
    }
    let inv_l1 = 1.0 / l1;
    let t = (-v[2]).max(0.0);
    [(v[0] + if v[0] >= 0.0 { t } else { -t }) * inv_l1, (v[1] + if v[1] >= 0.0 { t } else { -t }) * inv_l1]
}

#[inline]
pub fn frozen_decode(e: V2) -> V3 {
    let (x, y) = (e[0].clamp(-1.0, 1.0), e[1].clamp(-1.0, 1.0));
    let z = 1.0 - x.abs() - y.abs();
    let t = (-z).max(0.0);
    let x = x + if x >= 0.0 { -t } else { t };
    let y = y + if y >= 0.0 { -t } else { t };
    math::normalize_or([x, y, z], [0.0, 0.0, 1.0])
}

// Production before warm-fjord-frpr (`cd8078da9`): Cigolle's form, dividing by the L1 norm and
// folding with a branch.

#[inline]
pub fn original_encode(v: V3) -> V2 {
    let l1 = v[0].abs() + v[1].abs() + v[2].abs();
    if !(l1 > 0.0 && l1.is_finite()) {
        return [0.0; 2];
    }
    let (x, y) = (v[0] / l1, v[1] / l1);
    if v[2] >= 0.0 {
        return [x, y];
    }
    let sign = |c: f32| if c >= 0.0 { 1.0 } else { -1.0 };
    [(1.0 - y.abs()) * sign(x), (1.0 - x.abs()) * sign(y)]
}

#[inline]
pub fn original_decode(e: V2) -> V3 {
    let (x, y) = (e[0].clamp(-1.0, 1.0), e[1].clamp(-1.0, 1.0));
    let z = 1.0 - x.abs() - y.abs();
    let sign = |c: f32| if c >= 0.0 { 1.0 } else { -1.0 };
    let (x, y) = if z < 0.0 { ((1.0 - y.abs()) * sign(x), (1.0 - x.abs()) * sign(y)) } else { (x, y) };
    math::normalize_or([x, y, z], [0.0, 0.0, 1.0])
}

// Candidates.

/// Production with the L1 norm's reciprocal kept a normal float: an L1 norm at or below 2⁻¹²⁸
/// (where `1 / l1` overflows and production returns infinities and NaNs) or at or above 2¹²⁶
/// (where `1 / l1` is subnormal: a microcode assist on every product, and fewer bits) takes a
/// cold path that scales the vector by 2⁶⁴ or 2⁻⁶⁴ (exact) first. The same bits wherever
/// production's reciprocal is a normal float; zero and non-finite L1 norms still land on `+Z`.
#[inline]
pub fn rescued_encode(v: V3) -> V2 {
    // The smallest L1 norm whose reciprocal is finite, and 2¹²⁶.
    const LOW: u32 = 0x0020_0001;
    const HIGH: u32 = 0x7e80_0000;
    let l1 = v[0].abs() + v[1].abs() + v[2].abs();
    if l1.to_bits().wrapping_sub(LOW) >= HIGH - LOW {
        return rescue(v, l1);
    }
    fold(v, 1.0 / l1)
}

#[inline(always)]
fn fold(v: V3, inv_l1: f32) -> V2 {
    let t = (-v[2]).max(0.0);
    [(v[0] + if v[0] >= 0.0 { t } else { -t }) * inv_l1, (v[1] + if v[1] >= 0.0 { t } else { -t }) * inv_l1]
}

#[cold]
#[inline(never)]
fn rescue(v: V3, l1: f32) -> V2 {
    if !(l1 > 0.0 && l1 <= f32::MAX) {
        return [0.0; 2];
    }
    let v = math::scale(v, f32::from_bits(if l1 < 1.0 { 127 + 64 } else { 127 - 64 } << 23));
    fold(v, 1.0 / (v[0].abs() + v[1].abs() + v[2].abs()))
}

/// `rescued_encode` with both coordinates in two lanes: the sign of the fold from one packed
/// comparison (`c < 0`, so a zero folds as positive), one packed sum and one packed product.
/// The same operations per lane as production: the same bits wherever `rescued_encode` has them.
#[inline]
pub fn lanes_encode(v: V3) -> V2 {
    const LOW: u32 = 0x0020_0001;
    const HIGH: u32 = 0x7e80_0000;
    let l1 = v[0].abs() + v[1].abs() + v[2].abs();
    if l1.to_bits().wrapping_sub(LOW) >= HIGH - LOW {
        return rescue(v, l1);
    }
    simd::fold(v[0], v[1], (-v[2]).max(0.0), 1.0 / l1)
}

/// The original production's arithmetic (Cigolle's: divide by the L1 norm, then fold) in two
/// lanes and without the branch: `p = [x, y] / l1` as one packed division, the fold
/// `(1 - |p.yx|)` with `p`'s signs set by a mask, chosen by a mask where `z < 0`. The same bits
/// as `original_encode`: correctly rounded quotients, no reciprocal to overflow or go subnormal.
#[inline]
pub fn quotient_encode(v: V3) -> V2 {
    let l1 = v[0].abs() + v[1].abs() + v[2].abs();
    if l1.to_bits().wrapping_sub(1) >= 0x7f7fffff {
        return [0.0; 2];
    }
    simd::quotient(v[0], v[1], v[2], l1)
}

#[cfg(target_arch = "x86_64")]
mod simd {
    use std::arch::x86_64::*;
    use std::mem::transmute;

    #[inline(always)]
    pub fn quotient(x: f32, y: f32, z: f32, l1: f32) -> [f32; 2] {
        // SAFETY: SSE2 is baseline on x86-64; the lane casts preserve every bit.
        unsafe {
            let sign = _mm_set1_ps(-0.0);
            let p = _mm_div_ps(_mm_setr_ps(x, y, 0.0, 0.0), _mm_set1_ps(l1));
            let swapped = _mm_shuffle_ps::<0b11_10_00_01>(p, p);
            let wrapped = _mm_sub_ps(_mm_set1_ps(1.0), _mm_andnot_ps(sign, swapped));
            let wrapped = _mm_xor_ps(wrapped, _mm_and_ps(_mm_cmplt_ps(p, _mm_setzero_ps()), sign));
            let below = _mm_cmplt_ps(_mm_set1_ps(z), _mm_setzero_ps());
            let at = _mm_or_ps(_mm_and_ps(below, wrapped), _mm_andnot_ps(below, p));
            let [u, v, _, _] = transmute::<__m128, [f32; 4]>(at);
            [u, v]
        }
    }

    /// `[x + ±t, y + ±t] * inv`, `-t` where the coordinate is below zero.
    #[inline(always)]
    pub fn fold(x: f32, y: f32, t: f32, inv: f32) -> [f32; 2] {
        // SAFETY: SSE2 is baseline on x86-64; the lane casts preserve every bit.
        unsafe {
            let xy = _mm_setr_ps(x, y, 0.0, 0.0);
            let negative = _mm_and_ps(_mm_cmplt_ps(xy, _mm_setzero_ps()), _mm_set1_ps(-0.0));
            let at = _mm_mul_ps(_mm_add_ps(xy, _mm_xor_ps(_mm_set1_ps(t), negative)), _mm_set1_ps(inv));
            let [u, v, _, _] = transmute::<__m128, [f32; 4]>(at);
            [u, v]
        }
    }

    /// `[x + ±t, y + ±t]` (binary32 sums) divided by `l1` in binary64 lanes, rounded to binary32.
    #[inline(always)]
    pub fn fold_wide(x: f32, y: f32, t: f32, l1: f32) -> [f32; 2] {
        // SAFETY: SSE2 is baseline on x86-64; the lane casts preserve every bit.
        unsafe {
            let xy = _mm_setr_ps(x, y, 0.0, 0.0);
            let negative = _mm_and_ps(_mm_cmplt_ps(xy, _mm_setzero_ps()), _mm_set1_ps(-0.0));
            let sum = _mm_cvtps_pd(_mm_add_ps(xy, _mm_xor_ps(_mm_set1_ps(t), negative)));
            let at = _mm_cvtpd_ps(_mm_div_pd(sum, _mm_set1_pd(f64::from(l1))));
            let [u, v, _, _] = transmute::<__m128, [f32; 4]>(at);
            [u, v]
        }
    }

    /// `[x + ±t, y + ±t] / l1`, `-t` where the coordinate is below zero.
    #[inline(always)]
    pub fn fold_divided(x: f32, y: f32, t: f32, l1: f32) -> [f32; 2] {
        // SAFETY: SSE2 is baseline on x86-64; the lane casts preserve every bit.
        unsafe {
            let xy = _mm_setr_ps(x, y, 0.0, 0.0);
            let negative = _mm_and_ps(_mm_cmplt_ps(xy, _mm_setzero_ps()), _mm_set1_ps(-0.0));
            let at = _mm_div_ps(_mm_add_ps(xy, _mm_xor_ps(_mm_set1_ps(t), negative)), _mm_set1_ps(l1));
            let [u, v, _, _] = transmute::<__m128, [f32; 4]>(at);
            [u, v]
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod simd {
    use std::arch::wasm32::*;

    #[inline(always)]
    pub fn quotient(x: f32, y: f32, z: f32, l1: f32) -> [f32; 2] {
        let sign = f32x4_splat(-0.0);
        let p = f32x4_div(f32x4(x, y, 0.0, 0.0), f32x4_splat(l1));
        let swapped = i32x4_shuffle::<1, 0, 2, 3>(p, p);
        let wrapped = f32x4_sub(f32x4_splat(1.0), f32x4_abs(swapped));
        let wrapped = v128_xor(wrapped, v128_and(f32x4_lt(p, f32x4_splat(0.0)), sign));
        let at = v128_bitselect(wrapped, p, f32x4_lt(f32x4_splat(z), f32x4_splat(0.0)));
        [f32x4_extract_lane::<0>(at), f32x4_extract_lane::<1>(at)]
    }

    #[inline(always)]
    pub fn fold(x: f32, y: f32, t: f32, inv: f32) -> [f32; 2] {
        let xy = f32x4(x, y, 0.0, 0.0);
        let negative = v128_and(f32x4_lt(xy, f32x4_splat(0.0)), f32x4_splat(-0.0));
        let at = f32x4_mul(f32x4_add(xy, v128_xor(f32x4_splat(t), negative)), f32x4_splat(inv));
        [f32x4_extract_lane::<0>(at), f32x4_extract_lane::<1>(at)]
    }

    #[inline(always)]
    pub fn fold_wide(x: f32, y: f32, t: f32, l1: f32) -> [f32; 2] {
        let xy = f32x4(x, y, 0.0, 0.0);
        let negative = v128_and(f32x4_lt(xy, f32x4_splat(0.0)), f32x4_splat(-0.0));
        let sum = f64x2_promote_low_f32x4(f32x4_add(xy, v128_xor(f32x4_splat(t), negative)));
        let at = f32x4_demote_f64x2_zero(f64x2_div(sum, f64x2_splat(f64::from(l1))));
        [f32x4_extract_lane::<0>(at), f32x4_extract_lane::<1>(at)]
    }

    #[inline(always)]
    pub fn fold_divided(x: f32, y: f32, t: f32, l1: f32) -> [f32; 2] {
        let xy = f32x4(x, y, 0.0, 0.0);
        let negative = v128_and(f32x4_lt(xy, f32x4_splat(0.0)), f32x4_splat(-0.0));
        let at = f32x4_div(f32x4_add(xy, v128_xor(f32x4_splat(t), negative)), f32x4_splat(l1));
        [f32x4_extract_lane::<0>(at), f32x4_extract_lane::<1>(at)]
    }
}

/// `rescued_encode` with every choice a select, so a loop over many vectors runs four at a time:
/// the vector and its L1 norm scaled by 2⁶⁴ where the norm is at or below 2⁻¹²⁸ and by 2⁻⁶⁴
/// where it is at or above 2¹²⁶ (both exact: the scaled sum is the sum of the scaled parts),
/// so `1 / l1` is always a normal float; a zero or non-finite norm selects `+Z` at the end.
/// The same bits as `rescued_encode` everywhere, so production's wherever its reciprocal is
/// a normal float.
#[inline]
pub fn prescaled_encode(v: V3) -> V2 {
    let l1 = v[0].abs() + v[1].abs() + v[2].abs();
    let bits = l1.to_bits();
    let usable = bits.wrapping_sub(1) < 0x7f7fffff;
    let s = if bits < 0x0020_0001 {
        f32::from_bits((127 + 64) << 23)
    } else if bits >= 0x7e80_0000 {
        f32::from_bits((127 - 64) << 23)
    } else {
        1.0
    };
    let (x, y, z) = (v[0] * s, v[1] * s, v[2] * s);
    let inv_l1 = 1.0 / (l1 * s);
    let t = (-z).max(0.0);
    let e = [(x + if x >= 0.0 { t } else { -t }) * inv_l1, (y + if y >= 0.0 { t } else { -t }) * inv_l1];
    if usable { e } else { [0.0; 2] }
}

/// Production's arithmetic with every choice a select, so a loop over many vectors runs four at
/// a time, and right at every L1 norm: where `1 / l1` is a normal float (`2⁻¹²⁸ < l1 < 2¹²⁶`)
/// the folded coordinates times it (production's bits), elsewhere divided by `l1` (where
/// production's reciprocal overflows or loses bits). The reciprocal is taken of the norm clamped
/// into that range, so no lane ever multiplies by a subnormal (a microcode assist per product).
/// A zero or non-finite norm selects `+Z` at the end.
#[inline]
pub fn guarded_encode(v: V3) -> V2 {
    const LOW: u32 = 0x0020_0001;
    const HIGH: u32 = 0x7e80_0000;
    let l1 = v[0].abs() + v[1].abs() + v[2].abs();
    let bits = l1.to_bits();
    let usable = bits.wrapping_sub(1) < 0x7f7fffff;
    let normal = bits.wrapping_sub(LOW) < HIGH - LOW;
    let t = (-v[2]).max(0.0);
    let x = v[0] + if v[0] >= 0.0 { t } else { -t };
    let y = v[1] + if v[1] >= 0.0 { t } else { -t };
    let inv_l1 = 1.0 / l1.max(f32::from_bits(LOW)).min(f32::from_bits(HIGH - 1));
    let e = if normal { [x * inv_l1, y * inv_l1] } else { [x / l1, y / l1] };
    if usable { e } else { [0.0; 2] }
}

/// `divided_encode` with both coordinates in two lanes: the fold's sign from one packed
/// comparison (`c < 0`, so a zero folds as positive), one packed sum and one packed division by
/// the L1 norm. The same operations per lane as `divided_encode`: the same bits.
#[inline]
pub fn lanes_divided_encode(v: V3) -> V2 {
    let l1 = v[0].abs() + v[1].abs() + v[2].abs();
    if l1.to_bits().wrapping_sub(1) >= 0x7f7fffff {
        return [0.0; 2];
    }
    simd::fold_divided(v[0], v[1], (-v[2]).max(0.0), l1)
}

// Rejected: `split_encode` and `near_encode` send huge norms (`l1 ≥ 2⁶⁴`) to a cold path that
// flushes subnormal quotients; the call in the loop costs more than it saves on every ordinary
// row (see the write-up). The bits of `divided_encode` wherever `l1 < 2⁶⁴`, of `flushed_encode` above.
#[inline]
pub fn split_encode(v: [f32; 3]) -> [f32; 2] {
    let l1 = v[0].abs() + v[1].abs() + v[2].abs();
    // Positive finite floats below 2⁶⁴ have bit patterns in 1..=0x5f7fffff: one unsigned
    // comparison sends zero, non-finite and huge norms to the cold path.
    if l1.to_bits().wrapping_sub(1) >= 0x5f7f_ffff {
        return octahedral_far(v, l1);
    }
    // Divided, not multiplied by `1 / l1`: that reciprocal overflows at norms at or below 2⁻¹²⁸
    // and is subnormal (fewer bits, and a microcode assist per product) at or above 2¹²⁶.
    octahedral_fold(v[0], v[1], (-v[2]).max(0.0), l1)
}

/// `[x ± t, y ± t] / l1`, `-t` where the coordinate is below zero (a zero folds as positive):
/// both coordinates in two lanes on x86-64, the same operations per lane elsewhere.
#[inline(always)]
fn octahedral_fold(x: f32, y: f32, t: f32, l1: f32) -> [f32; 2] {
    #[cfg(target_arch = "x86_64")]
    {
        use core::arch::x86_64::*;
        // SAFETY: SSE2 is baseline on x86-64; the lane casts preserve every bit.
        unsafe {
            let xy = _mm_setr_ps(x, y, 0.0, 0.0);
            let negative = _mm_and_ps(_mm_cmplt_ps(xy, _mm_setzero_ps()), _mm_set1_ps(-0.0));
            let at = _mm_div_ps(_mm_add_ps(xy, _mm_xor_ps(_mm_set1_ps(t), negative)), _mm_set1_ps(l1));
            let [u, v, _, _] = core::mem::transmute::<__m128, [f32; 4]>(at);
            [u, v]
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    [(x + if x >= 0.0 { t } else { -t }) / l1, (y + if y >= 0.0 { t } else { -t }) / l1]
}

/// [`split_encode`] off its fast path: `+Z` for a zero or non-finite norm; for a norm at or above
/// 2⁶⁴, a coordinate 126 or more binades below it is taken as a signed zero before dividing, so
/// nothing is subnormal (under 2⁻¹²⁵ off the exact quotient).
#[cold]
#[inline(never)]
fn octahedral_far(v: [f32; 3], l1: f32) -> [f32; 2] {
    if !(l1 > 0.0 && l1 <= f32::MAX) {
        return [0.0; 2];
    }
    let t = (-v[2]).max(0.0);
    let scale = (l1.to_bits() >> 23) as i32;
    let fold = |c: f32| {
        let n = c + if c >= 0.0 { t } else { -t };
        let gap = scale - ((n.to_bits() & 0x7fff_ffff) >> 23) as i32;
        let n = if gap >= 126 { f32::from_bits(n.to_bits() & 0x8000_0000) } else { n };
        n / l1
    };
    [fold(v[0]), fold(v[1])]
}

/// `split_encode` with the zero and non-finite fallback answered in place (a second comparison
/// behind the first), so only a huge finite norm (`2⁶⁴ ≤ l1 ≤ f32::MAX`) takes the cold call.
/// The same bits as `split_encode`.
#[inline]
pub fn near_encode(v: [f32; 3]) -> [f32; 2] {
    let l1 = v[0].abs() + v[1].abs() + v[2].abs();
    // Positive finite floats below 2⁶⁴ have bit patterns in 1..=0x5f7fffff, and all of them in
    // 1..=0x7f7fffff: zero, negative and non-finite norms land on `+Z`, huge ones on the cold path.
    if l1.to_bits().wrapping_sub(1) >= 0x5f7f_ffff {
        if l1.to_bits().wrapping_sub(1) >= 0x7f7f_ffff {
            return [0.0; 2];
        }
        return octahedral_huge(v, l1);
    }
    octahedral_fold(v[0], v[1], (-v[2]).max(0.0), l1)
}

/// [`near_encode`] for a norm at or above 2⁶⁴: a coordinate 126 or more binades below it is taken
/// as a signed zero before dividing, so nothing is subnormal (under 2⁻¹²⁵ off the exact quotient).
#[cold]
#[inline(never)]
fn octahedral_huge(v: [f32; 3], l1: f32) -> [f32; 2] {
    let t = (-v[2]).max(0.0);
    let scale = (l1.to_bits() >> 23) as i32;
    let fold = |c: f32| {
        let n = c + if c >= 0.0 { t } else { -t };
        let gap = scale - ((n.to_bits() & 0x7fff_ffff) >> 23) as i32;
        let n = if gap >= 126 { f32::from_bits(n.to_bits() & 0x8000_0000) } else { n };
        n / l1
    };
    [fold(v[0]), fold(v[1])]
}

/// `divided_encode` without subnormal quotients: where a folded coordinate's exponent is 126 or
/// more below the L1 norm's, its quotient is below 2⁻¹²⁵ (subnormal, or a normal float within one
/// binade of them) and is taken as a signed zero before dividing, so no lane produces a
/// subnormal (a microcode assist per result on x86). Off the bits of `divided_encode` only there,
/// by under 2⁻¹²⁵.
#[inline]
pub fn flushed_encode(v: V3) -> V2 {
    let l1 = v[0].abs() + v[1].abs() + v[2].abs();
    if l1.to_bits().wrapping_sub(1) >= 0x7f7fffff {
        return [0.0; 2];
    }
    let t = (-v[2]).max(0.0);
    let scale = (l1.to_bits() >> 23) as i32;
    let fold = |c: f32| {
        let n = c + if c >= 0.0 { t } else { -t };
        let gap = scale - ((n.to_bits() & 0x7fff_ffff) >> 23) as i32;
        let n = if gap >= 126 { f32::from_bits(n.to_bits() & 0x8000_0000) } else { n };
        n / l1
    };
    [fold(v[0]), fold(v[1])]
}

/// `divided_encode` with every choice a select: the folded coordinates divided by the L1 norm
/// (correctly rounded quotients, right at every norm), four at a time in a loop. Different low
/// bits from production.
#[inline]
pub fn branchless_divided_encode(v: V3) -> V2 {
    let l1 = v[0].abs() + v[1].abs() + v[2].abs();
    let usable = l1.to_bits().wrapping_sub(1) < 0x7f7fffff;
    let t = (-v[2]).max(0.0);
    let e = [(v[0] + if v[0] >= 0.0 { t } else { -t }) / l1, (v[1] + if v[1] >= 0.0 { t } else { -t }) / l1];
    if usable { e } else { [0.0; 2] }
}

/// The original production (Cigolle's arithmetic: divide, then fold) with every choice a select,
/// the fallback included, so a loop over many vectors can run four at a time. The same bits as
/// `original_encode`.
#[inline]
pub fn branchless_encode(v: V3) -> V2 {
    let l1 = v[0].abs() + v[1].abs() + v[2].abs();
    let usable = l1.to_bits().wrapping_sub(1) < 0x7f7fffff;
    let (x, y) = (v[0] / l1, v[1] / l1);
    let sign = |c: f32| if c >= 0.0 { 1.0 } else { -1.0 };
    let e = if v[2] >= 0.0 { [x, y] } else { [(1.0 - y.abs()) * sign(x), (1.0 - x.abs()) * sign(y)] };
    if usable { e } else { [0.0; 2] }
}

/// Production (the pre-scale fold, the reciprocal) with the fallback a select: four at a time
/// in a loop. The same bits as production.
#[inline]
pub fn branchless_frozen_encode(v: V3) -> V2 {
    let l1 = v[0].abs() + v[1].abs() + v[2].abs();
    let usable = l1.to_bits().wrapping_sub(1) < 0x7f7fffff;
    let inv_l1 = 1.0 / l1;
    let t = (-v[2]).max(0.0);
    let e = [(v[0] + if v[0] >= 0.0 { t } else { -t }) * inv_l1, (v[1] + if v[1] >= 0.0 { t } else { -t }) * inv_l1];
    if usable { e } else { [0.0; 2] }
}

/// `divided_encode` with each quotient taken in binary64 and rounded once to binary32: the same
/// bits (binary64 has more than twice binary32's precision plus two bits, so the one rounding of the
/// binary64 quotient is the correctly rounded binary32 quotient, subnormal results included), but
/// no binary32 division: on x86 a binary32 division with a subnormal result takes a microcode
/// assist; the binary64 quotient is normal and its conversion to binary32 takes none. As written,
/// LLVM compiles it back into the binary32 division (see `barrier_encode`): kept to show that.
#[inline]
pub fn wide_encode(v: V3) -> V2 {
    let l1 = v[0].abs() + v[1].abs() + v[2].abs();
    if l1.to_bits().wrapping_sub(1) >= 0x7f7fffff {
        return [0.0; 2];
    }
    let t = (-v[2]).max(0.0);
    let l1 = f64::from(l1);
    let quotient = |c: f32| (f64::from(c + if c >= 0.0 { t } else { -t }) / l1) as f32;
    [quotient(v[0]), quotient(v[1])]
}

/// `wide_encode` with the binary64 divisor behind an optimization barrier: LLVM rewrites a binary32
/// quotient taken in binary64 (`fptrunc(fdiv(fpext a, fpext b))`) back into a binary32 division,
/// which is exact by the same argument, and the assists return. The same bits.
#[inline]
pub fn barrier_encode(v: V3) -> V2 {
    let l1 = v[0].abs() + v[1].abs() + v[2].abs();
    if l1.to_bits().wrapping_sub(1) >= 0x7f7fffff {
        return [0.0; 2];
    }
    let t = (-v[2]).max(0.0);
    let l1 = black_box(f64::from(l1));
    let quotient = |c: f32| (f64::from(c + if c >= 0.0 { t } else { -t }) / l1) as f32;
    [quotient(v[0]), quotient(v[1])]
}

/// `wide_encode` with the binary64 quotient taken of the doubled numerator and halved (both
/// exact), which hides the binary32 operands from LLVM's rewrite without a barrier. The same bits.
#[inline]
pub fn scaled_encode(v: V3) -> V2 {
    let l1 = v[0].abs() + v[1].abs() + v[2].abs();
    if l1.to_bits().wrapping_sub(1) >= 0x7f7fffff {
        return [0.0; 2];
    }
    let t = (-v[2]).max(0.0);
    let l1 = f64::from(l1);
    let quotient = |c: f32| (f64::from(c + if c >= 0.0 { t } else { -t }) * 2.0 / l1 * 0.5) as f32;
    [quotient(v[0]), quotient(v[1])]
}

/// `divided_encode`, with norms of 2⁶⁴ and more behind a branch after the fallback test: there
/// the quotients are taken in binary64 and rounded once (the same bits, and no subnormal binary32
/// quotient's microcode assist), below it the binary32 division, whose quotients can only be
/// subnormal for coordinates under 2⁻⁶². The binary64 quotient divides by half the norm and
/// doubles (both exact) so LLVM keeps it in binary64.
#[inline]
pub fn branched_encode(v: V3) -> V2 {
    let l1 = v[0].abs() + v[1].abs() + v[2].abs();
    if l1.to_bits().wrapping_sub(1) >= 0x7f7f_ffff {
        return [0.0; 2];
    }
    let t = (-v[2]).max(0.0);
    let fold = |c: f32| c + if c >= 0.0 { t } else { -t };
    if l1 >= f32::from_bits(0x5f80_0000) {
        let half = f64::from(l1) * 0.5;
        return [(f64::from(fold(v[0])) / half * 0.5) as f32, (f64::from(fold(v[1])) / half * 0.5) as f32];
    }
    [fold(v[0]) / l1, fold(v[1]) / l1]
}

/// `branched_encode` in two lanes: binary32 lanes below 2⁶⁴, binary64 lanes at and above, the two
/// comparisons in sequence (production on x86-64 makes one comparison on the common path). The
/// same bits.
#[inline]
pub fn branched_lanes_encode(v: V3) -> V2 {
    let l1 = v[0].abs() + v[1].abs() + v[2].abs();
    if l1.to_bits().wrapping_sub(1) >= 0x7f7f_ffff {
        return [0.0; 2];
    }
    let t = (-v[2]).max(0.0);
    if l1 >= f32::from_bits(0x5f80_0000) {
        return simd::fold_wide(v[0], v[1], t, l1);
    }
    simd::fold_divided(v[0], v[1], t, l1)
}

/// The first production form of sub-dove-ey4s: one comparison keeps the common path to norms in
/// (0, 2⁶⁴), and the rare path tells `+Z` from the binary64 lanes. The same bits; its `+Z` path is
/// two fused µops longer than the shipped form's.
#[inline]
pub fn common_first_encode(v: V3) -> V2 {
    let l1 = v[0].abs() + v[1].abs() + v[2].abs();
    if l1.to_bits().wrapping_sub(1) >= 0x5f7f_ffff {
        if l1.to_bits().wrapping_sub(1) < 0x7f7f_ffff {
            core::hint::cold_path();
            return simd::fold_wide(v[0], v[1], (-v[2]).max(0.0), l1);
        }
        return [0.0; 2];
    }
    simd::fold_divided(v[0], v[1], (-v[2]).max(0.0), l1)
}

/// `wide_encode` with both coordinates in two binary64 lanes. The same bits.
#[inline]
pub fn wide_lanes_encode(v: V3) -> V2 {
    let l1 = v[0].abs() + v[1].abs() + v[2].abs();
    if l1.to_bits().wrapping_sub(1) >= 0x7f7fffff {
        return [0.0; 2];
    }
    simd::fold_wide(v[0], v[1], (-v[2]).max(0.0), l1)
}

/// The pre-scale fold divided by the L1 norm (a correctly rounded quotient, no reciprocal):
/// right for subnormal norms too; different low bits from production.
#[inline]
pub fn divided_encode(v: V3) -> V2 {
    let l1 = v[0].abs() + v[1].abs() + v[2].abs();
    if l1.to_bits().wrapping_sub(1) >= 0x7f7fffff {
        return [0.0; 2];
    }
    let t = (-v[2]).max(0.0);
    [(v[0] + if v[0] >= 0.0 { t } else { -t }) / l1, (v[1] + if v[1] >= 0.0 { t } else { -t }) / l1]
}

/// Production's fold with the sign set by a bit instead of a select: `t | sign(c < 0)`.
#[inline]
pub fn signbit_encode(v: V3) -> V2 {
    let l1 = v[0].abs() + v[1].abs() + v[2].abs();
    if l1.to_bits().wrapping_sub(1) >= 0x7f7fffff {
        return [0.0; 2];
    }
    let inv_l1 = 1.0 / l1;
    let t = (-v[2]).max(0.0);
    let signed = |c: f32| f32::from_bits(t.to_bits() ^ (((c < 0.0) as u32) << 31));
    [(v[0] + signed(v[0])) * inv_l1, (v[1] + signed(v[1])) * inv_l1]
}

/// Cigolle et al. (JCGT 2014) `float32x3_to_oct`: `p = v.xy / l1` (as a reciprocal product),
/// then `(1 - |p.yx|) * signNotZero(p)` where `v.z <= 0`, with integra's fallback.
#[inline]
pub fn cigolle_encode(v: V3) -> V2 {
    let l1 = v[0].abs() + v[1].abs() + v[2].abs();
    if l1.to_bits().wrapping_sub(1) >= 0x7f7fffff {
        return [0.0; 2];
    }
    let s = 1.0 / l1;
    let p = [v[0] * s, v[1] * s];
    let sign = |c: f32| if c >= 0.0 { 1.0 } else { -1.0 };
    if v[2] <= 0.0 { [(1.0 - p[1].abs()) * sign(p[0]), (1.0 - p[0].abs()) * sign(p[1])] } else { p }
}

/// Cigolle et al. `oct_to_float32x3`: the branch on `z < 0`, `signNotZero`, then normalize, with
/// integra's clamp and fallback.
#[inline]
pub fn cigolle_decode(e: V2) -> V3 {
    let (x, y) = (e[0].clamp(-1.0, 1.0), e[1].clamp(-1.0, 1.0));
    let z = 1.0 - x.abs() - y.abs();
    let sign = |c: f32| if c >= 0.0 { 1.0 } else { -1.0 };
    let (x, y) = if z < 0.0 { ((1.0 - y.abs()) * sign(x), (1.0 - x.abs()) * sign(y)) } else { (x, y) };
    math::normalize_or([x, y, z], [0.0, 0.0, 1.0])
}

/// Production's decode with NaN refused up front, so the normalization needs no guard (on the
/// clamped octahedron the squared length is at least 1/3). The same bits.
#[inline]
pub fn nan_first_decode(e: V2) -> V3 {
    if e[0].is_nan() || e[1].is_nan() {
        return [0.0, 0.0, 1.0];
    }
    let (x, y) = (e[0].clamp(-1.0, 1.0), e[1].clamp(-1.0, 1.0));
    let z = 1.0 - x.abs() - y.abs();
    let t = (-z).max(0.0);
    let x = x + if x >= 0.0 { -t } else { t };
    let y = y + if y >= 0.0 { -t } else { t };
    let n = [x, y, z];
    math::scale(n, 1.0 / math::length(n))
}

/// `nan_first_decode` with the fold behind a branch on `z < 0` (where production's `t` is
/// nonzero; elsewhere production adds a zero, which leaves every coordinate as it is), so the
/// upper half skips it. The same bits.
#[inline]
pub fn folded_branch_decode(e: V2) -> V3 {
    if e[0].is_nan() || e[1].is_nan() {
        return [0.0, 0.0, 1.0];
    }
    let (x, y) = (e[0].clamp(-1.0, 1.0), e[1].clamp(-1.0, 1.0));
    let z = 1.0 - x.abs() - y.abs();
    let (x, y) = if z < 0.0 { (x + if x >= 0.0 { z } else { -z }, y + if y >= 0.0 { z } else { -z }) } else { (x, y) };
    let n = [x, y, z];
    math::scale(n, 1.0 / math::length(n))
}

/// `folded_branch_decode` (production) with x and y in two lanes on x86-64: one clamp, one abs, one
/// fold and one product for both, and the result stored as one 8-byte pair and z, the NaN `+Z`
/// included. The same operations per coordinate in the same order: the same bits.
#[inline]
pub fn lanes_decode(e: V2) -> V3 {
    if e[0].is_nan() || e[1].is_nan() {
        return [0.0, 0.0, 1.0];
    }
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::x86_64::*;
        // SAFETY: SSE2 is baseline on x86-64; the lane casts preserve every bit.
        unsafe {
            let xy = _mm_setr_ps(e[0], e[1], 0.0, 0.0);
            let xy = _mm_min_ps(_mm_max_ps(xy, _mm_set1_ps(-1.0)), _mm_set1_ps(1.0));
            let abs = _mm_andnot_ps(_mm_set1_ps(-0.0), xy);
            let z = _mm_sub_ss(_mm_sub_ss(_mm_set_ss(1.0), abs), _mm_shuffle_ps::<0x55>(abs, abs));
            let xy = if _mm_cvtss_f32(z) < 0.0 {
                let negative = _mm_and_ps(_mm_cmplt_ps(xy, _mm_setzero_ps()), _mm_set1_ps(-0.0));
                _mm_add_ps(xy, _mm_xor_ps(_mm_shuffle_ps::<0>(z, z), negative))
            } else {
                xy
            };
            let square = _mm_mul_ps(xy, xy);
            let square = _mm_add_ss(_mm_add_ss(square, _mm_shuffle_ps::<0x55>(square, square)), _mm_mul_ss(z, z));
            let inverse = _mm_div_ss(_mm_set_ss(1.0), _mm_sqrt_ss(square));
            let at = _mm_mul_ps(xy, _mm_shuffle_ps::<0>(inverse, inverse));
            let [x, y, _, _] = std::mem::transmute::<__m128, [f32; 4]>(at);
            [x, y, _mm_cvtss_f32(_mm_mul_ss(z, inverse))]
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    folded_branch_decode(e)
}

macro_rules! runners {
    ($($name:ident: $kind:ident = $f:path;)*) => {
        $(
            #[inline(never)]
            pub fn $name(input: &[runners!(@in $kind)], out: &mut [runners!(@out $kind)], runs: usize) {
                map(input, out, runs, $f);
            }
        )*
    };
    (@in encode) => { V3 };
    (@out encode) => { V2 };
    (@in decode) => { V2 };
    (@out decode) => { V3 };
}

runners! {
    encode_production: encode = math::octahedral;
    encode_original: encode = original_encode;
    encode_lanes: encode = lanes_encode;
    encode_quotient: encode = quotient_encode;
    encode_branchless: encode = branchless_encode;
    encode_branchless_frozen: encode = branchless_frozen_encode;
    encode_prescaled: encode = prescaled_encode;
    encode_guarded: encode = guarded_encode;
    encode_branchless_divided: encode = branchless_divided_encode;
    encode_flushed: encode = flushed_encode;
    encode_lanes_divided: encode = lanes_divided_encode;
    encode_split: encode = split_encode;
    encode_near: encode = near_encode;
    encode_previous: encode = frozen_encode;
    encode_divided: encode = divided_encode;
    encode_cigolle: encode = cigolle_encode;
    encode_wide: encode = wide_encode;
    encode_wide_lanes: encode = wide_lanes_encode;
    encode_barrier: encode = barrier_encode;
    encode_scaled: encode = scaled_encode;
    encode_branched: encode = branched_encode;
    encode_branched_lanes: encode = branched_lanes_encode;
    encode_common_first: encode = common_first_encode;
    decode_production: decode = math::from_octahedral;
    decode_original: decode = original_decode;
    decode_cigolle: decode = cigolle_decode;
    decode_nan_first: decode = nan_first_decode;
    decode_folded_branch: decode = folded_branch_decode;
    decode_previous: decode = frozen_decode;
    decode_lanes: decode = lanes_decode;
}

/// The octahedral map in f64 of the f32 input: `None` where an engine may answer either way
/// (an L1 norm within rounding of overflow, where the fallback and a direction are both right),
/// else the expected point, `[0, 0]` for no direction.
pub fn encode_oracle(v: V3) -> Option<[f64; 2]> {
    let [x, y, z] = v.map(f64::from);
    let l1 = x.abs() + y.abs() + z.abs();
    if !l1.is_finite() || l1 == 0.0 {
        return Some([0.0; 2]);
    }
    if l1 > f64::from(f32::MAX) * (1.0 - 1e-6) {
        return None;
    }
    let (px, py) = (x / l1, y / l1);
    let sign = |c: f64| if c >= 0.0 { 1.0 } else { -1.0 };
    Some(if z >= 0.0 { [px, py] } else { [(1.0 - py.abs()) * sign(x), (1.0 - px.abs()) * sign(y)] })
}

/// Within 3·10⁻⁷ (2.5 float steps at 1) of the oracle. A zero coordinate folds as positive on
/// every side (integra's rule, glam's `cmpge`, Cigolle's `signNotZero`), so seams have one answer.
pub fn encode_agrees(v: V3, got: V2) -> bool {
    encode_oracle(v).is_none_or(|e| got.iter().zip(e).all(|(&g, x)| (f64::from(g) - x).abs() <= 3e-7))
}

/// The unit direction at the clamped point in f64; `None` for NaN input (the `+Z` fallback).
pub fn decode_oracle(e: V2) -> [f64; 3] {
    if e[0].is_nan() || e[1].is_nan() {
        return [0.0, 0.0, 1.0];
    }
    let [x, y] = e.map(|c| f64::from(c).clamp(-1.0, 1.0));
    let z = 1.0 - x.abs() - y.abs();
    let sign = |c: f64| if c >= 0.0 { 1.0 } else { -1.0 };
    let (x, y) = if z < 0.0 { ((1.0 - y.abs()) * sign(x), (1.0 - x.abs()) * sign(y)) } else { (x, y) };
    let l = (x * x + y * y + z * z).sqrt();
    [x / l, y / l, z / l]
}

pub fn decode_agrees(e: V2, got: V3) -> bool {
    got.iter().zip(decode_oracle(e)).all(|(&g, x)| (f64::from(g) - x).abs() <= 3e-7)
}

fn digest(checksum: &mut u64, words: impl IntoIterator<Item = f32>) {
    for word in words {
        *checksum = (*checksum ^ u64::from(word.to_bits())).wrapping_mul(0x100_0000_01b3);
    }
}

/// Production against `divided_encode`'s bits and the frozen decode, bit for bit (and the same-bits
/// candidates against the frozen production they keep), on every combination of edge values, every snorm16 pair's neighbourhood and
/// millions of random inputs. The checksum covers production's outputs.
pub fn verify() -> u64 {
    let mut checksum = 0u64;
    let bits2 = |v: V2| v.map(f32::to_bits);
    let bits3 = |v: V3| v.map(f32::to_bits);
    let encode = |v: V3, checksum: &mut u64| {
        let e = math::octahedral(v);
        let old = frozen_encode(v);
        assert_eq!(bits2(divided_encode(v)), bits2(e), "{v:?}");
        assert_eq!(bits2(signbit_encode(v)), bits2(old), "{v:?}");
        assert_eq!(bits2(prescaled_encode(v)), bits2(rescued_encode(v)), "{v:?}");
        assert_eq!(bits2(branchless_divided_encode(v)), bits2(divided_encode(v)), "{v:?}");
        assert_eq!(bits2(lanes_divided_encode(v)), bits2(divided_encode(v)), "{v:?}");
        assert_eq!(bits2(wide_encode(v)), bits2(divided_encode(v)), "{v:?}");
        assert_eq!(bits2(wide_lanes_encode(v)), bits2(divided_encode(v)), "{v:?}");
        assert_eq!(bits2(barrier_encode(v)), bits2(divided_encode(v)), "{v:?}");
        assert_eq!(bits2(scaled_encode(v)), bits2(divided_encode(v)), "{v:?}");
        assert_eq!(bits2(branched_encode(v)), bits2(divided_encode(v)), "{v:?}");
        assert_eq!(bits2(branched_lanes_encode(v)), bits2(divided_encode(v)), "{v:?}");
        assert_eq!(bits2(common_first_encode(v)), bits2(divided_encode(v)), "{v:?}");
        let far = v[0].abs() + v[1].abs() + v[2].abs() >= f32::from_bits(0x5f80_0000);
        assert_eq!(bits2(split_encode(v)), bits2(if far { flushed_encode(v) } else { divided_encode(v) }), "{v:?}");
        assert_eq!(bits2(near_encode(v)), bits2(split_encode(v)), "{v:?}");
        let (flushed, divided) = (flushed_encode(v), divided_encode(v));
        for k in 0..2 {
            if divided[k].abs() >= f32::from_bits(2 << 23) {
                assert_eq!(flushed[k].to_bits(), divided[k].to_bits(), "{v:?}");
            } else {
                assert!(
                    flushed[k].abs() <= divided[k].abs()
                        && flushed[k].is_sign_negative() == divided[k].is_sign_negative(),
                    "{v:?}"
                );
            }
        }
        let l1 = v[0].abs() + v[1].abs() + v[2].abs();
        if (0x0020_0001..0x7e80_0000).contains(&l1.to_bits()) || !l1.is_finite() || l1 == 0.0 {
            assert_eq!(bits2(guarded_encode(v)), bits2(old), "{v:?}");
        } else {
            assert_eq!(bits2(guarded_encode(v)), bits2(divided_encode(v)), "{v:?}");
        }
        if (0x0020_0001..0x7e80_0000).contains(&l1.to_bits()) || !l1.is_finite() || l1 == 0.0 {
            assert_eq!(bits2(rescued_encode(v)), bits2(old), "{v:?}");
            assert_eq!(bits2(lanes_encode(v)), bits2(old), "{v:?}");
            assert_eq!(bits2(quotient_encode(v)), bits2(original_encode(v)), "{v:?}");
            assert_eq!(bits2(branchless_encode(v)), bits2(original_encode(v)), "{v:?}");
            assert_eq!(bits2(branchless_frozen_encode(v)), bits2(old), "{v:?}");
        }
        digest(checksum, e);
    };
    let edges = [
        0.0,
        -0.0,
        1.0,
        -1.0,
        0.5,
        f32::from_bits(1),
        f32::from_bits(0x0020_0000),
        f32::MIN_POSITIVE,
        1e-20,
        3e38,
        f32::MAX,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NAN,
    ];
    for x in edges {
        for y in edges {
            for z in edges {
                for s in [1.0, -1.0] {
                    encode([x * s, y, z], &mut checksum);
                    encode([x, y * s, -z], &mut checksum);
                }
            }
        }
    }
    let mut rng = Rng::seeded(0x0c7a_f00d);
    for _ in 0..1_000_000 {
        encode(std::array::from_fn(|_| f32::from_bits(rng.next_u64() as u32)), &mut checksum);
        encode(math::scale(unit(&mut rng), f32::from_bits((127 + rng.below(201) - 100) << 23)), &mut checksum);
    }
    let decode = |e: V2, checksum: &mut u64| {
        let n = math::from_octahedral(e);
        assert_eq!(bits3(frozen_decode(e)), bits3(n), "{e:?}");
        assert_eq!(bits3(nan_first_decode(e)), bits3(n), "{e:?}");
        assert_eq!(bits3(folded_branch_decode(e)), bits3(n), "{e:?}");
        assert_eq!(bits3(lanes_decode(e)), bits3(n), "{e:?}");
        digest(checksum, n);
    };
    let edges = [
        0.0,
        -0.0,
        1.0,
        -1.0,
        0.5,
        -0.5,
        f32::from_bits(1),
        1.0 + f32::EPSILON,
        2.0,
        -3e38,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NAN,
    ];
    for x in edges {
        for y in edges {
            decode([x, y], &mut checksum);
        }
    }
    for q in (-32767..=32767).step_by(7) {
        for r in (-32767..=32767).step_by(131) {
            decode([q as f32 / 32767.0, r as f32 / 32767.0], &mut checksum);
        }
    }
    for _ in 0..1_000_000 {
        decode([f32::from_bits(rng.next_u64() as u32), f32::from_bits(rng.next_u64() as u32)], &mut checksum);
        decode([rng.signed(), rng.signed()], &mut checksum);
    }
    checksum
}

/// Worst error of an encoder (against `encode_oracle`, in float steps at 1) and of its round trip
/// through production's decode (radians), over random unit vectors and the edge sweep; and how
/// many edge inputs it answers wrongly (non-finite output, or off the oracle).
pub fn encode_errors(f: fn(V3) -> V2) -> (f64, f64, usize) {
    let mut rng = Rng::seeded(0xe7707);
    let (mut worst, mut turn, mut wrong) = (0.0f64, 0.0f64, 0);
    for _ in 0..200_000 {
        let v = unit(&mut rng);
        let got = f(v);
        let e = encode_oracle(v).unwrap();
        worst = worst.max(
            got.iter().zip(e).map(|(&g, x)| (f64::from(g) - x).abs()).fold(0.0, f64::max) / f64::from(f32::EPSILON),
        );
        let (a, b) = (math::from_octahedral(got).map(f64::from), v.map(f64::from));
        let c = [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
        let dot = a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        turn = turn.max((c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt().atan2(dot));
    }
    let tiny = [f32::from_bits(1), f32::from_bits(0x0010_0000), f32::from_bits(0x0020_0000), 1e-39, 1e-30, 1.0, 3e38];
    for x in tiny {
        for y in tiny {
            for z in [0.0, -1e-40, 1e-40, -0.5, 0.5] {
                let v = [x, -y, z];
                let got = f(v);
                if !got.iter().all(|g| g.is_finite()) || !encode_agrees(v, got) {
                    wrong += 1;
                }
            }
        }
    }
    (worst, turn, wrong)
}

pub fn decode_errors(f: fn(V2) -> V3) -> f64 {
    let mut rng = Rng::seeded(0xdec0);
    let mut worst = 0.0f64;
    for _ in 0..200_000 {
        let e = [rng.signed(), rng.signed()];
        let got = f(e);
        worst = worst.max(got.iter().zip(decode_oracle(e)).map(|(&g, x)| (f64::from(g) - x).abs()).fold(0.0, f64::max));
    }
    worst / f64::from(f32::EPSILON)
}
