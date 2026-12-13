use std::{f64::consts::LN_2, hint::black_box};

pub const MAX: usize = 4096;
pub const DATASETS: [&str; 6] = ["damping", "tiny", "wide", "subnormal", "mixed", "extremes"];

pub fn fixture(dataset: usize) -> [f32; MAX] {
    let mut seed = 0x7b15_4a91u32;
    std::array::from_fn(|i| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let unit = (seed >> 8) as f32 * (1.0 / 16_777_216.0);
        let rate = [2.2, 5.0, 7.0, 8.0, 14.0, 1.0 / 0.06][i % 6];
        let damping = -(1.0 / 144.0 + unit * (1.0 / 30.0 - 1.0 / 144.0)) * rate;
        let wide = -84.0 + unit * 168.0;
        match dataset {
            0 => damping,
            1 => (unit - 0.5) * 0.02,
            2 => wide,
            3 => -103.95 + unit * 16.6,
            4 if seed & 1 == 0 => damping,
            4 => wide,
            5 if i % 11 == 0 => [f32::NEG_INFINITY, f32::INFINITY, f32::NAN][(i / 11) % 3],
            5 => (unit - 0.5) * 420.0,
            _ => unreachable!("unknown fixture"),
        }
    })
}

#[inline]
pub fn previous(x: f32) -> f32 {
    let x = f64::from(x);
    if x.is_nan() {
        return f32::NAN;
    }
    if x > 128.0 {
        return f32::INFINITY;
    }
    if x < -160.0 {
        return 0.0;
    }
    let n = (x * (1.0 / LN_2)).round_ties_even();
    let r = x - n * LN_2;
    let mut sum = 1.0;
    let mut k = 13.0;
    while k >= 1.0 {
        sum = 1.0 + r * sum / k;
        k -= 1.0;
    }
    (sum * f64::from_bits(((n as i64 + 1023) as u64) << 52)) as f32
}

#[inline(always)]
pub fn repeat(input: &[f32], out: &mut [f32], runs: usize, exp: impl Fn(f32) -> f32) {
    for _ in 0..runs {
        for (&x, result) in black_box(input).iter().zip(black_box(&mut *out)) {
            *result = exp(x);
        }
        black_box(&*out);
    }
}

/// Exhaust the signed bit patterns from 2^-26 through 128. Smaller magnitudes round to 1,
/// and larger magnitudes already round to zero or infinity. Check representatives there too.
pub fn verification_inputs() -> impl Iterator<Item = f32> {
    let magnitudes = (0x3280_0000..=128.0f32.to_bits()).chain([
        0,
        1,
        f32::MIN_POSITIVE.to_bits(),
        0x327f_ffff,
        128.0f32.to_bits() + 1,
        f32::MAX.to_bits(),
        f32::INFINITY.to_bits(),
        f32::NAN.to_bits(),
        f32::NAN.to_bits() | 0x0123,
        f32::INFINITY.to_bits() | 1,
    ]);
    magnitudes.flat_map(|bits| [f32::from_bits(bits), f32::from_bits(bits | 0x8000_0000)])
}

pub fn checksum(outputs: impl Iterator<Item = f32>) -> u64 {
    outputs.fold(0xcbf2_9ce4_8422_2325, |hash, y| (hash ^ u64::from(y.to_bits())).wrapping_mul(0x100_0000_01b3))
}
