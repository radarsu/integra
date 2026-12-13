//! Shared by the native arena (`../euler_quaternion.rs`, Bevy 0.20.1) and the SIMD128 WASM arena
//! (`wasm.rs`, glam 0.33.12, Bevy's math): fixtures, the f64 oracle, the engines and the proofs.
//! `comparison` is `bevy_math` natively and `glam` in WASM; both expose glam's `Quat`.

use integra_model::{Quat, V3};

use super::comparison;

#[path = "candidates.rs"]
pub mod candidates;

pub const MAX: usize = 4096;
#[allow(dead_code, reason = "native driver only")]
pub const COUNTS: [usize; 4] = [1, 32, 512, MAX];
/// `wide`: each angle in [-π, π]. `small`: each in [-0.1, 0.1]. `yaw`: only z, in [-π, π].
/// `cardinal`: each a multiple of π/2 in [-π, π] (the rounded binary32 values). `turns`: each in
/// [-8π, 8π]. `huge`: magnitudes 1e2 to 1e6, log-uniform, either sign. `mixed`: the first six,
/// element by element.
pub const DATASETS: [&str; 7] = ["wide", "small", "yaw", "cardinal", "turns", "huge", "mixed"];
#[allow(dead_code, reason = "native driver only")]
pub const ENGINES: [&str; 16] = [
    "production",
    "previous",
    "composition",
    "direct",
    "bevy",
    "three_port",
    "playcanvas_port",
    "shoemake",
    "paired",
    "paired_shoemake",
    "paired_simd",
    "reduced_simd",
    "vector",
    "vector_reduced",
    "creek",
    "three_portable",
];
pub const BEVY: usize = 4;
/// Component error against the f64 oracle, and |q·q - 1|.
pub const TOLERANCE: f64 = 3e-7;
pub const NORM_TOLERANCE: f64 = 6e-7;

/// x, y, z (radians).
pub type Sample = [f32; 3];
pub type Output = [f32; 4];
pub type Runner = fn(&[Sample], &mut [Output], usize);

/// The code `Quat::from_euler` replaced in 230fe7c39 (lucid-anchor-aogb), frozen: the axis
/// quaternions from the platform's `sin_cos` and the scalar Hamilton product of that commit's
/// parent.
#[inline]
pub fn previous([x, y, z]: Sample) -> Quat {
    fn axis(axis: V3, angle: f32) -> Quat {
        let (s, c) = (angle * 0.5).sin_cos();
        Quat { x: axis.x * s, y: axis.y * s, z: axis.z * s, w: c }
    }
    fn mul(a: Quat, o: Quat) -> Quat {
        Quat {
            w: a.w * o.w - a.x * o.x - a.y * o.y - a.z * o.z,
            x: a.w * o.x + a.x * o.w + a.y * o.z - a.z * o.y,
            y: a.w * o.y - a.x * o.z + a.y * o.w + a.z * o.x,
            z: a.w * o.z + a.x * o.y - a.y * o.x + a.z * o.w,
        }
    }
    mul(mul(axis(V3::Z, z), axis(V3::Y, y)), axis(V3::X, x))
}

/// Production before sub-napkin-dfwf, as LLVM compiled it: `Quat::from_euler` was `#[inline]` and
/// stayed a call (thin LTO declined to inline its three half-angle kernels into a caller's loop):
/// the same arithmetic as production, behind `#[inline(never)]`.
#[inline(never)]
pub fn creek(s: Sample) -> Quat {
    candidates::paired(s)
}

/// Today's axis quaternions (paired half-angle polynomial) composed with today's SIMD product:
/// WASM production, and what the earlier bench called "previous".
#[inline]
pub fn composition([x, y, z]: Sample) -> Quat {
    Quat::from_axis_angle(V3::Z, z) * Quat::from_axis_angle(V3::Y, y) * Quat::from_axis_angle(V3::X, x)
}

