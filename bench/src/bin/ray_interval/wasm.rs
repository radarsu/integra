//! Dependency-free WASM arena for the production interval, frozen baselines and research candidates.
//! From the repo root:
//! rustc --edition 2024 --crate-type cdylib --target wasm32-unknown-unknown \
//!   -C opt-level=3 -C target-feature=+simd128 bench/src/bin/ray_interval/wasm.rs -o /tmp/ray-interval.wasm

// The frozen kernel implementation only needs these data fields. Keep its source unchanged;
// compiling the math in isolation avoids pulling renderer dependencies into this small arena.
extern crate self as integra_kernel;
pub mod math {
    pub struct Vec3 {
        pub x: f32,
        pub y: f32,
        pub z: f32,
    }
    pub struct Aabb {
        pub min: Vec3,
        pub max: Vec3,
    }
}
mod interval_previous;
#[cfg(target_feature = "simd128")]
mod interval_wasm_research;
mod packed_previous;
mod previous;
// Production's step sweep is not timed here.
#[allow(dead_code)]
#[path = "../../../../crates/math/src/ray.rs"]
mod production;

#[unsafe(no_mangle)]
pub extern "C" fn allocate(floats: usize) -> *mut f32 {
    vec![0.0; floats].leak().as_mut_ptr()
}

/// Run a complete batch, including ray setup, and write both interval ends and a hit flag.
///
/// # Safety
/// `input` and `output` must name non-overlapping allocations from `allocate` containing at
/// least `queries * 12` and `queries * 3` floats respectively.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn run(engine: u32, input: *const f32, output: *mut f32, queries: usize) -> u32 {
    // SAFETY: the JS arena allocates both buffers before filling or timing them.
    let input = unsafe { std::slice::from_raw_parts(input, queries * 12) };
    let output = unsafe { std::slice::from_raw_parts_mut(output, queries * 3) };
    match engine {
        0 => batch::<0>(input, output),
        1 => batch::<1>(input, output),
        2 => batch::<2>(input, output),
        #[cfg(target_feature = "simd128")]
        6 => batch::<6>(input, output),
        #[cfg(target_feature = "simd128")]
        7 => batch::<7>(input, output),
        #[cfg(target_feature = "simd128")]
        8 => batch::<8>(input, output),
        #[cfg(target_feature = "simd128")]
        9 => batch::<9>(input, output),
        #[cfg(target_feature = "simd128")]
        10 => batch::<10>(input, output),
        #[cfg(target_feature = "simd128")]
        11 => batch::<11>(input, output),
        #[cfg(target_feature = "simd128")]
        12 => batch::<12>(input, output),
        #[cfg(target_feature = "simd128")]
        13 => batch::<13>(input, output),
        14 => batch::<14>(input, output),
        _ => unreachable!(),
    }
}

/// Repeat whole batches inside WASM so single-query timings do not measure the JS boundary.
///
/// # Safety
/// The same allocation requirements as `run` apply for every repetition.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn repeat(engine: u32, input: *const f32, output: *mut f32, queries: usize, runs: usize) -> u32 {
    let mut hits = 0u32;
    for _ in 0..runs {
        // SAFETY: the caller supplies the same valid, disjoint buffers required by `run`.
        hits = hits.wrapping_add(unsafe { run(engine, input, output, queries) });
    }
    hits
}

fn batch<const ENGINE: u32>(input: &[f32], output: &mut [f32]) -> u32 {
    use math::{Aabb, Vec3};
    let mut hits = 0;
    for (i, out) in std::hint::black_box(input).chunks_exact(12).zip(output.chunks_exact_mut(3)) {
        let result = if ENGINE == 14 {
            interval_previous::intersect(
                [i[0], i[1], i[2]],
                [i[3], i[4], i[5]],
                [i[6], i[7], i[8]],
                [i[9], i[10], i[11]],
            )
        } else if ENGINE >= 6 {
            #[cfg(target_feature = "simd128")]
            {
                interval_wasm_research::engine::<ENGINE>(
                    [i[0], i[1], i[2]],
                    [i[3], i[4], i[5]],
                    [i[6], i[7], i[8]],
                    [i[9], i[10], i[11]],
                )
            }
            #[cfg(not(target_feature = "simd128"))]
            {
                unreachable!()
            }
        } else if ENGINE == 1 {
            production::intersect([i[0], i[1], i[2]], [i[3], i[4], i[5]], [i[6], i[7], i[8]], [i[9], i[10], i[11]])
        } else if ENGINE == 2 {
            packed_previous::intersect([i[0], i[1], i[2]], [i[3], i[4], i[5]], [i[6], i[7], i[8]], [i[9], i[10], i[11]])
        } else {
            previous::ray(
                &Aabb { min: Vec3 { x: i[0], y: i[1], z: i[2] }, max: Vec3 { x: i[3], y: i[4], z: i[5] } },
                Vec3 { x: i[6], y: i[7], z: i[8] },
                Vec3 { x: i[9], y: i[10], z: i[11] },
            )
        };
        let hit = result.is_some();
        let (near, far) = result.unwrap_or((0.0, 0.0));
        out.copy_from_slice(&[near, far, hit as u8 as f32]);
        hits += hit as u32;
    }
    hits
}
