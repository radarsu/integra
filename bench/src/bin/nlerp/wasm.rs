//! Arena linked to the actual model crate and glam 0.33.12 (Bevy 0.20.1's math), both built for
//! wasm32 with simd128. From integra/:
//! cargo build --profile dev -p integra-model --target wasm32-unknown-unknown
//! (glam: a scratch crate in /tmp/glam-wasm depending on
//!  glam = { version = "=0.33.12", default-features = false, features = ["std"] }, built with
//!  RUSTFLAGS="-C target-feature=+simd128" cargo build --release --target wasm32-unknown-unknown)
//! rustc --edition 2024 --crate-type cdylib --target wasm32-unknown-unknown \
//!   -C opt-level=3 -C codegen-units=1 -C target-feature=+simd128 \
//!   $(for d in target/wasm32-unknown-unknown/debug/build/*/*/out target/debug/build/*/*/out; do echo -L dependency=$d; done) \
//!   --extern integra_model=target/wasm32-unknown-unknown/debug/libintegra_model.rlib \
//!   --extern glam=$(ls /tmp/glam-wasm/target/wasm32-unknown-unknown/release/build/glam/*/out/libglam-*.rlib) \
//!   bench/src/bin/nlerp/wasm.rs -o /tmp/nlerp.wasm
//! cargo run --profile dev --manifest-path bench/Cargo.toml --bin nlerp -- /tmp/nlerp-cases.bin
//! node bench/js/nlerp.mjs /tmp/nlerp-cases.bin /tmp/nlerp.wasm /work/refs/three.js /work/refs/engine
//! Input: 9 floats per case (a, b, t); output: 4 floats per case. Every engine reads the same
//! input and stores four floats.

use integra_model::Quat;
mod previous_wasm;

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
fn previous(i: &[f32]) -> [f32; 4] {
    let q = previous_wasm::previous(quat(&i[..4]), quat(&i[4..8]), i[8]);
    [q.x, q.y, q.z, q.w]
}

#[inline(always)]
fn integra(i: &[f32]) -> [f32; 4] {
    let q = quat(&i[..4]).nlerp(quat(&i[4..8]), i[8]);
    [q.x, q.y, q.z, q.w]
}

#[inline(always)]
fn bevy(i: &[f32]) -> [f32; 4] {
    let a = glam::Quat::from_xyzw(i[0], i[1], i[2], i[3]);
    let b = glam::Quat::from_xyzw(i[4], i[5], i[6], i[7]);
    a.lerp(b, i[8]).to_array()
}

