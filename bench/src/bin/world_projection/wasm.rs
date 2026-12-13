//! Standalone SIMD128 build of the world-projection arena for V8 (`js/world_projection.mjs`).

#[allow(dead_code)]
mod common;

use common::{CASES, Camera, MAX, Oracle, Output, P, Runner};

static mut POINTS: [P; MAX] = [[0.0; 3]; MAX];
static mut OUTPUT: [Output; MAX] = [None; MAX];
static mut CAMERA: Camera = Camera { eye: [0.0; 3], target: [0.0; 3], up: [0.0; 3], fov: 0.0, aspect: 0.0 };
static mut ORACLE: Option<Oracle> = None;

#[unsafe(no_mangle)]
pub extern "C" fn points_pointer() -> *mut P {
    (&raw mut POINTS).cast()
}

/// The camera as nine floats and two (eye, target, up, fov, aspect), for the JavaScript engines.
#[unsafe(no_mangle)]
pub extern "C" fn camera_pointer() -> *mut Camera {
    &raw mut CAMERA
}

#[unsafe(no_mangle)]
pub extern "C" fn cases() -> usize {
    CASES.len()
}

#[unsafe(no_mangle)]
pub extern "C" fn load_fixture(case: usize) {
    // SAFETY: the fixed buffers are exclusively held for this synchronous call.
    unsafe {
        CAMERA = common::fixture(case, std::slice::from_raw_parts_mut(points_pointer(), MAX));
        ORACLE = Some(Oracle::new(&*camera_pointer()));
    }
}

/// Whether a JavaScript engine's answer for point `i` is right: `some` 0 for no place on the
/// picture; `depth` NaN where its contract gives no linear depth.
#[unsafe(no_mangle)]
pub extern "C" fn agrees(i: usize, some: u32, u: f64, v: f64, depth: f64) -> bool {
    // SAFETY: read-only views of the fixed buffers, between synchronous calls.
    let (p, oracle) = unsafe { (*points_pointer().add(i), (*(&raw const ORACLE)).as_ref().unwrap()) };
    oracle.agrees(p, (some != 0).then_some(([u as f32, v as f32], depth as f32)))
}

const RUNNERS: [Runner; 6] =
    [common::production, common::previous, common::frozen, common::single, common::columns, common::folded];
const FRAMES: [Runner; 3] = [common::production_frame, common::previous_frame, common::frozen_frame];

/// Whether integra engine `engine`'s answers for the first `count` points are right.
#[unsafe(no_mangle)]
pub extern "C" fn check(engine: usize, frame: bool, count: usize) -> bool {
    run(engine, frame, count, 1);
    // SAFETY: read-only views of the fixed buffers, between synchronous calls.
    let (points, out, oracle) = unsafe {
        (
            std::slice::from_raw_parts(points_pointer(), count),
            std::slice::from_raw_parts((&raw const OUTPUT).cast::<Output>(), count),
            (*(&raw const ORACLE)).as_ref().unwrap(),
        )
    };
    points.iter().zip(out).all(|(&p, &o)| oracle.agrees(p, o))
}

#[unsafe(no_mangle)]
pub extern "C" fn run(engine: usize, frame: bool, count: usize, runs: usize) {
    assert!(count <= MAX);
    // SAFETY: separate fixed allocations, used by one synchronous call at a time.
    let (camera, points, out) = unsafe {
        (
            &*camera_pointer(),
            std::slice::from_raw_parts(points_pointer(), count),
            std::slice::from_raw_parts_mut((&raw mut OUTPUT).cast::<Output>(), count),
        )
    };
    if frame { FRAMES[engine](camera, points, out, runs) } else { RUNNERS[engine](camera, points, out, runs) }
}

#[unsafe(no_mangle)]
pub extern "C" fn verify_checksum() -> u64 {
    common::verify()
}
