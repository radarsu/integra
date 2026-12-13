#[path = "common.rs"]
mod common;

use common::{MAX, Query};

static mut INPUT: [Query; MAX] = [Query {
    min: [0.0; 3],
    max: [0.0; 3],
    x: 0.0,
    z: 0.0,
    radius: 0.0,
    bottom: 0.0,
    top: 0.0,
    pad: 0.0,
}; MAX];
static mut OUTPUT: [u8; MAX] = [0; MAX];

#[unsafe(no_mangle)]
pub extern "C" fn input_pointer() -> *const Query {
    (&raw const INPUT).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn output_pointer() -> *const u8 {
    (&raw const OUTPUT).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn fixture(dataset: usize) {
    // SAFETY: WASM is single-threaded and JS only reads the fixture between calls.
    common::fixture(dataset, unsafe { &mut *(&raw mut INPUT) });
}

#[unsafe(no_mangle)]
pub extern "C" fn run(id: usize, count: usize, repeats: usize) {
    // SAFETY: the buffers are disjoint, and WASM is single-threaded.
    let (input, output) = unsafe { (&*(&raw const INPUT), &mut *(&raw mut OUTPUT)) };
    common::runner(id)(&input[..count], &mut output[..count], repeats);
}

#[unsafe(no_mangle)]
pub extern "C" fn verify() -> u64 {
    common::verify().2
}
