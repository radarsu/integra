//! Inverse trigonometry: `atan2`, `atan`, `asin` and `acos`.
//!
//! Each reduces its argument to a short interval, evaluates one division-free polynomial and rounds
//! to `f32` once. The polynomials are weighted minimax fits whose relative error is below 2^-30, so
//! every result is within an ulp of the exact value (at most 0.508 ulp, checked over every `f32`
//! input of the one-argument functions).
//!
//! `atan2` chooses its octant with branches, which loops over it vectorise as selects. In
//! WebAssembly it first returns ±π/2 or ±π without a division near those axes; natively those exits
//! would keep loops scalar, where random octants defeat the branch predictor, so they are left to
//! the full evaluation, which rounds to the same angles.
//!
//! `atan`'s fold and shift are branches, which loops over it vectorise as selects. So is the half
//! choice of `asin` and `acos` natively. In WebAssembly, where the rules call those two one at a
//! time, they instead pick a row of constants by an integer test on the binary32 bits, Rust's
//! libm's own shape: V8 folds every row load into the arithmetic as a memory operand where it
//! would rebuild each constant from an immediate, and a lone call runs no vector-loop dispatch.
//! Both shapes run the same operations on every input and return the same bits; the tests compare
//! them on every input.

use std::f64::consts::{FRAC_PI_2, FRAC_PI_6};
use std::hint::select_unpredictable as select;

const SIGN: u64 = 1 << 63;
const TAN_PI_12: f64 = 0.267_949_192_431_122_7;
const SQRT_3: f64 = 1.732_050_807_568_877_2;
/// `(atan(√w)/√w - 1)/w` on `[0, tan²(π/12)]`: weighted minimax fit of degree 3, relative error
/// of the arc tangent below 2^-30.8.
const ATAN_Q: [f64; 4] =
    [-0.333_333_203_123_617_25, 0.199_979_940_755_517_5, -0.141_981_387_592_907_46, 0.096_299_315_080_796_88];
/// `(asin(√z)/√z - 1)/z` on `[0, 1/4]`: weighted minimax fit of degree 5, relative error of asin
/// and acos below 2^-30.6.
const ARC_Q: [f64; 6] = [
    0.166_666_622_198_220_54,
    0.075_004_290_838_935_19,
    0.044_523_616_096_517_796,
    0.031_799_506_912_402_98,
    0.014_335_053_301_911_49,
    0.037_806_361_535_886_554,
];

/// The angle whose tangent is `y / x`, in the quadrant of `(x, y)`: radians in `[-π, π]`.
#[inline]
pub fn atan2(y: f32, x: f32) -> f32 {
    #[cfg(target_arch = "wasm32")]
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
    // Above 1, atan(t) = π/2 - atan(1/t); above tan(π/12), atan(t) = π/6 + atan((t·√3 - 1)/(√3
    // + t)). Both fold into one quotient, whose sign the fold and x decide before the division.
    // Branches, as in `atan2`'s octant: a lone call runs only its case, and loops over it
    // vectorise with both as selects.
    let (small, large, turn, quadrant) = if t > 1.0 { (1.0, t, SIGN, FRAC_PI_2) } else { (t, 1.0, 0, 0.0) };
    let (num, den, offset) = if small > large * TAN_PI_12 {
        (small * SQRT_3 - large, large * SQRT_3 + small, FRAC_PI_6)
    } else {
        (small, large, 0.0)
    };
    let base = flip(quadrant + flip(offset, turn), sign);
    let r = flip(num, turn ^ sign) / den;
    // w >= 2^-298 for every nonzero input, so no power of w is subnormal.
    let w = r * r;
    // At -0 the correction is +0 (q < 0), so atan(-0) = (-0 + -0) + +0 = +0 as before.
    ((base + r) + (r * w) * atan_correction(w)) as f32
}

