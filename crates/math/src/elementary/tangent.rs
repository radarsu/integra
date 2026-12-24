use std::f64::consts::{FRAC_2_PI, FRAC_PI_4};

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
    let (r, quarter) = super::reduce_huge(magnitude);
    // Odd quarter turns give -d / n, and a negative x negates the result. Out of line the
    // compiler turns selects into branches, which random large angles mispredict: use masks.
    let (n, d) = reduced(r);
    let mask = 0u64.wrapping_sub(quarter & 1);
    let exchange = (n.to_bits() ^ d.to_bits()) & mask;
    let numerator = f64::from_bits(n.to_bits() ^ exchange ^ (mask & (1 << 63)));
    let value = (numerator / f64::from_bits(d.to_bits() ^ exchange)) as f32;
    f32::from_bits(value.to_bits() ^ (x.to_bits() & 0x8000_0000))
}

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
