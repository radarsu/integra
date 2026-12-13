//! SIMD128 WASM side of the quaternion product arena: integra and glam 0.33.12 (Bevy's
//! quaternion) compiled to wasm32, driven by bench/js/quaternion_multiply.mjs beside the actual
//! three.js and PlayCanvas APIs. Build commands: bench/optimizations/quaternions.md.
mod common;

use common::{MAX, Sample};
use glam as comparison;

static mut INPUT: [Sample; MAX] = [[0.0; 8]; MAX];
static mut OUTPUT: [[f32; 4]; MAX] = [[0.0; 4]; MAX];

#[unsafe(no_mangle)]
pub extern "C" fn input_pointer() -> *const Sample {
    (&raw const INPUT).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn output_pointer() -> *mut [f32; 4] {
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
pub extern "C" fn production_bound() -> f64 {
    common::PRODUCTION_BOUND
}

static mut WORST: f64 = 0.0;

#[unsafe(no_mangle)]
pub extern "C" fn verify() -> u64 {
    let (digest, worst) = common::verify();
    unsafe { WORST = worst };
    digest
}

#[unsafe(no_mangle)]
pub extern "C" fn verify_worst() -> f64 {
    unsafe { WORST }
}
