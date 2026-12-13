//! Standalone SIMD128 build for the V8 arena. See OPTIMIZATIONS.md.

#[allow(dead_code)]
mod common;

use common::{CASES, Input, MAX, Runner, ZERO};

static mut INPUT: [Input; MAX] = [[ZERO; 2]; MAX];
static mut OUTPUT: [f32; MAX * 3] = [0.0; MAX * 3];

#[unsafe(no_mangle)]
pub extern "C" fn input_pointer() -> *mut Input {
    (&raw mut INPUT).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn output_pointer() -> *mut f32 {
    (&raw mut OUTPUT).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn load_fixture(case: usize) {
    // SAFETY: the fixed input buffer is exclusively held for this synchronous call.
    common::fixture(case, unsafe { std::slice::from_raw_parts_mut(input_pointer(), MAX) });
}

#[unsafe(no_mangle)]
pub extern "C" fn run(case: usize, engine: usize, count: usize, runs: usize) {
    let runners: [Runner; 5] =
        [common::previous, common::production, common::float_guard, common::branchless, common::square_guard];
    let op = CASES[case].1;
    assert!(count <= MAX);
    // SAFETY: separate fixed allocations, used by one synchronous call at a time.
    let input = unsafe { std::slice::from_raw_parts(input_pointer(), count) };
    let out = unsafe { std::slice::from_raw_parts_mut(output_pointer(), count * op.width()) };
    runners[engine](op, input, out, runs);
}

#[unsafe(no_mangle)]
pub extern "C" fn verify_checksum() -> u64 {
    common::verify()
}
