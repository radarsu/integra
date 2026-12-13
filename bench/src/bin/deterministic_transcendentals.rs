//! Timings and binary32 validation of deterministic elementary math. See OPTIMIZATIONS.md.
use std::time::Instant;

#[path = "deterministic_transcendentals/common.rs"]
mod common;
use common::{
    CASES, MAX, OPS, Op, expected, fixture, frozen, production, push_checksum, repeat, same, ulps, verification,
};

/// Every binary32 input of each one-argument operation, on every core: at most one ULP from the
/// rounded binary64 oracle, the worst error against the unrounded oracle, and the results that
/// differ from the frozen kernels. Then 2^32 random pairs for each two-argument operation.
fn verify_exhaustive() {
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()) as u64;
    let chunk = (1u64 << 32).div_ceil(threads);
    for op in [Op::Atan, Op::Asin, Op::Acos, Op::Ln, Op::Tan] {
        let parts: Vec<(u64, u64, u64, f64)> = std::thread::scope(|scope| {
            let workers: Vec<_> = (0..threads)
                .map(|t| {
                    scope.spawn(move || {
                        let (mut rounded_off, mut frozen_off, mut changed, mut worst) = (0, 0, 0, 0.0f64);
                        for bits in t * chunk..((t + 1) * chunk).min(1 << 32) {
                            let pair = [f32::from_bits(bits as u32), 0.0];
                            let got = production(op, pair);
                            let want = expected(op, pair);
                            let error = ulps(want, got);
                            assert!(
                                want.is_finite() == got.is_finite() && error <= 1,
                                "{op:?} {pair:?}: {got:?} vs {want:?}"
                            );
                            rounded_off += u64::from(error != 0);
                            let old = frozen(op, pair);
                            frozen_off += u64::from(ulps(want, old) != 0);
                            changed += u64::from(!same(got, old));
                            if let Some(exact) = exact(op, pair[0]) {
                                worst = worst.max(real_ulps(got, exact));
                            }
                        }
                        (rounded_off, frozen_off, changed, worst)
                    })
                })
                .collect();
            workers.into_iter().map(|w| w.join().unwrap()).collect()
        });
        let rounded_off: u64 = parts.iter().map(|p| p.0).sum();
        let frozen_off: u64 = parts.iter().map(|p| p.1).sum();
        let changed: u64 = parts.iter().map(|p| p.2).sum();
        let worst = parts.iter().map(|p| p.3).fold(0.0, f64::max);
        println!(
            "{op:?}: 4294967296 inputs, max 1 ULP, {rounded_off} not the rounded oracle (frozen {frozen_off}), worst {worst:.4} ULP from the exact value, {changed} changes from frozen bits"
        );
    }
    // The exponential, which this arena does not time: every input against the binary64 oracle.
    let parts: Vec<(u64, f64)> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|t| {
                scope.spawn(move || {
                    let (mut rounded_off, mut worst) = (0, 0.0f64);
                    for bits in t * chunk..((t + 1) * chunk).min(1 << 32) {
                        let x = f32::from_bits(bits as u32);
                        let got = integra_kernel::math::exp(x);
                        let exact = f64::from(x).exp();
                        let error = ulps(exact as f32, got);
                        assert!(error <= 1, "exp {x:?}: {got:?} vs {exact:?}");
                        rounded_off += u64::from(error != 0);
                        if exact.is_finite() && exact != 0.0 && (exact as f32).is_finite() {
                            worst = worst.max(real_ulps(got, exact));
                        }
                    }
                    (rounded_off, worst)
                })
            })
            .collect();
        workers.into_iter().map(|w| w.join().unwrap()).collect()
    });
    let rounded_off: u64 = parts.iter().map(|p| p.0).sum();
    let worst = parts.iter().map(|p| p.1).fold(0.0, f64::max);
    println!(
        "Exp: 4294967296 inputs, max 1 ULP, {rounded_off} not the rounded oracle, worst {worst:.4} ULP from the exact value"
    );
    // Two-argument operations: 2^32 random pairs each, half raw bits and half shaped to the
    // evaluated range (powers whose results are finite and nonzero, ratios across all octants).
    for op in [Op::Pow, Op::Atan2, Op::Hypot] {
        let parts: Vec<(u64, u64)> = std::thread::scope(|scope| {
            let workers: Vec<_> = (0..threads)
                .map(|t| {
                    scope.spawn(move || {
                        let (mut rounded_off, mut changed) = (0, 0);
                        let mut seed = 0x9e37_79b9_7f4a_7c15u64.wrapping_mul(t + 1);
                        let mut next = || {
                            seed = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
                            let mut z = seed;
                            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
                            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
                            z ^ (z >> 31)
                        };
                        for _ in 0..chunk / 2 {
                            let raw = next();
                            let shaped = next();
                            let x = f32::from_bits(raw as u32);
                            let pairs = match op {
                                Op::Pow => {
                                    let base = f32::from_bits((shaped as u32) & 0x7fff_ffff);
                                    let target = -150.0 + 278.0 * ((shaped >> 32) as f64 / 4_294_967_296.0);
                                    let log = f64::from(base).log2();
                                    let exponent =
                                        if log.is_finite() && log != 0.0 { (target / log) as f32 } else { 1.0 };
                                    [[x, f32::from_bits((raw >> 32) as u32)], [base, exponent]]
                                }
                                Op::Hypot => {
                                    // Exponents within 16 of each other, where both squares count.
                                    let e = ((shaped >> 48) as u32 % 200) + 20;
                                    let a = f32::from_bits((shaped as u32 & 0x807f_ffff) | (e << 23));
                                    let b = f32::from_bits(
                                        ((shaped >> 24) as u32 & 0x807f_ffff)
                                            | ((e + (shaped >> 56) as u32 % 16) << 23),
                                    );
                                    [[x, f32::from_bits((raw >> 32) as u32)], [a, b]]
                                }
                                _ => {
                                    let scale = f32::from_bits(((shaped >> 40) as u32 & 0x3f) + 97 << 23);
                                    let y = f32::from_bits(shaped as u32 & 0x807f_ffff | 0x3f80_0000) * scale;
                                    [
                                        [x, f32::from_bits((raw >> 32) as u32)],
                                        [y, f32::from_bits((shaped >> 32) as u32 & 0x807f_ffff | 0x3f80_0000)],
                                    ]
                                }
                            };
                            for pair in pairs {
                                let got = production(op, pair);
                                let want = expected(op, pair);
                                let error = ulps(want, got);
                                assert!(
                                    want.is_finite() == got.is_finite() && error <= 1,
                                    "{op:?} {pair:?}: {got:?} vs {want:?}"
                                );
                                rounded_off += u64::from(error != 0);
                                changed += u64::from(!same(got, frozen(op, pair)));
                            }
                        }
                        (rounded_off, changed)
                    })
                })
                .collect();
            workers.into_iter().map(|w| w.join().unwrap()).collect()
        });
        let rounded_off: u64 = parts.iter().map(|p| p.0).sum();
        let changed: u64 = parts.iter().map(|p| p.1).sum();
        println!(
            "{op:?}: {} random pairs, max 1 ULP, {rounded_off} not the rounded oracle, {changed} changes from frozen bits",
            chunk * threads
        );
    }
}

