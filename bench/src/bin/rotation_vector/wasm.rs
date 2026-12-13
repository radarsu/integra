//! SIMD128 side of the rotation constructor arena. See bench/OPTIMIZATIONS.md.

#[path = "common.rs"]
mod common;
#[path = "research.rs"]
mod research;

use common::{MAX, Op, Sample};

static mut INPUT: [Sample; MAX] = [[0.0; 4]; MAX];
static mut OUTPUT: [Sample; MAX] = [[0.0; 4]; MAX];
static mut VERIFICATION: [f64; 6] = [0.0; 6];

#[unsafe(no_mangle)]
pub extern "C" fn load_fixture(op: usize, dataset: usize) {
    // The JS driver owns this instance and calls the exports serially.
    unsafe { common::fixture(Op::ALL[op], dataset, &mut *(&raw mut INPUT)) }
}

#[unsafe(no_mangle)]
pub extern "C" fn input_pointer() -> *const Sample {
    (&raw const INPUT).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn output_pointer() -> *mut Sample {
    (&raw mut OUTPUT).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn run(op: usize, engine: usize, count: usize, repeat: usize) {
    assert!(count <= MAX);
    let compute = common::runner(Op::ALL[op], engine);
    // The buffers are distinct and count is bounded by their capacity.
    unsafe {
        compute(
            std::slice::from_raw_parts(input_pointer(), count),
            std::slice::from_raw_parts_mut(output_pointer(), count),
            repeat,
        )
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn error(op: usize, count: usize) -> f64 {
    assert!(count <= MAX);
    // As in run(), the driver calls this while no other export is active.
    unsafe {
        common::error(
            Op::ALL[op],
            std::slice::from_raw_parts(input_pointer(), count),
            std::slice::from_raw_parts(output_pointer(), count),
        )
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn tolerance(op: usize) -> f64 {
    common::tolerance(Op::ALL[op])
}

#[unsafe(no_mangle)]
pub extern "C" fn verify() -> *const f64 {
    unsafe { VERIFICATION = common::verify() };
    (&raw const VERIFICATION).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn digest() -> u64 {
    common::digest()
}
