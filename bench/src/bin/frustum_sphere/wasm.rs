//! Standalone SIMD128 library for the sphere/frustum JS comparison
//! (`bench/js/frustum_sphere.mjs`): every engine of the native bench built for SIMD128 (Bevy's
//! glam included), over the same planes and fixtures in linear memory. The JavaScript engines
//! write their decisions into the same output buffer and are checked by `mismatches`.

#[allow(dead_code)]
mod before;
#[allow(dead_code)]
mod common;
#[allow(dead_code)]
#[path = "../../../../crates/render/src/frustum.rs"]
mod frustum;

use common::{Prepared, Sphere, KERNELS, MAX, PLANES, PREPARED};
use std::sync::LazyLock;

static PREPARED_PLANES: LazyLock<Prepared> = LazyLock::new(|| Prepared::new(&PLANES));

static mut INPUT: [Sphere; MAX] = [[0.0; 4]; MAX];
static mut OUTPUT: [u8; MAX] = [0; MAX];
static mut EXPECTED: [u8; MAX] = [0; MAX];

fn input(count: usize) -> &'static mut [Sphere] {
    assert!(count <= MAX);
    // SAFETY: calls are synchronous and the buffers separate; nothing else holds them.
    unsafe { std::slice::from_raw_parts_mut((&raw mut INPUT).cast(), count) }
}

fn output(count: usize) -> &'static mut [u8] {
    assert!(count <= MAX);
    // SAFETY: as above.
    unsafe { std::slice::from_raw_parts_mut((&raw mut OUTPUT).cast(), count) }
}

fn expected(count: usize) -> &'static mut [u8] {
    assert!(count <= MAX);
    // SAFETY: as above.
    unsafe { std::slice::from_raw_parts_mut((&raw mut EXPECTED).cast(), count) }
}

#[unsafe(no_mangle)]
pub extern "C" fn input_pointer() -> *mut f32 {
    (&raw mut INPUT).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn output_pointer() -> *mut u8 {
    (&raw mut OUTPUT).cast()
}

/// The planes, for the JavaScript engines to build their frusta from.
#[unsafe(no_mangle)]
pub extern "C" fn plane(i: usize, component: usize) -> f32 {
    PLANES[i][component]
}

/// Loads distribution `kind` (all `MAX` spheres) and its exact decisions; returns how many
/// are visible.
#[unsafe(no_mangle)]
pub extern "C" fn load_fixture(kind: usize) -> usize {
    let fixture = common::fixture(MAX, kind);
    input(MAX).copy_from_slice(&fixture);
    for (e, &s) in expected(MAX).iter_mut().zip(&fixture) {
        *e = common::previous(&PLANES, s) as u8;
    }
    expected(MAX).iter().map(|&v| v as usize).sum()
}

/// Mode 0: each engine prepares its planes inside the call; 1: they were prepared once.
#[unsafe(no_mangle)]
/// `count` spheres as lists of `window`.
pub extern "C" fn run(mode: usize, engine: usize, count: usize, window: usize, runs: usize) {
    let (input, output) = (input(count), output(count));
    if mode == 0 {
        for _ in 0..runs {
            KERNELS[engine](&PLANES, input, output, window);
        }
    } else {
        let p = &*PREPARED_PLANES;
        for _ in 0..runs {
            PREPARED[engine](p, input, output, window);
        }
    }
}

/// How many of the first `count` decisions in the output buffer differ from the exact ones.
#[unsafe(no_mangle)]
pub extern "C" fn mismatches(count: usize) -> usize {
    output(count).iter().zip(expected(count).iter()).filter(|(a, b)| a != b).count()
}
