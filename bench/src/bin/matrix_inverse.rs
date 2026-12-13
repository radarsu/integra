//! General 4x4 inverse: previous production, production, and Bevy's actual inverse APIs:
//! `Mat4::inverse` (no guard), `inverse_or_zero` (its own guard: zero when the inverse is not
//! finite) and `bevy_guarded`, its API at integra's guarantee (zero when |det| < 1e-20, built
//! from `determinant` and `inverse`). `laplace` is the production kernel before sub-tea-2we8, frozen.
//! Run: `cargo run --release --manifest-path bench/Cargo.toml --bin matrix_inverse`.
//! Timings are ns per matrix: preallocated outputs, direct inner-loop calls, warmed and
//! interleaved over 21 samples. Accuracy is checked against f64 pivoted elimination first.
use std::hint::black_box;
use std::time::{Duration, Instant};

// Exercise the renderer's private production implementation without building a GPU backend.
#[allow(dead_code)]
#[path = "../../../crates/render/src/math.rs"]
mod math;
#[path = "matrix_inverse/common.rs"]
mod common;

use common::{Matrix, DATASETS, ENGINES, KERNELS};

#[inline(always)]
fn fill(input: &[Matrix], output: &mut [Matrix], invert: impl Fn(&Matrix) -> Matrix) {
    for (m, out) in input.iter().zip(output) {
        *out = invert(m);
    }
}

#[inline(never)]
fn run(engine: usize, input: &[Matrix], output: &mut [Matrix]) {
    let input = black_box(input);
    let output = black_box(output);
    match engine {
        0 => fill(input, output, common::previous),
        1 => fill(input, output, common::production),
        2 => fill(input, output, common::bevy),
        3 => fill(input, output, common::bevy_checked),
        4 => fill(input, output, common::bevy_guarded),
        _ => fill(input, output, common::laplace),
    }
    black_box(output);
}

fn sample(mut run: impl FnMut(), runs: usize) -> f64 {
    let start = Instant::now();
    for _ in 0..runs {
        run();
    }
    start.elapsed().as_nanos() as f64 / runs as f64
}

fn median(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

fn main() {
    let engines = ENGINES.len();
    eprintln!("dataset,engine,count,max_component_error_over_1_plus_reference,max_identity_residual");
    for (kind, name) in DATASETS.iter().enumerate() {
        let input = common::fixture(25_000, kind);
        for (engine, label) in ENGINES.iter().enumerate() {
            let output: Vec<Matrix> = input.iter().map(KERNELS[engine]).collect();
            // Bevy's unchecked and checked forms promise nothing on the singular set.
            let (error, residual) = common::validate(&input, &output, kind, engine != 2 && engine != 3);
            eprintln!("{name},{label},{},{error:.9e},{residual:.9e}", input.len());
        }
    }
    println!(
        "dataset,count,{},{}",
        ENGINES.iter().map(|e| format!("{e}_ns")).collect::<Vec<_>>().join(","),
        ENGINES.iter().map(|e| format!("{e}_mad_ns")).collect::<Vec<_>>().join(",")
    );
    for (kind, name) in DATASETS.iter().enumerate() {
        for n in [1, 32, 3200] {
            let input = common::fixture(n, kind);
            let mut output = vec![[[0.0; 4]; 4]; n];
            let mut runs = vec![1; engines];
            for engine in 0..engines {
                let start = Instant::now();
                while start.elapsed() < Duration::from_millis(100) {
                    run(engine, &input, &mut output);
                }
                while sample(|| run(engine, &input, &mut output), runs[engine]) * (runs[engine] as f64) < 20e6 {
                    runs[engine] *= 2;
                }
            }
            let mut samples = vec![Vec::with_capacity(21); engines];
            for s in 0..21 {
                for k in 0..engines {
                    let engine = (s + k) % engines;
                    samples[engine].push(sample(|| run(engine, &input, &mut output), runs[engine]) / n as f64);
                }
            }
            let medians: Vec<f64> = samples.iter_mut().map(|s| median(s)).collect();
            let deviations: Vec<f64> = samples
                .iter()
                .zip(&medians)
                .map(|(s, m)| median(&mut s.iter().map(|v| (v - m).abs()).collect::<Vec<_>>()))
                .collect();
            print!("{name},{n}");
            for value in medians.iter().chain(&deviations) {
                print!(",{value:.3}");
            }
            println!();
        }
    }
}
