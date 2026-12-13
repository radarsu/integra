use std::hint::black_box;

use integra_kernel::math;
#[path = "previous.rs"]
mod previous;

pub const MAX: usize = 4096;

#[derive(Clone, Copy, Debug)]
pub enum Op {
    Pow,
    Atan2,
    Atan,
    Asin,
    Acos,
    Ln,
    Tan,
    Hypot,
}
use Op::{Acos, Asin, Atan, Atan2, Hypot, Ln, Pow, Tan};

pub const OPS: [Op; 8] = [Pow, Atan2, Atan, Asin, Acos, Ln, Tan, Hypot];

// Keep the row names and types in step with the JS arena.
pub const CASES: [(&str, Op); 19] = [
    ("power_wide", Pow),
    ("power_damping", Pow),
    ("power_near_one", Pow),
    ("power_tiny_base", Pow),
    ("power_tiny_result", Pow),
    ("atan2_wide", Atan2),
    ("atan2_shallow", Atan2),
    ("atan2_scales", Atan2),
    ("atan_wide", Atan),
    ("asin_wide", Asin),
    ("acos_wide", Acos),
    ("ln_wide", Ln),
    ("ln_near_one", Ln),
    ("ln_subnormal", Ln),
    ("tan_lens", Tan),
    ("tan_wide", Tan),
    ("tan_huge", Tan),
    ("hypot_planar", Hypot),
    ("hypot_extremes", Hypot),
];

pub fn fixture(case: usize, input: &mut [[f32; 2]]) {
    let mut seed = 0x7b15_4a91_0464_a73b;
    for pair in input {
        let u = unit(&mut seed);
        let v = unit(&mut seed);
        let (a, b) = (2.0 * u - 1.0, 2.0 * v - 1.0);
        *pair = match case {
            0 => [0.25 + 8.0 * u, 4.0 * b],
            1 => [0.5, (1.0 / 144.0 + u * (1.0 / 30.0 - 1.0 / 144.0)) / 0.15],
            2 => [1.0 + a * (1.0 / 1024.0), b * 65_536.0],
            3 => [f32::from_bits(1 + (bits(&mut seed) & 0x007f_fffe)), b],
            4 => [2.0, -149.9 + u * 23.9],
            5 => [a, b],
            6 => [a * 0.1, 1.0 + v],
            7 => [f32::from_bits(bits(&mut seed) & 0xfeff_ffff), f32::from_bits(bits(&mut seed) & 0xfeff_ffff)],
            8 => [50.0 * a, 0.0],
            9 | 10 => [a, 0.0],
            11 => [f32::from_bits(0x0080_0000 + bits(&mut seed) % 0x7f00_0000), 0.0],
            12 => [1.0 + a / 256.0, 0.0],
            13 => [f32::from_bits(1 + bits(&mut seed) % 0x007f_ffff), 0.0],
            14 => [0.35 + u * 0.35, 0.0],
            15 => [8192.0 * a, 0.0],
            16 => [f32::from_bits(0x4980_0000 + bits(&mut seed) % 0x35ff_ffff).copysign(a), 0.0],
            17 => [a * 128.0, b * 128.0],
            18 => [f32::from_bits(bits(&mut seed) & 0xfeff_ffff), f32::from_bits(bits(&mut seed) & 0xfeff_ffff)],
            _ => unreachable!(),
        };
    }
}

fn bits(seed: &mut u64) -> u32 {
    *seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
    (*seed >> 32) as u32
}

fn unit(seed: &mut u64) -> f32 {
    (bits(seed) >> 8) as f32 * (1.0 / 16_777_216.0)
}

