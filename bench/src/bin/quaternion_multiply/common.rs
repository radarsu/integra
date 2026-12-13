//! Fixtures, kernels and checks shared by the native and SIMD128 quaternion product arenas.
//! Fixtures use integer RNG and f64 basic operations only, so both targets build the same bits.

use integra_model::Quat;

use super::comparison;

pub const MAX: usize = 4096;
#[cfg(not(target_arch = "wasm32"))]
pub const DATASETS: [&str; 6] = ["wide", "near", "inverse", "half_turn", "non_unit", "mixed"];
#[cfg(not(target_arch = "wasm32"))]
pub const ENGINES: [&str; 8] =
    ["production", "previous", "bevy", "three_port", "playcanvas_port", "hadamard", "glam_form", "other_mask"];
/// Two quaternions, x y z w each.
pub type Sample = [f32; 8];
pub type Runner = fn(&[Sample], &mut [[f32; 4]], usize);
/// gamma(3) = 3u/(1-3u), u = 2^-24: production's bound on each component, relative to |a||b|.
pub const PRODUCTION_BOUND: f64 = 3.0 / 16_777_216.0 / (1.0 - 3.0 / 16_777_216.0);
/// gamma(4): the bound of a left-to-right sum of four products (three.js, PlayCanvas).
pub const TOLERANCE: f64 = 4.0 / 16_777_216.0 / (1.0 - 4.0 / 16_777_216.0);

#[inline]
fn previous(a: Quat, b: Quat) -> Quat {
    Quat {
        w: a.w * b.w - a.x * b.x - a.y * b.y - a.z * b.z,
        x: a.w * b.x + a.x * b.w + a.y * b.z - a.z * b.y,
        y: a.w * b.y - a.x * b.z + a.y * b.w + a.z * b.x,
        z: a.w * b.z + a.x * b.y - a.y * b.x + a.z * b.w,
    }
}

#[inline]
fn three(a: Quat, b: Quat) -> Quat {
    // refs/three.js/src/math/Quaternion.js: multiplyQuaternions, in its term order.
    Quat {
        x: a.x * b.w + a.w * b.x + a.y * b.z - a.z * b.y,
        y: a.y * b.w + a.w * b.y + a.z * b.x - a.x * b.z,
        z: a.z * b.w + a.w * b.z + a.x * b.y - a.y * b.x,
        w: a.w * b.w - a.x * b.x - a.y * b.y - a.z * b.z,
    }
}

#[inline]
fn playcanvas(a: Quat, b: Quat) -> Quat {
    // refs/engine/src/core/math/quat.js: mul2(lhs, rhs), in its term order.
    Quat {
        x: a.w * b.x + a.x * b.w + a.y * b.z - a.z * b.y,
        y: a.w * b.y + a.y * b.w + a.z * b.x - a.x * b.z,
        z: a.w * b.z + a.z * b.w + a.x * b.y - a.y * b.x,
        w: a.w * b.w - a.x * b.x - a.y * b.y - a.z * b.z,
    }
}

/// Eight-multiplication Hadamard algorithm, Cariow et al. (2024), doi:10.3390/app14188123,
/// equations 9-13, both variable operands transformed.
#[inline]
fn hadamard(a: Quat, b: Quat) -> Quat {
    let (a0, a1, a2, a3) = (a.w + a.x, a.w - a.x, a.y + a.z, a.y - a.z);
    let (b0, b1, b2, b3) = (b.w + b.x, b.w - b.x, b.y + b.z, b.y - b.z);
    let p0 = (a0 + a2) * (b0 + b2) * 0.25;
    let p1 = (a1 + a3) * (b1 + b3) * 0.25;
    let p2 = (a0 - a2) * (b0 - b2) * 0.25;
    let p3 = (a1 - a3) * (b1 - b3) * 0.25;
    let (u, v, s, t) = (p0 + p2, p1 + p3, p0 - p2, p1 - p3);
    Quat {
        w: 2.0 * a.w * b.w - (u + v),
        x: (u - v) - 2.0 * a.z * b.y,
        y: (s + t) - 2.0 * a.x * b.z,
        z: (s - t) - 2.0 * a.y * b.x,
    }
}

