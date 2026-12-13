//! Frozen baselines, research alternatives and Bevy's algorithm on the same words, shared by the
//! native and SIMD128 arenas. Every sampler draws from production SplitMix64, cost included;
//! `asm_step` and `volatile_step` are production's map on the generator candidates of
//! `random_scalar/generators.rs` (the same words through a step LLVM cannot vectorize).
use crate::generators::{AsmStep, VolatileStep, Words};
use crate::random::Rng;
use std::hint::black_box;

pub const ENGINES: [&str; 12] = [
    "integra",
    "last_session",
    "previous",
    "bevy_port",
    "marsaglia",
    "marsaglia_packed",
    "cook",
    "disk_angle",
    "clarberg",
    "polar_horner",
    "asm_step",
    "volatile_step",
];

#[inline(always)]
pub fn direction<const ENGINE: usize>(rng: &mut Rng) -> [f32; 3] {
    match ENGINE {
        0 => rng.direction(),
        1 => last_session(rng.next_u64()),
        2 => previous(rng),
        3 => bevy_port(rng),
        4 => marsaglia(rng),
        5 => marsaglia_packed(rng),
        6 => cook(rng),
        7 => disk_angle(rng),
        8 => clarberg(rng),
        9 => polar_horner(rng),
        10 => on::<AsmStep>(rng),
        11 => on::<VolatileStep>(rng),
        _ => unreachable!(),
    }
}

/// Production's direction on a generator candidate's step.
#[inline(always)]
fn on<G: Words>(rng: &mut Rng) -> [f32; 3] {
    let mut g = G::new(rng.state);
    let d = g.direction();
    rng.state = g.state();
    d
}

/// `count` directions per run, `runs` runs. One direction is a single call with the state loaded
/// and stored around it, as `kernel::Random` keeps it; a batch keeps the state in a local.
#[inline(always)]
pub fn fill<G: Clone>(g: &mut G, out: &mut [[f32; 3]], runs: usize, mut f: impl FnMut(&mut G) -> [f32; 3]) {
    if let [slot] = out {
        for _ in 0..runs {
            *black_box(&mut *slot) = f(black_box(&mut *g));
        }
        return;
    }
    for _ in 0..runs {
        let mut local = black_box(&*g).clone();
        for v in out.iter_mut() {
            *v = f(&mut local);
        }
        *g = local;
        black_box(&mut *out);
    }
}

/// Production before paddle-tx2e: rejection in the cube's inscribed ball, three words a try.
#[inline(always)]
fn previous(rng: &mut Rng) -> [f32; 3] {
    loop {
        let v = [signed(rng), signed(rng), signed(rng)];
        let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        if len > 0.05 && len <= 1.0 {
            let inv = 1.0 / len;
            return v.map(|v| v * inv);
        }
    }
}

/// `Rng::signed` as it was then (the same bits as now).
#[inline(always)]
fn signed(rng: &mut Rng) -> f32 {
    (rng.next_u64() >> 40) as f32 * (1.0 / 16_777_216.0) * 2.0 - 1.0
}

/// Production as paddle-tx2e left it: today's map with the height through an unsigned conversion,
/// `k·2⁻²³ − 1` (the same bits as now).
#[inline(always)]
fn last_session(bits: u64) -> [f32; 3] {
    let z = (bits >> 40) as f32 * (1.0 / 8_388_608.0) - 1.0;
    let angle = (bits as u32) >> 8;
    let quadrant = angle >> 22;
    let centered = (angle & 0x3f_ffff) as i32 - 0x20_0000;
    let r = centered as f32 * (std::f32::consts::FRAC_PI_2 / 4_194_304.0);
    let t = r * r;
    let t2 = t * t;
    let t4 = t2 * t2;
    let sin = r * ((1.0 - t * (1.0 / 6.0)) + ((1.0 / 120.0 - t * (1.0 / 5040.0)) * t2 + t4 * (1.0 / 362_880.0)));
    let cos = (1.0 - t * 0.5) + ((1.0 / 24.0 - t * (1.0 / 720.0)) * t2 + t4 * (1.0 / 40_320.0));
    let swap = 0u32.wrapping_sub(quadrant & 1);
    let x = (sin.to_bits() & swap) | (cos.to_bits() & !swap);
    let y = (cos.to_bits() & swap) | (sin.to_bits() & !swap);
    let x = f32::from_bits(x ^ (((quadrant + 1) & 2) << 30));
    let y = f32::from_bits(y ^ ((quadrant & 2) << 30));
    let radius = ((1.0 - z) * (1.0 + z)).sqrt();
    [x * radius, y * radius, z]
}

