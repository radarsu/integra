//! General 4x4 multiplication: frozen previous kernels, production, Bevy's actual API and a
//! DirectXMath port. Run from integra/: cargo run --release --manifest-path bench/Cargo.toml
//! --bin matrix_multiply [-- --research]. Preallocated outputs, direct inner-loop calls, 21
//! interleaved samples, median/MAD ns per product.
//!
//! Shapes: `pairs` (a fresh left and right factor per product), `fixed_left` (one left factor
//! for the whole batch: a parent's transform times its kits' placements, view-projection times
//! models) and `chain` (each product's result is the next one's left factor: a hierarchy walked
//! down, so the time is the product's latency).
//!
//! Production is timed twice: as call sites write it (`Mat4(a).mul(&Mat4(b))`, the right factor
//! a temporary the compiler copies to the stack before the kernel reads it), and borrowing the
//! caller's own memory (`Mat4` is `repr(transparent)`). The `_avx` rows are informational: Bevy
//! and DirectXMath with the whole loop compiled for AVX, a build integra does not ship (baseline
//! x86-64 runs everywhere; `Mat4::mul` picks its AVX kernel at run time).
//!
//! `--research` adds the losing candidates: two-level Strassen, Dumas et al.'s 2026 rank-48
//! straight-line program and the original scalar loop forced inline.

use std::hint::black_box;
use std::time::{Duration, Instant};

#[allow(dead_code)]
#[path = "../../../crates/render/src/math.rs"]
mod math;
#[path = "matrix_multiply/references.rs"]
mod references;
#[path = "matrix_multiply/research.rs"]
mod research;
#[path = "matrix_multiply/common.rs"]
mod common;

use common::{bevy, fill, fixture, previous, production, Matrix, Pair, Shape};

#[derive(Clone, Copy)]
struct InlinedPrevious(Matrix);

impl InlinedPrevious {
    #[inline]
    fn mul(&self, rhs: &Self) -> Self {
        let mut out = [[0.0; 4]; 4];
        for (c, column) in out.iter_mut().enumerate() {
            for (r, cell) in column.iter_mut().enumerate() {
                *cell = (0..4).map(|k| self.0[k][r] * rhs.0[c][k]).sum();
            }
        }
        Self(out)
    }
}


#[inline]
fn inlined_previous(a: &Matrix, b: &Matrix) -> Matrix {
    InlinedPrevious(*a).mul(&InlinedPrevious(*b)).0
}


#[inline]
fn production_borrowed(a: &Matrix, b: &Matrix) -> Matrix {
    let borrow = |m: &Matrix| -> &math::Mat4 {
        // SAFETY: Mat4 is repr(transparent) over its columns.
        unsafe { &*(m as *const Matrix).cast::<math::Mat4>() }
    };
    borrow(a).mul(borrow(b)).0
}

#[inline]
fn dxmath_avx(a: &Matrix, b: &Matrix) -> Matrix {
    assert!(std::is_x86_feature_detected!("avx"));
    // SAFETY: the processor supports AVX.
    unsafe { references::dxmath_avx(a, b) }
}


const NAMES: [&str; 11] = [
    "previous",
    "lanes",
    "integra",
    "integra_borrowed",
    "bevy",
    "dxmath",
    "bevy_avx",
    "dxmath_avx",
    "strassen",
    "rank48",
    "inlined_previous",
];
const DEFAULT: usize = 8;
// Same bits as the original scalar loop (the others are held to the error bound only).
const EXACT: [bool; 11] = [true, true, true, true, true, false, true, false, false, false, true];

fn kernel(engine: usize) -> fn(&Matrix, &Matrix) -> Matrix {
    [
        previous,
        references::lanes,
        production,
        production_borrowed,
        bevy,
        references::dxmath,
        bevy,
        dxmath_avx,
        research::strassen,
        research::rank48,
        inlined_previous,
    ][engine]
}


fn validate(input: &[Pair], name: &str, engines: usize) {
    let mut errors = [0.0f64; NAMES.len()];
    let mut accuracy_failures = [0usize; NAMES.len()];
    for (a, b) in input {
        let original = previous(a, b);
        for (engine, error) in errors.iter_mut().enumerate().take(engines) {
            let actual = kernel(engine)(a, b);
            let e = common::error(a, b, &actual);
            if e >= common::BOUND {
                accuracy_failures[engine] += 1;
                assert!(NAMES[engine] == "strassen" || NAMES[engine] == "rank48", "{name}, {}: {e}", NAMES[engine]);
            }
            *error = error.max(e);
            if EXACT[engine] {
                assert_eq!(actual.map(|c| c.map(f32::to_bits)), original.map(|c| c.map(f32::to_bits)), "{name}, {}", NAMES[engine]);
            }
        }
    }
    eprintln!("{name},count={},max_error_over_1_plus_sum_abs_products={:?}", input.len(), &errors[..engines]);
    eprintln!("{name},accuracy_failures={:?}", &accuracy_failures[..engines]);
}

