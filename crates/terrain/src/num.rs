//! The numeric building blocks every stage uses, chosen so results are bit-identical everywhere.
//!
//! Generation obeys the same rule as the simulation (`integra_kernel::math`): only IEEE-754 basic
//! operations, `sqrt` and `floor`, which are correctly rounded on every target. On top of that:
//! `min`/`max` are written as comparisons (the standard ones may differ in the sign of a zero
//! result between targets), there is no fused multiply-add, no iteration over hash maps and no
//! threads. Randomness is integer hashing or the shared seeded generator ([`integra_math::random`],
//! which the kernel's `Random` is).

use integra_math::random;

/// The smaller of two values (`a` when equal), the same on every target.
#[inline]
pub fn min(a: f32, b: f32) -> f32 {
    if b < a { b } else { a }
}

/// The larger of two values (`a` when equal), the same on every target.
#[inline]
pub fn max(a: f32, b: f32) -> f32 {
    if b > a { b } else { a }
}

#[inline]
pub fn clamp(x: f32, low: f32, high: f32) -> f32 {
    min(max(x, low), high)
}

#[inline]
pub fn clamp01(x: f32) -> f32 {
    clamp(x, 0.0, 1.0)
}

#[inline]
pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// The quintic fade `6t⁵ - 15t⁴ + 10t³` for `t` in 0..1: continuous slope and curvature across
/// the ends (how noise and cell blends meet smoothly).
#[inline]
pub fn fade(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

/// `(sin 2πt, cos 2πt)`, as polynomials: basic float operations and `floor` only, so they are
/// the same to the bit on every target, which the standard `sin` and `cos` are not. `t` is turns
/// (any finite value of the sizes noise phases have); it is taken to the nearest quarter turn,
/// leaving at most an eighth, where Taylor series through x⁹ (sine) and x⁸ (cosine) are as
/// close as single precision holds, then the quarter turns are put back by swapping signs.
#[inline]
pub fn sin_cos_turns(t: f32) -> (f32, f32) {
    let quarter = (t * 4.0 + 0.5).floor();
    let x = (t - quarter * 0.25) * std::f32::consts::TAU;
    let x2 = x * x;
    let sin = x * (1.0 + x2 * (-1.0 / 6.0 + x2 * (1.0 / 120.0 + x2 * (-1.0 / 5040.0 + x2 * (1.0 / 362_880.0)))));
    let cos = 1.0 + x2 * (-0.5 + x2 * (1.0 / 24.0 + x2 * (-1.0 / 720.0 + x2 * (1.0 / 40_320.0))));
    match (quarter as i64).rem_euclid(4) {
        0 => (sin, cos),
        1 => (cos, -sin),
        2 => (-sin, -cos),
        _ => (-cos, sin),
    }
}

/// Whether `x` lies in the closed range `[range[0], range[1]]`.
#[inline]
pub fn within(x: f32, range: [f32; 2]) -> bool {
    x >= range[0] && x <= range[1]
}

/// A 32-bit integer hash of a seed and two lattice coordinates (murmur3-style multiply-xorshift
/// rounds, one coordinate at a time): what noise is built on.
#[inline]
pub fn hash2(seed: u32, x: i32, y: i32) -> u32 {
    hash2_y(hash2_x(seed, x), y)
}

/// The first half of [`hash2`]: the seed and `x` mixed. Lattice corners sharing an `x` share it.
#[inline]
pub fn hash2_x(seed: u32, x: i32) -> u32 {
    let mut h = seed.wrapping_add(0x9E37_79B9);
    h ^= x as u32;
    h = h.wrapping_mul(0x85EB_CA6B);
    h ^ (h >> 13)
}

/// The second half of [`hash2`]: `y` mixed into [`hash2_x`]'s result.
#[inline]
pub fn hash2_y(hx: u32, y: i32) -> u32 {
    let mut h = hx ^ y as u32;
    h = h.wrapping_mul(0xC2B2_AE35);
    h ^= h >> 16;
    h = h.wrapping_mul(0x27D4_EB2F);
    h ^ (h >> 15)
}

/// A 64-bit seed for one purpose (`salt`) derived from a map seed: each stage, layer and cell
/// draws from its own stream, so changing one never shifts the numbers another sees. It is the
/// shared finalizer ([`random::mix`]) of `seed ^ salt·γ` itself (the `γ` [`random::mix`] adds
/// taken off first).
#[inline]
pub fn derive(seed: u64, salt: u64) -> u64 {
    random::mix((seed ^ salt.wrapping_mul(random::GOLDEN)).wrapping_sub(random::GOLDEN))
}

/// A salt from a name, for [`derive`] ([`integra_math::hash::fnv64`]).
pub fn salt(name: &str) -> u64 {
    integra_math::hash::fnv64(name.as_bytes())
}

/// The bearing of `(along, aside)` in turns, 0..1: 0 along `along`, a quarter along `aside`
/// (`atan2(aside, along) / 2π`, taken round to 0..1). Basic float operations only, so the same
/// to the bit on every target, as the standard `atan2` is not: the angle is folded into the first
/// eighth (`atan(t) = π/4 + atan((t - 1)/(t + 1))` past tan π/8) and its arctangent's series
/// summed through x¹⁵, within 2e-7 radians.
#[inline]
pub fn turns(along: f32, aside: f32) -> f32 {
    let (ax, ay) = (if along < 0.0 { -along } else { along }, if aside < 0.0 { -aside } else { aside });
    let (lo, hi) = if ax < ay { (ax, ay) } else { (ay, ax) };
    if hi == 0.0 {
        return 0.0;
    }
    let t = lo / hi;
    let (u, base) = if t > 0.414_213_57 { ((t - 1.0) / (t + 1.0), std::f32::consts::FRAC_PI_4) } else { (t, 0.0) };
    let u2 = u * u;
    let series = u
        * (1.0
            + u2 * (-1.0 / 3.0
                + u2 * (1.0 / 5.0
                    + u2 * (-1.0 / 7.0 + u2 * (1.0 / 9.0 + u2 * (-1.0 / 11.0 + u2 * (1.0 / 13.0 - u2 / 15.0)))))));
    let mut a = base + series;
    if ax < ay {
        a = std::f32::consts::FRAC_PI_2 - a;
    }
    if along < 0.0 {
        a = std::f32::consts::PI - a;
    }
    let t = a / std::f32::consts::TAU;
    if aside < 0.0 { if t == 0.0 { 0.0 } else { 1.0 - t } } else { t }
}

/// A float as a `u32` key whose integer order is the float order (for heaps and sorts).
#[inline]
pub fn order_key(x: f32) -> u32 {
    let x = if x == 0.0 { 0.0 } else { x };
    let bits = x.to_bits();
    if bits & 0x8000_0000 != 0 { !bits } else { bits | 0x8000_0000 }
}

#[cfg(test)]
mod tests {
    use super::{derive, salt, sin_cos_turns, turns};

    #[test]
    fn turns_is_the_bearing() {
        for k in 0..20_000 {
            let a = k as f64 * 0.000_731 * std::f64::consts::TAU;
            for r in [0.37_f64, 1.0, 180.0] {
                let (along, aside) = ((a.cos() * r) as f32, (a.sin() * r) as f32);
                let want = (aside as f64).atan2(along as f64).rem_euclid(std::f64::consts::TAU) / std::f64::consts::TAU;
                let got = turns(along, aside) as f64;
                let off = (got - want).abs();
                assert!(off.min(1.0 - off) < 1e-6, "{along}, {aside}: {got} for {want}");
                assert!((0.0..1.0).contains(&got), "{got} within 0..1");
            }
        }
        assert_eq!(turns(0.0, 0.0), 0.0);
        assert_eq!(turns(1.0, 0.0), 0.0);
        assert_eq!(turns(-1.0, 0.0), 0.5);
    }

    #[test]
    fn derived_seeds_stay_put() {
        // Every map's stages, layers and cells draw from these: they must not move.
        assert_eq!(derive(0, 0), 0);
        assert_eq!(derive(1, 2), 0xBEEB_8DA1_658E_EC67);
        assert_eq!(salt("cover grass"), 0xA525_3D33_4585_B00A);
        assert_eq!(derive(0xDEAD_BEEF, salt("cover grass")), 0xAB0F_9713_629F_2630);
        assert_eq!(derive(u64::MAX, u64::MAX), 0xE4D9_7177_1B65_2C20);
    }

    #[test]
    fn sin_cos_turns_is_sine_and_cosine() {
        for k in -40_000..40_000 {
            let t = k as f32 * 0.000_731;
            let (s, c) = sin_cos_turns(t);
            let a = t as f64 * std::f64::consts::TAU;
            assert!((s as f64 - a.sin()).abs() < 2e-6 && (c as f64 - a.cos()).abs() < 2e-6, "{t}: {s} {c}");
        }
    }
}
