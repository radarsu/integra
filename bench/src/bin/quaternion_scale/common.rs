//! Shared by the native arena (`../quaternion_scale.rs`, Bevy 0.20.1) and the SIMD128 WASM arena
//! (`wasm.rs`, glam 0.33.12, Bevy's math): fixtures, the f64 oracle, the engines and the proofs.
//! `comparison` is `bevy_math` natively and `glam` in WASM; both expose glam's `Quat`.

use integra_model::{Quat, V3};

use super::comparison;

#[path = "candidates.rs"]
pub mod candidates;

pub const MAX: usize = 4096;
#[allow(dead_code, reason = "native driver only")]
pub const COUNTS: [usize; 3] = [1, 32, MAX];
/// `wide`: any rotation, either sign. `near`: inside the 0.9995 small-angle branch.
/// `tiny`: 1e-8 to 1e-3 radians. `half_turn`: within 1e-3 of a half turn, an eighth with w = ±0.
/// `identity`: ±1 with signed zeros. `endpoints`: t exactly 0 or 1. `extrapolate`: t in
/// [-1, 0) or (1, 2]. `mixed`: the first six, shuffled element by element.
pub const DATASETS: [&str; 8] = ["wide", "near", "tiny", "half_turn", "identity", "endpoints", "extrapolate", "mixed"];
#[allow(dead_code, reason = "native driver only")]
pub const ENGINES: [&str; 32] = [
    "production",
    "previous",
    "composed",
    "bevy",
    "bevy_scaled",
    "three_port",
    "playcanvas_port",
    "rich_ember",
    "outlined",
    "branchless",
    "unified",
    "folded",
    "half_cosine",
    "series",
    "series_branch",
    "series_inline",
    "masked",
    "series_masked",
    "folded_masked",
    "extended",
    "power",
    "power_parts",
    "power_packed",
    "power_lane",
    "power_signs",
    "proposal",
    "proposal_plain",
    "proposal_weights",
    "proposal_unit",
    "short_inline",
    "sub_moose",
    "playcanvas_checked",
];
pub const BEVY: usize = 3;
pub const BEVY_SCALED: usize = 4;
/// Production's documented guarantee (`scaling_matches_quaternion_power_*` in math.rs).
pub const TOLERANCE: f64 = 1e-6;

/// x, y, z, w, t.
pub type Sample = [f32; 5];
pub type Output = [f32; 4];
pub type Runner = fn(&[Sample], &mut [Output], usize);

/// The code `Quat::scale` replaced in 5b1a094a0 (rich-ember-sddi), frozen with the
/// `to_scaled_axis`, `from_scaled_axis` and `from_axis_angle` of that commit's parent: the
/// platform's `atan2` and `sin_cos`.
#[inline]
pub fn previous(q: Quat, t: f32) -> Quat {
    let q = if q.w < 0.0 { Quat { x: -q.x, y: -q.y, z: -q.z, w: -q.w } } else { q };
    let v = V3::new(q.x, q.y, q.z);
    let s = v.length();
    let v = if s < 1e-7 { v * 2.0 } else { v * (2.0 * s.atan2(q.w) / s) };
    let v = v * t;
    let angle = v.length();
    if angle < 1e-7 {
        Quat { x: v.x * 0.5, y: v.y * 0.5, z: v.z * 0.5, w: 1.0 }.normalize()
    } else {
        let axis = V3::new(v.x / angle, v.y / angle, v.z / angle);
        let (s, c) = (angle * 0.5).sin_cos();
        Quat { x: axis.x * s, y: axis.y * s, z: axis.z * s, w: c }
    }
}

/// Today's rotation-vector round trip (walrus-dphs and plane-abwz kernels): what production
/// runs outside 0..=1, and what the earlier bench called "previous".
#[inline]
pub fn composed(q: Quat, t: f32) -> Quat {
    Quat::from_scaled_axis(q.to_scaled_axis() * t)
}

#[inline]
fn unpack(q: comparison::Quat) -> Quat {
    let [x, y, z, w] = q.to_array();
    Quat { x, y, z, w }
}

/// Bevy has no quaternion power; its interpolation API with the identity start is the idiom.
#[inline]
pub fn bevy(q: Quat, t: f32) -> Quat {
    unpack(comparison::Quat::IDENTITY.slerp(comparison::Quat::from_xyzw(q.x, q.y, q.z, q.w), t))
}

