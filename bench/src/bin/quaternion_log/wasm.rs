//! SIMD128 WASM side of the quaternion logarithm arena. See bench/OPTIMIZATIONS.md.
mod common;

use common::{MAX, Sample};
use glam as comparison;

static mut INPUT: [Sample; MAX] = [[0.0; 4]; MAX];
static mut OUTPUT: [[f32; 3]; MAX] = [[0.0; 3]; MAX];

#[unsafe(no_mangle)]
pub extern "C" fn input_pointer() -> *const Sample {
    (&raw const INPUT).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn output_pointer() -> *mut [f32; 3] {
    (&raw mut OUTPUT).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn load_fixture(dataset: usize) {
    // The JS driver owns the instance and calls the exports serially.
    unsafe { common::fixture(dataset, &mut *(&raw mut INPUT)) }
}

#[unsafe(no_mangle)]
pub extern "C" fn run(engine: usize, count: usize, repeat: usize) {
    assert!(count <= MAX);
    // The buffers are distinct and count is bounded by their capacity.
    unsafe {
        common::runner(engine)(
            std::slice::from_raw_parts(input_pointer(), count),
            std::slice::from_raw_parts_mut(output_pointer(), count),
            repeat,
        )
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn raw_comparable(count: usize) -> bool {
    assert!(count <= MAX);
    unsafe { common::raw_comparable(std::slice::from_raw_parts(input_pointer(), count)) }
}

#[unsafe(no_mangle)]
pub extern "C" fn error(count: usize) -> f64 {
    assert!(count <= MAX);
    unsafe {
        common::error(
            std::slice::from_raw_parts(input_pointer(), count),
            std::slice::from_raw_parts(output_pointer(), count),
        )
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn tolerance() -> f64 {
    common::TOLERANCE
}

#[unsafe(no_mangle)]
pub extern "C" fn verify(engine: usize) -> f64 {
    assert!(engine < common::BEVY);
    common::verify(engine)
}
