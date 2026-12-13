//! WASM arena for `Rigid::to_cols`: production, its scalar form before sub-domino-eaxz, the older path (three
//! `Quat::rotate` calls) and glam 0.33.12's `Mat4::from_rotation_translation` (Bevy 0.20.1's math),
//! all built for wasm32 with simd128 in one module, against three.js `Matrix4.compose` and
//! PlayCanvas `Mat4.setTRS` (unit scale) in bench/js/rigid_matrix.mjs. Built like
//! bench/src/bin/slerp/wasm.rs (commands in bench/optimizations/rigid-transform.md).
//! Input: 7 floats per transform (rotation x, y, z, w, translation x, y, z); output: 16 floats.

use integra_model::{Quat, Rigid, V3};

const MAX: usize = 4096;
static mut INPUT: [f32; MAX * 7] = [0.0; MAX * 7];
static mut OUTPUT: [f32; MAX * 16] = [0.0; MAX * 16];

#[unsafe(no_mangle)]
pub extern "C" fn input_pointer() -> *mut f32 {
    std::ptr::addr_of_mut!(INPUT).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn output_pointer() -> *mut f32 {
    std::ptr::addr_of_mut!(OUTPUT).cast()
}

#[inline(always)]
fn rigid(i: &[f32]) -> Rigid {
    Rigid { rotation: Quat { x: i[0], y: i[1], z: i[2], w: i[3] }, translation: V3::new(i[4], i[5], i[6]) }
}

#[inline(always)]
fn integra(i: &[f32]) -> [[f32; 4]; 4] {
    rigid(i).to_cols()
}

#[inline(always)]
fn previous(i: &[f32]) -> [[f32; 4]; 4] {
    let t = rigid(i);
    let x = t.rotation.rotate(V3::X);
    let y = t.rotation.rotate(V3::Y);
    let z = t.rotation.rotate(V3::Z);
    let p = t.translation;
    [[x.x, x.y, x.z, 0.0], [y.x, y.y, y.z, 0.0], [z.x, z.y, z.z, 0.0], [p.x, p.y, p.z, 1.0]]
}

// Rigid::to_cols before its WASM columns were built as vectors (sub-domino-eaxz): the same
// arithmetic, sixteen scalar stores.
#[inline(always)]
fn scalar(i: &[f32]) -> [[f32; 4]; 4] {
    let t = rigid(i);
    let Quat { x, y, z, w } = t.rotation;
    let (x2, y2, z2) = (x + x, y + y, z + z);
    let (xx, xy, xz) = (x * x2, x * y2, x * z2);
    let (yy, yz, zz) = (y * y2, y * z2, z * z2);
    let (wx, wy, wz) = (w * x2, w * y2, w * z2);
    let p = t.translation;
    [
        [1.0 - (yy + zz), xy + wz, xz - wy, 0.0],
        [xy - wz, 1.0 - (xx + zz), yz + wx, 0.0],
        [xz + wy, yz - wx, 1.0 - (xx + yy), 0.0],
        [p.x, p.y, p.z, 1.0],
    ]
}

#[inline(always)]
fn bevy(i: &[f32]) -> [[f32; 4]; 4] {
    glam::Mat4::from_rotation_translation(
        glam::Quat::from_xyzw(i[0], i[1], i[2], i[3]),
        glam::Vec3::new(i[4], i[5], i[6]),
    )
    .to_cols_array_2d()
}

#[inline(always)]
fn repeat(count: usize, runs: usize, f: impl Fn(&[f32]) -> [[f32; 4]; 4]) {
    assert!(count <= MAX);
    // SAFETY: fixed disjoint allocations; calls from JS are synchronous on a single thread.
    let input = unsafe { std::slice::from_raw_parts(input_pointer(), count * 7) };
    let output = unsafe { std::slice::from_raw_parts_mut(output_pointer(), count * 16) };
    for _ in 0..runs {
        for (i, out) in std::hint::black_box(input).chunks_exact(7).zip(output.as_chunks_mut::<16>().0) {
            *out = bytemuck_free(f(i));
        }
        std::hint::black_box(&*output);
    }
}

#[inline(always)]
fn bytemuck_free(m: [[f32; 4]; 4]) -> [f32; 16] {
    // SAFETY: [[f32; 4]; 4] and [f32; 16] have the same size and layout.
    unsafe { std::mem::transmute(m) }
}

#[unsafe(no_mangle)]
pub extern "C" fn run(engine: u32, count: usize, runs: usize) {
    match engine {
        0 => repeat(count, runs, previous),
        1 => repeat(count, runs, integra),
        2 => repeat(count, runs, bevy),
        3 => repeat(count, runs, scalar),
        // Production again, in a loop of its own: the same WebAssembly as engine 1 at another code
        // address, the control for code placement (sub-napkin-dfwf).
        4 => repeat(count, runs, integra),
        _ => panic!("unknown engine"),
    }
}