#[inline(always)]
fn repeat(count: usize, runs: usize, f: impl Fn(&[f32]) -> [f32; 4]) {
    assert!(count <= MAX);
    // SAFETY: fixed disjoint allocations; calls from JS are synchronous on a single thread.
    let input = unsafe { std::slice::from_raw_parts(input_pointer(), count * 9) };
    let output = unsafe { std::slice::from_raw_parts_mut(output_pointer(), count * 4) };
    for _ in 0..runs {
        for (i, out) in std::hint::black_box(input).chunks_exact(9).zip(output.chunks_exact_mut(4)) {
            out.copy_from_slice(&f(i));
        }
        std::hint::black_box(&*output);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn run(engine: u32, count: usize, runs: usize) {
    match engine {
        0 => repeat(count, runs, previous),
        1 => repeat(count, runs, integra),
        2 => repeat(count, runs, bevy),
        11 => repeat(count, runs, research::form::<11>),
        12 => repeat(count, runs, research::form::<12>),
        13 => repeat(count, runs, research::form::<13>),
        15 => repeat(count, runs, research::form::<15>),
        16 => repeat(count, runs, research::form::<16>),
        _ => panic!("unknown engine"),
    }
}

// Research, every form bit-identical to production (the harness checks every case). Production
// is the x86_64 kernel lane for lane in simd128, dividing before the guard (form 10, measured
// against these). 11: the guard before the division. 12: branchless, the rule as a biased signed
// compare on the lanes selecting the identity. 13: lanes loaded and stored as v128 straight from
// the slices. 15: the sign flips t before the product, b·(±t), which is ±(b·t) bit for bit.
// 16: the same kernel in scalar code (Quat::nlerp_portable, what WASM ran before simd128).
// (14, the sign as a signed compare with zero shifted to the sign bit, compiles to production's
// and-with-−0.0: LLVM folds it.)
mod research {
    use core::arch::wasm32::*;

    #[inline(always)]
    fn normalizable(square: u32) -> bool {
        const LOW: u32 = 0x2b8c_bcce;
        square.wrapping_sub(LOW) < f32::INFINITY.to_bits() - LOW
    }

    /// Pairwise sum, (x + z) + (y + w), in every lane.
    #[inline(always)]
    fn sum(v: v128) -> v128 {
        let s = f32x4_add(v, i32x4_shuffle::<2, 3, 0, 1>(v, v));
        f32x4_add(s, i32x4_shuffle::<1, 0, 3, 2>(s, s))
    }

    const IDENTITY: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

    #[inline(always)]
    fn lanes(v: v128) -> [f32; 4] {
        [f32x4_extract_lane::<0>(v), f32x4_extract_lane::<1>(v), f32x4_extract_lane::<2>(v), f32x4_extract_lane::<3>(v)]
    }

    #[inline(always)]
    pub fn form<const F: u32>(i: &[f32]) -> [f32; 4] {
        if F == 16 {
            return portable(i);
        }
        let (a, b) = if F == 13 {
            // SAFETY: i has 9 floats; wasm loads may be unaligned.
            unsafe { (v128_load(i.as_ptr().cast()), v128_load(i[4..].as_ptr().cast())) }
        } else {
            (f32x4(i[0], i[1], i[2], i[3]), f32x4(i[4], i[5], i[6], i[7]))
        };
        let t = f32x4_splat(i[8]);
        let near = f32x4_sub(a, f32x4_mul(a, t));
        let sign = v128_and(sum(f32x4_mul(a, b)), f32x4_splat(-0.0));
        let far = if F == 15 { f32x4_mul(b, v128_xor(t, sign)) } else { v128_xor(f32x4_mul(b, t), sign) };
        let q = f32x4_add(near, far);
        let square = sum(f32x4_mul(q, q));
        let bits = i32x4_extract_lane::<0>(square) as u32;
        match F {
            11 => {
                if !normalizable(bits) {
                    return IDENTITY;
                }
                lanes(f32x4_div(q, f32x4_sqrt(square)))
            }
            12 => {
                const LOW: u32 = 0x2b8c_bcce;
                let biased = i32x4_add(square, i32x4_splat(0x8000_0000u32.wrapping_sub(LOW) as i32));
                let valid = i32x4_gt(i32x4_splat(((0x7f80_0000 - LOW) ^ 0x8000_0000) as i32), biased);
                let out = f32x4_div(q, f32x4_sqrt(square));
                lanes(v128_bitselect(out, f32x4(0.0, 0.0, 0.0, 1.0), valid))
            }
            _ => {
                let out = lanes(f32x4_div(q, f32x4_sqrt(square)));
                if !normalizable(bits) {
                    core::hint::cold_path();
                    return IDENTITY;
                }
                out
            }
        }
    }

    #[inline(always)]
    fn portable(i: &[f32]) -> [f32; 4] {
        let ([ax, ay, az, aw], [bx, by, bz, bw], t) = ([i[0], i[1], i[2], i[3]], [i[4], i[5], i[6], i[7]], i[8]);
        let sign = ((ax * bx + az * bz) + (ay * by + aw * bw)).to_bits() & 0x8000_0000;
        let lerp = |a: f32, b: f32| (a - a * t) + f32::from_bits((b * t).to_bits() ^ sign);
        let [x, y, z, w] = [lerp(ax, bx), lerp(ay, by), lerp(az, bz), lerp(aw, bw)];
        let square = (x * x + z * z) + (y * y + w * w);
        if !normalizable(square.to_bits()) {
            return IDENTITY;
        }
        let l = square.sqrt();
        [x / l, y / l, z / l, w / l]
    }
}
