//! XXH3 as the engine's crate computes it: the hashes `xxh3_tests.blood` asserts, and its speed.
use std::hint::black_box;
use std::time::Instant;
use xxhash_rust::xxh3::*;

/// The bytes both sides hash.
fn bytes(n: usize) -> Vec<u8> {
    let mut x = 1u64;
    (0..n)
        .map(|_| {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (x >> 56) as u8
        })
        .collect()
}

/// Folds one digest after another.
fn fold(h: u64, x: u64) -> u64 {
    (h ^ x).wrapping_mul(0x9E3779B97F4A7C15).rotate_left(29)
}

fn main() {
    let data = bytes(1 << 24);
    let lengths = || (0..2001).chain([4096, 65537, 1 << 20, (1 << 24) - 3]);
    let (mut plain, mut seeded, mut wide) = (0, 0, 0);
    for n in lengths() {
        let b = &data[..n];
        plain = fold(plain, xxh3_64(b));
        seeded = fold(seeded, xxh3_64_with_seed(b, (n as u64).wrapping_mul(0x1234_5678_9ABC_DEF1)));
        let d = xxh3_128(b);
        wide = fold(fold(wide, d as u64), (d >> 64) as u64);
    }
    println!("plain 0x{plain:016x}\nseeded 0x{seeded:016x}\nwide 0x{wide:016x}");
    for n in [8, 40, 200, 1000, 16 << 10, 1 << 20, 1 << 24] {
        let b = &data[..n];
        let rounds = ((1usize << 28) / (n + 64)).min(1 << 21);
        let mut best = f64::MAX;
        for _ in 0..15 {
            let t = Instant::now();
            for _ in 0..rounds {
                black_box(xxh3_64(black_box(b)));
            }
            best = best.min(t.elapsed().as_nanos() as f64 / rounds as f64);
        }
        println!("{n:>9} bytes {best:>12.1} ns {:>6.1} GB/s", n as f64 / best);
    }
    for piece in [8, 100, 5000] {
        let rounds = 40;
        let mut best = f64::MAX;
        for _ in 0..9 {
            let t = Instant::now();
            for _ in 0..rounds {
                let mut h = Xxh3::new();
                for p in black_box(&data[..1 << 20]).chunks(piece) {
                    h.update(p);
                }
                black_box(h.digest128());
            }
            best = best.min(t.elapsed().as_nanos() as f64 / rounds as f64);
        }
        println!("streamed by {piece:>5} {:>6.2} GB/s", (1 << 20) as f64 / best);
    }
}
