//! View setup, once per view per frame: `Mat4::look_at`, `perspective`, `orthographic` against
//! Bevy's math (glam 0.33: `Mat4::look_at_rh`; `bevy_math::proj` = glam's
//! `camera::rh::proj::directx`: `perspective`, the camera's `perspective_infinite_reverse`,
//! `orthographic`). Run from integra/: cargo run --release
//! --manifest-path bench/Cargo.toml --bin view_matrices. Preallocated outputs, direct calls, 21
//! interleaved samples, median/MAD ns per matrix; counts 1 (one view) and 64 (cascades,
//! impostor captures, many views in one frame).
//!
//! Every engine's output is checked against an f64 oracle in its own depth convention before
//! anything is timed (`view_matrices/common.rs`); integra's against the frozen previous kernels
//! bit for bit, or within the oracle's bound where this pass changed the rounding.
//!
//! Bevy's `look_at_rh` normalizes without a guard (a degenerate view gives NaN); `bevy_guarded`
//! is the same built from glam's own `normalize_or_zero`, integra's guarantee. Its camera's
//! `PerspectiveProjection::get_clip_from_view` is `proj::perspective_infinite_reverse` plus an
//! early-out compare for oblique clip planes; `OrthographicProjection` calls `proj::orthographic`
//! with near and far swapped (reversed depth).

use std::hint::black_box;
use std::time::{Duration, Instant};

#[allow(dead_code)]
#[path = "../../../crates/render/src/math.rs"]
mod math;
#[allow(dead_code)]
#[path = "view_matrices/common.rs"]
mod common;

use common::{bevy, Matrix, Sample, CONVENTIONS, DATASETS, ENGINES, MAX, OPS};

// One function per op and engine, as each call site compiles it: a single function holding
// every loop grows past LLVM's inlining budget and leaves some callees out of line.
#[inline(never)]
fn each<const OP: usize, const ENGINE: usize>(input: &[Sample], output: &mut [Matrix]) {
    let input = black_box(input);
    let output = black_box(output);
    common::fill(OP, ENGINE, input, output);
    black_box(output);
}

const RUNS: [[fn(&[Sample], &mut [Matrix]); 4]; 3] = [
    [each::<0, 0>, each::<0, 1>, each::<0, 2>, each::<0, 3>],
    [each::<1, 0>, each::<1, 1>, each::<1, 2>, each::<1, 3>],
    [each::<2, 0>, each::<2, 1>, each::<2, 2>, each::<2, 3>],
];

fn run(op: usize, engine: usize, input: &[Sample], output: &mut [Matrix]) {
    RUNS[op][engine](input, output);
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

/// Checks every engine against the oracle (integra also bit for bit against the previous
/// kernels where `exact`), over many fixtures; returns the worst errors.
fn validate(op: usize, dataset: usize) -> [f64; 4] {
    let mut input = vec![[0.0; 9]; 4096];
    common::fixture(op, dataset, &mut input);
    let mut worst = [0.0f64; 4];
    let degenerate = op == 0 && dataset == 3;
    for s in &input {
        let previous = common::previous(op, s);
        let integra = common::integra(op, s);
        common::check_integra(op, s, &integra);
        // The look-at and orthographic kernels keep their bits; the perspective's lens changed
        // (held to the oracle above).
        if op != 1 {
            assert_eq!(previous.map(|c| c.map(f32::to_bits)), integra.map(|c| c.map(f32::to_bits)), "{} {s:?}", OPS[op]);
        }
        for (engine, w) in worst.iter_mut().enumerate() {
            let m = match engine {
                0 => previous,
                1 => integra,
                e => bevy(op, e, s),
            };
            if degenerate {
                // Only integra and the guarded Bevy promise anything here: finite matrices.
                if engine != 2 {
                    assert!(m.iter().flatten().all(|x| x.is_finite()), "{} {s:?}", ENGINES[op][engine]);
                }
                continue;
            }
            let e = common::error(op, s, &m, CONVENTIONS[op][engine]).expect("not degenerate");
            assert!(e <= common::TOLERANCE, "{} {} {s:?}: {e}", OPS[op], ENGINES[op][engine]);
            *w = w.max(e);
        }
    }
    worst
}

fn main() {
    println!("op,dataset,count,engine,ns,mad_ns,max_error_eps");
    for op in 0..3 {
        for (dataset, name) in DATASETS[op].iter().enumerate() {
            let worst = validate(op, dataset);
            for count in [1, 64] {
                assert!(count <= MAX);
                let mut input = vec![[0.0; 9]; count];
                common::fixture(op, dataset, &mut input);
                let mut output = vec![[[0.0; 4]; 4]; count];
                let mut runs = [1; 4];
                for engine in 0..4 {
                    let start = Instant::now();
                    while start.elapsed() < Duration::from_millis(100) {
                        run(op, engine, &input, &mut output);
                    }
                    while sample(|| run(op, engine, &input, &mut output), runs[engine]) * (runs[engine] as f64) < 20e6 {
                        runs[engine] *= 2;
                    }
                }
                let mut samples: [Vec<f64>; 4] = Default::default();
                for round in 0..21 {
                    for offset in 0..4 {
                        let engine = (round + offset) % 4;
                        samples[engine].push(sample(|| run(op, engine, &input, &mut output), runs[engine]) / count as f64);
                    }
                }
                for engine in 0..4 {
                    let m = median(&mut samples[engine]);
                    let mad = median(&mut samples[engine].iter().map(|s| (s - m).abs()).collect::<Vec<_>>());
                    let eps = worst[engine] / f64::from(f32::EPSILON);
                    println!("{},{name},{count},{},{m:.3},{mad:.3},{eps:.2}", OPS[op], ENGINES[op][engine]);
                }
            }
        }
    }
}