// Bevy and DirectXMath as a whole-program AVX build compiles them (informational).
#[target_feature(enable = "avx")]
fn fill_bevy_avx(shape: Shape, input: &[Pair], output: &mut [Matrix]) {
    fill(shape, input, output, bevy);
}

#[target_feature(enable = "avx")]
fn fill_dxmath_avx(shape: Shape, input: &[Pair], output: &mut [Matrix]) {
    fill(shape, input, output, |a, b| references::dxmath_avx(a, b));
}

#[inline(never)]
fn run(engine: usize, shape: Shape, input: &[Pair], output: &mut [Matrix]) {
    let input = black_box(input);
    let output = black_box(output);
    match engine {
        0 => fill(shape, input, output, previous),
        1 => fill(shape, input, output, references::lanes),
        2 => fill(shape, input, output, production),
        3 => fill(shape, input, output, production_borrowed),
        4 => fill(shape, input, output, bevy),
        5 => fill(shape, input, output, references::dxmath),
        // SAFETY: main checked that the processor supports AVX.
        6 => unsafe { fill_bevy_avx(shape, input, output) },
        // SAFETY: as above.
        7 => unsafe { fill_dxmath_avx(shape, input, output) },
        8 => fill(shape, input, output, research::strassen),
        9 => fill(shape, input, output, research::rank48),
        10 => fill(shape, input, output, inlined_previous),
        _ => unreachable!(),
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
    assert!(std::is_x86_feature_detected!("avx"), "the bench compares the AVX kernels");
    let engines = if std::env::args().any(|a| a == "--research") { NAMES.len() } else { DEFAULT };
    // Exact small-integer arithmetic checks the research transcriptions independently of
    // their floating-point error. Every intermediate is a small integer or dyadic fraction.
    for (a, b) in fixture(1000, 0) {
        let a = a.map(|c| c.map(f32::round));
        let b = b.map(|c| c.map(f32::round));
        assert_eq!(research::strassen(&a, &b), previous(&a, &b));
        assert_eq!(research::rank48(&a, &b), previous(&a, &b));
    }
    let kinds = common::KINDS;
    for (kind, name) in kinds.iter().enumerate() {
        validate(&fixture(25_000, kind), name, engines);
    }
    let names = &NAMES[..engines];
    println!(
        "shape,dataset,count,{},{}",
        names.iter().map(|n| format!("{n}_ns")).collect::<Vec<_>>().join(","),
        names.iter().map(|n| format!("{n}_mad_ns")).collect::<Vec<_>>().join(",")
    );
    for (shape, kinds_of_shape, counts) in common::ROWS {
        for &kind in kinds_of_shape {
            for &n in counts {
                let input = fixture(n, kind);
                let mut output = vec![[[0.0; 4]; 4]; n];
                // Every engine computes the same outputs in this shape before any is timed.
                let mut reference = None;
                for engine in (0..engines).filter(|&e| EXACT[e]) {
                    run(engine, shape, &input, &mut output);
                    let bits: Vec<_> = output.iter().map(|m| m.map(|c| c.map(f32::to_bits))).collect();
                    assert_eq!(*reference.get_or_insert_with(|| bits.clone()), bits, "{}", NAMES[engine]);
                }
                let mut runs = vec![1; engines];
                for engine in 0..engines {
                    let start = Instant::now();
                    while start.elapsed() < Duration::from_millis(100) {
                        run(engine, shape, &input, &mut output);
                    }
                    loop {
                        if sample(|| run(engine, shape, &input, &mut output), runs[engine]) * runs[engine] as f64 >= 20e6 {
                            break;
                        }
                        runs[engine] *= 2;
                    }
                }
                let mut samples = vec![Vec::with_capacity(21); engines];
                for round in 0..21 {
                    for offset in 0..engines {
                        let engine = (round + offset) % engines;
                        samples[engine].push(sample(|| run(engine, shape, &input, &mut output), runs[engine]) / n as f64);
                    }
                }
                let medians: Vec<f64> = samples.iter_mut().map(|s| median(s)).collect();
                let deviations: Vec<f64> = samples
                    .iter()
                    .zip(&medians)
                    .map(|(s, m)| median(&mut s.iter().map(|v| (v - m).abs()).collect::<Vec<_>>()))
                    .collect();
                let shape = common::SHAPES[shape as usize];
                print!("{shape},{},{n}", kinds[kind]);
                for value in medians.into_iter().chain(deviations) {
                    print!(",{value:.4}");
                }
                println!();
            }
        }
    }
}