/// glam's / rtm's schedule (sign constants multiplied, two pair sums) with production's lanes:
/// the DirectXMath `XMQuaternionMultiply` family with its operands swapped.
#[inline]
fn glam_form(a: Quat, b: Quat) -> Quat {
    #[cfg(target_arch = "x86_64")]
    unsafe {
        use std::arch::x86_64::*;
        let a = _mm_setr_ps(a.x, a.y, a.z, a.w);
        let b = _mm_setr_ps(b.x, b.y, b.z, b.w);
        let w = _mm_mul_ps(_mm_shuffle_ps::<0xff>(a, a), b);
        let wzyx = _mm_shuffle_ps::<0x1b>(b, b);
        let x = _mm_mul_ps(_mm_mul_ps(_mm_shuffle_ps::<0x00>(a, a), wzyx), _mm_setr_ps(1.0, -1.0, 1.0, -1.0));
        let zwxy = _mm_shuffle_ps::<0xb1>(wzyx, wzyx);
        let y = _mm_mul_ps(_mm_mul_ps(_mm_shuffle_ps::<0x55>(a, a), zwxy), _mm_setr_ps(1.0, 1.0, -1.0, -1.0));
        let yxwz = _mm_shuffle_ps::<0x1b>(zwxy, zwxy);
        let z = _mm_mul_ps(_mm_mul_ps(_mm_shuffle_ps::<0xaa>(a, a), yxwz), _mm_setr_ps(-1.0, 1.0, 1.0, -1.0));
        let r: [f32; 4] = std::mem::transmute(_mm_add_ps(_mm_add_ps(w, x), _mm_add_ps(y, z)));
        Quat { x: r[0], y: r[1], z: r[2], w: r[3] }
    }
    #[cfg(target_arch = "wasm32")]
    {
        use std::arch::wasm32::*;
        let a = f32x4(a.x, a.y, a.z, a.w);
        let b = f32x4(b.x, b.y, b.z, b.w);
        let w = f32x4_mul(i32x4_shuffle::<3, 3, 7, 7>(a, a), b);
        let wzyx = i32x4_shuffle::<3, 2, 5, 4>(b, b);
        let x = f32x4_mul(f32x4_mul(i32x4_shuffle::<0, 0, 4, 4>(a, a), wzyx), f32x4(1.0, -1.0, 1.0, -1.0));
        let zwxy = i32x4_shuffle::<1, 0, 7, 6>(wzyx, wzyx);
        let y = f32x4_mul(f32x4_mul(i32x4_shuffle::<1, 1, 5, 5>(a, a), zwxy), f32x4(1.0, 1.0, -1.0, -1.0));
        let yxwz = i32x4_shuffle::<3, 2, 5, 4>(zwxy, zwxy);
        let z = f32x4_mul(f32x4_mul(i32x4_shuffle::<2, 2, 6, 6>(a, a), yxwz), f32x4(-1.0, 1.0, 1.0, -1.0));
        let r = f32x4_add(f32x4_add(w, x), f32x4_add(y, z));
        Quat {
            x: f32x4_extract_lane::<0>(r),
            y: f32x4_extract_lane::<1>(r),
            z: f32x4_extract_lane::<2>(r),
            w: f32x4_extract_lane::<3>(r),
        }
    }
}

/// Production with the other target's mask placement: products masked on x86_64 (WASM's form),
/// inputs masked on wasm32 (SSE2's form). Same bits: negation commutes with rounding.
#[inline]
fn other_mask(a: Quat, b: Quat) -> Quat {
    #[cfg(target_arch = "x86_64")]
    unsafe {
        use std::arch::x86_64::*;
        let a = _mm_setr_ps(a.x, a.y, a.z, a.w);
        let b = _mm_setr_ps(b.x, b.y, b.z, b.w);
        let w = _mm_mul_ps(_mm_shuffle_ps::<0xff>(a, a), b);
        let x = _mm_mul_ps(_mm_shuffle_ps::<0x00>(a, a), _mm_shuffle_ps::<0x1b>(b, b));
        let y = _mm_mul_ps(_mm_shuffle_ps::<0x55>(a, a), _mm_shuffle_ps::<0x4e>(b, b));
        let z = _mm_mul_ps(_mm_shuffle_ps::<0xaa>(a, a), _mm_shuffle_ps::<0xb1>(b, b));
        let x = _mm_xor_ps(x, _mm_setr_ps(0.0, -0.0, 0.0, -0.0));
        let y = _mm_xor_ps(y, _mm_setr_ps(0.0, 0.0, -0.0, -0.0));
        let z = _mm_xor_ps(z, _mm_setr_ps(-0.0, 0.0, 0.0, -0.0));
        let r: [f32; 4] = std::mem::transmute(_mm_add_ps(_mm_add_ps(w, x), _mm_add_ps(y, z)));
        Quat { x: r[0], y: r[1], z: r[2], w: r[3] }
    }
    #[cfg(target_arch = "wasm32")]
    {
        use std::arch::wasm32::*;
        let a = f32x4(a.x, a.y, a.z, a.w);
        let b = f32x4(b.x, b.y, b.z, b.w);
        let bx = v128_xor(i32x4_shuffle::<3, 2, 5, 4>(b, b), i32x4(0, i32::MIN, 0, i32::MIN));
        let by = v128_xor(i32x4_shuffle::<2, 3, 0, 1>(b, b), i32x4(0, 0, i32::MIN, i32::MIN));
        let bz = v128_xor(i32x4_shuffle::<1, 0, 3, 2>(b, b), i32x4(i32::MIN, 0, 0, i32::MIN));
        let w = f32x4_mul(i32x4_shuffle::<3, 3, 7, 7>(a, a), b);
        let x = f32x4_mul(i32x4_shuffle::<0, 0, 4, 4>(a, a), bx);
        let y = f32x4_mul(i32x4_shuffle::<1, 1, 5, 5>(a, a), by);
        let z = f32x4_mul(i32x4_shuffle::<2, 2, 6, 6>(a, a), bz);
        let r = f32x4_add(f32x4_add(w, x), f32x4_add(y, z));
        Quat {
            x: f32x4_extract_lane::<0>(r),
            y: f32x4_extract_lane::<1>(r),
            z: f32x4_extract_lane::<2>(r),
            w: f32x4_extract_lane::<3>(r),
        }
    }
}

