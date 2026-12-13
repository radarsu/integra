//! Standalone SIMD128 library for the inverse's JS comparison (`bench/js/matrix_inverse.mjs`):
//! the frozen original, integra's and Bevy's three forms built for SIMD128, over the native
//! bench's fixtures. The JavaScript engines write into the same output buffer and are checked by
//! `validate`.

#[allow(dead_code)]
#[path = "../../../../crates/render/src/math.rs"]
mod math;
#[allow(dead_code)]
mod common;

use common::{Matrix, KERNELS};

const MAX: usize = 3200;
static mut INPUT: [Matrix; MAX] = [[[0.0; 4]; 4]; MAX];
static mut OUTPUT: [Matrix; MAX] = [[[0.0; 4]; 4]; MAX];
static mut KIND: usize = 0;

fn input(count: usize) -> &'static mut [Matrix] {
    assert!(count <= MAX);
    // SAFETY: calls are synchronous and the buffers separate; nothing else holds them.
    unsafe { std::slice::from_raw_parts_mut((&raw mut INPUT).cast(), count) }
}

fn output(count: usize) -> &'static mut [Matrix] {
    assert!(count <= MAX);
    // SAFETY: as above.
    unsafe { std::slice::from_raw_parts_mut((&raw mut OUTPUT).cast(), count) }
}

#[unsafe(no_mangle)]
pub extern "C" fn input_pointer() -> *mut f32 {
    (&raw mut INPUT).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn output_pointer() -> *mut f32 {
    (&raw mut OUTPUT).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn load_fixture(kind: usize, count: usize) {
    // SAFETY: as above.
    unsafe { KIND = kind };
    input(count).copy_from_slice(&common::fixture(count, kind));
}

/// Engines as `common::ENGINES` names them.
#[unsafe(no_mangle)]
pub extern "C" fn run(engine: usize, count: usize, runs: usize) {
    let (input, output) = (input(count), output(count));
    let invert = KERNELS[engine];
    for _ in 0..runs {
        let (input, output) = (std::hint::black_box(&*input), std::hint::black_box(&mut *output));
        for (m, out) in input.iter().zip(output) {
            *out = invert(m);
        }
    }
}

/// Checks the output buffer against f64 elimination (on the singular set, zero where
/// `guarded`); returns the worst component error over `1 + |reference|`.
#[unsafe(no_mangle)]
pub extern "C" fn validate(count: usize, guarded: bool) -> f64 {
    // SAFETY: as above.
    let kind = unsafe { KIND };
    common::validate(input(count), output(count), kind, guarded).0
}