/// The binary64 value of a one-argument operation where it is finite and nonzero.
fn exact(op: Op, x: f32) -> Option<f64> {
    let x = f64::from(x);
    let value = match op {
        Op::Atan => x.atan(),
        Op::Asin => x.clamp(-1.0, 1.0).asin(),
        Op::Acos => x.clamp(-1.0, 1.0).acos(),
        Op::Ln => x.ln(),
        Op::Tan => x.tan(),
        _ => unreachable!(),
    };
    (value.is_finite() && value != 0.0).then_some(value)
}

/// The distance from `got` to `exact` in binary32 ULPs of the binade holding `exact`
/// (`2^-149` below the normal range).
fn real_ulps(got: f32, exact: f64) -> f64 {
    let exponent = ((exact.abs().to_bits() >> 52) as i32 - 1023).max(-126);
    (f64::from(got) - exact).abs() / f64::from_bits(((exponent - 23 + 1023) as u64) << 52)
}

fn verify() {
    let mut hash = 0xcbf2_9ce4_8422_2325;
    for op in OPS {
        let (mut n, mut worst, mut changed, mut old_errors) = (0, 0, 0, 0);
        verification(op, |pair| {
            let got = production(op, pair);
            let want = expected(op, pair);
            let error = ulps(want, got);
            assert!(want.is_finite() == got.is_finite() && error <= 1, "{op:?} {pair:?}: {got:?} vs {want:?}");
            worst = worst.max(error);
            let old = frozen(op, pair);
            changed += usize::from(!same(got, old));
            old_errors += usize::from(ulps(want, old) > 1);
            n += 1;
            hash = push_checksum(hash, got);
        });
        eprintln!(
            "{op:?}: {n} cases, max {worst} ULP, {changed} changes from frozen bits, {old_errors} frozen errors >1 ULP"
        );
    }
    println!("{hash:016x}");
}

fn median(values: &mut [f64]) -> f64 {
    values.sort_unstable_by(f64::total_cmp);
    values[values.len() / 2]
}

fn main() {
    if std::env::args().any(|arg| arg == "--verify-exhaustive") {
        return verify_exhaustive();
    }
    if std::env::args().any(|arg| arg == "--verify") {
        return verify();
    }
    let mut input = vec![[0.0; 2]; MAX];
    let prefix = std::env::var("TRANSCENDENTALS_PREFIX").unwrap_or_default();
    println!("dataset,count,engine,ns,mad");
    for (case, (name, op)) in CASES.into_iter().enumerate() {
        if !name.starts_with(&prefix) {
            continue;
        }
        fixture(case, &mut input);
        let mut out = vec![0.0; MAX];
        repeat(op, 2, &input, &mut out, 1);
        for (&pair, &reference) in input.iter().zip(&out) {
            let exact = expected(op, pair);
            for got in [production(op, pair), frozen(op, pair), reference] {
                assert!(ulps(got, exact) <= 1, "{name} {pair:?}: {got:?} vs {exact:?}");
            }
        }
        for count in [1, 32, MAX] {
            let mut time = |engine, runs| {
                let start = Instant::now();
                repeat(op, engine, &input[..count], &mut out[..count], runs);
                start.elapsed().as_nanos() as f64
            };
            let runs = [0, 1, 2].map(|engine| {
                let mut n = (4096 / count).max(32);
                while time(engine, n) < 5e6 {
                    n *= 2;
                }
                n
            });
            let mut rounds = [[0.0; 15]; 3];
            for round in 0..15 {
                for offset in 0..3 {
                    let e = (round + offset) % 3;
                    rounds[e][round] = time(e, runs[e]) / (runs[e] * count) as f64;
                }
            }
            for (engine, mut values) in ["previous", "integra", "bevy_std"].into_iter().zip(rounds) {
                let ns = median(&mut values);
                let mad = median(&mut values.map(|v| (v - ns).abs()));
                println!("{name},{count},{engine},{ns:.3},{mad:.3}");
            }
        }
    }
}