/// Bevy's rotation-vector round trip, made to take the short way (glam's `to_axis_angle`
/// returns angles up to 2π).
#[inline]
pub fn bevy_scaled(q: Quat, t: f32) -> Quat {
    let q = comparison::Quat::from_xyzw(q.x, q.y, q.z, q.w);
    let q = if q.w < 0.0 { -q } else { q };
    unpack(comparison::Quat::from_scaled_axis(q.to_scaled_axis() * t))
}

#[inline]
fn positive(q: Quat) -> Quat {
    if q.w < 0.0 { Quat { x: -q.x, y: -q.y, z: -q.z, w: -q.w } } else { q }
}

/// three.js `Quaternion.slerp` (refs/three.js/src/math/Quaternion.js, b529cbbda2) from the
/// identity, in binary32: `this` is (0, 0, 0, 1), so `this.x * s` is zero.
#[inline]
pub fn three_port(q: Quat, t: f32) -> Quat {
    let q = positive(q);
    let s = 1.0 - t;
    if q.w < 0.9995 {
        let theta = q.w.acos();
        let sin = theta.sin();
        let s = (s * theta).sin() / sin;
        let t = (t * theta).sin() / sin;
        Quat { x: q.x * t, y: q.y * t, z: q.z * t, w: s + q.w * t }
    } else {
        let q = Quat { x: q.x * t, y: q.y * t, z: q.z * t, w: s + q.w * t };
        // `normalize`: one reciprocal of the length, then four multiplies.
        let inverse = 1.0 / q.dot(q).sqrt();
        Quat { x: q.x * inverse, y: q.y * inverse, z: q.z * inverse, w: q.w * inverse }
    }
}

/// PlayCanvas `Quat.slerp(lhs, rhs, alpha)` (refs/engine/src/core/math/quat.js, 9b2191916) with
/// lhs the identity, in binary32. Its midpoint shortcut below a half-angle sine of 0.001 ignores
/// alpha, so it fails the oracle on tiny rotations.
#[inline]
pub fn playcanvas_port(q: Quat, t: f32) -> Quat {
    let q = positive(q);
    if q.w.abs() >= 1.0 {
        return Quat::IDENTITY;
    }
    let theta = q.w.acos();
    let sin = (1.0 - q.w * q.w).sqrt();
    if sin.abs() < 0.001 {
        return Quat { x: q.x * 0.5, y: q.y * 0.5, z: q.z * 0.5, w: 0.5 + q.w * 0.5 };
    }
    let a = ((1.0 - t) * theta).sin() / sin;
    let b = (t * theta).sin() / sin;
    Quat { x: q.x * b, y: q.y * b, z: q.z * b, w: a + q.w * b }
}

/// `playcanvas_port` brought up to production's contract at the least cost (sub-phone-xvnq): its
/// `|cos| >= 1` early-out returns the start, which is right only for the exact identity, so it
/// scales the vector by t there instead (production's `|w| == 1` path); its midpoint shortcut
/// ignores t, so below a half-angle sine of 0.001 it takes the normalized lerp, whose error there
/// is below 1e-9. Elsewhere PlayCanvas's own arithmetic.
#[inline]
pub fn playcanvas_checked(q: Quat, t: f32) -> Quat {
    let q = positive(q);
    if q.w.abs() >= 1.0 {
        return Quat { x: q.x * t, y: q.y * t, z: q.z * t, w: 1.0 };
    }
    let theta = q.w.acos();
    let sin = (1.0 - q.w * q.w).sqrt();
    if sin.abs() < 0.001 {
        let q = Quat { x: q.x * t, y: q.y * t, z: q.z * t, w: (1.0 - t) + q.w * t };
        let inverse = 1.0 / q.dot(q).sqrt();
        return Quat { x: q.x * inverse, y: q.y * inverse, z: q.z * inverse, w: q.w * inverse };
    }
    let a = ((1.0 - t) * theta).sin() / sin;
    let b = (t * theta).sin() / sin;
    Quat { x: q.x * b, y: q.y * b, z: q.z * b, w: a + q.w * b }
}

#[inline(always)]
pub fn run(input: &[Sample], output: &mut [Output], runs: usize, kernel: impl Fn(Quat, f32) -> Quat) {
    for _ in 0..runs {
        for (&[x, y, z, w, t], out) in std::hint::black_box(input).iter().zip(output.iter_mut()) {
            let q = kernel(Quat { x, y, z, w }, t);
            *out = [q.x, q.y, q.z, q.w];
        }
        std::hint::black_box(&*output);
    }
}

