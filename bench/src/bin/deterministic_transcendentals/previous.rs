//! Frozen production for the arena's "previous" column: the inverse trigonometry as it stood at
//! the start of the 2026-11-24 WebAssembly pass (sub-salt-7axj), and the other operations as at the
//! start of the 2026-11-24 second pass (before the 128-bin logarithm, the quadratic power
//! exponential and the large-tangent change), plus a deterministic binary64 logarithm for the
//! verification corpus.
#![allow(clippy::excessive_precision)]
use std::f64::consts::{FRAC_2_PI, FRAC_PI_2, FRAC_PI_4, FRAC_PI_6, LN_2};
use std::hint::select_unpredictable as select;

#[inline]
pub fn hypot(x: f32, y: f32) -> f32 {
    let (x, y) = (f64::from(x), f64::from(y));
    (x * x + y * y).sqrt() as f32
}

const SIGN: u64 = 1 << 63;
const TAN_PI_12: f64 = 0.267_949_192_431_122_7;
const SQRT_3: f64 = 1.732_050_807_568_877_2;

/// The angle whose tangent is `y / x`, in the quadrant of `(x, y)`: radians in `[-π, π]`.
#[inline]
pub fn atan2(y: f32, x: f32) -> f32 {
    if let Some(angle) = off_axis(y, x) {
        return angle;
    }
    general_atan2(y, x)
}

/// [`atan2`] without the axis exits.
#[inline(always)]
fn general_atan2(y: f32, x: f32) -> f32 {
    let (y, x) = (f64::from(y), f64::from(x));
    let (ax, ay) = (x.abs(), y.abs());
    let west = x.to_bits() & SIGN;
    let south = y.to_bits() & SIGN;
    // 0, or π for the west half-plane (π/2 + π/2 is exact).
    let half_turn = FRAC_PI_2 - flip(FRAC_PI_2, west);
    let (num, den, base) = octant(ax, ay, west, half_turn);
    let r = flip(num, south) / den;
    let angle = atan_add(flip(base, south), r);
    // Both zero divide 0 by 0 above; they keep ±0, or ±π west of the origin.
    select(ax + ay == 0.0, flip(half_turn, south), angle) as f32
}

/// The angle whose tangent is `x`, radians in `[-π/2, π/2]`.
#[inline]
pub fn atan(x: f32) -> f32 {
    let x = f64::from(x);
    let t = x.abs();
    let sign = x.to_bits() & SIGN;
    let swap = t > 1.0;
    let small = if t < 1.0 { t } else { 1.0 };
    let large = if t < 1.0 { 1.0 } else { t };
    // Above tan(π/12), atan(t) = π/6 + atan((t·√3 - 1)/(√3 + t)); above 1, π/2 - atan(1/t). Both
    // fold into one quotient, whose sign the fold and x decide before the division.
    let shift = small > large * TAN_PI_12;
    let turn = if swap { SIGN } else { 0 };
    let base = flip(select(swap, FRAC_PI_2, 0.0) + flip(select(shift, FRAC_PI_6, 0.0), turn), sign);
    let num = select(shift, small * SQRT_3 - large, small);
    let den = select(shift, large * SQRT_3 + small, large);
    let r = flip(num, turn ^ sign) / den;
    // w >= 2^-298 for every nonzero input, so no power of w is subnormal.
    let w = r * r;
    // At -0 the correction is +0 (q < 0), so atan(-0) = (-0 + -0) + +0 = +0 as before.
    ((base + r) + (r * w) * atan_correction(w)) as f32
}

/// The angle whose sine is `x` (clamped to `[-1, 1]`), radians in `[-π/2, π/2]`.
#[inline]
pub fn asin(x: f32) -> f32 {
    let sign = f64::from(x).to_bits() & SIGN;
    // ±π/2 above 1/2. Below, +0, so asin(-0) = +0 + -0 = +0 as before.
    let (z, s, a) = arc_terms(x, flip(FRAC_PI_2, sign), 0.0);
    ((a + s) + (s * z) * arc_correction(z)) as f32
}