/// Native production's formula with the platform's `sin_cos` on every target.
#[inline]
pub fn direct([x, y, z]: Sample) -> Quat {
    let (sx, cx) = (x * 0.5).sin_cos();
    let (sy, cy) = (y * 0.5).sin_cos();
    let (sz, cz) = (z * 0.5).sin_cos();
    Quat {
        x: sx * cy * cz - cx * sy * sz,
        y: cx * sy * cz + sx * cy * sz,
        z: cx * cy * sz - sx * sy * cz,
        w: cx * cy * cz + sx * sy * sz,
    }
}

/// Bevy's API: glam's `EulerRot::ZYX` is Rz(a)·Ry(b)·Rx(c), Shoemake's factored form.
#[inline]
pub fn bevy([x, y, z]: Sample) -> Quat {
    let [x, y, z, w] = comparison::Quat::from_euler(comparison::EulerRot::ZYX, z, y, x).to_array();
    Quat { x, y, z, w }
}

/// three.js `Quaternion.setFromEuler` with order 'ZYX' (refs/three.js/src/math/Quaternion.js,
/// b529cbbda2), in binary32: separate cosines and sines of x / 2, then its 'ZYX' products.
#[inline]
pub fn three_port([x, y, z]: Sample) -> Quat {
    let (c1, c2, c3) = ((x / 2.0).cos(), (y / 2.0).cos(), (z / 2.0).cos());
    let (s1, s2, s3) = ((x / 2.0).sin(), (y / 2.0).sin(), (z / 2.0).sin());
    Quat {
        x: s1 * c2 * c3 - c1 * s2 * s3,
        y: c1 * s2 * c3 + s1 * c2 * s3,
        z: c1 * c2 * s3 - s1 * s2 * c3,
        w: c1 * c2 * c3 + s1 * s2 * s3,
    }
}

/// PlayCanvas `Quat.setFromEulerAngles` (refs/engine/src/core/math/quat.js, 9b2191916) in
/// binary32, given radians: its API takes degrees and multiplies by 0.5·DEG_TO_RAD, which here
/// is the half; then sine, cosine of each and the same products as Rz·Ry·Rx.
#[inline]
pub fn playcanvas_port([x, y, z]: Sample) -> Quat {
    let (ex, ey, ez) = (x * 0.5, y * 0.5, z * 0.5);
    let (sx, cx, sy, cy, sz, cz) = (ex.sin(), ex.cos(), ey.sin(), ey.cos(), ez.sin(), ez.cos());
    Quat {
        x: sx * cy * cz - cx * sy * sz,
        y: cx * sy * cz + sx * cy * sz,
        z: cx * cy * sz - sx * sy * cz,
        w: cx * cy * cz + sx * sy * sz,
    }
}

#[inline(always)]
pub fn run(input: &[Sample], output: &mut [Output], runs: usize, kernel: impl Fn(Sample) -> Quat) {
    for _ in 0..runs {
        for (&s, out) in std::hint::black_box(input).iter().zip(output.iter_mut()) {
            let q = kernel(s);
            *out = [q.x, q.y, q.z, q.w];
        }
        std::hint::black_box(&*output);
    }
}

pub fn kernel(id: usize) -> fn(Sample) -> Quat {
    match id {
        0 => |[x, y, z]| Quat::from_euler(x, y, z),
        1 => previous,
        2 => composition,
        3 => direct,
        BEVY => bevy,
        5 => three_port,
        6 => playcanvas_port,
        7 => candidates::shoemake,
        8 => candidates::paired,
        9 => candidates::paired_shoemake,
        10 => candidates::paired_simd,
        11 => candidates::reduced_simd,
        12 => candidates::vector,
        13 => candidates::vector_reduced,
        14 => creek,
        15 => candidates::three_portable,
        _ => unreachable!(),
    }
}

