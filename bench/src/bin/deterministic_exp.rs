//! From integra/: cargo run --release --locked --manifest-path bench/Cargo.toml --bin deterministic_exp
//! Add -- --verify for exhaustive native accuracy, baseline agreement and a native/WASM checksum.
use integra_kernel::math::exp;
use std::time::Instant;

#[path = "deterministic_exp/common.rs"]
mod common;
use common::{DATASETS, MAX, checksum, fixture, previous, repeat, verification_inputs};

const ENGINES: [&str; 3] = ["previous", "integra", "bevy"];

#[inline(never)]
fn sample(input: &[f32], out: &mut [f32], runs: usize, exp: impl Fn(f32) -> f32) -> f64 {
    let t = Instant::now();
    repeat(input, out, runs, exp);
    t.elapsed().as_nanos() as f64
}

fn time(engine: usize, input: &[f32], out: &mut [f32], runs: usize) -> f64 {
    match engine {
        0 => sample(input, out, runs, previous),
        1 => sample(input, out, runs, exp),
        2 => sample(input, out, runs, bevy_math::ops::exp),
        _ => unreachable!(),
    }
}

fn median(values: &mut [f64]) -> f64 {
    values.sort_unstable_by(f64::total_cmp);
    values[values.len() / 2]
}

fn error(x: f32, got: f32, expected: f32) -> u32 {
    if expected.is_nan() {
        assert!(got.is_nan(), "NaN input {x:?} gave {got:?}");
        return 0;
    }
    if !expected.is_finite() || expected == 0.0 || !got.is_finite() || got == 0.0 {
        assert_eq!(got.to_bits(), expected.to_bits(), "at {x:?}");
    }
    assert!(got.is_sign_positive() && !got.is_nan(), "at {x:?}: {got:?}");
    got.to_bits().abs_diff(expected.to_bits())
}

fn verify() {
    let mut differences = 0u64;
    let mut max_ulp = 0;
    let mut inputs = 0u64;
    let result = checksum(verification_inputs().map(|x| {
        let y = exp(x);
        let expected = f64::from(x).exp() as f32;
        let ulp = error(x, y, expected);
        assert!(ulp <= 1, "at {x:?}: {y:?} differs from {expected:?} by {ulp} ULP");
        differences += u64::from(y.to_bits() != previous(x).to_bits());
        max_ulp = max_ulp.max(ulp);
        inputs += 1;
        y
    }));
    eprintln!("{inputs} inputs; worst {max_ulp} ULP; changed {differences} frozen results");
    println!("{result:016x}");
}

fn main() {
    if std::env::args().any(|arg| arg == "--verify") {
        verify();
        return;
    }
    let win_gate = std::env::var_os("EXP_REQUIRE_WIN").is_some();
    let mut losses = Vec::new();
    println!("dataset,count,engine,ns,mad");
    for (d, dataset) in DATASETS.into_iter().enumerate() {
        let inputs = fixture(d);
        for x in inputs {
            let expected = f64::from(x).exp() as f32;
            for got in [previous(x), exp(x), bevy_math::ops::exp(x)] {
                assert!(error(x, got, expected) <= 1, "at {x:?}: {got:?} vs {expected:?}");
            }
        }
        for count in [1, 32, MAX] {
            let input = &inputs[..count];
            let mut out = vec![0.0; count];
            let mut runs = [1; ENGINES.len()];
            for (engine, n) in runs.iter_mut().enumerate() {
                while time(engine, input, &mut out, *n) < 20e6 {
                    *n *= 2;
                }
            }
            let mut times = [[0.0; 15]; ENGINES.len()];
            for round in 0..15 {
                for offset in 0..ENGINES.len() {
                    let e = (offset + round) % ENGINES.len();
                    times[e][round] = time(e, input, &mut out, runs[e]) / (count * runs[e]) as f64;
                }
            }
            let medians = times.each_mut().map(|samples| median(samples));
            for ((name, samples), med) in ENGINES.into_iter().zip(times).zip(medians) {
                let mad = median(&mut samples.map(|t| (t - med).abs()));
                println!("{dataset},{count},{name},{med:.3},{mad:.3}");
            }
            if win_gate && medians[1] >= medians[2] {
                losses.push(format!("{dataset}/{count}: {:.3} >= {:.3} ns", medians[1], medians[2]));
            }
        }
    }
    assert!(losses.is_empty(), "native losses:\n{}", losses.join("\n"));
}
