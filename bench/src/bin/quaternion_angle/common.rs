//! Fixtures, kernels and checks shared by the native and SIMD128 rotation-angle arenas.
//! Fixtures use integer RNG and f64 basic operations only, so both targets build the same bits.

use integra_model::Quat;

use super::comparison;

pub const MAX: usize = 4096;
#[cfg(not(target_arch = "wasm32"))]
pub const DATASETS: [&str; 6] = ["wide", "near", "half_turn", "identity", "drift", "mixed"];
#[cfg(not(target_arch = "wasm32"))]
pub const ENGINES: [&str; 13] = [
    "production",
    "previous",
    "bevy",
    "three_port",
    "playcanvas_port",
    "horner",
    "single_precision",
    "atan2",
    "f32_root",
    "early_one",
    "select_clamp",
    "early_cold",
    "clamp",
];
pub type Sample = [f32; 4];
pub type Runner = fn(&[Sample], &mut [f32], usize);

#[inline]
fn previous(q: Quat) -> f32 {
    2.0 * q.w.abs().min(1.0).acos()
}

#[inline]
fn bevy(q: Quat) -> f32 {
    // glam 0.33.12 angle_between: DirectXMath's XMScalarAcos degree-7 estimate of |dot|.
    comparison::Quat::IDENTITY.angle_between(comparison::Quat::from_xyzw(q.x, q.y, q.z, q.w))
}

#[inline]
fn three(q: Quat) -> f32 {
    // refs/three.js/src/math/Quaternion.js: identity.angleTo(q) = 2 acos(|clamp(dot, -1, 1)|).
    2.0 * q.w.clamp(-1.0, 1.0).abs().acos()
}

#[inline]
fn playcanvas(q: Quat) -> f32 {
    // refs/engine/src/core/math/quat.js: |getAxisAngle(axis)| back to radians, on the
    // canonical hemisphere (w >= 0) with w clamped, as the JS adapter feeds it. The axis
    // work does not reach the angle and is dropped here (it runs in the JS arena).
    let radians = 2.0 * q.w.abs().min(1.0).acos();
    let degrees = radians * (180.0 / std::f32::consts::PI);
    degrees * (std::f32::consts::PI / 180.0)
}

#[inline]
fn horner(q: Quat) -> f32 {
    // Same degree and coefficients as production: isolates the evaluation schedule.
    let w = f64::from(q.w.abs().min(1.0));
    let p = (((((((0.001_435_929_866_829_610_5 * w - 0.008_232_196_211_793_053) * w + 0.022_545_801_833_985_024)
        * w
        - 0.041_898_557_532_476_84)
        * w
        + 0.065_367_525_886_358_64)
        * w
        - 0.101_250_559_924_778_83)
        * w
        + 0.178_069_400_215_868_26)
        * w
        - 0.429_202_872_973_760_7)
        * w
        + std::f64::consts::PI;
    (p * (1.0 - w).sqrt()) as f32
}

#[inline]
fn single_precision(q: Quat) -> f32 {
    // Rejected by flour-sunm: degree 7, f32 Estrin.
    let w = q.w.abs().min(1.0);
    let w2 = w * w;
    let w4 = w2 * w2;
    let a = std::f32::consts::PI - 0.429_199_2 * w;
    let b = 0.177_973_9 - 0.100_415_684 * w;
    let c = 0.061_923_19 - 0.034_324_06 * w;
    let d = 0.013_414_461 - 0.002_538_123 * w;
    ((a + b * w2) + (c + d * w2) * w4) * (1.0 - w).sqrt()
}

#[inline]
fn atan2(q: Quat) -> f32 {
    // The geometric form: 2 atan2(|v|, |w|). Scale-invariant, keeps rotations whose w rounds
    // to 1, but a different contract from acos(min(|w|, 1)).
    let v = (q.x * q.x + q.y * q.y + q.z * q.z).sqrt();
    2.0 * v.atan2(q.w.abs())
}

