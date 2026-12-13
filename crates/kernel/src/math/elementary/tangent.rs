use std::f64::consts::{FRAC_2_PI, FRAC_PI_2, FRAC_PI_4};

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

/// `tan(x)` for `|x| >= 2^20`, and NaN for infinities and NaNs.
#[inline(never)]
fn large_tan(x: f32, magnitude: u32) -> f32 {
    if !x.is_finite() {
        return f32::NAN;
    }
    // Payne–Hanek reduction with 96 bits of 2/π chosen by the exponent, adapted from Arm
    // optimized-routines math/sincosf.h `reduce_large` (Copyright (c) 2018-2024, Arm Limited,
    // MIT license, reproduced in integra-math's trig.rs). The low 64 bits of
    // significand · 2^(exponent mod 8) · window hold x · 2/π modulo 4 with 62 fraction bits; the
    // integer part above them is a multiple of four and drops out. For every binary32 from 2^20
    // up this rounds to the same results as a 192-bit reduction.
    let first = ((magnitude >> 26) & 15) as usize;
    let significand = ((magnitude & 0x007f_ffff) | 0x0080_0000) << ((magnitude >> 23) & 7);
    let top = u64::from(significand.wrapping_mul(TWO_OVER_PI_WINDOWS[first]));
    let middle = u64::from(significand) * u64::from(TWO_OVER_PI_WINDOWS[first + 4]);
    let bottom = u64::from(significand) * u64::from(TWO_OVER_PI_WINDOWS[first + 8]);
    let turns = ((bottom >> 32) | (top << 32)).wrapping_add(middle);
    // Round to the nearest quarter turn and keep the signed remainder.
    let quarter = turns.wrapping_add(1 << 61) >> 62;
    let fraction = turns.wrapping_sub(quarter << 62) as i64;
    let r = (fraction as f64) * (FRAC_PI_2 / (1u64 << 62) as f64);
    // Odd quarter turns give -d / n, and a negative x negates the result. Out of line the
    // compiler turns selects into branches, which random large angles mispredict: use masks.
    let (n, d) = reduced(r);
    let mask = 0u64.wrapping_sub(quarter & 1);
    let exchange = (n.to_bits() ^ d.to_bits()) & mask;
    let numerator = f64::from_bits(n.to_bits() ^ exchange ^ (mask & (1 << 63)));
    let value = (numerator / f64::from_bits(d.to_bits() ^ exchange)) as f32;
    f32::from_bits(value.to_bits() ^ (x.to_bits() & 0x8000_0000))
}

// 2/π from bit 8i on, 32 bits at a time: entry i is bits 8i..8i+32 of its binary expansion.
// The magnitude's top four exponent bits pick the first word; 2^20 and above use entries 2..23.
#[rustfmt::skip]
static TWO_OVER_PI_WINDOWS: [u32; 24] = [
    0x0000_00a2, 0x0000_a2f9, 0x00a2_f983, 0xa2f9_836e, 0xf983_6e4e, 0x836e_4e44, 0x6e4e_4415, 0x4e44_1529,
    0x4415_29fc, 0x1529_fc27, 0x29fc_2757, 0xfc27_57d1, 0x2757_d1f5, 0x57d1_f534, 0xd1f5_34dd, 0xf534_ddc0,
    0x34dd_c0db, 0xddc0_db62, 0xc0db_6295, 0xdb62_9599, 0x6295_993c, 0x9599_3c43, 0x993c_4390, 0x3c43_9041,
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tangent_retains_the_remainder_at_poles_and_large_angles() {
        for x in [std::f32::consts::FRAC_PI_2, 128_679.64, 1_048_576.0_f32.next_down(), 1_048_576.0, 1e20, f32::MAX] {
            for x in [x, -x] {
                let want = f64::from(x).tan() as f32;
                assert!(tan(x).to_bits().abs_diff(want.to_bits()) <= 1, "tan({x}) vs {want}");
            }
        }
        assert_eq!(tan(-0.0).to_bits(), 0);
        assert!(tan(f32::INFINITY).is_nan());
        assert!(tan(f32::NAN).is_nan());
    }
}
