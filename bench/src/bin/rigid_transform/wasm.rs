//! Standalone SIMD128 library for the rigid-transform JS comparison.

#[allow(dead_code)]
mod common;
mod research;

use common::{Case, MAX, Runner, Sample};

static mut INPUT: [Sample; MAX] = [[0.0; 14]; MAX];
static mut OUTPUT: [f32; MAX * 7] = [0.0; MAX * 7];

#[unsafe(no_mangle)]
pub extern "C" fn input_pointer() -> *mut Sample {
    (&raw mut INPUT).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn output_pointer() -> *mut f32 {
    (&raw mut OUTPUT).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn load_fixture(dataset: usize) {
    // SAFETY: the fixture buffer is held exclusively during this synchronous call.
    common::fixture(dataset, unsafe { std::slice::from_raw_parts_mut(input_pointer(), MAX) });
}

#[unsafe(no_mangle)]
pub extern "C" fn run(op: usize, engine: usize, count: usize, runs: usize) {
    let case = Case::ALL[op];
    let runners: [Runner; 4] = [common::production, common::previous, research::RUNNERS[0].1, research::RUNNERS[1].1];
    assert!(count <= MAX);
    // SAFETY: the input and output occupy separate buffers and no other call runs concurrently.
    let input = unsafe { std::slice::from_raw_parts(input_pointer(), count) };
    let output = unsafe { std::slice::from_raw_parts_mut(output_pointer(), count * case.width()) };
    runners[engine](case, input, output, runs);
}

#[unsafe(no_mangle)]
pub extern "C" fn verify_checksum() -> u64 {
    common::verify()
}

#[unsafe(no_mangle)]
pub extern "C" fn validate(op: usize, count: usize) {
    let case = Case::ALL[op];
    assert!(count <= MAX);
    // SAFETY: the fixed buffers cannot be modified while this synchronous call is active.
    let input = unsafe { std::slice::from_raw_parts(input_pointer(), count) };
    let output = unsafe { std::slice::from_raw_parts(output_pointer(), count * case.width()) };
    common::validate(case, input, output);
}