pub fn runner(id: usize) -> Runner {
    match id {
        0 => |i, o, n| run(i, o, n, |[x, y, z]| Quat::from_euler(x, y, z)),
        1 => |i, o, n| run(i, o, n, previous),
        2 => |i, o, n| run(i, o, n, composition),
        3 => |i, o, n| run(i, o, n, direct),
        BEVY => |i, o, n| run(i, o, n, bevy),
        5 => |i, o, n| run(i, o, n, three_port),
        6 => |i, o, n| run(i, o, n, playcanvas_port),
        7 => |i, o, n| run(i, o, n, candidates::shoemake),
        8 => |i, o, n| run(i, o, n, candidates::paired),
        9 => |i, o, n| run(i, o, n, candidates::paired_shoemake),
        10 => |i, o, n| run(i, o, n, candidates::paired_simd),
        11 => |i, o, n| run(i, o, n, candidates::reduced_simd),
        12 => |i, o, n| run(i, o, n, candidates::vector),
        13 => |i, o, n| run(i, o, n, candidates::vector_reduced),
        14 => |i, o, n| run(i, o, n, creek),
        15 => |i, o, n| run(i, o, n, candidates::three_portable),
        _ => unreachable!(),
    }
}

fn bits(state: &mut u32) -> u32 {
    *state ^= *state << 13;
    *state ^= *state >> 17;
    *state ^= *state << 5;
    *state
}

fn random(state: &mut u32) -> f64 {
    f64::from(bits(state) >> 8) * (1.0 / 16_777_216.0)
}

pub fn sample(state: &mut u32, dataset: &str) -> Sample {
    let dataset = if dataset == "mixed" { DATASETS[(random(state) * 6.0) as usize] } else { dataset };
    let pi = std::f64::consts::PI;
    let angle = |state: &mut u32| -> f32 {
        let u = random(state);
        match dataset {
            "wide" | "yaw" => (pi * (2.0 * u - 1.0)) as f32,
            "small" => (0.1 * (2.0 * u - 1.0)) as f32,
            "cardinal" => [
                0.0,
                std::f32::consts::FRAC_PI_2,
                std::f32::consts::PI,
                -std::f32::consts::FRAC_PI_2,
                -std::f32::consts::PI,
            ][(u * 5.0) as usize],
            "turns" => (8.0 * pi * (2.0 * u - 1.0)) as f32,
            "huge" => {
                let sign = if bits(state) & 1 == 0 { 1.0 } else { -1.0 };
                (sign * 100.0 * 1e4f64.powf(u)) as f32
            }
            _ => unreachable!("{dataset}"),
        }
    };
    let s = [angle(state), angle(state), angle(state)];
    if dataset == "yaw" { [0.0, 0.0, s[2]] } else { s }
}

pub fn fixture(dataset: usize, input: &mut [Sample]) {
    let mut state = 0x2545_f491 ^ dataset as u32;
    for s in input {
        *s = sample(&mut state, DATASETS[dataset]);
    }
}

/// Rz·Ry·Rx, multiplying the three double-precision axis quaternions independently.
pub fn oracle([x, y, z]: Sample) -> [f64; 4] {
    fn mul(a: [f64; 4], b: [f64; 4]) -> [f64; 4] {
        [
            a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
            a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
            a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
            a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
        ]
    }
    let (sx, cx) = (f64::from(x) * 0.5).sin_cos();
    let (sy, cy) = (f64::from(y) * 0.5).sin_cos();
    let (sz, cz) = (f64::from(z) * 0.5).sin_cos();
    mul(mul([0.0, 0.0, sz, cz], [0.0, sy, 0.0, cy]), [sx, 0.0, 0.0, cx])
}

