//! Standalone V8 arena linked to integra-math's colour module. See OPTIMIZATIONS.md.

#[allow(dead_code)]
mod common;

use common::{MAX, fixture, repeat, verify};

static mut INPUT: [[f32; 3]; MAX] = [[0.0; 3]; MAX];
static mut OUTPUT: [[u8; 3]; MAX] = [[0; 3]; MAX];

#[unsafe(no_mangle)]
pub extern "C" fn input_pointer() -> *mut [f32; 3] {
    &raw mut INPUT as *mut [f32; 3]
}

#[unsafe(no_mangle)]
pub extern "C" fn output_pointer() -> *mut [u8; 3] {
    &raw mut OUTPUT as *mut [u8; 3]
}

#[unsafe(no_mangle)]
pub extern "C" fn load_fixture(case: usize) {
    // SAFETY: this is a synchronous arena with no concurrent readers of the buffers.
    fixture(case, unsafe { std::slice::from_raw_parts_mut(input_pointer(), MAX) });
}

#[unsafe(no_mangle)]
pub extern "C" fn run(engine: usize, count: usize, runs: usize) {
    assert!(count <= MAX);
    // SAFETY: two disjoint fixed allocations, used by one synchronous call at a time.
    let input = unsafe { std::slice::from_raw_parts(input_pointer(), count) };
    let out = unsafe { std::slice::from_raw_parts_mut(output_pointer(), count) };
    repeat(engine, input, out, runs);
}

#[unsafe(no_mangle)]
pub extern "C" fn verify_checksum() -> u64 {
    verify()
}
