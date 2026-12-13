//! Standalone SIMD128 build of the octahedral arena for V8 (`js/octahedral.mjs`).

#[allow(dead_code)]
mod common;

use common::{DECODE_CASES, DecodeRunner, ENCODE_CASES, EncodeRunner, MAX, V2, V3};

static mut VECTORS: [V3; MAX] = [[0.0; 3]; MAX];
static mut POINTS: [V2; MAX] = [[0.0; 2]; MAX];

#[unsafe(no_mangle)]
pub extern "C" fn vectors_pointer() -> *mut V3 {
    (&raw mut VECTORS).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn points_pointer() -> *mut V2 {
    (&raw mut POINTS).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn encode_cases() -> usize {
    ENCODE_CASES.len()
}

#[unsafe(no_mangle)]
pub extern "C" fn decode_cases() -> usize {
    DECODE_CASES.len()
}

/// Fills the vectors (to encode) or the points (to decode) with fixture `case`.
#[unsafe(no_mangle)]
pub extern "C" fn load_fixture(decode: bool, case: usize) {
    // SAFETY: the fixed buffers are exclusively held for this synchronous call.
    unsafe {
        if decode {
            common::decode_fixture(case, std::slice::from_raw_parts_mut(points_pointer(), MAX));
        } else {
            common::encode_fixture(case, std::slice::from_raw_parts_mut(vectors_pointer(), MAX));
        }
    }
}

/// Whether `(x, y)` is a right encoding of vector `i`.
#[unsafe(no_mangle)]
pub extern "C" fn encode_agrees(i: usize, x: f32, y: f32) -> bool {
    // SAFETY: read-only view of the fixed input, between synchronous calls.
    common::encode_agrees(unsafe { *vectors_pointer().add(i) }, [x, y])
}

/// Whether `(x, y, z)` is a right decoding of point `i`.
#[unsafe(no_mangle)]
pub extern "C" fn decode_agrees(i: usize, x: f32, y: f32, z: f32) -> bool {
    // SAFETY: read-only view of the fixed input, between synchronous calls.
    common::decode_agrees(unsafe { *points_pointer().add(i) }, [x, y, z])
}

const ENCODERS: [EncodeRunner; 22] = [
    common::encode_production,
    common::encode_original,
    common::encode_lanes,
    common::encode_quotient,
    common::encode_branchless,
    common::encode_branchless_frozen,
    common::encode_prescaled,
    common::encode_guarded,
    common::encode_branchless_divided,
    common::encode_flushed,
    common::encode_lanes_divided,
    common::encode_split,
    common::encode_near,
    common::encode_previous,
    common::encode_divided,
    common::encode_cigolle,
    common::encode_wide,
    common::encode_wide_lanes,
    common::encode_barrier,
    common::encode_scaled,
    common::encode_branched,
    common::encode_branched_lanes,
];
const DECODERS: [DecodeRunner; 6] = [
    common::decode_production,
    common::decode_original,
    common::decode_cigolle,
    common::decode_nan_first,
    common::decode_folded_branch,
    common::decode_previous,
];

/// Runs integra engine `engine`: encoding the vectors into the points, or decoding the points
/// into the vectors.
#[unsafe(no_mangle)]
pub extern "C" fn run(decode: bool, engine: usize, count: usize, runs: usize) {
    assert!(count <= MAX);
    // SAFETY: separate fixed allocations, used by one synchronous call at a time.
    unsafe {
        let vectors = std::slice::from_raw_parts_mut(vectors_pointer(), count);
        let points = std::slice::from_raw_parts_mut(points_pointer(), count);
        if decode { DECODERS[engine](points, vectors, runs) } else { ENCODERS[engine](vectors, points, runs) }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn verify_checksum() -> u64 {
    common::verify()
}