/// The angle whose cosine is `x` (clamped to `[-1, 1]`), radians in `[0, π]`.
#[inline]
pub fn acos(x: f32) -> f32 {
    let sign = f64::from(x).to_bits() & SIGN;
    // π/2 - asin(x): π/2 below 1/2; above, 0 for positive x and π for negative.
    let (z, s, a) = arc_terms(x, FRAC_PI_2 - flip(FRAC_PI_2, sign), FRAC_PI_2);
    ((a - s) - (s * z) * arc_correction(z)) as f32
}

/// `v` with its sign flipped where `sign` has the sign bit set.
#[inline(always)]
fn flip(v: f64, sign: u64) -> f64 {
    f64::from_bits(v.to_bits() ^ sign)
}

/// Off the y axis, or the negative x axis, by less than 2^-27 of the radius (an exponent gap of 28
/// or more), the full evaluation rounds to the binary32 π/2 or π: their nearest rounding midpoints
/// are 2^-25.9 and 2^-24.9 away. So these angles need no division. The bounds exclude NaN.
#[inline(always)]
fn off_axis(y: f32, x: f32) -> Option<f32> {
    let (bx, by) = (x.to_bits() & 0x7fff_ffff, y.to_bits() & 0x7fff_ffff);
    let south = y.to_bits() & 0x8000_0000;
    if by <= 0x7f80_0000 && by >= bx + (28 << 23) {
        return Some(f32::from_bits(std::f32::consts::FRAC_PI_2.to_bits() | south));
    }
    if bx <= 0x7f80_0000 && x.is_sign_negative() && bx >= by + (28 << 23) {
        return Some(f32::from_bits(std::f32::consts::PI.to_bits() | south));
    }
    None
}

/// Folds `(|x|, |y|)` into the first octant and shifts by π/6 above tan(π/12), applying the angle
/// addition formula to the components so one division remains. Returns the quotient's numerator
/// (with the fold's sign) and denominator, and the angle the reduced arc tangent is added to.
/// Branches rather than masks: a lone call, which is how the rules call `atan2`, then runs only
/// the half it needs.
#[inline(always)]
fn octant(ax: f64, ay: f64, west: u64, half_turn: f64) -> (f64, f64, f64) {
    let (small, large, swap) = if ay > ax { (ax, ay, true) } else { (ay, ax, false) };
    let turn = if swap { SIGN } else { 0 } ^ west;
    let quadrant = if swap { FRAC_PI_2 } else { half_turn };
    if small > large * TAN_PI_12 {
        (flip(small * SQRT_3 - large, turn), large * SQRT_3 + small, quadrant + flip(FRAC_PI_6, turn))
    } else {
        (flip(small, turn), large, quadrant + flip(0.0, turn))
    }
}

/// `base + atan(r)`. Below w = 2^-54 the correction is under half an ulp of `base + r`, so it is
/// skipped: the branch saves the polynomial's latency on a lone call, and in a vectorised loop,
/// where both sides run, the floor keeps every power of w normal for ratios down to 2^-277.
/// + 0.0 turns the ±0 of the positive x axis into +0, as the (negative) correction would.
#[inline(always)]
fn atan_add(base: f64, r: f64) -> f64 {
    const FLOOR: f64 = f64::from_bits((1023 - 128) << 52);
    let w = r * r;
    let near = base + r;
    let floored = if w < FLOOR { FLOOR } else { w };
    if w < 1.0 / (1u64 << 54) as f64 { near + 0.0 } else { near + (r * w) * atan_correction(floored) }
}

/// `(atan(√w)/√w - 1)/w` on `[0, tan²(π/12)]`: weighted minimax fit of degree 3, relative error
/// of the arc tangent below 2^-30.8. Estrin's scheme, so the powers are independent.
#[inline(always)]
fn atan_correction(w: f64) -> f64 {
    const C0: f64 = -0.333_333_203_123_617_25;
    const C1: f64 = 0.199_979_940_755_517_5;
    const C2: f64 = -0.141_981_387_592_907_46;
    const C3: f64 = 0.096_299_315_080_796_88;
    let w2 = w * w;
    (C0 + C1 * w) + w2 * (C2 + C3 * w)
}

