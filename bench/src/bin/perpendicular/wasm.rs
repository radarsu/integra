//! Standalone SIMD128 build of the perpendicular arena for V8 (`js/perpendicular.mjs`).

#[allow(dead_code)]
mod common;

use common::{MAX, V};

static mut INPUT: [V; MAX] = [[0.0; 3]; MAX];
static mut OUTPUT: [V; MAX] = [[0.0; 3]; MAX];

#[unsafe(no_mangle)]
pub extern "C" fn input_pointer() -> *mut V {
    (&raw mut INPUT).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn output_pointer() -> *mut V {
    (&raw mut OUTPUT).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn load_fixture(kind: usize, count: usize, seed: u64) {
    assert!(count <= MAX);
    // SAFETY: the fixed input buffer is exclusively held for this synchronous call.
    common::fixture(unsafe { std::slice::from_raw_parts_mut(input_pointer(), count) }, kind, seed);
}

#[unsafe(no_mangle)]
pub extern "C" fn run(engine: usize, count: usize, runs: usize) {
    assert!(count <= MAX);
    // SAFETY: separate fixed allocations, used by one synchronous call at a time.
    let input = unsafe { std::slice::from_raw_parts(input_pointer(), count) };
    let output = unsafe { std::slice::from_raw_parts_mut(output_pointer(), count) };
    match engine {
        0 => common::map(input, output, runs, integra_math::vec::perpendicular),
        1 => common::map(input, output, runs, common::previous),
        _ => unreachable!(),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn verify_checksum() -> u64 {
    common::verify()
}
