//! Elementary functions (sines, arc tangents, exponentials, powers) the rules may call.
//!
//! The platform's own (`f32::sin`, `f32::powf`, ...) are library routines that differ between
//! targets: the server's C library and a browser's WebAssembly build round some inputs the other
//! way, so a rule calling them would compute different worlds on each and mispredict. These are
//! made of IEEE-754 basic operations only (`+ - * /`, `sqrt`, rounding to an integer), carried in
//! `f64` and rounded to `f32` once, so they are bit-identical on every target and within an ulp
//! or so of the exact value.

use std::f64::consts::{FRAC_PI_2, LN_2, PI};

mod inverse;
mod power;
mod tangent;
pub use inverse::{acos, asin, atan, atan2};
pub use power::{ln, powf};
pub use tangent::tan;

/// Bits of the largest binary32 below π/4.
const FRAC_PI_4_BELOW: u32 = 0x3f49_0fda;

/// Sine and cosine of `x` radians.
#[inline]
pub fn sin_cos(x: f32) -> (f32, f32) {
    // Below π/4 the nearest quarter turn is zero, so the reduced angle is x itself and the
    // polynomial needs no reduction. The integer test also sends NaNs and infinities to the
    // general path. Preserve the general path's +0 for either zero.
    if x.to_bits() & 0x7fff_ffff <= FRAC_PI_4_BELOW {
        return crate::trig::sin_cos_polynomial_f32(f64::from(x) + 0.0);
    }
    if x.to_bits() & 0x7fff_ffff < 0x4600_0000 {
        return crate::trig::sin_cos_reduced_f32(x);
    }
    // Keeping the rare large-input body out of the WASM loop avoids spills on
    // the unchanged small-angle path. Native loop vectorization favors inlining.
    large_sin_cos(x)
}

#[cfg_attr(target_arch = "wasm32", cold, inline(never))]
#[cfg_attr(not(target_arch = "wasm32"), inline)]
fn large_sin_cos(x: f32) -> (f32, f32) {
    let angle = f64::from(x);
    // Also catches both infinities and every NaN.
    if !(angle.abs() < ONE_PRODUCT_BELOW) {
        return huge_sin_cos(x);
    }
    // Into a quarter turn either side of zero: x = k·π/2 + r, |r| <= π/4 (plus rounding). The
    // bounded entry point above instead splits π/2 to preserve small remainders.
    let (k, quadrant) = nearest_quarter_turn(angle * (2.0 / PI));
    let (s, c) = crate::trig::sin_cos_polynomial_in_quadrant(angle - k * FRAC_PI_2, quadrant);
    (s as f32, c as f32)
}

/// Below this one `f64` product takes the turns out of an angle and leaves an f32's worth of the
/// rest. The product's rounding grows with the angle: from here on it is worse than an f32's, and
/// long before `f32::MAX` nothing of the angle within its turn is left.
const ONE_PRODUCT_BELOW: f64 = (1u32 << 29) as f64;

/// Sine and cosine from [`ONE_PRODUCT_BELOW`] up, and NaN for infinities and NaNs.
#[cold]
#[inline(never)]
fn huge_sin_cos(x: f32) -> (f32, f32) {
    if !x.is_finite() {
        return (f32::NAN, f32::NAN);
    }
    let (r, quarter) = reduce_huge(x.to_bits() & 0x7fff_ffff);
    let (s, c) = crate::trig::sin_cos_polynomial_in_quadrant(r, quarter as u32);
    ((if x < 0.0 { -s } else { s }) as f32, c as f32)
}

