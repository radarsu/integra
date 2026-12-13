//! Arena linked to the actual model crate, built from integra/:
//! cargo build --release --target wasm32-unknown-unknown -p integra-model
//! rustc --edition 2024 --crate-type cdylib --target wasm32-unknown-unknown \
//!   -C opt-level=3 -C lto=thin -C codegen-units=1 -C target-feature=+simd128 \
//!   -L dependency=target/wasm32-unknown-unknown/release/deps -L dependency=target/release/deps \
//!   --extern integra_model=<model rlib from that directory> \
//!   --extern integra_math=<math rlib from that directory> \
//!   bench/src/bin/rotation_arc/wasm.rs -o /tmp/rotation-arc.wasm

use integra_model::{Quat, V3};
mod previous;

static mut INPUT: [f32; 4096 * 6] = [0.0; 4096 * 6];
static mut OUTPUT: [f32; 4096 * 4] = [0.0; 4096 * 4];

#[unsafe(no_mangle)]
pub extern "C" fn input_pointer() -> *mut f32 {
    std::ptr::addr_of_mut!(INPUT).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn output_pointer() -> *mut f32 {
    std::ptr::addr_of_mut!(OUTPUT).cast()
}

fn repeat<const PREVIOUS: bool>(count: usize, runs: usize) {
    assert!(count <= 4096);
    // SAFETY: fixed disjoint allocations; calls from JS are synchronous on a single thread.
    let input = unsafe { std::slice::from_raw_parts(input_pointer(), count * 6) };
    let output = unsafe { std::slice::from_raw_parts_mut(output_pointer(), count * 4) };
    for _ in 0..runs {
        for (i, out) in std::hint::black_box(input).chunks_exact(6).zip(output.chunks_exact_mut(4)) {
            let a = V3::new(i[0], i[1], i[2]);
            let b = V3::new(i[3], i[4], i[5]);
            let q = if PREVIOUS { previous::previous(a, b) } else { Quat::from_rotation_arc(a, b) };
            out.copy_from_slice(&[q.x, q.y, q.z, q.w]);
        }
        std::hint::black_box(&*output);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn run(engine: u32, count: usize, runs: usize) {
    match engine {
        0 => repeat::<true>(count, runs),
        1 => repeat::<false>(count, runs),
        _ => panic!("unknown engine"),
    }
}
