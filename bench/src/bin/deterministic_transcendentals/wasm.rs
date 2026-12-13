//! Link the shipping integra-kernel with rustc. See OPTIMIZATIONS.md.
#[allow(dead_code)]
mod common;

use common::{CASES, MAX, OPS, fixture, production, push_checksum, repeat, verification};

static mut INPUT: [[f32; 2]; MAX] = [[0.0; 2]; MAX];
static mut OUTPUT: [f32; MAX] = [0.0; MAX];

#[unsafe(no_mangle)]
pub extern "C" fn input_pointer() -> *mut [f32; 2] {
    std::ptr::addr_of_mut!(INPUT).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn output_pointer() -> *mut f32 {
    std::ptr::addr_of_mut!(OUTPUT).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn load_fixture(case: usize) {
    // SAFETY: fixed allocations used by synchronous, single-threaded JS calls.
    fixture(case, unsafe { std::slice::from_raw_parts_mut(input_pointer(), MAX) });
}

#[unsafe(no_mangle)]
pub extern "C" fn run(case: usize, engine: usize, count: usize, runs: usize) {
    assert!(count <= MAX);
    // SAFETY: fixed disjoint allocations, used by one synchronous JS call at a time.
    let input = unsafe { std::slice::from_raw_parts(input_pointer(), count) };
    let out = unsafe { std::slice::from_raw_parts_mut(output_pointer(), count) };
    repeat(CASES[case].1, engine, input, out, runs);
}

#[unsafe(no_mangle)]
pub extern "C" fn verify_checksum() -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325;
    for op in OPS {
        verification(op, |pair| hash = push_checksum(hash, production(op, pair)));
    }
    hash
}
