//! Smooth one-dimensional value noise: random values at whole numbers, joined by a quintic curve,
//! so neighbouring samples are close and the slope never jumps. A different `seed` is a different
//! curve; the same seed and position always give the same value.

use integra_math::ease::smoother;

/// A well-mixed 32-bit hash of a position and a seed.
fn hash(i: i32, seed: u32) -> u32 {
    let mut h = (i as u32).wrapping_mul(0x9E37_79B1) ^ seed.wrapping_mul(0x85EB_CA77);
    h ^= h >> 16;
    h = h.wrapping_mul(0x7FEB_352D);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846C_A68B);
    h ^ (h >> 16)
}

/// The random value at whole number `i`, in `-1..=1`.
fn lattice(i: i32, seed: u32) -> f32 {
    (hash(i, seed) >> 8) as f32 / ((1u32 << 24) - 1) as f32 * 2.0 - 1.0
}

/// The noise at `x` (in lattice units: one random value per unit), in `-1..=1`.
pub fn value(x: f32, seed: u32) -> f32 {
    let floor = x.floor();
    let i = floor as i32;
    let t = smoother(x - floor);
    let a = lattice(i, seed);
    let b = lattice(i.wrapping_add(1), seed);
    a + (b - a) * t
}
