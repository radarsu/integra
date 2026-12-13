//! SIMD128 WASM side of the quaternion scaling arena: integra and glam 0.33.12 (Bevy's math)
//! compiled to wasm32 with +simd128, driven by `bench/js/quaternion_scale.mjs`, which also times
//! the actual three.js and PlayCanvas `slerp` from the identity. See bench/OPTIMIZATIONS.md.
//!
//! The standalone arena, from `integra/` (release: the engine's shipping profile):
//!
//! ```sh
//! arena=$(mktemp -d)
//! cat > "$arena/Cargo.toml" <<EOF
//! [package]
//! name = "quaternion-scale-arena"
//! version = "0.0.0"
//! edition = "2024"
//! [lib]
//! path = "$PWD/bench/src/bin/quaternion_scale/wasm.rs"
//! crate-type = ["cdylib"]
//! [[bin]]
//! name = "quaternion_scale"
//! path = "$PWD/bench/src/bin/quaternion_scale.rs"
//! [dependencies]
//! integra-model = { path = "$PWD/crates/model" }
//! [target.'cfg(not(target_arch = "wasm32"))'.dependencies]
//! bevy_math = "=0.20.1"
//! [target.'cfg(target_arch = "wasm32")'.dependencies]
//! glam = "=0.33.12"
//! [profile.release]
//! codegen-units = 1
//! lto = "thin"
//! EOF
//! cp bench/Cargo.lock "$arena/"
//! cargo build --release --manifest-path "$arena/Cargo.toml" --bin quaternion_scale
//! "$arena/target/release/quaternion_scale" --verify
//! "$arena/target/release/quaternion_scale"
//! CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS='-C target-feature=+simd128' \
//!   cargo build --release --manifest-path "$arena/Cargo.toml" --target wasm32-unknown-unknown --lib
//! wasm="$arena/target/wasm32-unknown-unknown/release/quaternion_scale_arena.wasm"
//! SCALE_VERIFY_ONLY=1 node bench/js/quaternion_scale.mjs "$wasm"
//! node bench/js/quaternion_scale.mjs "$wasm"
//! ```

mod common;

use common::{MAX, Output, Sample};
use glam as comparison;

static mut INPUT: [Sample; MAX] = [[0.0; 5]; MAX];
static mut OUTPUT: [Output; MAX] = [[0.0; 4]; MAX];
static mut VERIFICATION: [f64; 2] = [0.0; 2];

#[unsafe(no_mangle)]
pub extern "C" fn input_pointer() -> *const Sample {
    (&raw const INPUT).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn output_pointer() -> *mut Output {
    (&raw mut OUTPUT).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn load_fixture(dataset: usize) {
    // The JS driver owns this instance and calls the exports serially.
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
    // As in run(), the driver calls this while no other export is active.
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

/// Oracle error and outputs changed against production over the proof corpus.
#[unsafe(no_mangle)]
pub extern "C" fn verify(engine: usize) -> *const f64 {
    let (error, changed, _, _, _) = common::verify(engine);
    unsafe { VERIFICATION = [error, changed as f64] };
    (&raw const VERIFICATION).cast()
}

/// Output digest over the proof corpus, to compare with `quaternion_scale --verify`.
#[unsafe(no_mangle)]
pub extern "C" fn digest(engine: usize) -> u64 {
    common::digest(engine)
}
