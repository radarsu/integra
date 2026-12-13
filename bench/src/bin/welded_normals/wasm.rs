//! Standalone SIMD128 build of the welded-normals arena for V8 (`js/welded_normals.mjs`).

#[allow(dead_code)]
mod common;

use common::{CASES, Kernel, V};
use std::hint::black_box;

struct Arena {
    positions: Vec<V>,
    triangles: Vec<[u32; 3]>,
    expected: Vec<Option<([f64; 3], f64)>>,
    out: Vec<V>,
}

static mut ARENA: Arena = Arena { positions: Vec::new(), triangles: Vec::new(), expected: Vec::new(), out: Vec::new() };

fn arena() -> &'static mut Arena {
    // SAFETY: one synchronous call at a time from JavaScript.
    unsafe { &mut *(&raw mut ARENA) }
}

#[unsafe(no_mangle)]
pub extern "C" fn cases() -> usize {
    CASES.len()
}

/// Builds mesh `case` at `size` and its oracle; JavaScript then reads the counts and pointers
/// (memory may have grown: views are made after this call).
#[unsafe(no_mangle)]
pub extern "C" fn load_mesh(case: usize, size: usize) {
    let a = arena();
    let (positions, triangles) = common::mesh(case, size);
    a.expected = common::oracle(&positions, &triangles);
    a.out = Vec::with_capacity(positions.len());
    (a.positions, a.triangles) = (positions, triangles);
}

#[unsafe(no_mangle)]
pub extern "C" fn vertices() -> usize {
    arena().positions.len()
}

#[unsafe(no_mangle)]
pub extern "C" fn triangles() -> usize {
    arena().triangles.len()
}

#[unsafe(no_mangle)]
pub extern "C" fn positions_pointer() -> *const V {
    arena().positions.as_ptr()
}

#[unsafe(no_mangle)]
pub extern "C" fn triangles_pointer() -> *const [u32; 3] {
    arena().triangles.as_ptr()
}

/// Whether `(x, y, z)` is a right normal for vertex `i`.
#[unsafe(no_mangle)]
pub extern "C" fn agrees(i: usize, x: f32, y: f32, z: f32) -> bool {
    common::agrees(arena().expected[i], [x, y, z])
}

const KERNELS: [Kernel; 6] = [
    integra_math::vec::welded_vertex_normals,
    common::previous,
    common::narrow,
    common::fast,
    common::compact,
    common::lean,
];

/// Runs integra engine `engine` `runs` times; the last result is kept for `check`.
#[unsafe(no_mangle)]
pub extern "C" fn run(engine: usize, runs: usize) {
    let a = arena();
    for _ in 0..runs.saturating_sub(1) {
        black_box(KERNELS[engine](black_box(&a.positions), black_box(&a.triangles)));
    }
    a.out = KERNELS[engine](black_box(&a.positions), black_box(&a.triangles));
}

/// Whether the last run's normals are all right.
#[unsafe(no_mangle)]
pub extern "C" fn check() -> bool {
    let a = arena();
    a.out.len() == a.positions.len() && a.out.iter().zip(&a.expected).all(|(&g, &e)| common::agrees(e, g))
}

#[unsafe(no_mangle)]
pub extern "C" fn verify_checksum() -> u64 {
    common::verify()
}