/// The angle whose sine is `x` (clamped to `[-1, 1]`), radians in `[-π/2, π/2]`.
#[inline]
pub fn asin(x: f32) -> f32 {
    #[cfg(target_arch = "wasm32")]
    return asin_rows(x);
    #[cfg(not(target_arch = "wasm32"))]
    asin_branched(x)
}

/// The angle whose cosine is `x` (clamped to `[-1, 1]`), radians in `[0, π]`.
#[inline]
pub fn acos(x: f32) -> f32 {
    #[cfg(target_arch = "wasm32")]
    return acos_rows(x);
    #[cfg(not(target_arch = "wasm32"))]
    acos_branched(x)
}

/// [`asin`] with its half choice as a branch.
#[cfg(any(not(target_arch = "wasm32"), test))]
#[inline(always)]
fn asin_branched(x: f32) -> f32 {
    let v = f64::from(x);
    let sign = v.to_bits() & SIGN;
    // ±π/2 above 1/2. Below, +0, so asin(-0) = +0 + -0 = +0 as before.
    let (z, s, a) = arc_terms(v, sign, flip(FRAC_PI_2, sign), 0.0);
    ((a + s) + (s * z) * arc_correction(z)) as f32
}

/// [`acos`] with its half choice as a branch.
#[cfg(any(not(target_arch = "wasm32"), test))]
#[inline(always)]
fn acos_branched(x: f32) -> f32 {
    let v = f64::from(x);
    let sign = v.to_bits() & SIGN;
    // π/2 - asin(x): π/2 below 1/2; above, 0 for positive x and π for negative.
    let (z, s, a) = arc_terms(v, sign, FRAC_PI_2 - flip(FRAC_PI_2, sign), FRAC_PI_2);
    ((a - s) - (s * z) * arc_correction(z)) as f32
}

/// A row of [`asin`]'s or [`acos`]'s constants for one half: `c` and `h` (above 1/2, z = h·x + c,
/// which is (1 - |x|)/2 with h = ∓1/2 by the sign of x), `a` and `k` (s = k·w, where w is x itself
/// below 1/2 and √z above), and the correction's coefficients.
#[cfg(any(target_arch = "wasm32", test))]
struct ArcRow([f64; 10]);

#[cfg(any(target_arch = "wasm32", test))]
impl ArcRow {
    const fn new(c: f64, h: f64, a: f64, k: f64) -> Self {
        let q = ARC_Q;
        Self([c, h, a, k, q[0], q[1], q[2], q[3], q[4], q[5]])
    }
}

/// Rows below 1/2, above it for positive x, above it for negative x.
#[cfg(any(target_arch = "wasm32", test))]
static ASIN_ROWS: [ArcRow; 3] =
    [ArcRow::new(0.0, 0.0, 0.0, 1.0), ArcRow::new(0.5, -0.5, FRAC_PI_2, -2.0), ArcRow::new(0.5, 0.5, -FRAC_PI_2, 2.0)];
#[cfg(any(target_arch = "wasm32", test))]
static ACOS_ROWS: [ArcRow; 3] = [
    ArcRow::new(0.0, 0.0, FRAC_PI_2, 1.0),
    ArcRow::new(0.5, -0.5, 0.0, -2.0),
    ArcRow::new(0.5, 0.5, FRAC_PI_2 + FRAC_PI_2, 2.0),
];

/// [`asin`] with its constants from a row.
#[cfg(any(target_arch = "wasm32", test))]
#[inline(always)]
fn asin_rows(x: f32) -> f32 {
    let (a, s, z, q) = arc_row_terms(&ASIN_ROWS, x);
    ((a + s) + (s * z) * q) as f32
}

/// [`acos`] with its constants from a row.
#[cfg(any(target_arch = "wasm32", test))]
#[inline(always)]
fn acos_rows(x: f32) -> f32 {
    let (a, s, z, q) = arc_row_terms(&ACOS_ROWS, x);
    ((a - s) - (s * z) * q) as f32
}