/// The magnitude of `x`, clamped to 1 (NaN stays NaN).
#[inline(always)]
fn unit_magnitude(x: f32) -> f64 {
    let a = f64::from(x.abs());
    if a > 1.0 { 1.0 } else { a }
}

/// The reduction shared by asin and acos. Below |x| = 1/2, z = x² and asin|x| = √z·(1 + z·q(z));
/// above, z = (1 - |x|)/2 and asin|x| = π/2 - 2√z·(1 + z·q(z)). Returns z, s = ±b·√z (b = 1
/// below and -2 above, signed like x) and the constant `upper` or `lower` of the half, so the
/// result is (a + s) + (s·z)·q(z) with every constant applied while q is evaluated.
#[inline(always)]
fn arc_terms(x: f32, upper: f64, lower: f64) -> (f64, f64, f64) {
    #[cfg(target_arch = "wasm32")]
    return arc_terms_branched(x, upper, lower);
    #[cfg(not(target_arch = "wasm32"))]
    arc_terms_masked(x, upper, lower)
}

#[cfg(any(not(target_arch = "wasm32"), test))]
#[inline(always)]
fn arc_terms_masked(x: f32, upper: f64, lower: f64) -> (f64, f64, f64) {
    let m = unit_magnitude(x);
    let above = m > 0.5;
    let sign = f64::from(x).to_bits() & SIGN;
    // √(m²) = m exactly for a binary32 m, so one square root serves both halves.
    let z = select(above, (1.0 - m) * 0.5, m * m);
    let s = flip(select(above, -2.0, 1.0), sign) * z.sqrt();
    (z, s, select(above, upper, lower))
}

/// [`arc_terms_masked`] as a branch: below 1/2 there is no square root.
#[cfg(any(target_arch = "wasm32", test))]
#[inline(always)]
fn arc_terms_branched(x: f32, upper: f64, lower: f64) -> (f64, f64, f64) {
    let m = unit_magnitude(x);
    let sign = f64::from(x).to_bits() & SIGN;
    if m > 0.5 {
        let z = (1.0 - m) * 0.5;
        (z, flip(-2.0, sign) * z.sqrt(), upper)
    } else {
        (m * m, flip(m, sign), lower)
    }
}

/// `(asin(√z)/√z - 1)/z` on `[0, 1/4]`: weighted minimax fit of degree 5, relative error of
/// asin and acos below 2^-30.6. The deepest power, z⁵, is subnormal only for subnormal inputs,
/// where it costs time but not accuracy.
#[inline(always)]
fn arc_correction(z: f64) -> f64 {
    const C0: f64 = 0.166_666_622_198_220_54;
    const C1: f64 = 0.075_004_290_838_935_19;
    const C2: f64 = 0.044_523_616_096_517_796;
    const C3: f64 = 0.031_799_506_912_402_98;
    const C4: f64 = 0.014_335_053_301_911_49;
    const C5: f64 = 0.037_806_361_535_886_554;
    let z2 = z * z;
    let z4 = z2 * z2;
    ((C0 + C1 * z) + z2 * (C2 + C3 * z)) + z4 * (C4 + C5 * z)
}

/// Tangent of `x` radians, within one f32 ULP. Either zero maps to positive zero.
#[inline]
pub fn tan(x: f32) -> f32 {
    let angle = f64::from(x);
    let magnitude = x.to_bits() & 0x7fff_ffff;
    if magnitude <= (FRAC_PI_4 as f32).next_down().to_bits() {
        let (n, d) = reduced(angle);
        return (n / d + 0.0) as f32;
    }
    if magnitude >= 1_048_576.0_f32.to_bits() {
        return large_tan(x, magnitude);
    }

    // The 33-bit high part of pi/2 times the at-most-20-bit quarter turn count
    // is exact. Subtract the low part separately for accuracy near a pole.
    const BIAS: f64 = (3u64 << 51) as f64;
    let biased = angle * FRAC_2_PI + BIAS;
    let turns = biased - BIAS;
    let r = (angle - turns * 1.570_796_326_734_125_6) - turns * 6.077_100_506_506_192e-11;
    with_parity(r, biased.to_bits() & 1 != 0)
}