/// rand 0.10.3 `random_range(low..=high)` for `f32` (`UniformFloat::sample_single_inclusive`)
/// with `next_u32` a word's top half: 23 bits under a fixed exponent, `value0_1 * scale + low`.
#[inline(always)]
pub fn rand_inclusive(rng: &mut Rng, low: f32, high: f32) -> f32 {
    let value0_1 = f32::from_bits(0x3f80_0000 | (rng.next_u64() >> 41) as u32) - 1.0;
    value0_1 * (high - low) + low
}

/// Bevy 0.20.1 `Dir3::from_rng` (`sample_unit_sphere_boundary` in
/// `bevy_math/src/sampling/standard.rs`), on rand's construction and the same words: the WASM
/// arena's stand-in for the real API, which the native arena checks it against bit for bit.
#[inline(always)]
pub fn bevy_port(rng: &mut Rng) -> [f32; 3] {
    use std::f32::consts::PI;
    let z = rand_inclusive(rng, -1.0, 1.0);
    let (a_sin, a_cos) = rand_inclusive(rng, -PI, PI).sin_cos();
    let c = (1.0 - z * z).sqrt();
    [a_sin * c, a_cos * c, z]
}

/// Marsaglia (1972), equation 4: https://doi.org/10.1214/aoms/1177692644
#[inline(always)]
fn marsaglia(rng: &mut Rng) -> [f32; 3] {
    loop {
        let x = signed(rng);
        let y = signed(rng);
        let s = x * x + y * y;
        if s < 1.0 {
            let f = 2.0 * (1.0 - s).sqrt();
            return [x * f, y * f, 1.0 - 2.0 * s];
        }
    }
}

/// Two 24-bit fields of one word in `[-1, 1)`.
#[inline(always)]
fn pair(rng: &mut Rng) -> (f32, f32) {
    let bits = rng.next_u64();
    ((bits >> 40) as f32 * (1.0 / 8_388_608.0) - 1.0, ((bits as u32) >> 8) as f32 * (1.0 / 8_388_608.0) - 1.0)
}

/// Marsaglia's disk rejection with both coordinates from one word.
#[inline(always)]
fn marsaglia_packed(rng: &mut Rng) -> [f32; 3] {
    loop {
        let (x, y) = pair(rng);
        let s = x * x + y * y;
        if s < 1.0 {
            let f = 2.0 * (1.0 - s).sqrt();
            return [x * f, y * f, 1.0 - 2.0 * s];
        }
    }
}

/// Cook (1957), as Marsaglia (1972) gives it: a point in the 4-ball by rejection (two words a
/// try, π²/32 of tries kept) mapped to the sphere through its quaternion's rotation of the axis.
#[inline(always)]
fn cook(rng: &mut Rng) -> [f32; 3] {
    loop {
        let ((a, b), (c, d)) = (pair(rng), pair(rng));
        let s = a * a + b * b + c * c + d * d;
        if s < 1.0 && s > 0.0 {
            let inv = 1.0 / s;
            return [2.0 * (b * d + a * c) * inv, 2.0 * (c * d - a * b) * inv, (a * a + d * d - b * b - c * c) * inv];
        }
    }
}

/// Uniform height, and the azimuth's cosine and sine by doubling the angle of a point in the unit
/// disk (von Neumann 1951): no polynomial, one division and a rejection loop.
#[inline(always)]
fn disk_angle(rng: &mut Rng) -> [f32; 3] {
    let z = ((rng.next_u64() >> 40) as i32 - 0x80_0000) as f32 * (1.0 / 8_388_608.0);
    let radius = ((1.0 - z) * (1.0 + z)).sqrt();
    loop {
        let (u, v) = pair(rng);
        let s = u * u + v * v;
        if s < 1.0 && s > 0.0 {
            let scale = radius / s;
            return [(u * u - v * v) * scale, 2.0 * u * v * scale, z];
        }
    }
}

