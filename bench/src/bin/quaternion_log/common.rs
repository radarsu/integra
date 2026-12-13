use integra_model::{Quat, V3};

use super::comparison;

#[path = "candidates.rs"]
mod candidates;

pub const MAX: usize = 4096;
pub const DATASETS: [&str; 8] = ["identity", "tiny", "small", "wide", "half_turn", "flipped", "drift", "mixed"];
pub const ENGINES: [&str; 29] = [
    "production",
    "previous",
    "previous_call",
    "sophus",
    "ratio",
    "norm",
    "near_unit",
    "near_unit_f32",
    "tiny_shortcut",
    "quadratic_norm",
    "integer_cutoff",
    "bevy",
    "bevy_checked",
    "sign_bit",
    "sign_branch",
    "unit_first",
    "packed",
    "flip_first",
    "packed_flip",
    "walrus_dphs",
    "cold_negative",
    "hemisphere_split",
    "tiny_xor",
    "tiny_or",
    "tiny_factor",
    "lanes",
    "lanes_early",
    "lanes_both",
    "lanes_signed",
];
pub const BEVY: usize = 11;
pub type Sample = [f32; 4];
pub type Runner = fn(&[Sample], &mut [[f32; 3]], usize);

#[inline]
pub fn previous(q: Quat) -> V3 {
    let q = if q.w < 0.0 { Quat { x: -q.x, y: -q.y, z: -q.z, w: -q.w } } else { q };
    let v = V3::new(q.x, q.y, q.z);
    let s = v.length();
    if s < 1e-7 { v * 2.0 } else { v * (2.0 * s.atan2(q.w) / s) }
}

#[inline(never)]
fn previous_call(q: Quat) -> V3 {
    previous(q)
}

#[inline(always)]
pub fn run(input: &[Sample], output: &mut [[f32; 3]], runs: usize, kernel: impl Fn(Quat) -> V3) {
    for _ in 0..runs {
        for (&[x, y, z, w], out) in std::hint::black_box(input).iter().zip(output.iter_mut()) {
            *out = kernel(Quat { x, y, z, w }).to_array();
        }
        std::hint::black_box(&*output);
    }
}

pub fn runner(id: usize) -> Runner {
    match id {
        0 => |i, o, n| run(i, o, n, Quat::to_scaled_axis),
        1 => |i, o, n| run(i, o, n, previous),
        2 => |i, o, n| run(i, o, n, previous_call),
        3 => |i, o, n| run(i, o, n, candidates::sophus),
        4 => |i, o, n| run(i, o, n, candidates::ratio),
        5 => |i, o, n| run(i, o, n, candidates::norm),
        6 => |i, o, n| run(i, o, n, candidates::near_unit),
        7 => |i, o, n| run(i, o, n, candidates::near_unit_f32),
        8 => |i, o, n| run(i, o, n, candidates::tiny_shortcut),
        9 => |i, o, n| run(i, o, n, candidates::quadratic_norm),
        10 => |i, o, n| run(i, o, n, candidates::integer_cutoff),
        BEVY => |i, o, n| {
            run(i, o, n, |q| comparison::Quat::from_xyzw(q.x, q.y, q.z, q.w).to_scaled_axis().to_array().into())
        },
        12 => |i, o, n| {
            run(i, o, n, |q| {
                let q = comparison::Quat::from_xyzw(q.x, q.y, q.z, q.w);
                let q = if q.w < 0.0 { -q } else { q };
                let v = V3::new(q.x, q.y, q.z);
                if v.length() < 1e-7 { v * 2.0 } else { q.to_scaled_axis().to_array().into() }
            })
        },
        13 => |i, o, n| run(i, o, n, candidates::sign_bit),
        14 => |i, o, n| run(i, o, n, candidates::sign_branch),
        15 => |i, o, n| run(i, o, n, candidates::unit_first),
        #[cfg(target_arch = "x86_64")]
        16 => |i, o, n| run(i, o, n, candidates::packed),
        17 => |i, o, n| run(i, o, n, candidates::flip_first),
        #[cfg(target_arch = "x86_64")]
        18 => |i, o, n| run(i, o, n, candidates::packed_flip),
        19 => |i, o, n| run(i, o, n, candidates::walrus_dphs),
        20 => |i, o, n| run(i, o, n, candidates::cold_negative),
        21 => |i, o, n| run(i, o, n, candidates::hemisphere_split),
        22 => |i, o, n| run(i, o, n, candidates::tiny_xor),
        23 => |i, o, n| run(i, o, n, candidates::tiny_or),
        24 => |i, o, n| run(i, o, n, candidates::tiny_factor),
        #[cfg(target_arch = "x86_64")]
        25 => |i, o, n| run(i, o, n, candidates::lanes),
        #[cfg(target_arch = "x86_64")]
        26 => |i, o, n| run(i, o, n, candidates::lanes_early),
        #[cfg(target_arch = "x86_64")]
        27 => |i, o, n| run(i, o, n, candidates::lanes_both),
        #[cfg(target_arch = "x86_64")]
        28 => |i, o, n| run(i, o, n, candidates::lanes_signed),
        _ => unreachable!(),
    }
}

pub fn raw_comparable(input: &[Sample]) -> bool {
    input.iter().all(|&[x, y, z, w]| {
        let s = V3::new(x, y, z).length();
        w >= 0.0 && (s == 0.0 || s >= 1e-7)
    })
}

fn bits(state: &mut u32) -> u32 {
    *state ^= *state << 13;
    *state ^= *state >> 17;
    *state ^= *state << 5;
    *state
}

fn random(state: &mut u32) -> f32 {
    (bits(state) >> 8) as f32 * (1.0 / 16_777_216.0)
}