/// Seventh convergent of Lambert's continued fraction for tan(r). Evaluate
/// the numerator and denominator independently on |r| <= pi/4.
#[inline]
fn reduced(r: f64) -> (f64, f64) {
    let z = r * r;
    let z2 = z * z;
    let n = (135_135.0 - 17_325.0 * z) + z2 * (378.0 - z);
    let d = (135_135.0 - 62_370.0 * z) + z2 * (3_150.0 - 28.0 * z);
    (r * n, d)
}

#[inline]
fn with_parity(r: f64, odd: bool) -> f32 {
    use std::hint::select_unpredictable;

    let (n, d) = reduced(r);
    (select_unpredictable(odd, -d, n) / select_unpredictable(odd, n, d)) as f32
}

#[cold]
fn large_tan(x: f32, magnitude: u32) -> f32 {
    if !x.is_finite() {
        return f32::NAN;
    }

    // Payne–Hanek reduction. Multiply the integer significand by floor(2^192 * 2/pi).
    // For x = significand * 2^(exponent - 23), the binary point is 215 - exponent
    // bits from the bottom of the product. We need just the integer's parity and
    // the top 64 fraction bits. Treat the fraction as signed to round to the nearest turn.
    let significand = u128::from((magnitude & 0x007f_ffff) | 0x0080_0000);
    let low = significand * 0xdb62_9599_3c43_9041;
    let mid = significand * 0xfc27_57d1_f534_ddc0 + (low >> 64);
    let high = significand * 0xa2f9_836e_4e44_1529 + (mid >> 64);
    let words = [low as u64, mid as u64, high as u64, (high >> 64) as u64];
    let exponent = (magnitude >> 23) - 127;
    let position = (151 - exponent) as usize;
    let limb = position / 64;
    let offset = position % 64;
    let window = u128::from(words[limb]) | (u128::from(words[limb + 1]) << 64);
    let fraction = (window >> offset) as i64;
    let odd = (words[limb + 1] >> offset) & 1 != 0;
    let r = (fraction as f64) * (FRAC_PI_2 / (1u128 << 64) as f64);
    let value = with_parity(r, odd ^ (fraction < 0));
    if x.is_sign_negative() { -value } else { value }
}

const NEAR_MIN: u32 = (1.0f32 - 1.0 / 256.0).to_bits();
const NEAR_MAX: u32 = (1.0f32 + 1.0 / 256.0).to_bits();

/// The natural logarithm of `x`: NaN below zero, minus infinity at zero.
#[inline]
pub fn ln(x: f32) -> f32 {
    let bits = x.to_bits();
    if bits.wrapping_sub(NEAR_MIN) <= NEAR_MAX - NEAR_MIN {
        let r = f64::from(x) - 1.0;
        return (r * log1p_over_r(r)) as f32;
    }
    if bits.wrapping_sub(0x0080_0000) >= 0x7f00_0000 {
        return ln_special(x);
    }
    let (anchor, r) = log2_anchor(bits);
    (anchor * LN_2 + r * log1p_over_r(r)) as f32
}

#[cold]
fn ln_special(x: f32) -> f32 {
    if x == 0.0 {
        return f32::NEG_INFINITY;
    }
    if x < 0.0 || x.is_nan() {
        return f32::NAN;
    }
    if x.is_infinite() {
        return x;
    }
    (log2_scaled_subnormal(x.to_bits()) * (LN_2 / 128.0)) as f32
}

/// `x` to the power `y`, for `x >= 0` (NaN for a negative base): `0^0` is 1, `0^y` is 0 for
/// positive `y` and infinity for negative.
#[inline]
pub fn powf(x: f32, y: f32) -> f32 {
    let bits = x.to_bits();
    // Positive normal bases and finite exponents cover the common path.
    if bits.wrapping_sub(0x0080_0000) >= 0x7f00_0000 || !y.is_finite() {
        return powf_special(x, y);
    }
    let y = f64::from(y);
    let z = if bits.wrapping_sub(NEAR_MIN) <= NEAR_MAX - NEAR_MIN {
        // Both sides of 1 have an exact residual and need no table lookup.
        let r = f64::from(x) - 1.0;
        ((r * y) * (128.0 / LN_2)) * log1p_over_r(r)
    } else {
        y * log2_scaled(bits)
    };
    exp2_saturating(z)
}