#[inline]
fn bevy(a: Quat, b: Quat) -> Quat {
    let q = comparison::Quat::from_xyzw(a.x, a.y, a.z, a.w) * comparison::Quat::from_xyzw(b.x, b.y, b.z, b.w);
    Quat { x: q.x, y: q.y, z: q.z, w: q.w }
}

#[inline]
fn quat(s: &[f32]) -> Quat {
    Quat { x: s[0], y: s[1], z: s[2], w: s[3] }
}

#[inline(always)]
fn run(input: &[Sample], output: &mut [[f32; 4]], runs: usize, kernel: impl Fn(Quat, Quat) -> Quat) {
    for _ in 0..runs {
        for (s, out) in std::hint::black_box(input).iter().zip(output.iter_mut()) {
            let q = kernel(quat(&s[..4]), quat(&s[4..]));
            *out = [q.x, q.y, q.z, q.w];
        }
        std::hint::black_box(&*output);
    }
}

pub fn runner(id: usize) -> Runner {
    match id {
        0 => |i, o, n| run(i, o, n, |a, b| a * b),
        1 => |i, o, n| run(i, o, n, previous),
        2 => |i, o, n| run(i, o, n, bevy),
        3 => |i, o, n| run(i, o, n, three),
        4 => |i, o, n| run(i, o, n, playcanvas),
        5 => |i, o, n| run(i, o, n, hadamard),
        6 => |i, o, n| run(i, o, n, glam_form),
        7 => |i, o, n| run(i, o, n, other_mask),
        _ => unreachable!(),
    }
}

/// SplitMix64.
pub struct Random(pub u64);
impl Random {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    /// Uniform in [-1, 1).
    pub fn signed(&mut self) -> f64 {
        (self.next() >> 11) as f64 * (2.0 / (1u64 << 53) as f64) - 1.0
    }
    pub fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    /// Uniform inside the unit 4-ball (rejection), so its direction is uniform on S³.
    fn ball4(&mut self) -> [f64; 4] {
        loop {
            let v = [self.signed(), self.signed(), self.signed(), self.signed()];
            let n = v.iter().map(|c| c * c).sum::<f64>();
            if n > 1e-6 && n <= 1.0 {
                return v;
            }
        }
    }
    fn ball3(&mut self) -> [f64; 3] {
        loop {
            let v = [self.signed(), self.signed(), self.signed()];
            let n = v.iter().map(|c| c * c).sum::<f64>();
            if n > 1e-6 && n <= 1.0 {
                return v;
            }
        }
    }
}

fn unit(v: [f64; 4]) -> [f32; 4] {
    let r = 1.0 / v.iter().map(|c| c * c).sum::<f64>().sqrt();
    v.map(|c| (c * r) as f32)
}

/// A uniform random rotation.
fn wide(r: &mut Random) -> [f32; 4] {
    unit(r.ball4())
}

/// A rotation below 0.05 rad about a uniform axis, either sign of w.
fn near(r: &mut Random) -> [f32; 4] {
    let [x, y, z] = r.ball3().map(|c| c * 0.025);
    let w = if r.below(2) == 0 { 1.0 } else { -1.0 };
    unit([x, y, z, w])
}

/// A half turn: zero scalar, uniform axis.
fn half_turn(r: &mut Random) -> [f32; 4] {
    let [x, y, z] = r.ball3();
    unit([x, y, z, 0.0])
}

