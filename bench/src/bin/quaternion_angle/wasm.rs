//! SIMD128 WASM side of the rotation-angle arena: integra and glam 0.33.12 (Bevy's quaternion)
//! compiled to wasm32, driven by bench/js/quaternion_angle.mjs beside the actual three.js and
//! PlayCanvas APIs. Build commands: bench/optimizations/quaternions.md.
mod common;

use common::{MAX, Sample};
use glam as comparison;

static mut INPUT: [Sample; MAX] = [[0.0; 4]; MAX];
static mut OUTPUT: [f32; MAX] = [0.0; MAX];

#[unsafe(no_mangle)]
pub extern "C" fn input_pointer() -> *const Sample {
    (&raw const INPUT).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn output_pointer() -> *mut f32 {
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

/// Error of the output buffer against engine `engine`'s contract (`three`, `playcanvas`: the
/// acos contract, as engine 0's).
#[unsafe(no_mangle)]
pub extern "C" fn error(engine: usize, count: usize) -> f64 {
    assert!(count <= MAX);
    unsafe {
        common::error(
            engine,
            std::slice::from_raw_parts(input_pointer(), count),
            std::slice::from_raw_parts(output_pointer(), count),
        )
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn geometric_error(count: usize) -> f64 {
    assert!(count <= MAX);
    unsafe {
        common::geometric_error(
            std::slice::from_raw_parts(input_pointer(), count),
            std::slice::from_raw_parts(output_pointer(), count),
        )
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn ulps(count: usize) -> u32 {
    assert!(count <= MAX);
    unsafe {
        common::ulps(
            std::slice::from_raw_parts(input_pointer(), count),
            std::slice::from_raw_parts(output_pointer(), count),
        )
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn tolerance(engine: usize) -> f64 {
    common::tolerance(engine)
}

#[unsafe(no_mangle)]
pub extern "C" fn digest() -> u64 {
    common::verify(3, false).0
}