#[cold]
fn powf_special(x: f32, y: f32) -> f32 {
    if x.is_nan() || y.is_nan() || x < 0.0 {
        return f32::NAN;
    }
    if y == 0.0 || x == 1.0 {
        return 1.0;
    }
    if x == 0.0 || x.is_infinite() || y.is_infinite() {
        return if (x > 1.0) == y.is_sign_positive() { f32::INFINITY } else { 0.0 };
    }

    exp2_saturating(f64::from(y) * log2_scaled_subnormal(x.to_bits()))
}

#[inline]
fn log2_scaled_subnormal(bits: u32) -> f64 {
    // Move the leading bit of a positive subnormal into the implicit leading
    // bit of a normal significand. The same shift makes its biased exponent 1.
    let shift = bits.leading_zeros() - 8;
    log2_scaled(bits << shift) - f64::from(shift) * 128.0
}

#[inline]
fn exp2_saturating(z: f64) -> f32 {
    if z > 128.0 * 128.0 {
        return f32::INFINITY;
    }
    if z < -150.0 * 128.0 {
        return 0.0;
    }
    exp2_scaled(z)
}

/// `128 * log2(x)` for the bits of a positive normal binary32 value.
#[inline]
fn log2_scaled(bits: u32) -> f64 {
    if bits & 0x007f_ffff == 0 {
        let exponent = (bits >> 23) as i32 - 127;
        return f64::from(exponent) * 128.0;
    }
    let (anchor, r) = log2_anchor(bits);
    anchor * 128.0 + (r * (128.0 / LN_2)) * log1p_over_r(r)
}

/// Anchor in log2 space and the residual relative to its significand.
#[inline]
fn log2_anchor(bits: u32) -> (f64, f64) {
    let exponent = (bits >> 23) as i32 - 127;
    let fraction = bits & 0x007f_ffff;
    let index = ((fraction + (1 << 17)) >> 18) as usize;
    let (inverse, log) = LOG2_ANCHORS[index];
    let mantissa = f64::from(f32::from_bits(fraction | 0x3f80_0000));

    // Reduce around the nearest anchor. At either end of the table the
    // reciprocal is exact, retaining the small logarithm on both sides of 1.
    (f64::from(exponent) + log, mantissa * inverse - 1.0)
}

#[inline]
fn log1p_over_r(r: f64) -> f64 {
    let square = r * r;
    let a = 1.0 - r * 0.5;
    let b = (1.0 / 3.0) - r * 0.25;
    let c = (1.0 / 5.0) - r * (1.0 / 6.0);
    a + square * (b + square * c)
}