/// [`arc_terms`] and [`arc_correction`] from a row, chosen by the binary32 bits: the same
/// operations, so the same a, s, z and q. NaN takes the upper half and stays NaN.
#[cfg(any(target_arch = "wasm32", test))]
#[inline(always)]
fn arc_row_terms(rows: &[ArcRow; 3], x: f32) -> (f64, f64, f64, f64) {
    let bits = x.to_bits();
    let v = f64::from(x);
    let (row, z, w) = if bits & 0x7fff_ffff > 0x3f00_0000 {
        let row = &rows[1 + (bits >> 31) as usize].0;
        let z = v * row[1] + row[0];
        let z = if z < 0.0 { 0.0 } else { z };
        (row, z, z.sqrt())
    } else {
        (&rows[0].0, v * v, v)
    };
    let (z2, q) = (z * z, &row[4..]);
    let z4 = z2 * z2;
    (row[2], w * row[3], z, ((z * q[1] + q[0]) + z2 * (z * q[3] + q[2])) + z4 * (z * q[5] + q[4]))
}

/// `v` with its sign flipped where `sign` has the sign bit set.
#[inline(always)]
fn flip(v: f64, sign: u64) -> f64 {
    f64::from_bits(v.to_bits() ^ sign)
}

/// Off the y axis, or the negative x axis, by less than 2^-27 of the radius (an exponent gap of 28
/// or more), the full evaluation rounds to the binary32 π/2 or π: their nearest rounding midpoints
/// are 2^-25.9 and 2^-24.9 away. So these angles need no division. The bounds exclude NaN.
#[cfg(any(target_arch = "wasm32", test))]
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

/// [`ATAN_Q`] at w by Estrin's scheme, so the powers are independent.
#[inline(always)]
fn atan_correction(w: f64) -> f64 {
    let [c0, c1, c2, c3] = ATAN_Q;
    let w2 = w * w;
    (c0 + c1 * w) + w2 * (c2 + c3 * w)
}

/// The reduction shared by asin and acos, for `v = x` and its sign bit. Up to |x| = 1/2, z = x²
/// and asin x = x·(1 + z·q(z)), so s = x. Above, z = (1 - |x|)/2 and asin|x| = π/2 -
/// 2√z·(1 + z·q(z)), so s = ∓2√z signed like x. Returns z, s and the constant `upper` or `lower`
/// of the half, so the result is (a + s) + (s·z)·q(z) with every constant applied while q is
/// evaluated.
///
/// A branch: a lone call runs only its half, with x itself below 1/2 and the signs on constants
/// above, and loops over it vectorise with the branch as a select. The test compares binary64
/// magnitudes, which keeps that vector body short (in WebAssembly's SIMD, integer bit tests widen
/// lane by lane); [`arc_row_terms`] is the same reduction for lone WebAssembly calls.
#[cfg(any(not(target_arch = "wasm32"), test))]
#[inline(always)]
fn arc_terms(v: f64, sign: u64, upper: f64, lower: f64) -> (f64, f64, f64) {
    let m = flip(v, sign);
    if m > 0.5 {
        // 1/2 - m/2 is (1 - m)/2 exactly up to m = 1. Past 1 it is negative and 0 stands for
        // the clamped magnitude 1; NaN fails the test above and stays NaN below.
        let z = 0.5 - 0.5 * m;
        let z = if z < 0.0 { 0.0 } else { z };
        (z, flip(-2.0, sign) * z.sqrt(), upper)
    } else {
        (v * v, v, lower)
    }
}

