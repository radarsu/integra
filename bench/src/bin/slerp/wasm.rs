//! WASM arena for `Quat::slerp`: production, the frozen previous algorithm and glam 0.33.12's
//! `Quat::slerp` (Bevy 0.20.1's math), all built for wasm32 with simd128 in one module, against
//! three.js `Quaternion.slerpFlat` and PlayCanvas `Quat.slerp` in bench/js/slerp.mjs. Built as a
//! cdylib whose dependencies are the model crate and glam, with the shipping release profile
//! (thin LTO, one codegen unit) and `-C target-feature=+simd128`; the commands are in
//! bench/optimizations/quaternions.md (*Slerp re-audit*).
//! Input: 9 floats per case (a, b, t); output: 4 floats per case. Every engine reads the same input
//! and stores four floats; `shared` blends a whole batch by one t (0.37), as `Pose::blend` does.

use integra_model::Quat;
#[path = "previous.rs"]
mod previous;

const MAX: usize = 4096;
static mut INPUT: [f32; MAX * 9] = [0.0; MAX * 9];
static mut OUTPUT: [f32; MAX * 4] = [0.0; MAX * 4];

#[unsafe(no_mangle)]
pub extern "C" fn input_pointer() -> *mut f32 {
    std::ptr::addr_of_mut!(INPUT).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn output_pointer() -> *mut f32 {
    std::ptr::addr_of_mut!(OUTPUT).cast()
}

#[inline(always)]
fn quat(i: &[f32]) -> Quat {
    Quat { x: i[0], y: i[1], z: i[2], w: i[3] }
}

#[inline(always)]
fn integra(i: &[f32], t: f32) -> [f32; 4] {
    let q = quat(&i[..4]).slerp(quat(&i[4..8]), t);
    [q.x, q.y, q.z, q.w]
}

#[inline(always)]
fn previous(i: &[f32], t: f32) -> [f32; 4] {
    let q = previous::previous(quat(&i[..4]), quat(&i[4..8]), t);
    [q.x, q.y, q.z, q.w]
}

#[inline(always)]
fn eberly(i: &[f32], t: f32) -> [f32; 4] {
    let q = previous::eberly(quat(&i[..4]), quat(&i[4..8]), t);
    [q.x, q.y, q.z, q.w]
}

#[inline(always)]
fn bevy(i: &[f32], t: f32) -> [f32; 4] {
    let a = glam::Quat::from_xyzw(i[0], i[1], i[2], i[3]);
    let b = glam::Quat::from_xyzw(i[4], i[5], i[6], i[7]);
    a.slerp(b, t).to_array()
}

#[inline(always)]
fn repeat<const SHARED: bool>(count: usize, runs: usize, f: impl Fn(&[f32], f32) -> [f32; 4]) {
    assert!(count <= MAX);
    // SAFETY: fixed disjoint allocations; calls from JS are synchronous on a single thread.
    let input = unsafe { std::slice::from_raw_parts(input_pointer(), count * 9) };
    let output = unsafe { std::slice::from_raw_parts_mut(output_pointer(), count * 4) };
    for _ in 0..runs {
        let t = std::hint::black_box(0.37f32);
        for (i, out) in std::hint::black_box(input).chunks_exact(9).zip(output.chunks_exact_mut(4)) {
            out.copy_from_slice(&f(i, if SHARED { t } else { i[8] }));
        }
        std::hint::black_box(&*output);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn run(engine: u32, count: usize, runs: usize, shared: u32) {
    match (engine, shared != 0) {
        (0, false) => repeat::<false>(count, runs, previous),
        (0, true) => repeat::<true>(count, runs, previous),
        (1, false) => repeat::<false>(count, runs, integra),
        (1, true) => repeat::<true>(count, runs, integra),
        (2, false) => repeat::<false>(count, runs, bevy),
        (2, true) => repeat::<true>(count, runs, bevy),
        (3, false) => repeat::<false>(count, runs, eberly),
        (3, true) => repeat::<true>(count, runs, eberly),
        _ => panic!("unknown engine"),
    }
}
