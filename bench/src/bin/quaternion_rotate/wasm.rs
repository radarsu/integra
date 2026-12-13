//! WASM arena linked with shipping integra-model and glam 0.33.12 (Bevy's math).
//! Compile with wasm32-unknown-unknown and +simd128. See bench/OPTIMIZATIONS.md.
use integra_model::{Quat, V3};

mod kernels;
use kernels::{Input, MAX, previous, production};

static mut INPUT: [f32; 7 * MAX] = [0.0; 7 * MAX];
static mut OUTPUT: [f32; 3 * MAX] = [0.0; 3 * MAX];

#[unsafe(no_mangle)]
pub extern "C" fn input_pointer() -> *mut f32 {
    std::ptr::addr_of_mut!(INPUT).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn output_pointer() -> *mut f32 {
    std::ptr::addr_of_mut!(OUTPUT).cast()
}

#[inline(always)]
fn bevy(i: Input) -> V3 {
    let q = glam::Quat::from_xyzw(i.q.x, i.q.y, i.q.z, i.q.w);
    V3::from(q.mul_vec3(glam::Vec3::from_array(i.v.to_array())).to_array())
}

#[inline(always)]
fn repeat(count: usize, runs: usize, rotate: impl Fn(Input) -> V3) {
    assert!(count <= MAX);
    // SAFETY: fixed disjoint allocations. Calls from JS are synchronous on a single thread.
    let input = unsafe { std::slice::from_raw_parts(input_pointer(), count * 7) };
    let output = unsafe { std::slice::from_raw_parts_mut(output_pointer(), count * 3) };
    for _ in 0..runs {
        for (i, out) in std::hint::black_box(input).chunks_exact(7).zip(output.chunks_exact_mut(3)) {
            let q = Quat { x: i[0], y: i[1], z: i[2], w: i[3] };
            let v = V3::new(i[4], i[5], i[6]);
            out.copy_from_slice(&rotate(Input { q, v }).to_array());
        }
        std::hint::black_box(&*output);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn run(engine: u32, count: usize, runs: usize) {
    match engine {
        0 => repeat(count, runs, previous),
        1 => repeat(count, runs, production),
        2 => repeat(count, runs, bevy),
        _ => panic!("unknown engine"),
    }
}
