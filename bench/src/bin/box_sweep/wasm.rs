#[path = "common.rs"]
mod common;

use common::{MAX, Query};
use integra_kernel::math::{Aabb, Vec3};

static mut INPUT: [Query; MAX] = [Query {
    from: Vec3::ZERO,
    to: Vec3::ZERO,
    half: Vec3::ZERO,
    bounds: Aabb { min: Vec3::ZERO, max: Vec3::ZERO },
    other: Vec3::ZERO,
}; MAX];
static mut OUTPUT: [f32; MAX] = [-1.0; MAX];

#[unsafe(no_mangle)]
pub extern "C" fn input_pointer() -> *const Query {
    (&raw const INPUT).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn output_pointer() -> *const f32 {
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
    common::verify().1
}