/// [`ARC_Q`] at z by Estrin's scheme. The deepest power, z⁵, is subnormal only for subnormal
/// inputs, where it costs time but not accuracy.
#[cfg(any(not(target_arch = "wasm32"), test))]
#[inline(always)]
fn arc_correction(z: f64) -> f64 {
    let [c0, c1, c2, c3, c4, c5] = ARC_Q;
    let z2 = z * z;
    let z4 = z2 * z2;
    ((c0 + c1 * z) + z2 * (c2 + c3 * z)) + z4 * (c4 + c5 * z)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn same(a: f32, b: f32) -> bool {
        a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan())
    }

    /// f32 steps between `got` and the binary64 oracle rounded to f32.
    fn ulps(got: f32, exact: f64) -> u32 {
        let exact = exact as f32;
        // Signed zeros follow integra's own rules, checked in the elementary tests.
        if same(got, exact) || got == exact {
            return 0;
        }
        assert!(got.is_sign_negative() == exact.is_sign_negative() || got == exact, "{got:?} vs {exact:?}");
        got.to_bits().abs_diff(exact.to_bits())
    }

    /// Every 4099th bit pattern, both signs: about two million inputs over every exponent.
    fn sweep() -> impl Iterator<Item = f32> {
        (0..=u32::MAX / 4099).map(|i| f32::from_bits(i * 4099))
    }

    fn pairs() -> impl Iterator<Item = (f32, f32)> {
        let mut seed = 0x3620_28fa_0769_6953u64;
        std::iter::repeat_with(move || {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            let (a, b) = ((seed >> 32) as u32, seed as u32);
            match seed >> 62 {
                0 | 1 => (f32::from_bits(a), f32::from_bits(b)),
                2 => (f32::from_bits(a & 0x807f_ffff | 0x3f00_0000), f32::from_bits(b & 0x807f_ffff | 0x3f00_0000)),
                // Exponent gaps up to ±31 around 1, where the axis exits begin.
                _ => (
                    f32::from_bits(a & 0x807f_ffff | ((96 + (a >> 24) % 64) << 23)),
                    f32::from_bits(b & 0x807f_ffff | (127 << 23)),
                ),
            }
        })
    }

    #[test]
    fn arc_functions_are_faithful_on_a_sweep() {
        for x in sweep() {
            for x in [x, -x] {
                if x.is_nan() || x == 0.0 {
                    continue;
                }
                let wide = f64::from(x);
                assert!(ulps(atan(x), wide.atan()) <= 1, "atan({x:?})");
                assert!(ulps(asin(x), wide.clamp(-1.0, 1.0).asin()) <= 1, "asin({x:?})");
                assert!(ulps(acos(x), wide.clamp(-1.0, 1.0).acos()) <= 1, "acos({x:?})");
            }
        }
    }

    /// The WebAssembly row forms of asin and acos against the native branch forms: the same bits
    /// over every exponent, around each range boundary and on the specials.
    #[test]
    fn row_forms_match_the_branch_forms() {
        let edges: [u32; 6] = [0, 0x0080_0000, 0x3f00_0000, 0x3f80_0000, 0x7f7f_ffff, 0x7f80_0000];
        let near = edges.into_iter().flat_map(|b| b.saturating_sub(64)..=b.saturating_add(64)).map(f32::from_bits);
        for x in sweep().chain(near).chain([f32::NAN, f32::INFINITY, f32::from_bits(1)]) {
            for x in [x, -x] {
                assert!(same(asin_rows(x), asin_branched(x)), "asin({x:?})");
                assert!(same(acos_rows(x), acos_branched(x)), "acos({x:?})");
            }
        }
    }

    /// [`row_forms_match_the_branch_forms`] on every binary32 input, on every core:
    /// `cargo test -p integra-kernel --lib -- --ignored row_forms_match_on_every_input`.
    #[test]
    #[ignore = "2^32 inputs"]
    fn row_forms_match_on_every_input() {
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get()) as u64;
        let chunk = (1u64 << 32).div_ceil(threads);
        std::thread::scope(|scope| {
            for t in 0..threads {
                scope.spawn(move || {
                    for bits in t * chunk..((t + 1) * chunk).min(1 << 32) {
                        let x = f32::from_bits(bits as u32);
                        assert!(same(asin_rows(x), asin_branched(x)), "asin({x:?})");
                        assert!(same(acos_rows(x), acos_branched(x)), "acos({x:?})");
                    }
                });
            }
        });
    }

    #[test]
    fn atan2_is_faithful_near_octant_and_shift_boundaries() {
        let t12 = TAN_PI_12;
        let mut seed = 99u32;
        for exponent in -149..=127 {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let x = f32::from_bits(seed & 0x007f_ffff | 0x3f80_0000) * 2f32.powi(exponent);
            if x == 0.0 || !x.is_finite() {
                continue;
            }
            for ratio in [1.0, t12, 1.0 / t12, 2f64.powi(-27), 2f64.powi(-28), 2f64.powi(27), 2f64.powi(28)] {
                let y0 = (f64::from(x) * ratio) as f32;
                if y0 == 0.0 || !y0.is_finite() {
                    continue;
                }
                for k in -8..=8 {
                    let y = f32::from_bits(y0.to_bits().wrapping_add_signed(k));
                    for (y, x) in [(y, x), (-y, x), (y, -x), (-y, -x)] {
                        let exact = f64::from(y).atan2(f64::from(x));
                        assert!(ulps(atan2(y, x), exact) <= 1, "atan2({y:?}, {x:?})");
                    }
                }
            }
        }
        for (y, x) in pairs().take(2_000_000) {
            if y.is_finite() && x.is_finite() && y != 0.0 && x != 0.0 {
                assert!(ulps(atan2(y, x), f64::from(y).atan2(f64::from(x))) <= 1, "atan2({y:?}, {x:?})");
            }
        }
    }

    /// The shortcuts of `atan2` (the skipped correction and the axis exits) against the full
    /// evaluation they stand for.
    #[test]
    fn atan2_shortcuts_match_the_full_evaluation() {
        let specials = [0.0, -0.0, 1.0, -1.0, f32::from_bits(1), f32::MAX, f32::INFINITY, -f32::INFINITY, f32::NAN];
        let corpus =
            pairs().take(4_000_000).chain(specials.iter().flat_map(|&y| specials.iter().map(move |&x| (y, x))));
        for (y, x) in corpus {
            let (yw, xw) = (f64::from(y), f64::from(x));
            let (ax, ay, west, south) = (xw.abs(), yw.abs(), xw.to_bits() & SIGN, yw.to_bits() & SIGN);
            let half_turn = FRAC_PI_2 - flip(FRAC_PI_2, west);
            let (num, den, base) = octant(ax, ay, west, half_turn);
            // The skipped correction changes no bit of the always-evaluated sum.
            let (base, r) = (flip(base, south), flip(num, south) / den);
            let w = r * r;
            let always = (base + r) + (r * w) * atan_correction(w.max(f64::from_bits((1023 - 128) << 52)));
            let skipped = atan_add(base, r);
            assert!(always.to_bits() == skipped.to_bits() || always.is_nan(), "correction at ({y:?}, {x:?})");
            if let Some(angle) = off_axis(y, x) {
                assert!(same(angle, general_atan2(y, x)), "axis exit at ({y:?}, {x:?})");
            }
        }
    }

    #[test]
    fn axis_exits_cover_the_axes_and_keep_signs() {
        assert_eq!(off_axis(1.0, 0.0), Some(std::f32::consts::FRAC_PI_2));
        assert_eq!(off_axis(-1.0, -0.0), Some(-std::f32::consts::FRAC_PI_2));
        assert_eq!(off_axis(-0.0, -1.0).map(f32::to_bits), Some((-std::f32::consts::PI).to_bits()));
        assert_eq!(off_axis(0.0, 1.0), None);
        assert_eq!(off_axis(f32::NAN, 1.0), None);
        assert_eq!(off_axis(1.0, f32::NAN), None);
        assert_eq!(off_axis(f32::INFINITY, 1.0), Some(std::f32::consts::FRAC_PI_2));
        // Just short of the gap: no exit.
        assert_eq!(off_axis(2f32.powi(27), 1.0), None);
        assert_eq!(off_axis(2f32.powi(28), 1.0), Some(std::f32::consts::FRAC_PI_2));
    }
}
