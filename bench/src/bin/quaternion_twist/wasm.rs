//! WASM side of the twist arena. From integra/:
//! cargo build --release --target wasm32-unknown-unknown -p integra-model
//! rustc --edition 2024 --crate-type cdylib --target wasm32-unknown-unknown \
//!   -C opt-level=3 -C lto=thin -C codegen-units=1 -C target-feature=+simd128 \
//!   -L dependency=target/wasm32-unknown-unknown/release/deps \
//!   --extern integra_model=target/wasm32-unknown-unknown/release/libintegra_model.rlib \
//!   bench/src/bin/quaternion_twist/wasm.rs -o /tmp/quaternion-twist.wasm
//! TWIST_VALIDATE_ONLY=1 cargo run --release --manifest-path bench/Cargo.toml \
//!   --bin quaternion_twist -- /tmp/quaternion-twist.bin
//! node bench/js/quaternion_twist.mjs /tmp/quaternion-twist.bin /tmp/quaternion-twist.wasm /work/refs/three.js /work/refs/engine

#[allow(dead_code)]
mod kernels;

use integra_model::Quat;
use kernels::*;
use std::hint::black_box;

const MAX: usize = 4096;
static mut INPUT: [Input; MAX] = [[0.0; 7]; MAX];
static mut OUTPUT: [[f32; 4]; MAX] = [[0.0; 4]; MAX];

#[unsafe(no_mangle)]
pub extern "C" fn input_pointer() -> *mut Input {
    std::ptr::addr_of_mut!(INPUT).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn output_pointer() -> *mut [f32; 4] {
    std::ptr::addr_of_mut!(OUTPUT).cast()
}

#[inline(never)]
fn repeat(count: usize, runs: usize, kernel: impl Fn(Input) -> Quat) {
    assert!(count <= MAX);
    // SAFETY: the allocations are disjoint, and JS calls this synchronously on one thread.
    let input = unsafe { std::slice::from_raw_parts(input_pointer(), count) };
    let output = unsafe { std::slice::from_raw_parts_mut(output_pointer(), count) };
    for _ in 0..runs {
        for (&i, out) in black_box(input).iter().zip(black_box(&mut *output)) {
            *out = components(kernel(i));
        }
        black_box(&*output);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn run(engine: u32, count: usize, runs: usize) {
    match engine {
        0 => repeat(count, runs, previous),
        1 => repeat(count, runs, production),
        2 => repeat(count, runs, square_guard),
        3 => repeat(count, runs, divide_first),
        4 => repeat(count, runs, reciprocal),
        5 => repeat(count, runs, unit_axis),
        6 => repeat(count, runs, jolt::<false>),
        7 => repeat(count, runs, jolt::<true>),
        8 => repeat(count, runs, wide_dot),
        #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
        9 => repeat(count, runs, packed),
        10 => repeat(count, runs, |[x, y, z, w, _, _, _]| previous([x, y, z, w, 1.0, 0.0, 0.0])),
        11 => repeat(count, runs, |[x, y, z, w, _, _, _]| production([x, y, z, w, 1.0, 0.0, 0.0])),
        12 => repeat(count, runs, cardinal_x),
        13 => repeat(count, runs, square_guard_float),
        14 => repeat(count, runs, cardinal_axis),
        15 => repeat(count, runs, zero_first),
        _ => panic!("unknown twist kernel"),
    }
}