/// Max component error, or infinity for a non-finite output or a norm off by more than
/// `NORM_TOLERANCE`.
pub fn error(input: &[Sample], output: &[Output]) -> f64 {
    input.iter().zip(output).fold(0.0, |max, (&s, out)| {
        let norm = out.iter().map(|&v| f64::from(v) * f64::from(v)).sum::<f64>();
        if (norm - 1.0).abs() > NORM_TOLERANCE {
            return f64::INFINITY;
        }
        oracle(s).into_iter().zip(out).fold(max, |max, (expected, &got)| {
            if got.is_finite() { max.max((f64::from(got) - expected).abs()) } else { f64::INFINITY }
        })
    })
}

fn fnv(hash: u64, word: u32) -> u64 {
    (hash ^ u64::from(word)).wrapping_mul(0x0000_0100_0000_01b3)
}

/// Every input of the proof corpus, for `verify` and `digest`: the fixtures, the special angles
/// of math.rs's `euler_rotations_match_sequential_fixed_axes`, each binary32 step around the
/// branch points of the half-angle kernel, and its random scales up to f32::MAX.
fn corpus(mut check: impl FnMut(Sample)) {
    let mut state = 0x6c07_8965;
    for dataset in DATASETS {
        for _ in 0..262_144 {
            check(sample(&mut state, dataset));
        }
    }
    let half_pi = std::f32::consts::FRAC_PI_2;
    for y in [0.0, -0.0, half_pi.next_down(), half_pi, half_pi.next_up(), -half_pi] {
        for x in [0.0, -0.7, half_pi, std::f32::consts::PI] {
            for z in [0.0, 0.3, -std::f32::consts::PI] {
                check([x, y, z]);
            }
        }
    }
    for center in [0.0f32, 1.0 / 2048.0, half_pi, std::f32::consts::PI, 524_288.0] {
        let mut a = center;
        let mut b = center;
        for _ in 0..2048 {
            for v in [a, b, -a, -b] {
                check([v, 0.3, -1.1]);
                check([0.2, v, 2.9]);
                check([-2.0, 0.7, v]);
            }
            a = a.next_up();
            b = b.next_down();
        }
    }
    for scale in [1e-6, std::f32::consts::PI, 1e3, 1e6, f32::MAX] {
        for _ in 0..20_000 {
            let mut r = || ((2.0 * random(&mut state) - 1.0) * f64::from(scale)) as f32;
            check([r(), r(), r()]);
        }
    }
}

/// Max component error of `id` against the oracle over the corpus (non-finite and norm
/// failures count as infinite), outputs differing in bits from production's, and the worst input.
pub fn verify(id: usize) -> (f64, u64, Sample) {
    let (kernel, production) = (kernel(id), kernel(0));
    let mut max = 0.0f64;
    let mut worst = [0.0; 3];
    let mut changed = 0;
    corpus(|s| {
        let q = kernel(s);
        let p = production(s);
        let out = [q.x, q.y, q.z, q.w];
        let e = error(&[s], &[out]);
        if e > max {
            max = e;
            worst = s;
        }
        if out.iter().zip([p.x, p.y, p.z, p.w]).any(|(a, b)| a.to_bits() != b.to_bits() && !(a.is_nan() && b.is_nan()))
        {
            changed += 1;
        }
    });
    (max, changed, worst)
}

/// FNV-1a of the output bits of `id` over the corpus (NaNs by class), skipping inputs with an
/// angle of 2^29 or more (where `half_angle_sin_cos` calls the platform's `sin_cos`) when
/// `bounded`: equal natively and in WASM when the kernel is bit-identical across the targets.
pub fn digest(id: usize, bounded: bool) -> u64 {
    let kernel = kernel(id);
    let mut hash = 0xcbf2_9ce4_8422_2325;
    corpus(|s| {
        if bounded && s.iter().any(|a| a.abs() >= 536_870_912.0) {
            return;
        }
        let q = kernel(s);
        for v in [q.x, q.y, q.z, q.w] {
            hash = fnv(hash, if v.is_nan() { 0x7fc0_0000 } else { v.to_bits() });
        }
    });
    hash
}