/// The angle whose bits are `magnitude` (positive, 2^20 or more, finite), less its nearest number of
/// quarter turns, and that number modulo four.
///
/// Payne–Hanek reduction with 96 bits of 2/π chosen by the exponent, adapted from Arm
/// optimized-routines math/sincosf.h `reduce_large` (Copyright (c) 2018-2024, Arm Limited, MIT
/// license, reproduced in `trig.rs`). The low 64 bits of significand · 2^(exponent mod 8) · window
/// hold x · 2/π modulo 4 with 62 fraction bits; the integer part above them is a multiple of four
/// and drops out. For every binary32 from 2^20 up the tangent this leaves rounds to the same
/// results as a 192-bit reduction's.
#[inline(always)]
fn reduce_huge(magnitude: u32) -> (f64, u64) {
    let first = ((magnitude >> 26) & 15) as usize;
    let significand = ((magnitude & 0x007f_ffff) | 0x0080_0000) << ((magnitude >> 23) & 7);
    let top = u64::from(significand.wrapping_mul(TWO_OVER_PI_WINDOWS[first]));
    let middle = u64::from(significand) * u64::from(TWO_OVER_PI_WINDOWS[first + 4]);
    let bottom = u64::from(significand) * u64::from(TWO_OVER_PI_WINDOWS[first + 8]);
    let turns = ((bottom >> 32) | (top << 32)).wrapping_add(middle);
    // Round to the nearest quarter turn and keep the signed remainder.
    let quarter = turns.wrapping_add(1 << 61) >> 62;
    let fraction = turns.wrapping_sub(quarter << 62) as i64;
    ((fraction as f64) * (FRAC_PI_2 / (1u64 << 62) as f64), quarter)
}

// 2/π from bit 8i on, 32 bits at a time: entry i is bits 8i..8i+32 of its binary expansion.
// The magnitude's top four exponent bits pick the first word; 2^20 and above use entries 2..23.
#[rustfmt::skip]
static TWO_OVER_PI_WINDOWS: [u32; 24] = [
    0x0000_00a2, 0x0000_a2f9, 0x00a2_f983, 0xa2f9_836e, 0xf983_6e4e, 0x836e_4e44, 0x6e4e_4415, 0x4e44_1529,
    0x4415_29fc, 0x1529_fc27, 0x29fc_2757, 0xfc27_57d1, 0x2757_d1f5, 0x57d1_f534, 0xd1f5_34dd, 0xf534_ddc0,
    0x34dd_c0db, 0xddc0_db62, 0xc0db_6295, 0xdb62_9599, 0x6295_993c, 0x9599_3c43, 0x993c_4390, 0x3c43_9041,
];

/// Sine of `x` radians.
#[inline]
pub fn sin(x: f32) -> f32 {
    sin_cos(x).0
}

/// Cosine of `x` radians.
#[inline]
pub fn cos(x: f32) -> f32 {
    sin_cos(x).1
}

/// `e` to the power `x`, within one f32 ULP.
#[inline]
pub fn exp(x: f32) -> f32 {
    let magnitude = x.to_bits() << 1;
    if magnitude <= 0.015625_f32.to_bits() << 1 {
        // |x| <= 2^-6 needs no range reduction. Fold the fifth Taylor term's
        // lower Chebyshev terms into the quartic to keep its rounding error small.
        const H2: f64 = 1.0 / 4096.0;
        const C1: f64 = 1.0 - (5.0 / 16.0) * H2 * H2 / 120.0;
        const C3: f64 = 1.0 / 6.0 + (5.0 / 4.0) * H2 / 120.0;
        let x = f64::from(x);
        let square = x * x;
        return ((1.0 + C1 * x) + square * ((0.5 + C3 * x) + square * (1.0 / 24.0))) as f32;
    }
    // Also catches both infinities and every NaN. At either finite limit the
    // rounded f32 result is already zero or infinity.
    if magnitude >= 128.0f32.to_bits() << 1 {
        return if x.is_nan() {
            f32::NAN
        } else if x.is_sign_negative() {
            0.0
        } else {
            f32::INFINITY
        };
    }

    exp2_scaled(f64::from(x) * (128.0 / LN_2))
}

