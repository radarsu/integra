//! Standalone SIMD128 build of the scalar-draw arena for V8 (`js/random_scalar.mjs`): production,
//! the frozen previous kernels, the candidates and ports of rand, three.js and PlayCanvas, all on
//! the same SplitMix64 words, and the loop shapes on the generator candidates (`loops.rs`,
//! `generators.rs`). No dependencies:
//! rustc --edition 2024 --crate-type cdylib --target wasm32-unknown-unknown -C opt-level=3 \
//!   -C target-feature=+simd128 bench/src/bin/random_scalar/wasm.rs -o /tmp/random_scalar.wasm
#![allow(dead_code)]

mod common;
mod generators;
mod loops;
/// The engine's `integra_math::fault!`: none is ever planted here.
macro_rules! fault {
    ($name:literal) => {
        false
    };
}
pub(crate) use fault;

#[path = "../../../../crates/math/src/random.rs"]
mod random;

use common::{Bounds, FLOAT_CASES, INT_CASES, Kind, MAX};
use random::Rng;

static mut BOUNDS: [u32; MAX] = [0; MAX];
/// Every engine's outputs, the JavaScript ones included (f32 outputs as their bits).
static mut OUTPUT: [u32; MAX] = [0; MAX];
static mut STATE: u64 = 37 ^ random::GOLDEN;
static mut NAMES: Vec<u8> = Vec::new();
/// The loop shapes' outputs: `loops::WIDTH` floats an element.
static mut LOOP_OUTPUT: [f32; MAX * loops::WIDTH] = [0.0; MAX * loops::WIDTH];