#[inline]
fn f32_root(q: Quat) -> f32 {
    // Production's polynomial with the root in binary32: 1 - w is exact in f32 for w >= 1/2.
    let w32 = q.w.abs().min(1.0);
    let w = f64::from(w32);
    let w2 = w * w;
    let w4 = w2 * w2;
    let a = std::f64::consts::PI - 0.429_202_872_973_760_7 * w;
    let b = 0.178_069_400_215_868_26 - 0.101_250_559_924_778_83 * w;
    let c = 0.065_367_525_886_358_64 - 0.041_898_557_532_476_84 * w;
    let d = 0.022_545_801_833_985_024 - 0.008_232_196_211_793_053 * w;
    let high = (c + d * w2) + 0.001_435_929_866_829_610_5 * w4;
    let root = f64::from(((1.0 - w) as f32).sqrt());
    (((a + b * w2) + high * w4) * root) as f32
}

#[inline]
fn early_one(q: Quat) -> f32 {
    // Production with an early return where its result is exactly +0: |w| >= 1 and NaN
    // (min(NaN, 1) = 1). Same bits on every input; one branch, never taken on unit rotations.
    let w = q.w.abs();
    if !(w < 1.0) {
        return 0.0;
    }
    let w = f64::from(w);
    let w2 = w * w;
    let w4 = w2 * w2;
    let a = std::f64::consts::PI - 0.429_202_872_973_760_7 * w;
    let b = 0.178_069_400_215_868_26 - 0.101_250_559_924_778_83 * w;
    let c = 0.065_367_525_886_358_64 - 0.041_898_557_532_476_84 * w;
    let d = 0.022_545_801_833_985_024 - 0.008_232_196_211_793_053 * w;
    let high = (c + d * w2) + 0.001_435_929_866_829_610_5 * w4;
    (((a + b * w2) + high * w4) * (1.0 - w).sqrt()) as f32
}

#[inline]
fn early_cold(q: Quat) -> f32 {
    // `early_one` with the early arm marked cold. LLVM 23's loop vectorizer weights a predicated
    // block by its branch probability, 1/2 without weights: the scalar loop then looks half as
    // costly as it is and vectorizing "not beneficial". Cold, the polynomial's block weighs fully,
    // a batch vectorizes (both arms computed, then blended), and a lone call keeps the branch.
    let w = q.w.abs();
    if !(w < 1.0) {
        core::hint::cold_path();
        return 0.0;
    }
    polynomial(f64::from(w))
}

/// The branch-free native kernel before sub-phone-xvnq: `min(|w|, 1)`, then the polynomial.
#[inline]
fn clamp(q: Quat) -> f32 {
    polynomial(f64::from(q.w.abs().min(1.0)))
}

/// Production's degree-8 polynomial times the root, on w in [0, 1].
#[inline(always)]
fn polynomial(w: f64) -> f32 {
    let w2 = w * w;
    let w4 = w2 * w2;
    let a = std::f64::consts::PI - 0.429_202_872_973_760_7 * w;
    let b = 0.178_069_400_215_868_26 - 0.101_250_559_924_778_83 * w;
    let c = 0.065_367_525_886_358_64 - 0.041_898_557_532_476_84 * w;
    let d = 0.022_545_801_833_985_024 - 0.008_232_196_211_793_053 * w;
    let high = (c + d * w2) + 0.001_435_929_866_829_610_5 * w4;
    (((a + b * w2) + high * w4) * (1.0 - w).sqrt()) as f32
}

#[inline]
fn select_clamp(q: Quat) -> f32 {
    // Production with min(|w|, 1) as a select. Same value for every |w|: NaN fails the comparison
    // and takes 1, as f32::min does. WASM's f32.min propagates NaN, so f32::min costs a NaN
    // fix-up there; the select is f32.lt and select. Natively both are minss.
    let w = q.w.abs();
    let w = f64::from(if w < 1.0 { w } else { 1.0 });
    let w2 = w * w;
    let w4 = w2 * w2;
    let a = std::f64::consts::PI - 0.429_202_872_973_760_7 * w;
    let b = 0.178_069_400_215_868_26 - 0.101_250_559_924_778_83 * w;
    let c = 0.065_367_525_886_358_64 - 0.041_898_557_532_476_84 * w;
    let d = 0.022_545_801_833_985_024 - 0.008_232_196_211_793_053 * w;
    let high = (c + d * w2) + 0.001_435_929_866_829_610_5 * w4;
    (((a + b * w2) + high * w4) * (1.0 - w).sqrt()) as f32
}