pub fn verification(op: Op, mut check: impl FnMut([f32; 2])) {
    let special = [
        0.0,
        -0.0,
        1.0,
        -1.0,
        2.0,
        -2.0,
        0.5,
        f32::from_bits(1),
        -f32::from_bits(1),
        f32::MIN_POSITIVE,
        f32::MAX,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NAN,
    ];
    for x in special {
        for y in special {
            check([x, y]);
        }
    }

    let near = |x: f32| {
        let bits = x.to_bits();
        (bits - 32..=bits + 32).map(f32::from_bits)
    };
    match op {
        Pow => {
            for x in [1.0 - 1.0 / 256.0, 1.0, 1.0 + 1.0 / 256.0].into_iter().flat_map(near) {
                for y in [-65_536.0, -4.0, 0.0, 4.0, 65_536.0] {
                    check([x, y]);
                }
            }
        }
        Atan2 => {
            for y in [0.267_949_2, 1.0].into_iter().flat_map(near) {
                for x in [1.0, -1.0] {
                    check([y, x]);
                    check([-y, x]);
                }
            }
        }
        Atan | Asin | Acos => {
            let pi_over_two = std::f64::consts::FRAC_PI_2;
            let rounded = pi_over_two as f32;
            let low = (f64::from(rounded) + f64::from(rounded.next_down())) * 0.5;
            let high = (f64::from(rounded) + f64::from(rounded.next_up())) * 0.5;
            // The two tiny magnitudes where acos leaves the inexact binary32 π/2.
            let rounding = [(pi_over_two - low).abs() as f32, (high - pi_over_two).abs() as f32];
            for x in [1.0 / 4096.0, 0.5, 1.0, 4.0].into_iter().chain(rounding).flat_map(near) {
                check([x, 0.0]);
                check([-x, 0.0]);
            }
        }
        Ln => {
            // Subnormal normalization, the 128 reduction bins and the sensitive interval at 1.
            for bits in 1..0x0080_0000 {
                check([f32::from_bits(bits), 0.0]);
            }
            for bin in 0..=128 {
                for x in near(f32::from_bits(0x3f33_8000 + (bin << 16))) {
                    check([x, 0.0]);
                    check([x * 0.5, 0.0]);
                }
            }
            for x in [1.0 - 1.0 / 256.0, 1.0 + 1.0 / 256.0].into_iter().flat_map(near) {
                check([x, 0.0]);
            }
        }
        Tan => {
            let large_boundaries = [20, 23, 24, 87, 88].map(|e| f32::from_bits((127 + e) << 23));
            for x in [std::f32::consts::FRAC_PI_4, 8192.0].into_iter().chain(large_boundaries).flat_map(near) {
                check([x, 0.0]);
                check([-x, 0.0]);
            }
            for turn in 0..=8192 {
                let pole = ((f64::from(turn) + 0.5) * std::f64::consts::PI) as f32;
                for x in near(pole) {
                    check([x, 0.0]);
                    check([-x, 0.0]);
                }
            }
        }
        Hypot => {}
    }

    let mut seed = 0x3620_28fa_0769_6953;
    for _ in 0..2_000_000 {
        let x = f32::from_bits(bits(&mut seed));
        let y = f32::from_bits(bits(&mut seed));
        let u = unit(&mut seed);
        let v = 2.0 * unit(&mut seed) - 1.0;
        check([x, y]);
        match op {
            Pow => {
                check([x.abs(), 512.0 * v]);
                check([1.0 + v * (1.0 / 512.0), 32_768.0 * (2.0 * u - 1.0)]);
                // Sample both rounding boundaries, with normal and subnormal bases.
                let b = x.abs();
                if b.is_finite() && b != 0.0 && b != 1.0 {
                    for p in [-150.0, 128.0] {
                        let y = (p * std::f64::consts::LN_2 / previous::ln_f64(f64::from(b))) as f32;
                        check([b, y.next_down()]);
                        check([b, y.next_up()]);
                    }
                }
            }
            Atan2 => check([2.0 * u - 1.0, v]),
            Atan | Asin | Acos => check([v, 0.0]),
            Ln => {
                check([x.abs(), 0.0]);
                check([1.0 + v / 256.0, 0.0]);
            }
            Tan => {
                check([8192.0 * v, 0.0]);
                check([0.35 + u * 0.35, 0.0]);
            }
            Hypot => check([128.0 * (2.0 * u - 1.0), 128.0 * v]),
        }
    }
}