#[unsafe(no_mangle)]
pub extern "C" fn bounds_pointer() -> *mut u32 {
    (&raw mut BOUNDS).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn output_pointer() -> *mut u32 {
    (&raw mut OUTPUT).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn reseed(state: u64) {
    // SAFETY: single-threaded arena; no reference to the state survives a call.
    unsafe { STATE = state }
}

#[unsafe(no_mangle)]
pub extern "C" fn int_cases() -> usize {
    INT_CASES.len()
}

#[unsafe(no_mangle)]
pub extern "C" fn int_fixed(case: usize) -> bool {
    common::int_fixed(case).is_some()
}

#[unsafe(no_mangle)]
pub extern "C" fn load_int_case(case: usize) {
    // SAFETY: the fixed buffer is exclusively held for this synchronous call.
    common::int_bounds(case, unsafe { &mut *(&raw mut BOUNDS) });
}

#[unsafe(no_mangle)]
pub extern "C" fn float_cases() -> usize {
    FLOAT_CASES.len()
}

#[unsafe(no_mangle)]
pub extern "C" fn float_low(case: usize) -> f32 {
    FLOAT_CASES[case].2[0]
}

#[unsafe(no_mangle)]
pub extern "C" fn float_high(case: usize) -> f32 {
    FLOAT_CASES[case].2[1]
}

/// 0 for `[0, 1)`, 1 for `[-1, 1)`, 2 for `range`.
#[unsafe(no_mangle)]
pub extern "C" fn float_kind(case: usize) -> u32 {
    FLOAT_CASES[case].1 as u32
}

const KINDS: [Kind; 3] = [Kind::Unit, Kind::Signed, Kind::Range];

/// The engines of a family (0 integers, then the float kinds, then each loop case from 4),
/// comma-separated: the pointer in the high half, the length in the low.
#[unsafe(no_mangle)]
pub extern "C" fn names(family: u32) -> u64 {
    let names: Vec<&str> = match family {
        0 => common::int_engines().into_iter().map(|(name, _)| name).collect(),
        1..=3 => common::float_engines(KINDS[family as usize - 1]).into_iter().map(|(name, _)| name).collect(),
        _ => loops::loop_engines(family as usize - 4).into_iter().map(|(name, _)| name).collect(),
    };
    // SAFETY: single-threaded arena; the bytes are read by JavaScript before the next call.
    let bytes = unsafe { &mut *(&raw mut NAMES) };
    *bytes = names.join(",").into_bytes();
    ((bytes.as_ptr() as u64) << 32) | bytes.len() as u64
}

#[unsafe(no_mangle)]
pub extern "C" fn run_int(engine: usize, case: usize, count: usize, runs: usize) {
    assert!(count <= MAX);
    let run = common::int_engines()[engine].1;
    // SAFETY: separate fixed buffers, used by one synchronous call at a time.
    let (bounds, out) = unsafe {
        (std::slice::from_raw_parts(bounds_pointer(), count), std::slice::from_raw_parts_mut(output_pointer(), count))
    };
    let workload = match common::int_fixed(case) {
        Some(n) => Bounds::Fixed(n),
        None => Bounds::Each(bounds),
    };
    // SAFETY: as above.
    let mut rng = Rng { state: unsafe { STATE } };
    run(&mut rng, &workload, out, runs);
    unsafe { STATE = rng.state }
}

#[unsafe(no_mangle)]
pub extern "C" fn run_float(engine: usize, case: usize, count: usize, runs: usize) {
    assert!(count <= MAX);
    let (_, kind, bounds) = FLOAT_CASES[case];
    let run = common::float_engines(kind)[engine].1;
    // SAFETY: the output buffer is exclusively held for this synchronous call; f32 and u32 share
    // size and alignment.
    let out = unsafe { std::slice::from_raw_parts_mut(output_pointer().cast::<f32>(), count) };
    let mut rng = Rng { state: unsafe { STATE } };
    run(&mut rng, bounds, out, runs);
    unsafe { STATE = rng.state }
}

/// Whether the outputs of the last run (whoever wrote them) do the integer workload's work.
#[unsafe(no_mangle)]
pub extern "C" fn int_agree(count: usize) -> bool {
    // SAFETY: read-only views between synchronous calls.
    unsafe {
        common::ints_agree(std::slice::from_raw_parts(bounds_pointer(), count), std::slice::from_raw_parts(output_pointer(), count))
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn float_agree(case: usize, count: usize) -> bool {
    // SAFETY: as above.
    let out = unsafe { std::slice::from_raw_parts(output_pointer().cast::<f32>(), count) };
    common::floats_agree(FLOAT_CASES[case].2, out)
}

#[unsafe(no_mangle)]
pub extern "C" fn float_valid(engine: usize, case: usize) -> bool {
    let (_, kind, bounds) = FLOAT_CASES[case];
    common::float_valid(common::float_engines(kind)[engine].0, bounds)
}

#[unsafe(no_mangle)]
pub extern "C" fn loop_cases() -> usize {
    loops::LOOP_CASES.len()
}

#[unsafe(no_mangle)]
pub extern "C" fn run_loop(engine: usize, case: usize, count: usize, runs: usize) {
    assert!(count <= MAX);
    let run = loops::loop_engines(case)[engine].1;
    // SAFETY: single-threaded arena; the fixed buffer and state are held for this synchronous call.
    let out = unsafe { &mut *(&raw mut LOOP_OUTPUT) };
    let mut rng = Rng { state: unsafe { STATE } };
    run(&mut rng, out, count, runs);
    unsafe { STATE = rng.state }
}

/// Every generator candidate draws production's words, and every loop candidate computes
/// production's outputs; the digest of those outputs, which the native arena prints as `loops`.
#[unsafe(no_mangle)]
pub extern "C" fn loop_checksum() -> u64 {
    generators::verify();
    let digest = loops::verify();
    // SAFETY: as above.
    loops::reset(unsafe { &mut *(&raw mut LOOP_OUTPUT) });
    digest
}

#[unsafe(no_mangle)]
pub extern "C" fn checksum() -> u64 {
    common::verify_exact();
    common::verify_floats();
    common::checksum()
}
