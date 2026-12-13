//! Standalone SIMD128 library for the view-matrix JS comparison (`bench/js/view_matrices.mjs`):
//! integra's kernels, the frozen previous ones and Bevy's (glam built for SIMD128), over the
//! fixture in linear memory; the JavaScript engines write into the same output buffer and are
//! checked by `validate`.

#[allow(dead_code)]
#[path = "../../../../crates/render/src/math.rs"]
mod math;
#[allow(dead_code)]
mod common;

use common::{Convention, Matrix, Sample, MAX};

static mut INPUT: [Sample; MAX] = [[0.0; 9]; MAX];
static mut OUTPUT: [Matrix; MAX] = [[[0.0; 4]; 4]; MAX];
static mut DATASET: usize = 0;

#[unsafe(no_mangle)]
pub extern "C" fn input_pointer() -> *mut f32 {
    (&raw mut INPUT).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn output_pointer() -> *mut f32 {
    (&raw mut OUTPUT).cast()
}

fn input(count: usize) -> &'static [Sample] {
    assert!(count <= MAX);
    // SAFETY: no call runs concurrently; the fixture is only written by `load_fixture`.
    unsafe { std::slice::from_raw_parts((&raw const INPUT).cast(), count) }
}

fn output(count: usize) -> &'static mut [Matrix] {
    assert!(count <= MAX);
    // SAFETY: as above; the output buffer is separate from the input.
    unsafe { std::slice::from_raw_parts_mut((&raw mut OUTPUT).cast(), count) }
}

#[unsafe(no_mangle)]
pub extern "C" fn load_fixture(op: usize, dataset: usize) {
    // SAFETY: as above.
    unsafe { DATASET = dataset };
    common::fixture(op, dataset, output_input());
}

fn output_input() -> &'static mut [Sample] {
    // SAFETY: as above.
    unsafe { std::slice::from_raw_parts_mut((&raw mut INPUT).cast(), MAX) }
}

// One function per op and engine, as each call site compiles it (see `view_matrices.rs`).
#[inline(never)]
fn each<const OP: usize, const ENGINE: usize>(input: &[Sample], output: &mut [Matrix], runs: usize) {
    for _ in 0..runs {
        common::fill(OP, ENGINE, std::hint::black_box(input), std::hint::black_box(&mut *output));
    }
}

const RUNS: [[fn(&[Sample], &mut [Matrix], usize); 4]; 3] = [
    [each::<0, 0>, each::<0, 1>, each::<0, 2>, each::<0, 3>],
    [each::<1, 0>, each::<1, 1>, each::<1, 2>, each::<1, 3>],
    [each::<2, 0>, each::<2, 1>, each::<2, 2>, each::<2, 3>],
];

#[unsafe(no_mangle)]
pub extern "C" fn run(op: usize, engine: usize, count: usize, runs: usize) {
    RUNS[op][engine](input(count), output(count), runs);
}

/// Checks the output buffer against the oracle; `convention`: 0 view, 1 reversed, 2 zero to
/// one, 3 infinite reversed, 4 minus one to one. Returns the worst error in f32 epsilons.
#[unsafe(no_mangle)]
pub extern "C" fn validate(op: usize, convention: usize, count: usize, finite: bool) -> f64 {
    let convention = [Convention::View, Convention::Reversed, Convention::ZeroOne, Convention::InfiniteReversed, Convention::MinusOneOne][convention];
    // SAFETY: as above.
    let dataset = unsafe { DATASET };
    common::validate(op, dataset, input(count), output(count), convention, finite) / f64::from(f32::EPSILON)
}

/// The conventions of the engines `run` knows (see `common::CONVENTIONS`), as `validate` numbers them.
#[unsafe(no_mangle)]
pub extern "C" fn convention(op: usize, engine: usize) -> usize {
    common::CONVENTIONS[op][engine] as usize
}