pub fn expected(op: Op, [x, y]: [f32; 2]) -> f32 {
    // Integra has its own signed zero, clamping and negative-base semantics.
    match op {
        Pow if !x.is_finite() || !y.is_finite() || x <= 0.0 => return frozen(op, [x, y]),
        Atan2 if !x.is_finite() || !y.is_finite() || x == 0.0 || y == 0.0 => return frozen(op, [x, y]),
        Atan | Asin | Acos if x == 0.0 || x.is_nan() => return frozen(op, [x, y]),
        Tan if x == 0.0 => return 0.0,
        // The API evaluates the sum of squares even when one operand is infinite.
        Hypot if x.is_nan() || y.is_nan() => return f32::NAN,
        _ => {}
    }
    let (x, y) = (f64::from(x), f64::from(y));
    (match op {
        Pow => x.powf(y),
        Atan2 => x.atan2(y),
        Atan => x.atan(),
        Asin => x.clamp(-1.0, 1.0).asin(),
        Acos => x.clamp(-1.0, 1.0).acos(),
        Ln => x.ln(),
        Tan => x.tan(),
        Hypot => x.hypot(y),
    }) as f32
}

pub fn frozen(op: Op, [x, y]: [f32; 2]) -> f32 {
    match op {
        Pow => previous::powf(x, y),
        Atan2 => previous::atan2(x, y),
        Atan => previous::atan(x),
        Asin => previous::asin(x),
        Acos => previous::acos(x),
        Ln => previous::ln(x),
        Tan => previous::tan(x),
        Hypot => previous::hypot(x, y),
    }
}

pub fn production(op: Op, [x, y]: [f32; 2]) -> f32 {
    match op {
        Pow => math::powf(x, y),
        Atan2 => math::atan2(x, y),
        Atan => math::atan(x),
        Asin => math::asin(x),
        Acos => math::acos(x),
        Ln => math::ln(x),
        Tan => math::tan(x),
        Hypot => math::hypot(x, y),
    }
}

pub fn same(a: f32, b: f32) -> bool {
    a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan())
}

pub fn ulps(a: f32, b: f32) -> u32 {
    if same(a, b) {
        return 0;
    }
    if a.is_nan() || b.is_nan() || a.is_sign_negative() != b.is_sign_negative() {
        return u32::MAX;
    }
    a.to_bits().abs_diff(b.to_bits())
}

pub fn repeat(op: Op, engine: usize, input: &[[f32; 2]], output: &mut [f32], runs: usize) {
    #[inline(always)]
    fn batch(input: &[[f32; 2]], out: &mut [f32], runs: usize, f: impl Fn(f32, f32) -> f32) {
        for _ in 0..runs {
            for (&[x, y], result) in black_box(input).iter().zip(black_box(&mut *out)) {
                *result = f(x, y);
            }
            black_box(&*out);
        }
    }
    macro_rules! unary {
        ($f:expr) => {
            batch(input, output, runs, |x, _| $f(x))
        };
    }
    // The default Bevy ops forward to these f32 functions.
    match (op, engine) {
        (Pow, 0) => batch(input, output, runs, previous::powf),
        (Pow, 1) => batch(input, output, runs, math::powf),
        (Pow, 2) => batch(input, output, runs, f32::powf),
        (Atan2, 0) => batch(input, output, runs, previous::atan2),
        (Atan2, 1) => batch(input, output, runs, math::atan2),
        (Atan2, 2) => batch(input, output, runs, f32::atan2),
        (Atan, 0) => unary!(previous::atan),
        (Atan, 1) => unary!(math::atan),
        (Atan, 2) => unary!(f32::atan),
        (Asin, 0) => unary!(previous::asin),
        (Asin, 1) => unary!(math::asin),
        (Asin, 2) => unary!(f32::asin),
        (Acos, 0) => unary!(previous::acos),
        (Acos, 1) => unary!(math::acos),
        (Acos, 2) => unary!(f32::acos),
        (Ln, 0) => unary!(previous::ln),
        (Ln, 1) => unary!(math::ln),
        (Ln, 2) => unary!(f32::ln),
        (Tan, 0) => unary!(previous::tan),
        (Tan, 1) => unary!(math::tan),
        (Tan, 2) => unary!(f32::tan),
        (Hypot, 0) => batch(input, output, runs, previous::hypot),
        (Hypot, 1) => batch(input, output, runs, math::hypot),
        (Hypot, 2) => batch(input, output, runs, f32::hypot),
        _ => unreachable!(),
    }
}

pub fn push_checksum(hash: u64, value: f32) -> u64 {
    let value = if value.is_nan() { f32::NAN } else { value };
    (hash ^ u64::from(value.to_bits())).wrapping_mul(0x100_0000_01b3)
}
