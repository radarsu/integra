//! Standalone SIMD128 build of the direction arena for V8 (`js/random_direction.mjs`). Bevy is
//! its algorithm on rand's construction here (`kernels::bevy_port`, checked against Bevy's own
//! sampler bit for bit by the native arena). No dependencies:
//! rustc --edition 2024 --crate-type cdylib --target wasm32-unknown-unknown -C opt-level=3 \
//!   -C target-feature=+simd128 bench/src/bin/random_direction/wasm.rs -o /tmp/random_direction.wasm
#![allow(dead_code)]

#[path = "../random_scalar/generators.rs"]
mod generators;
mod kernels;
/// The engine's `integra_math::fault!`: none is ever planted here.
macro_rules! fault {
    ($name:literal) => {
        false
    };
}
pub(crate) use fault;

#[path = "../../../../crates/math/src/random.rs"]
mod random;

use kernels::fill;
use random::Rng;

static mut OUTPUT: [[f32; 3]; 4096] = [[0.0; 3]; 4096];
static mut STATE: u64 = 37 ^ random::GOLDEN;

#[unsafe(no_mangle)]
pub extern "C" fn output_pointer() -> *mut [f32; 3] {
    (&raw mut OUTPUT).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn engines() -> usize {
    kernels::ENGINES.len()
}

#[inline(never)]
fn run_engine<const ENGINE: usize>(rng: &mut Rng, out: &mut [[f32; 3]], runs: usize) {
    fill(rng, out, runs, kernels::direction::<ENGINE>);
}

#[unsafe(no_mangle)]
pub extern "C" fn run(engine: usize, count: usize, runs: usize) {
    assert!(count <= 4096);
    // SAFETY: single-threaded arena; the fixed buffer and state are held for this synchronous call.
    let out = unsafe { std::slice::from_raw_parts_mut(output_pointer(), count) };
    let mut rng = Rng { state: unsafe { STATE } };
    let runners: [fn(&mut Rng, &mut [[f32; 3]], usize); 12] = [
        run_engine::<0>,
        run_engine::<1>,
        run_engine::<2>,
        run_engine::<3>,
        run_engine::<4>,
        run_engine::<5>,
        run_engine::<6>,
        run_engine::<7>,
        run_engine::<8>,
        run_engine::<9>,
        run_engine::<10>,
        run_engine::<11>,
    ];
    runners[engine](&mut rng, out, runs);
    unsafe { STATE = rng.state }
}

#[unsafe(no_mangle)]
pub extern "C" fn checksum() -> u64 {
    kernels::checksum()
}