/// `2^(z/128)` after the caller has bounded the exponent.
#[inline]
fn exp2_scaled(z: f64) -> f32 {
    // Split z = k + r, with |r| <= 1/2.
    let biased = z + EXP2_BIAS;
    let r = z - (biased - EXP2_BIAS);
    let scale = exp2_scale(biased);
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

/// Adding this to a binary64 below 2^51 in magnitude rounds it to an integer `k` and leaves `k` in
/// the low bits, including for negative `k`.
const EXP2_BIAS: f64 = (3u64 << 51) as f64;

/// `2^(k/128)` for `biased = EXP2_BIAS + k`.
#[inline]
fn exp2_scale(biased: f64) -> f64 {
    let k = biased.to_bits();
    f64::from_bits(EXP2_FRACTIONS[k as usize & 127].wrapping_add(k << 45))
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

/// `sqrt(x² + y²)`, without the overflow or rounding of computing it in `f32`.
#[inline]
pub fn hypot(x: f32, y: f32) -> f32 {
    let (x, y) = (x as f64, y as f64);
    (x * x + y * y).sqrt() as f32
}

/// Nearest integer number of quarter turns (ties to even), and its Euclidean remainder by 4, for
/// fewer than 2^51 of them.
#[inline]
fn nearest_quarter_turn(scaled: f64) -> (f64, u32) {
    // Throughout [2^52, 2^53), adjacent doubles are one integer apart. Adding 1.5·2^52 therefore
    // rounds scaled to an integer with IEEE ties-to-even, and the biased value's low two mantissa
    // bits already hold its quadrant. The bias is a multiple of four.
    const BIAS: f64 = (3u64 << 51) as f64;
    let biased = scaled + BIAS;
    // Restore negative zero from round_ties_even: it affects the sign of x - k·pi/2 at -0.
    ((biased - BIAS).copysign(scaled), (biased.to_bits() & 3) as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How many f32 steps apart two values are (0: the same).
    fn ulps(a: f32, b: f32) -> u32 {
        if a == b {
            return 0;
        }
        let key = |v: f32| {
            let i = v.to_bits() as i32;
            if i < 0 { i32::MIN - i } else { i }
        };
        key(a).abs_diff(key(b))
    }

    /// The exact value, rounded to f32: the f64 library's, which is within an f64 ulp.
    fn near(name: &str, x: f32, ours: f32, exact: f64, most: u32) {
        let exact = exact as f32;
        let off = ulps(ours, exact);
        assert!(off <= most || (ours - exact).abs() < 1e-7, "{name}({x}) = {ours}, exactly {exact}: {off} ulps");
    }

    fn inputs(from: f32, to: f32, count: u32) -> impl Iterator<Item = f32> {
        (0..=count).map(move |i| from + (to - from) * (i as f32 / count as f32))
    }

    #[test]
    fn sines_and_cosines_are_within_an_ulp() {
        for x in inputs(-200.0, 200.0, 400_000) {
            let (s, c) = sin_cos(x);
            near("sin", x, s, (x as f64).sin(), 1);
            near("cos", x, c, (x as f64).cos(), 1);
        }
        assert_eq!(sin_cos(0.0), (0.0, 1.0));
    }

    #[test]
    fn small_angle_limit_is_below_a_quarter_pi() {
        assert!(f64::from(f32::from_bits(FRAC_PI_4_BELOW)) < std::f64::consts::FRAC_PI_4);
        assert!(f64::from(f32::from_bits(FRAC_PI_4_BELOW + 1)) > std::f64::consts::FRAC_PI_4);
    }

    #[test]
    fn quadrant_reduction_preserves_small_remainders() {
        // Full-range bit enumeration lives in deterministic_trig --verify-reduced.
        let check = |x: f32| {
            let q = sin_cos(x);
            assert!(ulps(q.0, f64::from(x).sin() as f32) <= 1, "sin {x:?}: {q:?}");
            assert!(ulps(q.1, f64::from(x).cos() as f32) <= 1, "cos {x:?}: {q:?}");
        };
        for k in -5215..=5215 {
            for offset in [0.0, 0.5] {
                let x = ((k as f64 + offset) * FRAC_PI_2) as f32;
                for x in [x.next_down(), x, x.next_up()] {
                    if x.abs() < 8192.0 {
                        check(x);
                    }
                }
            }
        }
        for x in [f32::from_bits(0x457c_e5f1), 0.5, 8192.0f32.next_down()] {
            check(x);
            check(-x);
        }
    }

    #[test]
    fn small_angles_remain_within_one_ulp() {
        let check = |x: f32| {
            let actual = sin_cos(x);
            let exact = (f64::from(x).sin() as f32, f64::from(x).cos() as f32);
            assert!(ulps(actual.0, exact.0) <= 1 && ulps(actual.1, exact.1) <= 1, "{x:?}: {actual:?}, {exact:?}");
        };
        for x in [0.0f32, f32::from_bits(1), f32::MIN_POSITIVE, 0.5f32.next_down(), 0.5, 0.5f32.next_up()] {
            check(x);
            check(-x);
        }
        for exponent in 0..=126 {
            let x = f32::from_bits(exponent << 23);
            for x in [x.next_down(), x, x.next_up()] {
                check(x);
                check(-x);
            }
        }
        for x in inputs(-0.5, 0.5, 200_000) {
            check(x);
        }
        for x in [0.0, -0.0] {
            assert_eq!(sin_cos(x).0.to_bits(), 0);
        }
        let mut seed = 17u32;
        for _ in 0..100_000 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let x = f32::from_bits(seed % 0x3f00_0001);
            check(x);
            check(-x);
        }
    }

    #[test]
    fn quarter_turn_rounding_matches_even_ties_and_euclidean_quadrants() {
        let check = |scaled: f64| {
            let expected = scaled.round_ties_even();
            let (actual, quadrant) = nearest_quarter_turn(scaled);
            assert_eq!(actual.to_bits(), expected.to_bits(), "scaled {scaled:?}");
            assert_eq!(quadrant, expected.rem_euclid(4.0) as u32, "scaled {scaled:?}");
        };
        for k in -8192..=8192 {
            let halfway = k as f64 + 0.5;
            for scaled in [halfway.next_down(), halfway, halfway.next_up(), k as f64] {
                check(scaled);
            }
        }
        for scaled in [0.0, -0.0, f64::from(f32::MIN_POSITIVE), f64::from(f32::from_bits(1))] {
            check(scaled);
            check(-scaled);
        }
        // Every exponent it takes.
        for exponent in 0..=50 {
            let power = f64::from_bits(((exponent + 1023) as u64) << 52);
            for value in [power.next_down(), power, power.next_up()] {
                check(value);
                check(-value);
            }
        }
        let mut seed = 17u64;
        for _ in 0..100_000 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let scaled = f64::from(f32::from_bits(seed as u32)) * (2.0 / PI);
            if scaled.abs() < ONE_PRODUCT_BELOW {
                check(scaled);
            }
        }
    }

    #[test]
    fn sines_keep_the_angle_within_its_turn_at_every_size() {
        // Every exponent from the first whose product alone rounds worse than an f32's.
        for exponent in 29..=127u32 {
            let mut seed = exponent;
            for _ in 0..4096 {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let x = f32::from_bits((exponent + 127) << 23 | seed >> 9);
                for x in [x, -x] {
                    let (s, c) = sin_cos(x);
                    near("sin", x, s, f64::from(x).sin(), 1);
                    near("cos", x, c, f64::from(x).cos(), 1);
                }
            }
        }
        for x in [ONE_PRODUCT_BELOW as f32, f32::MAX, -f32::MAX] {
            near("sin", x, sin(x), f64::from(x).sin(), 1);
        }
        for x in [f32::INFINITY, f32::NEG_INFINITY, f32::NAN] {
            assert!(sin(x).is_nan() && cos(x).is_nan());
        }
    }

    #[test]
    fn arc_functions_are_within_an_ulp() {
        for x in inputs(-50.0, 50.0, 200_000) {
            near("atan", x, atan(x), (x as f64).atan(), 1);
        }
        for x in inputs(-1.0, 1.0, 200_000) {
            near("asin", x, asin(x), (x as f64).asin(), 1);
            near("acos", x, acos(x), (x as f64).acos(), 1);
        }
        for y in inputs(-3.0, 3.0, 300) {
            for x in inputs(-3.0, 3.0, 300) {
                near("atan2", y, atan2(y, x), (y as f64).atan2(x as f64), 1);
            }
        }
        assert_eq!(atan2(0.0, -1.0), std::f32::consts::PI);
        assert_eq!(atan2(1.0, 0.0), std::f32::consts::FRAC_PI_2);
    }

    #[test]
    fn inverse_trig_keeps_axes_and_clamps() {
        assert_eq!(atan2(-0.0, 1.0).to_bits(), 0);
        assert_eq!(atan2(-0.0, 0.0).to_bits(), (-0.0f32).to_bits());
        assert_eq!(atan2(-0.0, -0.0), -std::f32::consts::PI);
        assert!(atan2(f32::INFINITY, f32::NEG_INFINITY).is_nan());
        assert_eq!(atan(-0.0).to_bits(), 0);
        assert_eq!(asin(-0.0).to_bits(), 0);
        assert_eq!(asin(f32::NEG_INFINITY), -std::f32::consts::FRAC_PI_2);
        assert_eq!(acos(1.0f32.next_up()).to_bits(), 0);
        assert_eq!(acos((-1.0f32).next_down()), std::f32::consts::PI);
    }

    #[test]
    fn exponentials_and_powers_are_within_an_ulp() {
        for x in inputs(-80.0, 80.0, 400_000) {
            near("exp", x, exp(x), (x as f64).exp(), 1);
        }
        for x in inputs(1e-6, 1e4, 400_000) {
            near("ln", x, ln(x), (x as f64).ln(), 1);
        }
        for b in inputs(0.0, 100.0, 1000) {
            for e in inputs(-4.0, 4.0, 200) {
                near("powf", b, powf(b, e), (b as f64).powf(e as f64), 1);
            }
        }
        assert_eq!(powf(0.0, 0.0), 1.0);
        assert_eq!(powf(0.0, 2.0), 0.0);
        assert_eq!(powf(4.0, 0.5), 2.0);
        assert!(powf(-1.0, 2.0).is_nan());
        assert_eq!(hypot(3.0, 4.0), 5.0);
    }

    #[test]
    fn exponential_preserves_binary32_saturation() {
        assert_eq!(exp(f32::from_bits(0xc2cf_f1b4)).to_bits(), 1);
        assert_eq!(exp(f32::from_bits(0xc2cf_f1b5)).to_bits(), 0);
        assert!(exp(f32::from_bits(0x42b1_7217)).is_finite());
        assert_eq!(exp(f32::from_bits(0x42b1_7218)), f32::INFINITY);
        assert_eq!(exp(f32::NEG_INFINITY).to_bits(), 0);
        assert_eq!(exp(f32::INFINITY), f32::INFINITY);
        assert!(exp(f32::NAN).is_nan());
        assert_eq!(exp(-0.0), 1.0);
    }

    #[test]
    fn power_keeps_binary32_subnormals_and_special_values() {
        assert_eq!(powf(f32::from_bits(1), 1.0).to_bits(), 1);
        assert_eq!(powf(2.0, -150.0).to_bits(), 0);
        assert_eq!(powf(2.0, (-150.0f32).next_up()).to_bits(), 1);
        assert!(powf(2.0, 128.0f32.next_down()).is_finite());
        assert_eq!(powf(2.0, 128.0), f32::INFINITY);
        assert_eq!(powf(-0.0, -1.0), f32::INFINITY);
        assert_eq!(powf(0.5, f32::NEG_INFINITY), f32::INFINITY);
        assert_eq!(powf(1.0, f32::INFINITY), 1.0);
        assert!(powf(f32::NAN, 0.0).is_nan());
    }
}
