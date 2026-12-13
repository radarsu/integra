//! Standalone SIMD128 library for the product's JS comparison (`bench/js/matrix_multiply.mjs`):
//! the frozen original loop, integra's lane kernel (the browser build's) and Bevy's glam built
//! for SIMD128, over the native bench's fixtures and shapes. The JavaScript engines write into
//! the same output buffer and are checked by `validate`.

#[allow(dead_code)]
#[path = "../../../../crates/render/src/math.rs"]
mod math;
#[allow(dead_code)]
mod common;

use common::{Matrix, Pair, Shape};

const MAX: usize = 3200;
static mut INPUT: [Pair; MAX] = [([[0.0; 4]; 4], [[0.0; 4]; 4]); MAX];
static mut OUTPUT: [Matrix; MAX] = [[[0.0; 4]; 4]; MAX];
const SHAPES: [Shape; 3] = [Shape::Pairs, Shape::FixedLeft, Shape::Chain];

fn input(count: usize) -> &'static mut [Pair] {
    assert!(count <= MAX);
    // SAFETY: calls are synchronous and the buffers separate; nothing else holds them.
    unsafe { std::slice::from_raw_parts_mut((&raw mut INPUT).cast(), count) }
}

fn output(count: usize) -> &'static mut [Matrix] {
    assert!(count <= MAX);
    // SAFETY: as above.
    unsafe { std::slice::from_raw_parts_mut((&raw mut OUTPUT).cast(), count) }
}

#[unsafe(no_mangle)]
pub extern "C" fn input_pointer() -> *mut f32 {
    (&raw mut INPUT).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn output_pointer() -> *mut f32 {
    (&raw mut OUTPUT).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn load_fixture(kind: usize, count: usize) {
    input(count).copy_from_slice(&common::fixture(count, kind));
}

// Research: the lane kernel with some broadcasts as `v128.load32_splat` from memory (V8 emits
// a broadcast load on processors with AVX), the same products and sums.
#[inline]
fn splat<const ALL: bool>(a: &Matrix, b: &Matrix) -> Matrix {
    use core::arch::wasm32::*;
    // SAFETY: SIMD128 is enabled; every pointer is to four readable floats.
    unsafe {
        let [a0, a1, a2, a3] = a.map(|c| v128_load(c.as_ptr().cast()));
        b.each_ref().map(|c| {
            let v = v128_load(c.as_ptr().cast());
            let at = |k: usize| v128_load32_splat((&c[k] as *const f32).cast());
            let (x, z) = if ALL { (at(0), at(2)) } else { (i32x4_shuffle::<0, 0, 4, 4>(v, v), i32x4_shuffle::<2, 2, 6, 6>(v, v)) };
            let sum = f32x4_add(f32x4_add(f32x4_add(f32x4_mul(a0, x), f32x4_mul(a1, at(1))), f32x4_mul(a2, z)), f32x4_mul(a3, at(3)));
            let mut out = [0.0; 4];
            v128_store(out.as_mut_ptr().cast(), sum);
            out
        })
    }
}

/// Engines: 0 the original loop, 1 integra, 2 Bevy; research: 3 half the broadcasts from
/// memory, 4 all of them.
#[unsafe(no_mangle)]
pub extern "C" fn run(shape: usize, engine: usize, count: usize, runs: usize) {
    let shape = SHAPES[shape];
    let (input, output) = (input(count), output(count));
    for _ in 0..runs {
        let (input, output) = (std::hint::black_box(&*input), std::hint::black_box(&mut *output));
        match engine {
            0 => common::fill(shape, input, output, common::previous),
            1 => common::fill(shape, input, output, common::production),
            2 => common::fill(shape, input, output, common::bevy),
            3 => common::fill(shape, input, output, splat::<false>),
            _ => common::fill(shape, input, output, splat::<true>),
        }
    }
}

/// Checks the output buffer as `shape` computes it: within the error bound of the f64 product
/// of each output's own operands. A chain is checked link by link, from its first left factor.
/// Returns the worst error in f32 epsilons.
#[unsafe(no_mangle)]
pub extern "C" fn validate(shape: usize, count: usize) -> f64 {
    let shape = SHAPES[shape];
    let (input, output) = (input(count), output(count));
    if shape == Shape::Chain {
        // Only the end of the chain is stored, and rounding compounds along it: compared with
        // integra's chain within 1e-4 of the result's largest entry.
        let mut m = input[0].0;
        for (_, b) in input.iter() {
            m = common::production(&m, b);
        }
        let scale = m.iter().flatten().fold(0.0f32, |s, v| s.max(v.abs()));
        let e = m.iter().flatten().zip(output[0].iter().flatten()).fold(0.0f64, |w, (x, y)| w.max(f64::from((x - y).abs() / scale)));
        assert!(e <= 1e-4, "chain: {e}");
        return e / f64::from(f32::EPSILON);
    }
    let mut worst = 0.0f64;
    for i in 0..count {
        let (a, b) = match shape {
            Shape::FixedLeft => (input[0].0, input[i].1),
            _ => input[i],
        };
        let e = common::error(&a, &b, &output[i]);
        assert!(e <= common::BOUND, "{i}: {e}");
        worst = worst.max(e);
    }
    worst / f64::from(f32::EPSILON)
}

/// The bits of the output buffer (for integra, the original loop and Bevy to agree on).
#[unsafe(no_mangle)]
pub extern "C" fn checksum(count: usize) -> u64 {
    let out = output(count);
    out.iter().flatten().flatten().fold(0xcbf2_9ce4_8422_2325u64, |h, v| (h ^ u64::from(v.to_bits())).wrapping_mul(0x100_0000_01b3))
}