fn fixture_quat(state: &mut u32, dataset: &str) -> Sample {
    let dataset = if dataset == "mixed" { DATASETS[(random(state) * 7.0) as usize] } else { dataset };
    if dataset == "identity" {
        return [0.0, 0.0, 0.0, 1.0];
    }
    let axis = loop {
        let mut next = || 2.0 * f64::from(random(state)) - 1.0;
        let v = [next(), next(), next()];
        let square = v.iter().map(|x| x * x).sum::<f64>();
        if (0.01..=1.0).contains(&square) {
            break v.map(|x| x / square.sqrt());
        }
    };
    let u = f64::from(random(state));
    let half_angle = match dataset {
        "tiny" => 4e-7 * u,
        "small" => 0.25 * u,
        "wide" | "flipped" | "drift" => std::f64::consts::FRAC_PI_2 * u,
        "half_turn" => std::f64::consts::FRAC_PI_2 - 1e-3 * u,
        _ => unreachable!(),
    };
    let magnitude = match dataset {
        "flipped" => -1.0,
        "drift" => 0.999 + 0.002 * f64::from(random(state)),
        _ => 1.0,
    };
    let [x, y, z] = axis.map(|v| (v * half_angle.sin() * magnitude) as f32);
    [x, y, z, (half_angle.cos() * magnitude) as f32]
}

pub fn fixture(dataset: usize, input: &mut [Sample]) {
    let mut state = 0x8c6b_1883;
    for sample in &mut *input {
        *sample = fixture_quat(&mut state, DATASETS[dataset]);
    }
    match DATASETS[dataset] {
        "tiny" => input[0] = [1e-7, -0.0, 0.0, 1.0],
        "mixed" => input[0] = fixture_quat(&mut state, "wide"),
        _ => {}
    }
}

fn oracle([x, y, z, w]: Sample) -> [f64; 3] {
    let v = [x, y, z].map(f64::from);
    let [x, y, z] = v;
    let s = (x * x + y * y + z * z).sqrt();
    let old_length = V3::new(x as f32, y as f32, z as f32).length();
    let scale = if old_length < 1e-7 { 2.0 } else { 2.0 * s.atan2(f64::from(w).abs()) / s };
    v.map(|x| x * if w < 0.0 { -scale } else { scale })
}

pub const TOLERANCE: f64 = 6e-7;

pub fn error(input: &[Sample], output: &[[f32; 3]]) -> f64 {
    input.iter().zip(output).fold(0.0, |max, (&input, &out)| {
        oracle(input).into_iter().zip(out).fold(max, |max, (expected, got)| {
            if got.is_finite() { max.max((f64::from(got) - expected).abs()) } else { f64::INFINITY }
        })
    })
}

pub fn verify(id: usize) -> f64 {
    let run = runner(id);
    let mut state = 0x7eef_90a3;
    let mut max = 0.0f64;
    let mut check = |input: Sample| {
        let [x, y, z, w] = input;
        let v = V3::new(x, y, z);
        let length = v.length();
        let mut out = [[0.0; 3]];
        run(&[input], &mut out, 1);
        let base = previous(Quat { x, y, z, w }).to_array();
        if id == 0 {
            // Production keeps walrus-dphs's output bits on every input (NaNs by class).
            let frozen = candidates::walrus_dphs(Quat { x, y, z, w }).to_array();
            for (got, kept) in out[0].into_iter().zip(frozen) {
                assert!(got.to_bits() == kept.to_bits() || got.is_nan() && kept.is_nan(), "{input:?}: {out:?} vs {frozen:?}");
            }
        }
        let special = !length.is_finite() || !w.is_finite();
        for ((got, before), component) in out[0].into_iter().zip(base).zip([x, y, z]) {
            if before.is_nan() {
                assert!(got.is_nan(), "{input:?}: {out:?} vs {base:?}");
            } else if special || length < 1e-7 || component == 0.0 {
                assert_eq!(got.to_bits(), before.to_bits(), "{input:?}");
            } else {
                assert!(got.is_finite(), "{input:?}: {out:?} vs {base:?}");
            }
        }
        if !special {
            max = max.max(error(&[input], &out));
        }
    };
    for dataset in DATASETS {
        for _ in 0..131_072 {
            check(fixture_quat(&mut state, dataset));
        }
    }
    for _ in 0..524_288 {
        check(std::array::from_fn(|_| f32::from_bits(bits(&mut state))));
    }
    for exponent in -149..=127 {
        let magnitude = 2.0f64.powi(exponent) as f32;
        for w in [0.0, -0.0, 1.0, -1.0, magnitude, -magnitude, f32::INFINITY, f32::NEG_INFINITY, f32::NAN] {
            for v in [0.0, -0.0, magnitude, -magnitude, 1.0, -1.0, f32::INFINITY, f32::NAN] {
                check([v, -v, -0.0, w]);
            }
        }
    }
    for threshold in [1e-7f32, 1.0 / 4096.0] {
        for bits in threshold.to_bits() - 128..=threshold.to_bits() + 128 {
            for w in [0.0, -0.0, 1.0, -1.0, 0.99, -0.99] {
                check([f32::from_bits(bits), 0.0, -0.0, w]);
            }
        }
    }
    // Step across both bounds of the approximate reciprocal norm.
    for delta in [-1.0 / 256.0, -1.0 / 8192.0, 1.0 / 8192.0, 1.0 / 256.0] {
        for v in [1.0 / 4096.0f64, 0.125, 0.75, 0.99] {
            let w = ((1.0 + delta - v * v).sqrt() as f32).to_bits();
            for bits in w - 32..=w + 32 {
                check([v as f32, -0.0, 0.0, f32::from_bits(bits)]);
            }
        }
    }
    assert!(max < TOLERANCE, "{}: {max}", ENGINES[id]);
    max
}
