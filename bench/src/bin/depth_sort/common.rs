//! Fixtures, oracle and checksum shared by the native and the V8 depth-sort arenas. Every
//! fixture is built from basic f32 operations on one seeded generator, so both targets sort the
//! same keys; the oracle is the standard library's stable sort with `total_cmp`, greatest first.

use std::hint::black_box;

pub type Key = (f32, u32);

pub const SIZES: [usize; 9] = [8, 64, 256, 257, 1024, 4096, 16_384, 100_000, 1_000_000];
pub const DISTRIBUTIONS: [&str; 8] =
    ["uniform", "descending", "ascending", "nearly", "equal", "few", "bursts", "special"];

/// Rows where NaN or signed zeros make `FloatOrd`/JavaScript comparisons differ from `total_cmp`.
pub fn special(distribution: usize) -> bool {
    DISTRIBUTIONS[distribution] == "special"
}

pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1)
    }

    pub fn next(&mut self) -> u32 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 32) as u32
    }

    pub fn unit(&mut self) -> f32 {
        (self.next() >> 8) as f32 * (1.0 / 16_777_216.0)
    }
}

fn descending(keys: &mut [Key]) {
    keys.sort_by(|a, b| b.0.total_cmp(&a.0));
}

/// The keys of `distribution` at `n`, indices ascending in push order as every caller pushes them.
pub fn fixture(distribution: usize, n: usize, out: &mut Vec<Key>) {
    fixture_seeded(distribution, n, 0, out);
}

/// `fixture` drawn from another seed (`DEPTH_SEED`): the same distribution, other keys.
pub fn fixture_seeded(distribution: usize, n: usize, seed: u64, out: &mut Vec<Key>) {
    let mut rng = Rng::new(0x5eed ^ (distribution as u64) << 40 ^ n as u64 ^ seed << 48);
    out.clear();
    let depth = |rng: &mut Rng| 0.1 + 500.0 * rng.unit();
    match DISTRIBUTIONS[distribution] {
        // View depths of sprites spread through the scene.
        "uniform" => out.extend((0..n).map(|i| (depth(&mut rng), i as u32))),
        // The order the sort produces, or its reverse, then numbered in that order.
        "descending" | "ascending" => {
            out.extend((0..n).map(|i| (depth(&mut rng), i as u32)));
            descending(out);
            if DISTRIBUTIONS[distribution] == "ascending" {
                out.reverse();
            }
            for (i, key) in out.iter_mut().enumerate() {
                key.1 = i as u32;
            }
        }
        // Last frame's order of particles in front of a running camera, keyed again this frame:
        // the eye stepped 11 cm and each particle drifted up to 1 cm (squared radial distance,
        // the particles' key).
        "nearly" => {
            let points: Vec<[f32; 3]> =
                (0..n).map(|_| [(rng.unit() - 0.5) * 40.0, rng.unit() * 10.0, -5.0 - rng.unit() * 75.0]).collect();
            let drift: Vec<[f32; 3]> = (0..n)
                .map(|_| [(rng.unit() - 0.5) * 0.02, (rng.unit() - 0.5) * 0.02, (rng.unit() - 0.5) * 0.02])
                .collect();
            let squared = |p: [f32; 3], eye: [f32; 3]| {
                let d = [p[0] - eye[0], p[1] - eye[1], p[2] - eye[2]];
                d[0] * d[0] + d[1] * d[1] + d[2] * d[2]
            };
            out.extend(points.iter().enumerate().map(|(i, &p)| (squared(p, [0.0, 1.7, 0.0]), i as u32)));
            descending(out);
            for (j, key) in out.iter_mut().enumerate() {
                let (p, v) = (points[key.1 as usize], drift[key.1 as usize]);
                *key = (squared([p[0] + v[0], p[1] + v[1], p[2] + v[2]], [0.1, 1.7, -0.05]), j as u32);
            }
        }
        "equal" => out.extend((0..n).map(|i| (3.0, i as u32))),
        // Sprites on a few layers (decals, a HUD-like stack of planes).
        "few" => {
            const LAYERS: [f32; 8] = [2.0, 5.0, 9.0, 14.0, 20.0, 27.0, 35.0, 44.0];
            out.extend((0..n).map(|i| (LAYERS[(rng.next() >> 29) as usize], i as u32)));
        }
        // Sixteen bursts, three particles in four exactly at their burst's depth (one emitter
        // centre), the rest spread round it.
        "bursts" => {
            let centres: Vec<f32> = (0..16).map(|_| 5.0 + 115.0 * rng.unit()).collect();
            out.extend((0..n).map(|i| {
                let centre = centres[(rng.next() >> 28) as usize];
                let spread = if rng.next() >> 30 == 0 { (rng.unit() - 0.5) * 4.0 } else { 0.0 };
                (centre + spread, i as u32)
            }));
        }
        // Depths along the view, before and behind the eye, with NaNs of both signs and payloads,
        // signed zeros, infinities and subnormals sprinkled through.
        "special" => out.extend((0..n).map(|i| {
            let roll = rng.next() % 100;
            let bits = match roll {
                0 => 0x7fc0_0000,
                1 => 0xffc0_0000 | (rng.next() & 0x3f_ffff),
                2..=4 => 0,
                5..=7 => 0x8000_0000,
                8 => 0x7f80_0000,
                9 => 0xff80_0000,
                10 => rng.next() & 0x807f_ffff,
                _ => ((rng.unit() - 0.5) * 100.0).to_bits(),
            };
            (f32::from_bits(bits), i as u32)
        })),
        other => unreachable!("{other}"),
    }
}