pub fn kernel(id: usize) -> fn(Quat, f32) -> Quat {
    match id {
        0 => Quat::scale,
        1 => previous,
        2 => composed,
        BEVY => bevy,
        BEVY_SCALED => bevy_scaled,
        5 => three_port,
        6 => playcanvas_port,
        7 => candidates::rich_ember,
        8 => candidates::outlined,
        9 => candidates::branchless,
        10 => candidates::unified,
        11 => candidates::folded,
        12 => candidates::half_cosine,
        13 => candidates::series,
        14 => candidates::series_branch,
        15 => candidates::series_inline,
        16 => candidates::masked,
        17 => candidates::series_masked,
        18 => candidates::folded_masked,
        19 => candidates::extended,
        20 => candidates::power,
        21 => candidates::power_parts,
        22 => candidates::power_packed,
        23 => candidates::power_lane,
        24 => candidates::power_signs,
        25 => candidates::proposal,
        26 => candidates::proposal_plain,
        27 => candidates::proposal_weights,
        28 => candidates::proposal_unit,
        29 => candidates::short_inline,
        30 => candidates::sub_moose,
        31 => playcanvas_checked,
        _ => unreachable!(),
    }
}

pub fn runner(id: usize) -> Runner {
    match id {
        0 => |i, o, n| run(i, o, n, Quat::scale),
        1 => |i, o, n| run(i, o, n, previous),
        2 => |i, o, n| run(i, o, n, composed),
        BEVY => |i, o, n| run(i, o, n, bevy),
        BEVY_SCALED => |i, o, n| run(i, o, n, bevy_scaled),
        5 => |i, o, n| run(i, o, n, three_port),
        6 => |i, o, n| run(i, o, n, playcanvas_port),
        7 => |i, o, n| run(i, o, n, candidates::rich_ember),
        8 => |i, o, n| run(i, o, n, candidates::outlined),
        9 => |i, o, n| run(i, o, n, candidates::branchless),
        10 => |i, o, n| run(i, o, n, candidates::unified),
        11 => |i, o, n| run(i, o, n, candidates::folded),
        12 => |i, o, n| run(i, o, n, candidates::half_cosine),
        13 => |i, o, n| run(i, o, n, candidates::series),
        14 => |i, o, n| run(i, o, n, candidates::series_branch),
        15 => |i, o, n| run(i, o, n, candidates::series_inline),
        16 => |i, o, n| run(i, o, n, candidates::masked),
        17 => |i, o, n| run(i, o, n, candidates::series_masked),
        18 => |i, o, n| run(i, o, n, candidates::folded_masked),
        19 => |i, o, n| run(i, o, n, candidates::extended),
        20 => |i, o, n| run(i, o, n, candidates::power),
        21 => |i, o, n| run(i, o, n, candidates::power_parts),
        22 => |i, o, n| run(i, o, n, candidates::power_packed),
        23 => |i, o, n| run(i, o, n, candidates::power_lane),
        24 => |i, o, n| run(i, o, n, candidates::power_signs),
        25 => |i, o, n| run(i, o, n, candidates::proposal),
        26 => |i, o, n| run(i, o, n, candidates::proposal_plain),
        27 => |i, o, n| run(i, o, n, candidates::proposal_weights),
        28 => |i, o, n| run(i, o, n, candidates::proposal_unit),
        29 => |i, o, n| run(i, o, n, candidates::short_inline),
        30 => |i, o, n| run(i, o, n, candidates::sub_moose),
        31 => |i, o, n| run(i, o, n, playcanvas_checked),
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

fn axis(state: &mut u32) -> [f64; 3] {
    loop {
        let v = [0; 3].map(|_| 2.0 * random(state) - 1.0);
        let square = v.iter().map(|x| x * x).sum::<f64>();
        if (0.01..=1.0).contains(&square) {
            break v.map(|x| x / square.sqrt());
        }
    }
}

/// A unit rotation by `angle` (radians, rounded once from f64), on a random axis and sign.
fn rotation(state: &mut u32, angle: f64) -> [f32; 4] {
    let a = axis(state);
    let sign = if bits(state) & 1 == 0 { 1.0 } else { -1.0 };
    let (s, c) = (angle * 0.5).sin_cos();
    [(a[0] * s * sign) as f32, (a[1] * s * sign) as f32, (a[2] * s * sign) as f32, (c * sign) as f32]
}

pub fn sample(state: &mut u32, dataset: &str) -> Sample {
    let dataset = if dataset == "mixed" { DATASETS[(random(state) * 6.0) as usize] } else { dataset };
    let u = random(state);
    let t = random(state) as f32;
    let [x, y, z, w] = match dataset {
        "wide" | "endpoints" | "extrapolate" => rotation(state, std::f64::consts::PI * u),
        // acos(0.9995) * 2 = 0.06325 radians.
        "near" => rotation(state, 0.0632 * u),
        "tiny" => rotation(state, 1e-8 * 1e5f64.powf(u)),
        "half_turn" => {
            let [x, y, z, w] = rotation(state, std::f64::consts::PI - 1e-3 * u);
            if bits(state) & 7 == 0 { [x, y, z, if w < 0.0 { -0.0 } else { 0.0 }] } else { [x, y, z, w] }
        }
        "identity" => {
            let r = bits(state);
            let sign = |bit: u32| if r >> bit & 1 == 0 { 0.0 } else { -0.0 };
            [sign(0), sign(1), sign(2), if r & 8 == 0 { 1.0 } else { -1.0 }]
        }
        _ => unreachable!("{dataset}"),
    };
    let t = match dataset {
        "endpoints" => (bits(state) & 1) as f32,
        "extrapolate" => {
            if bits(state) & 1 == 0 {
                -0.001 - t
            } else {
                1.001 + t
            }
        }
        _ => t,
    };
    [x, y, z, w, t]
}

pub fn fixture(dataset: usize, input: &mut [Sample]) {
    let mut state = 0x9e37_79b9 ^ dataset as u32;
    for s in input {
        *s = sample(&mut state, DATASETS[dataset]);
    }
}

/// Quaternion power in f64, the short way round, independently of any SLERP formula
/// (`scale_reference` in math.rs's tests).
pub fn oracle([x, y, z, w, t]: Sample) -> [f64; 4] {
    let flip = if w < 0.0 { -1.0 } else { 1.0 };
    let v = [x, y, z].map(|v| f64::from(v) * flip);
    let length = v.iter().map(|v| v * v).sum::<f64>().sqrt();
    if length == 0.0 {
        return [0.0, 0.0, 0.0, 1.0];
    }
    let angle = length.atan2(f64::from(w).abs()) * f64::from(t);
    let (sin, cos) = angle.sin_cos();
    [v[0] * sin / length, v[1] * sin / length, v[2] * sin / length, cos]
}

pub fn error(input: &[Sample], output: &[Output]) -> f64 {
    input.iter().zip(output).fold(0.0, |max, (&s, out)| {
        oracle(s).into_iter().zip(out).fold(max, |max, (expected, &got)| {
            if got.is_finite() { max.max((f64::from(got) - expected).abs()) } else { f64::INFINITY }
        })
    })
}

fn fnv(hash: u64, word: u32) -> u64 {
    (hash ^ u64::from(word)).wrapping_mul(0x0000_0100_0000_01b3)
}

/// Every input of the proof corpus, for `verify` and `digest`.
fn corpus(mut check: impl FnMut(Sample)) {
    let mut state = 0x5bd1_e995;
    for dataset in DATASETS {
        for _ in 0..262_144 {
            check(sample(&mut state, dataset));
        }
    }
    // Both sides of the small-angle branch (w = 0.9995) and of the halves of t.
    let threshold = 0.9995f32.to_bits();
    for bits in threshold - 64..=threshold + 64 {
        let w = f32::from_bits(bits);
        let s = (1.0 - f64::from(w) * f64::from(w)).sqrt();
        let a = axis(&mut state);
        for t in [0.0, -0.0, 1e-30, 0.25, 0.5f32.next_down(), 0.5, 0.5f32.next_up(), 0.75, 1.0f32.next_down(), 1.0] {
            for sign in [1.0, -1.0] {
                check([(a[0] * s) as f32 * sign, (a[1] * s) as f32 * sign, (a[2] * s) as f32 * sign, w * sign, t]);
            }
        }
    }
    // Every t step near 0, 1/2 and 1 on a spread of angles, and the subnormal rotations.
    for i in 0..=64 {
        let angle = std::f64::consts::PI * f64::from(i) / 64.0;
        let [x, y, z, w] = rotation(&mut state, angle);
        for center in [0.0f32, 0.5, 1.0] {
            let mut t = center;
            for _ in 0..256 {
                check([x, y, z, w, t]);
                check([x, y, z, w, -t + 2.0 * center]);
                t = t.next_up();
            }
        }
    }
    // The inputs of math.rs's `scaling_matches_quaternion_power_*` and `scaling_extrapolates_*` tests.
    let n = (1.0f32 + 4.0 + 9.0).sqrt();
    for axis in [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0 / n, -2.0 / n, 3.0 / n]] {
        let angles = (0..=256)
            .map(|i| std::f32::consts::PI * i as f32 / 256.0)
            .chain([1e-30, 1e-8, 1e-5, 0.0632, 0.0633, 0.001, 0.05, 0.7, 2.8]);
        for angle in angles {
            let q = Quat::from_axis_angle(V3::new(axis[0], axis[1], axis[2]), angle);
            for sign in [1.0, -1.0] {
                let [x, y, z, w] = [q.x * sign, q.y * sign, q.z * sign, q.w * sign];
                for i in 0..=128 {
                    check([x, y, z, w, i as f32 / 128.0]);
                }
                for t in [-3.0, -0.25, 1.25, 3.0, 10_000.0] {
                    check([x, y, z, w, t]);
                }
            }
        }
    }
    for exponent in -149..=-2 {
        let v = 2.0f32.powi(exponent);
        for t in [0.0, 0.3, 0.5, 1.0] {
            if exponent <= -13 {
                // |q| rounds to one.
                check([v, -0.0, 0.0, 1.0, t]);
                check([0.0, v, 0.0, -1.0, t]);
            }
            check([v, 0.0, -v, (1.0 - 2.0 * f64::from(v) * f64::from(v)).sqrt() as f32, t]);
        }
    }
}

/// Max component error of `id` against the oracle over the corpus, and how many of its outputs
/// differ in bits from production's (NaNs by class).
/// Also the max error by region (small angles, |w| > 0.9995, and larger ones for t in 0..=1, then
/// t outside it) and the largest |q·q - 1| of an output from a unit input.
pub fn verify(id: usize) -> (f64, u64, Sample, [f64; 3], f64) {
    let (kernel, production) = (kernel(id), kernel(0));
    let mut max = 0.0f64;
    let mut worst = [0.0; 5];
    let mut regions = [0.0f64; 3];
    let mut norm = 0.0f64;
    let mut changed_by_region = [0u64; 3];
    let mut changed = 0;
    corpus(|s| {
        let [x, y, z, w, t] = s;
        let q = kernel(Quat { x, y, z, w }, t);
        let p = production(Quat { x, y, z, w }, t);
        let out = [q.x, q.y, q.z, q.w];
        // As the tests: far outside 0..=1 the rounded binary32 angle times t is the answer's own
        // error, so the oracle is held only for tiny rotations there.
        let tiny = f64::from(x).hypot(f64::from(y)).hypot(f64::from(z)) <= 5e-4;
        let e = if t.abs() <= 3.0 || tiny { error(&[s], &[out]) } else { 0.0 };
        let region = if !(0.0..=1.0).contains(&t) {
            2
        } else if w.abs() > 0.9995 {
            0
        } else {
            1
        };
        regions[region] = regions[region].max(e);
        // Unit inputs give unit outputs: the tests' |q·q - 1| < 1e-6.
        let unit = |q: [f32; 4]| q.iter().map(|v| f64::from(*v) * f64::from(*v)).sum::<f64>();
        if (unit([x, y, z, w]) - 1.0).abs() < 1e-6 {
            norm = norm.max((unit(out) - 1.0).abs());
        }
        if e > max {
            max = e;
            worst = s;
        }
        if out.iter().zip([p.x, p.y, p.z, p.w]).any(|(a, b)| a.to_bits() != b.to_bits() && !(a.is_nan() && b.is_nan()))
        {
            changed += 1;
            changed_by_region[region] += 1;
        }
    });
    eprintln!("{}: outputs differing from production by region: {changed_by_region:?}", ENGINES[id]);
    (max, changed, worst, regions, norm)
}

/// FNV-1a of the output bits of `id` over the corpus: equal natively and in WASM when the
/// kernel is bit-identical across the targets.
pub fn digest(id: usize) -> u64 {
    let kernel = kernel(id);
    let mut hash = 0xcbf2_9ce4_8422_2325;
    corpus(|[x, y, z, w, t]| {
        let q = kernel(Quat { x, y, z, w }, t);
        for v in [q.x, q.y, q.z, q.w] {
            hash = fnv(hash, if v.is_nan() { 0x7fc0_0000 } else { v.to_bits() });
        }
    });
    hash
}
