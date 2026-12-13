//! Standalone SIMD128 build of the face-normal arena for V8 (`js/face_normal.mjs`).

#[allow(dead_code)]
mod common;

use common::{CASES, Input, MAX, Runner};

static mut INPUT: [Input; MAX] = [[[0.0; 3]; 3]; MAX];
static mut OUTPUT: [[f32; 3]; MAX] = [[0.0; 3]; MAX];

#[unsafe(no_mangle)]
pub extern "C" fn input_pointer() -> *mut Input {
    (&raw mut INPUT).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn output_pointer() -> *mut [f32; 3] {
    (&raw mut OUTPUT).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn cases() -> usize {
    CASES.len()
}

#[unsafe(no_mangle)]
pub extern "C" fn load_fixture(case: usize) {
    // SAFETY: the fixed input buffer is exclusively held for this synchronous call.
    common::fixture(case, unsafe { std::slice::from_raw_parts_mut(input_pointer(), MAX) });
}

/// Whether output item `i` is a correct answer for input item `i` (the f64 oracle).
#[unsafe(no_mangle)]
pub extern "C" fn agrees(i: usize, x: f32, y: f32, z: f32) -> bool {
    // SAFETY: read-only view of the fixed input, between synchronous calls.
    let input = unsafe { &*input_pointer().add(i) };
    common::agrees([x, y, z], common::reference(*input))
}

#[unsafe(no_mangle)]
pub extern "C" fn run(engine: usize, count: usize, runs: usize) {
    let runners: [Runner; 2] = [common::production, common::previous];
    assert!(count <= MAX);
    // SAFETY: separate fixed allocations, used by one synchronous call at a time.
    let input = unsafe { std::slice::from_raw_parts(input_pointer(), count) };
    let out = unsafe { std::slice::from_raw_parts_mut(output_pointer(), count) };
    runners[engine](input, out, runs);
}

#[unsafe(no_mangle)]
pub extern "C" fn verify_checksum() -> u64 {
    common::verify()
}