/// Hamilton's product is defined for any quaternions (glam's `mul_quat` asserts nothing):
/// lengths log-uniform in [1/16, 16].
fn non_unit(r: &mut Random) -> [f32; 4] {
    let s = 2f64.powi(r.below(9) as i32 - 4) * (1.0 + 0.5 * (r.signed() + 1.0));
    wide(r).map(|c| (f64::from(c) * s) as f32)
}

fn pair(dataset: usize, r: &mut Random) -> Sample {
    let dataset = if dataset == 5 { r.below(5) as usize } else { dataset };
    let (a, b) = match dataset {
        0 => (wide(r), wide(r)),
        // A delta on a pose, as an animation layer or an integrator step applies it.
        1 => (wide(r), near(r)),
        // q · q*: the vector part cancels to rounding.
        2 => {
            let a = wide(r);
            (a, [-a[0], -a[1], -a[2], a[3]])
        }
        3 => (wide(r), half_turn(r)),
        4 => (non_unit(r), non_unit(r)),
        _ => unreachable!(),
    };
    [a[0], a[1], a[2], a[3], b[0], b[1], b[2], b[3]]
}

pub fn fixture(dataset: usize, out: &mut [Sample]) {
    let mut r = Random(0x5eed_0000 + dataset as u64);
    for s in out {
        *s = pair(dataset, &mut r);
    }
}

pub fn reference(s: &Sample) -> [f64; 4] {
    let [x, y, z, w, i, j, k, v] = s.map(f64::from);
    [
        w * i + x * v + y * k - z * j,
        w * j - x * k + y * v + z * i,
        w * k + x * j - y * i + z * v,
        w * v - x * i - y * j - z * k,
    ]
}

/// Largest component error relative to |a||b| (each component is bounded by |a||b|).
pub fn error(input: &[Sample], output: &[[f32; 4]]) -> f64 {
    input
        .iter()
        .zip(output)
        .map(|(s, out)| {
            let [x, y, z, w, i, j, k, v] = s.map(f64::from);
            let scale = ((x * x + y * y + z * z + w * w) * (i * i + j * j + k * k + v * v)).sqrt();
            let expected = reference(s);
            (0..4).map(|c| (f64::from(out[c]) - expected[c]).abs() / scale).fold(0.0, f64::max)
        })
        .fold(0.0, f64::max)
}

fn fnv(hash: &mut u64, q: [f32; 4]) {
    for c in q {
        // NaN payloads are unspecified: hash one canonical NaN.
        let bits = if c.is_nan() { 0x7fc0_0000 } else { c.to_bits() };
        for byte in bits.to_le_bytes() {
            *hash = (*hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
}

/// Edge components: signed zeros, subnormals, extremes, infinities, NaN.
const SPECIAL: [f32; 12] =
    [0.0, -0.0, 1.0, -1.0, 1e-40, -1e-40, f32::MIN_POSITIVE, 3e38, -3e38, f32::INFINITY, f32::NEG_INFINITY, f32::NAN];

/// FNV-1a over production's output bits: 2^20 pairs of each dataset, 2^20 pairs of arbitrary
/// binary32 bit patterns and every special-component pattern of the form (s, s', s'', s''')
/// times a random operand. Also returns the largest relative error on the finite datasets.
pub fn verify() -> (u64, f64) {
    let mut hash = 0xcbf2_9ce4_8422_2325;
    let mut worst = 0.0f64;
    let mut block = vec![[0.0; 8]; MAX];
    let mut out = vec![[0.0; 4]; MAX];
    let mut r = Random(0xd16e_57);
    for dataset in 0..5 {
        for _ in 0..(1 << 20) / MAX {
            for s in block.iter_mut() {
                *s = pair(dataset, &mut r);
            }
            runner(0)(&block, &mut out, 1);
            worst = worst.max(error(&block, &out));
            out.iter().for_each(|&q| fnv(&mut hash, q));
        }
    }
    for _ in 0..(1 << 20) / MAX {
        for s in block.iter_mut() {
            *s = std::array::from_fn(|_| f32::from_bits(r.next() as u32));
        }
        runner(0)(&block, &mut out, 1);
        out.iter().for_each(|&q| fnv(&mut hash, q));
    }
    let n = SPECIAL.len();
    for pattern in 0..n * n * n * n {
        let a = [SPECIAL[pattern % n], SPECIAL[pattern / n % n], SPECIAL[pattern / n / n % n], SPECIAL[pattern / n / n / n]];
        let b = wide(&mut r);
        for s in [[a[0], a[1], a[2], a[3], b[0], b[1], b[2], b[3]], [b[0], b[1], b[2], b[3], a[0], a[1], a[2], a[3]]] {
            runner(0)(&[s], &mut out[..1], 1);
            fnv(&mut hash, out[0]);
        }
    }
    (hash, worst)
}