#[inline(always)]
fn run(input: &[Sample], output: &mut [f32], runs: usize, kernel: impl Fn(Quat) -> f32) {
    if input.len() == 1 {
        // A lone call, as every caller in the engine makes one (sub-phone-xvnq): a loop over one
        // input would charge a kernel the compiler vectorizes across inputs its vector loop's
        // dispatch, which an inlined call never pays. Every engine gets this same loop.
        for _ in 0..runs {
            let [x, y, z, w] = *std::hint::black_box(&input[0]);
            output[0] = kernel(Quat { x, y, z, w });
            std::hint::black_box(&*output);
        }
        return;
    }
    for _ in 0..runs {
        for (&[x, y, z, w], out) in std::hint::black_box(input).iter().zip(output.iter_mut()) {
            *out = kernel(Quat { x, y, z, w });
        }
        std::hint::black_box(&*output);
    }
}

pub fn runner(id: usize) -> Runner {
    match id {
        0 => |i, o, n| run(i, o, n, Quat::angle),
        1 => |i, o, n| run(i, o, n, previous),
        2 => |i, o, n| run(i, o, n, bevy),
        3 => |i, o, n| run(i, o, n, three),
        4 => |i, o, n| run(i, o, n, playcanvas),
        5 => |i, o, n| run(i, o, n, horner),
        6 => |i, o, n| run(i, o, n, single_precision),
        7 => |i, o, n| run(i, o, n, atan2),
        8 => |i, o, n| run(i, o, n, f32_root),
        9 => |i, o, n| run(i, o, n, early_one),
        10 => |i, o, n| run(i, o, n, select_clamp),
        11 => |i, o, n| run(i, o, n, early_cold),
        12 => |i, o, n| run(i, o, n, clamp),
        _ => unreachable!(),
    }
}

/// The acos contract every engine but `atan2` implements: 2 acos(min(|w|, 1)) of the binary32 w.
pub fn contract(q: &Sample) -> f64 {
    2.0 * f64::from(q[3]).abs().min(1.0).acos()
}

/// The angle of the rotation the four components represent: 2 atan2(|v|, |w|).
pub fn geometric(q: &Sample) -> f64 {
    let [x, y, z, w] = q.map(f64::from);
    2.0 * (x * x + y * y + z * z).sqrt().atan2(w.abs())
}

/// Each engine against its own contract: `atan2` against the geometric angle.
pub fn error(engine: usize, input: &[Sample], output: &[f32]) -> f64 {
    let oracle = if engine == 7 { geometric } else { contract };
    input.iter().zip(output).map(|(q, &a)| (f64::from(a) - oracle(q)).abs()).fold(0.0, f64::max)
}

pub fn geometric_error(input: &[Sample], output: &[f32]) -> f64 {
    input.iter().zip(output).map(|(q, &a)| (f64::from(a) - geometric(q)).abs()).fold(0.0, f64::max)
}

/// Production: 1.3e-7 and one ulp (checked separately); glam's degree-7 estimate: 1e-6.
pub fn tolerance(engine: usize) -> f64 {
    match engine {
        2 | 4 | 6 => 1e-6,
        _ => 2.5e-7,
    }
}

/// Production's ulp distance from the correctly rounded contract, largest over the batch.
pub fn ulps(input: &[Sample], output: &[f32]) -> u32 {
    input.iter().zip(output).map(|(q, &a)| a.to_bits().abs_diff((contract(q) as f32).to_bits())).max().unwrap_or(0)
}

/// SplitMix64.
struct Random(u64);
impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn signed(&mut self) -> f64 {
        (self.next() >> 11) as f64 * (2.0 / (1u64 << 53) as f64) - 1.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn sign(&mut self) -> f64 {
        if self.below(2) == 0 { 1.0 } else { -1.0 }
    }
    fn ball(&mut self, n: usize) -> [f64; 4] {
        loop {
            let mut v = [0.0; 4];
            v[..n].iter_mut().for_each(|c| *c = self.signed());
            let s = v.iter().map(|c| c * c).sum::<f64>();
            if s > 1e-6 && s <= 1.0 {
                return v;
            }
        }
    }
}

fn unit(v: [f64; 4]) -> [f64; 4] {
    let r = 1.0 / v.iter().map(|c| c * c).sum::<f64>().sqrt();
    v.map(|c| c * r)
}

