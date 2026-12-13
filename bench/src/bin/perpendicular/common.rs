//! Fixtures, kernels and checks shared by the native and SIMD128 perpendicular arenas.
//! Duff et al. (2017), https://jcgt.org/published/0006/01/01/;
//! Frisvad (2012), doi:10.1080/2165347X.2012.689606; Reynolds (2016/2017),
//! https://marc-b-reynolds.github.io/quaternions/2016/07/06/Orthonormal.html.

use std::hint::black_box;

use integra_math::vec::{self, UP, X};

pub type V = [f32; 3];
pub const MAX: usize = 4096;
/// Sphere inputs are normalized cube samples; upright inputs lean near +Y; pole inputs approach
/// both +Z and -Z geometrically. All satisfy the unit-vector contract.
pub const KINDS: [&str; 3] = ["sphere", "upright", "poles"];

/// Production before session sub-petal-mfsr (zebra-yncd): `a = y / (1 + |z|)`, then
/// `[-x*a, 1 - y*a, -sign(z)*y]`.
#[inline]
pub fn previous([x, y, z]: V) -> V {
    let a = y / (1.0 + z.abs());
    let signed_y = f32::from_bits(y.to_bits() ^ (z.to_bits() & 0x8000_0000));
    [-x * a, 1.0 - y * a, -signed_y]
}

/// Production before zebra-yncd: the cross product with whichever of `UP` and `X` is less aligned.
#[inline]
pub fn cross_axis(d: V) -> V {
    let other = if d[1].abs() < 0.9 { UP } else { X };
    vec::normalize_or(vec::cross(d, other), UP)
}

#[inline]
pub fn specialized(d: V) -> V {
    let p = if d[1].abs() < 0.9 { [-d[2], 0.0, d[0]] } else { [0.0, d[2], -d[1]] };
    vec::normalize_or(p, UP)
}

#[inline]
pub fn duff([x, y, z]: V) -> V {
    let sign = if z < 0.0 { -1.0 } else { 1.0 };
    let a = -1.0 / (sign + z);
    [x * y * a, sign + y * y * a, -y]
}

#[inline]
pub fn frisvad([x, y, z]: V) -> V {
    if z < -0.9999999 {
        return [0.0, -1.0, 0.0];
    }
    let a = 1.0 / (1.0 + z);
    [-x * y * a, 1.0 - y * y * a, -y]
}

/// Research: production's negated denominator written as `-1 - |z|` (an `and` and a float
/// subtraction instead of an `or` and an addition); the same bits.
#[inline]
pub fn negated_abs([x, y, z]: V) -> V {
    let a = y / (-1.0 - z.abs());
    [x * a, 1.0 + y * a, f32::from_bits(y.to_bits() ^ (!z.to_bits() & 0x8000_0000))]
}

pub struct Random(pub u64);

impl Random {
    pub fn unit(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1);
        (self.0 >> 32) as f64 / 4294967296.0
    }

    pub fn direction(&mut self) -> V {
        let p: [f64; 3] = std::array::from_fn(|_| 2.0 * self.unit() - 1.0);
        let r = 1.0 / p.iter().map(|v| v * v).sum::<f64>().sqrt();
        p.map(|v| (v * r) as f32)
    }
}

pub fn fixture(out: &mut [V], kind: usize, seed: u64) {
    let mut r = Random(seed);
    for (i, d) in out.iter_mut().enumerate() {
        *d = match kind {
            0 => r.direction(),
            1 => {
                let p = r.direction();
                vec::normalize_or([p[0] * 0.01, 1.0, p[2] * 0.01], UP)
            }
            _ => {
                let angle = r.unit() * std::f64::consts::TAU;
                let z = if i % 2 == 0 { -1.0 } else { 1.0 };
                let radius = 2.0f64.powi(-((i % 23) as i32) - 2);
                [radius * angle.cos(), radius * angle.sin(), z * (1.0 - radius * radius).sqrt()].map(|v| v as f32)
            }
        };
    }
}

/// The worst |d·p| and |p·p - 1| over a batch, in f64.
pub fn errors(input: &[V], output: &[V]) -> [f64; 2] {
    let mut worst = [0.0f64; 2];
    for (&d, &p) in input.iter().zip(output) {
        let d = d.map(f64::from);
        let p = p.map(f64::from);
        let dot = (0..3).map(|k| d[k] * p[k]).sum::<f64>().abs();
        let norm = (p.iter().map(|v| v * v).sum::<f64>() - 1.0).abs();
        worst = [worst[0].max(if dot.is_nan() { f64::INFINITY } else { dot }), worst[1].max(if norm.is_nan() { f64::INFINITY } else { norm })];
    }
    worst
}

#[inline(always)]
pub fn map(input: &[V], output: &mut [V], runs: usize, f: impl Fn(V) -> V) {
    for _ in 0..runs {
        for (&d, o) in black_box(input).iter().zip(black_box(&mut *output)) {
            *o = f(d);
        }
        black_box(&*output);
    }
}

/// Production against the frozen previous kernel, bit for bit (NaN payloads aside), on the
/// timing fixtures, poles, signed zeros, arbitrary binary32 patterns and random unit vectors.
pub fn verify() -> u64 {
    let mut checksum = 0u64;
    let mut check = |d: V| {
        let new = vec::perpendicular(d);
        let old = previous(d);
        for (n, o) in new.iter().zip(old) {
            assert!(n.to_bits() == o.to_bits() || n.is_nan() && o.is_nan(), "{d:?}: {new:?} vs {old:?}");
            checksum = (checksum ^ u64::from(if n.is_nan() { 0x7fc0_0000 } else { n.to_bits() })).wrapping_mul(0x100_0000_01b3);
        }
    };
    let mut batch = vec![[0.0; 3]; MAX];
    for kind in 0..KINDS.len() {
        for seed in [0xa1b2_c3d4, 0x1234_5678] {
            fixture(&mut batch, kind, seed);
            batch.iter().copied().for_each(&mut check);
        }
    }
    let edges = [0.0, -0.0, 1.0, -1.0, f32::from_bits(1), f32::MIN_POSITIVE, 0.5, f32::EPSILON, 1.0 - f32::EPSILON, f32::INFINITY, f32::NAN];
    for x in edges {
        for y in edges {
            for z in edges {
                check([x, y, z]);
            }
        }
    }
    let mut r = Random(0x9e37_79b9);
    for _ in 0..1_000_000 {
        check(r.direction());
        check(std::array::from_fn(|_| {
            r.unit();
            f32::from_bits((r.0 >> 32) as u32)
        }));
    }
    checksum
}