pub fn oracle(keys: &[Key]) -> Vec<Key> {
    let mut sorted = keys.to_vec();
    descending(&mut sorted);
    sorted
}

pub fn same(a: &[Key], b: &[Key]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a.0.to_bits(), a.1) == (b.0.to_bits(), b.1))
}

/// FNV-1a over every fixture's sorted keys and indices: the native and WASM builds must agree.
pub fn checksum(mut sort: impl FnMut(&mut Vec<Key>)) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    let mut keys = Vec::new();
    for distribution in 0..DISTRIBUTIONS.len() {
        for n in SIZES {
            fixture(distribution, n, &mut keys);
            sort(&mut keys);
            for &(key, index) in &keys {
                for word in [key.to_bits(), index] {
                    hash = (hash ^ u64::from(word)).wrapping_mul(0x100_0000_01b3);
                }
            }
        }
    }
    hash
}

/// Number of pairs out of order (merge count): how far from sorted a fixture is.
pub fn inversions(keys: &[Key]) -> u64 {
    fn count(v: &mut [u32], tmp: &mut Vec<u32>) -> u64 {
        if v.len() < 2 {
            return 0;
        }
        let mid = v.len() / 2;
        let mut total = count(&mut v[..mid], tmp) + count(&mut v[mid..], tmp);
        tmp.clear();
        let (mut i, mut j) = (0, mid);
        while i < mid && j < v.len() {
            if v[i] <= v[j] {
                tmp.push(v[i]);
                i += 1;
            } else {
                total += (mid - i) as u64;
                tmp.push(v[j]);
                j += 1;
            }
        }
        tmp.extend_from_slice(&v[i..mid]);
        tmp.extend_from_slice(&v[j..]);
        v.copy_from_slice(tmp);
        total
    }
    let mut order: Vec<u32> = keys.iter().map(|k| crate::kernels::order_bits(k.0)).collect();
    count(&mut order, &mut Vec::new())
}

pub struct Scratch {
    pub pairs: Vec<Key>,
    pub wide: Vec<u64>,
}

impl Scratch {
    pub fn new() -> Self {
        Scratch { pairs: Vec::new(), wide: Vec::new() }
    }
}

pub type Sorter = fn(&mut Vec<Key>, &mut Scratch);

/// One timed run: restore the fixture (charged alike to every engine), sort it.
#[inline(never)]
pub fn run(sort: Sorter, fixture: &[Key], keys: &mut Vec<Key>, scratch: &mut Scratch, runs: usize) {
    for _ in 0..runs {
        keys.clear();
        keys.extend_from_slice(black_box(fixture));
        sort(keys, scratch);
        black_box(&mut *keys);
    }
}

/// Neighbours out of order: what the kernel's survey counts before trying insertion.
pub fn descents(keys: &[Key]) -> usize {
    keys.windows(2).filter(|w| crate::kernels::order_bits(w[1].0) < crate::kernels::order_bits(w[0].0)).count()
}
