//! Standalone V8 arena linked to integra-math. See OPTIMIZATIONS.md.

#[allow(dead_code)]
mod common;

use common::{CASES, MAX, fixture, repeat, verify};

static mut INPUT: [[u32; 3]; MAX] = [[0; 3]; MAX];
static mut OUTPUT: [[f32; 3]; MAX] = [[0.0; 3]; MAX];

#[unsafe(no_mangle)]
pub extern "C" fn input_pointer() -> *mut [u32; 3] {
    &raw mut INPUT as *mut [u32; 3]
}

#[unsafe(no_mangle)]
pub extern "C" fn output_pointer() -> *mut [f32; 3] {
    &raw mut OUTPUT as *mut [f32; 3]
}

#[unsafe(no_mangle)]
pub extern "C" fn load_fixture(case: usize) {
    // SAFETY: this is a synchronous arena with no concurrent readers of the buffers.
    fixture(case, unsafe { std::slice::from_raw_parts_mut(input_pointer(), MAX) });
}

#[unsafe(no_mangle)]
pub extern "C" fn run(case: usize, engine: usize, count: usize, runs: usize) {
    assert!(count <= MAX);
    // SAFETY: two disjoint fixed allocations, used by one synchronous call at a time.
    let input = unsafe { std::slice::from_raw_parts(input_pointer(), count) };
    let out = unsafe { std::slice::from_raw_parts_mut(output_pointer(), count) };
    repeat(CASES[case].1, engine, input, out, runs);
}

#[unsafe(no_mangle)]
pub extern "C" fn verify_checksum() -> u64 {
    verify()
}
