//! SIMD128 WASM side of the Euler-angle arena: integra and glam 0.33.12 (Bevy's math) compiled to
//! wasm32 with +simd128, driven by `bench/js/euler_quaternion.mjs`, which also times the actual
//! three.js `setFromEuler` (order 'ZYX') and PlayCanvas `setFromEulerAngles`. See
//! bench/OPTIMIZATIONS.md.
//!
//! The standalone arena, from `integra/` (release: the engine's shipping profile):
//!
//! ```sh
//! arena=$(mktemp -d)
//! cat > "$arena/Cargo.toml" <<EOF
//! [package]
//! name = "euler-quaternion-arena"
//! version = "0.0.0"
//! edition = "2024"
//! [lib]
//! path = "$PWD/bench/src/bin/euler_quaternion/wasm.rs"
//! crate-type = ["cdylib"]
//! [[bin]]
//! name = "euler_quaternion"
//! path = "$PWD/bench/src/bin/euler_quaternion.rs"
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
//! cargo build --release --manifest-path "$arena/Cargo.toml" --bin euler_quaternion
//! "$arena/target/release/euler_quaternion" --verify
//! "$arena/target/release/euler_quaternion"
//! CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS='-C target-feature=+simd128' \
//!   cargo build --release --manifest-path "$arena/Cargo.toml" --target wasm32-unknown-unknown --lib
//! wasm="$arena/target/wasm32-unknown-unknown/release/euler_quaternion_arena.wasm"
//! EULER_VERIFY_ONLY=1 node bench/js/euler_quaternion.mjs "$wasm"
//! node bench/js/euler_quaternion.mjs "$wasm"
//! ```

mod common;

use common::{MAX, Output, Sample};
use glam as comparison;

static mut INPUT: [Sample; MAX] = [[0.0; 3]; MAX];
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
    let (error, changed, _) = common::verify(engine);
    unsafe { VERIFICATION = [error, changed as f64] };
    (&raw const VERIFICATION).cast()
}

/// Output digest over the proof corpus, to compare with `euler_quaternion --verify`.
#[unsafe(no_mangle)]
pub extern "C" fn digest(engine: usize, bounded: bool) -> u64 {
    common::digest(engine, bounded)
}
