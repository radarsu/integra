//! Previous production deterministic sine/cosine, retained as the benchmark baseline.
use std::f64::consts::{FRAC_PI_2, PI};
#[inline]
pub fn sin_cos(x: f32) -> (f32, f32) {
    let (s, c) = sin_cos_f64(x as f64);
    (s as f32, c as f32)
}
fn sin_cos_f64(x: f64) -> (f64, f64) {
    if !x.is_finite() {
        return (f64::NAN, f64::NAN);
    }
    // Into a quarter turn either side of zero: x = k·π/2 + r, |r| <= π/4 (plus rounding). The
    // product k·π/2 loses no more than f32 inputs can tell for |x| up to thousands of radians.
    let k = (x * (2.0 / PI)).round_ties_even();
    let r = x - k * FRAC_PI_2;
    let r2 = r * r;
    // Taylor series, within 1e-11 of exact for |r| <= π/4.
    let s = r
        * (1.0
            + r2 * (-1.0 / 6.0
                + r2 * (1.0 / 120.0 + r2 * (-1.0 / 5040.0 + r2 * (1.0 / 362_880.0 + r2 * (-1.0 / 39_916_800.0))))));
    let c = 1.0
        + r2 * (-0.5
            + r2 * (1.0 / 24.0
                + r2 * (-1.0 / 720.0
                    + r2 * (1.0 / 40_320.0 + r2 * (-1.0 / 3_628_800.0 + r2 * (1.0 / 479_001_600.0))))));
    match (k.rem_euclid(4.0)) as u8 {
        0 => (s, c),
        1 => (c, -s),
        2 => (-s, -c),
        _ => (-c, s),
    }
}