fn sample(dataset: usize, r: &mut Random) -> Sample {
    let dataset = if dataset == 5 { r.below(5) as usize } else { dataset };
    let q = match dataset {
        // Uniform rotations: both hemispheres, angles weighted toward the half turn.
        0 => unit(r.ball(4)),
        // Below 0.05 rad, either hemisphere.
        1 => {
            let [x, y, z, _] = r.ball(3).map(|c| c * 0.025);
            unit([x, y, z, r.sign()])
        }
        // Within 0.05 rad of a half turn, either hemisphere.
        2 => {
            let [x, y, z, _] = unit(r.ball(3));
            unit([x, y, z, 0.025 * r.signed()])
        }
        // w = ±1 after rounding: exact identities and vector parts below 2^-13.
        3 => {
            let scale = if r.below(4) == 0 { 0.0 } else { 2f64.powi(-13 - r.below(20) as i32) };
            let [x, y, z, _] = r.ball(3).map(|c| c * scale);
            [x, y, z, r.sign()]
        }
        // Accumulated products: any of the above, length off by up to 2^-20 (|w| may pass 1).
        _ => {
            let q = sample(r.below(4) as usize, r).map(f64::from);
            let s = 1.0 + r.signed() * 2f64.powi(-20);
            q.map(|c| c * s)
        }
    };
    q.map(|c| c as f32)
}

pub fn fixture(dataset: usize, out: &mut [Sample]) {
    let mut r = Random(0xa461_e000 + dataset as u64);
    for s in out {
        *s = sample(dataset, &mut r);
    }
}

fn fnv(hash: &mut u64, a: f32) {
    let bits = if a.is_nan() { 0x7fc0_0000 } else { a.to_bits() };
    for byte in bits.to_le_bytes() {
        *hash = (*hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
    }
}

/// FNV-1a over production's output bits for every `step`-th binary32 w in [0, 1] (the result
/// depends on |w| only), both signs of each, then w above 1, infinities and NaN. With
/// `accuracy`, also the largest error against the f64 contract and in ulps.
pub fn verify(step: u32, accuracy: bool) -> (u64, f64, u32) {
    let mut hash = 0xcbf2_9ce4_8422_2325;
    let (mut worst, mut ulps) = (0.0f64, 0u32);
    let mut bits = 0u32;
    while bits <= 1.0f32.to_bits() {
        let w = f32::from_bits(bits);
        for w in [w, -w] {
            let a = Quat { x: 0.0, y: 0.0, z: 0.0, w }.angle();
            fnv(&mut hash, a);
            if accuracy && w >= 0.0 {
                assert_eq!(early_one(Quat { x: 0.0, y: 0.0, z: 0.0, w }).to_bits(), a.to_bits(), "early_one at {w}");
                assert_eq!(select_clamp(Quat { x: 0.0, y: 0.0, z: 0.0, w }).to_bits(), a.to_bits(), "select_clamp at {w}");
                assert_eq!(early_cold(Quat { x: 0.0, y: 0.0, z: 0.0, w }).to_bits(), a.to_bits(), "early_cold at {w}");
                assert_eq!(clamp(Quat { x: 0.0, y: 0.0, z: 0.0, w }).to_bits(), a.to_bits(), "clamp at {w}");
                let expected = 2.0 * f64::from(w).acos();
                worst = worst.max((f64::from(a) - expected).abs());
                ulps = ulps.max(a.to_bits().abs_diff((expected as f32).to_bits()));
            }
        }
        bits += step;
    }
    for w in [1.0000001f32, 1.5, 3e38, f32::INFINITY, -f32::INFINITY, f32::NAN, -f32::NAN] {
        let q = Quat { x: 0.5, y: 0.5, z: 0.5, w };
        let a = q.angle();
        if accuracy {
            assert_eq!(early_one(q).to_bits(), a.to_bits(), "early_one at {w}");
            assert_eq!(select_clamp(q).to_bits(), a.to_bits(), "select_clamp at {w}");
            assert_eq!(early_cold(q).to_bits(), a.to_bits(), "early_cold at {w}");
            assert_eq!(clamp(q).to_bits(), a.to_bits(), "clamp at {w}");
        }
        fnv(&mut hash, a);
    }
    (hash, worst, ulps)
}