// Rounded binary64 (1/c, log2(c)) at c = 1 + i/32. This bounds |r| by 1/64.
const LOG2_ANCHORS: [(f64, f64); 33] = [
    (1.0, 0.0),
    (0.9696969696969697, 0.044394119358453436),
    (0.9411764705882353, 0.0874628412503394),
    (0.9142857142857143, 0.12928301694496647),
    (0.8888888888888888, 0.16992500144231237),
    (0.8648648648648649, 0.20945336562894978),
    (0.8421052631578947, 0.2479275134435855),
    (0.8205128205128205, 0.28540221886224837),
    (0.8, 0.32192809488736235),
    (0.7804878048780488, 0.3575520046180837),
    (0.7619047619047619, 0.3923174227787603),
    (0.7441860465116279, 0.42626475470209796),
    (0.7272727272727273, 0.45943161863729726),
    (0.7111111111111111, 0.4918530963296747),
    (0.6956521739130435, 0.5235619560570128),
    (0.6808510638297872, 0.5545888516776374),
    (0.6666666666666666, 0.5849625007211562),
    (0.6530612244897959, 0.6147098441152082),
    (0.64, 0.6438561897747247),
    (0.6274509803921569, 0.6724253419714956),
    (0.6153846153846154, 0.7004397181410922),
    (0.6037735849056604, 0.7279204545631992),
    (0.5925925925925926, 0.7548875021634686),
    (0.5818181818181818, 0.7813597135246596),
    (0.5714285714285714, 0.8073549220576041),
    (0.5614035087719298, 0.8328900141647416),
    (0.5517241379310345, 0.8579809951275721),
    (0.5423728813559322, 0.8826430493618412),
    (0.5333333333333333, 0.9068905956085185),
    (0.5245901639344263, 0.9307373375628862),
    (0.5161290322580645, 0.9541963103868752),
    (0.5079365079365079, 0.9772799234999164),
    (0.5, 1.0),
];
/// `2^(z/128)` after the caller has bounded the exponent.
#[inline]
fn exp2_scaled(z: f64) -> f32 {
    // Split z = k + r, with |r| <= 1/2. Adding the bias rounds to
    // an integer and encodes k in the low bits, including for negative k.
    const BIAS: f64 = (3u64 << 51) as f64;
    let biased = z + BIAS;
    let r = z - (biased - BIAS);
    let k = biased.to_bits();
    let scale = f64::from_bits(EXP2_FRACTIONS[k as usize & 127].wrapping_add(k << 45));

    // Cubic for exp(r * ln(2)/128). Project the fourth and fifth Taylor
    // terms onto the lower Chebyshev terms on [-1/2, 1/2].
    const STEP: f64 = LN_2 / 128.0;
    const SQUARE: f64 = STEP * STEP;
    const FOURTH: f64 = SQUARE * SQUARE / 24.0;
    const FIFTH: f64 = SQUARE * SQUARE * STEP / 120.0;
    const C0: f64 = 1.0 - FOURTH / 128.0;
    const C1: f64 = STEP - FIFTH * (5.0 / 256.0);
    const C2: f64 = SQUARE / 2.0 + FOURTH / 4.0;
    const C3: f64 = SQUARE * STEP / 6.0 + FIFTH * (5.0 / 16.0);
    let reduced = C0 + r * (C1 + r * (C2 + C3 * r));
    (scale * reduced) as f32
}