#[inline(always)]
fn polynomial(r: f32) -> (f32, f32) {
    let t = r * r;
    let s = r * (1.0 + t * (-1.0 / 6.0 + t * (1.0 / 120.0 + t * (-1.0 / 5040.0 + t * (1.0 / 362_880.0)))));
    let c = 1.0 + t * (-0.5 + t * (1.0 / 24.0 + t * (-1.0 / 720.0 + t * (1.0 / 40_320.0))));
    (s, c)
}

/// Clarberg (2008), sections 2.2 and 3.1: the octahedral equal-area map. Centering the
/// first-quadrant angle lets us use more accurate degree 9/8 Taylor polynomials, rather
/// than the paper's degree 7/6 approximations whose error exceeds production's tolerance.
#[inline(always)]
fn clarberg(rng: &mut Rng) -> [f32; 3] {
    let (u, v) = pair(rng);
    let d = 1.0 - (u.abs() + v.abs());
    let r = 1.0 - d.abs();
    let phi = if r > 0.0 { (v.abs() - u.abs()) / r * std::f32::consts::FRAC_PI_4 } else { 0.0 };
    let (s, c) = polynomial(phi);
    let f = r * (2.0 - r * r).sqrt() * std::f32::consts::FRAC_1_SQRT_2;
    [((c - s) * f).copysign(u), ((c + s) * f).copysign(v), (1.0 - r * r).copysign(d)]
}

/// Same map as production, with serial Horner evaluation instead of a balanced tree.
#[inline(always)]
fn polar_horner(rng: &mut Rng) -> [f32; 3] {
    let bits = rng.next_u64();
    let z = ((bits >> 40) as i32 - 0x80_0000) as f32 * (1.0 / 8_388_608.0);
    let angle = (bits as u32) >> 8;
    let q = angle >> 22;
    let r = ((angle & 0x3f_ffff) as i32 - 0x20_0000) as f32 * (std::f32::consts::FRAC_PI_2 / 4_194_304.0);
    let (s, c) = polynomial(r);
    let swap = 0u32.wrapping_sub(q & 1);
    let x = (s.to_bits() & swap) | (c.to_bits() & !swap);
    let y = (c.to_bits() & swap) | (s.to_bits() & !swap);
    let radius = ((1.0 - z) * (1.0 + z)).sqrt();
    [f32::from_bits(x ^ (((q + 1) & 2) << 30)) * radius, f32::from_bits(y ^ ((q & 2) << 30)) * radius, z]
}

/// Equal-area screen: 2²⁰ directions into 32 height slabs × 32 azimuth sectors (equal areas);
/// returns χ² (1,023 degrees of freedom: mean 1,023, standard deviation 45).
pub fn chi_squared(mut draw: impl FnMut() -> [f32; 3]) -> f64 {
    const N: usize = 1 << 20;
    let mut bins = [0u32; 1024];
    for _ in 0..N {
        let d = draw().map(f64::from);
        let z = (((d[2] + 1.0) * 16.0) as usize).min(31);
        let phi = d[1].atan2(d[0]).rem_euclid(std::f64::consts::TAU);
        let a = ((phi * (32.0 / std::f64::consts::TAU)) as usize).min(31);
        bins[z * 32 + a] += 1;
    }
    let expected = N as f64 / bins.len() as f64;
    bins.iter().map(|&n| (f64::from(n) - expected).powi(2) / expected).sum()
}

/// Production's directions, folded: native and WASM must print the same; and production equals
/// the frozen copy of the last session's map bit for bit.
pub fn checksum() -> u64 {
    let mut rng = Rng::seeded(0x3676);
    let mut hash = 0u64;
    for _ in 0..1 << 20 {
        let word = { rng }.next_u64();
        let d = rng.direction();
        assert_eq!(d.map(f32::to_bits), last_session(word).map(f32::to_bits));
        for v in d {
            hash = hash.rotate_left(7) ^ u64::from(v.to_bits());
        }
    }
    hash ^ rng.state
}