// Bits of round-to-nearest binary64 2^(j/128), minus j << 45. Adding
// k << 45 back folds the table index and the power-of-two exponent together.
#[rustfmt::skip]
const EXP2_FRACTIONS: [u64; 128] = [
    0x3ff0000000000000, 0x3feff63da9fb3335, 0x3fefec9a3e778061, 0x3fefe315e86e7f85,
    0x3fefd9b0d3158574, 0x3fefd06b29ddf6de, 0x3fefc74518759bc8, 0x3fefbe3ecac6f383,
    0x3fefb5586cf9890f, 0x3fefac922b7247f7, 0x3fefa3ec32d3d1a2, 0x3fef9b66affed31b,
    0x3fef9301d0125b51, 0x3fef8abdc06c31cc, 0x3fef829aaea92de0, 0x3fef7a98c8a58e51,
    0x3fef72b83c7d517b, 0x3fef6af9388c8dea, 0x3fef635beb6fcb75, 0x3fef5be084045cd4,
    0x3fef54873168b9aa, 0x3fef4d5022fcd91d, 0x3fef463b88628cd6, 0x3fef3f49917ddc96,
    0x3fef387a6e756238, 0x3fef31ce4fb2a63f, 0x3fef2b4565e27cdd, 0x3fef24dfe1f56381,
    0x3fef1e9df51fdee1, 0x3fef187fd0dad990, 0x3fef1285a6e4030b, 0x3fef0cafa93e2f56,
    0x3fef06fe0a31b715, 0x3fef0170fc4cd831, 0x3feefc08b26416ff, 0x3feef6c55f929ff1,
    0x3feef1a7373aa9cb, 0x3feeecae6d05d866, 0x3feee7db34e59ff7, 0x3feee32dc313a8e5,
    0x3feedea64c123422, 0x3feeda4504ac801c, 0x3feed60a21f72e2a, 0x3feed1f5d950a897,
    0x3feece086061892d, 0x3feeca41ed1d0057, 0x3feec6a2b5c13cd0, 0x3feec32af0d7d3de,
    0x3feebfdad5362a27, 0x3feebcb299fddd0d, 0x3feeb9b2769d2ca7, 0x3feeb6daa2cf6642,
    0x3feeb42b569d4f82, 0x3feeb1a4ca5d920f, 0x3feeaf4736b527da, 0x3feead12d497c7fd,
    0x3feeab07dd485429, 0x3feea9268a5946b7, 0x3feea76f15ad2148, 0x3feea5e1b976dc09,
    0x3feea47eb03a5585, 0x3feea34634ccc320, 0x3feea23882552225, 0x3feea155d44ca973,
    0x3feea09e667f3bcd, 0x3feea012750bdabf, 0x3fee9fb23c651a2f, 0x3fee9f7df9519484,
    0x3fee9f75e8ec5f74, 0x3fee9f9a48a58174, 0x3fee9feb564267c9, 0x3feea0694fde5d3f,
    0x3feea11473eb0187, 0x3feea1ed0130c132, 0x3feea2f336cf4e62, 0x3feea427543e1a12,
    0x3feea589994cce13, 0x3feea71a4623c7ad, 0x3feea8d99b4492ed, 0x3feeaac7d98a6699,
    0x3feeace5422aa0db, 0x3feeaf3216b5448c, 0x3feeb1ae99157736, 0x3feeb45b0b91ffc6,
    0x3feeb737b0cdc5e5, 0x3feeba44cbc8520f, 0x3feebd829fde4e50, 0x3feec0f170ca07ba,
    0x3feec49182a3f090, 0x3feec86319e32323, 0x3feecc667b5de565, 0x3feed09bec4a2d33,
    0x3feed503b23e255d, 0x3feed99e1330b358, 0x3feede6b5579fdbf, 0x3feee36bbfd3f37a,
    0x3feee89f995ad3ad, 0x3feeee07298db666, 0x3feef3a2b84f15fb, 0x3feef9728de5593a,
    0x3feeff76f2fb5e47, 0x3fef05b030a1064a, 0x3fef0c1e904bc1d2, 0x3fef12c25bd71e09,
    0x3fef199bdd85529c, 0x3fef20ab5fffd07a, 0x3fef27f12e57d14b, 0x3fef2f6d9406e7b5,
    0x3fef3720dcef9069, 0x3fef3f0b555dc3fa, 0x3fef472d4a07897c, 0x3fef4f87080d89f2,
    0x3fef5818dcfba487, 0x3fef60e316c98398, 0x3fef69e603db3285, 0x3fef7321f301b460,
    0x3fef7c97337b9b5f, 0x3fef864614f5a129, 0x3fef902ee78b3ff6, 0x3fef9a51fbc74c83,
    0x3fefa4afa2a490da, 0x3fefaf482d8e67f1, 0x3fefba1bee615a27, 0x3fefc52b376bba97,
    0x3fefd0765b6e4540, 0x3fefdbfdad9cbe14, 0x3fefe7c1819e90d8, 0x3feff3c22b8f71f1,
];

pub(super) fn ln_f64(x: f64) -> f64 {
    if x.is_nan() || x < 0.0 {
        return f64::NAN;
    }
    if x == 0.0 {
        return f64::NEG_INFINITY;
    }
    if x.is_infinite() {
        return f64::INFINITY;
    }
    // x = 2^e · m with m in [√½, √2): ln x = e·ln 2 + ln m. Every f32 is a normal f64, so the
    // exponent field holds e whole.
    let bits = x.to_bits();
    let mut e = ((bits >> 52) & 0x7ff) as i64 - 1023;
    let mut m = f64::from_bits((bits & ((1 << 52) - 1)) | (1023 << 52));
    if m > std::f64::consts::SQRT_2 {
        m *= 0.5;
        e += 1;
    }
    // ln m = 2·atanh(s), s = (m - 1) / (m + 1), |s| <= 0.172: the series to s¹⁹ is within 1e-16.
    let s = (m - 1.0) / (m + 1.0);
    let s2 = s * s;
    let mut sum = 0.0;
    let mut k = 19.0;
    while k >= 3.0 {
        sum = s2 * (1.0 / k + sum);
        k -= 2.0;
    }
    2.0 * s * (1.0 + sum) + e as f64 * LN_2
}
