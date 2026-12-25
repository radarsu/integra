//! Sphere/frustum boolean queries, including preparation once per timed batch.
//! Run: cargo run --release --manifest-path bench/Cargo.toml --bin frustum_sphere
//! The production module is included directly, as is its frozen predecessor
//! (`frustum_sphere/before.rs`); the WebAssembly side, against three.js and PlayCanvas
//! themselves, is `frustum_sphere/wasm.rs` with `bench/js/frustum_sphere.mjs`.
//! Bevy's kernel uses its real Vec4 dot product; the JS engines here are f32 Rust ports,
//! comparing algorithms, not language runtimes. PlayCanvas's extra containment count is dead for
//! a boolean caller. Ordinary inputs agree; the engines intentionally differ on tangency and NaNs.
//! Papers: Boulos/Wald/Shirley (2006), section 4, four independent bounding-plane tests in SIMD:
//! https://graphics.stanford.edu/~boulos/papers/ia.pdf
//! Sykora/Jelinek (2002), plane coherence, masking and hierarchy:
//! https://old.cescg.org/CESCG-2002/DSykoraJJelinek/
//! Research alternatives measure branchless plane SIMD and four-object SIMD (including AoS
//! transposition), to avoid assuming that fewer scalar operations or branches means less time,
//! and `integra_scalar`: integra's exact test plane by plane with the engines' early exit.
//! `integra_batch` is production: `Frustum::intersects_spheres4`, what `ViewCull` runs for each view
//! (`crates/render/src/visibility.rs`); `before_batch` the frozen kernel (`frustum_sphere/before.rs`)
//! under the dispatch it shipped with (packets from four spheres, the tail sphere by sphere).
//! A row's count is a list size: each timed call culls max(count, 4096) spheres as lists of
//! `count` (many small lists in a frame), so small lists see varied spheres and branches as a
//! frame does, not one sphere predicted perfectly. `per_batch`: every list prepares its own
//! planes; `prepared`: once per view, as `MeshView::new` builds `Frustum` (production).

#[path = "frustum_sphere/before.rs"]
#[allow(dead_code)]
mod before;
#[path = "frustum_sphere/common.rs"]
mod common;
#[path = "../../../crates/render/src/frustum.rs"]
mod frustum;

use common::{Planes, Prepared, Sphere, COUNTS, DISTRIBUTIONS, ENGINES, KERNELS, PLANES, PREPARED};
use std::time::Instant;

// CPU time excludes descheduling on this shared machine. Elsewhere use elapsed wall time.
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
fn thread_ns() -> Option<u64> {
    #[repr(C)]
    struct Timespec {
        seconds: i64,
        nanos: i64,
    }
    unsafe extern "C" {
        fn clock_gettime(clock: i32, time: *mut Timespec) -> i32;
    }
    let mut time = Timespec { seconds: 0, nanos: 0 };
    // SAFETY: 64-bit Linux timespec ABI, writable output; CLOCK_THREAD_CPUTIME_ID = 3.
    assert_eq!(unsafe { clock_gettime(3, &mut time) }, 0);
    Some(time.seconds as u64 * 1_000_000_000 + time.nanos as u64)
}
#[cfg(not(all(target_os = "linux", target_pointer_width = "64")))]
fn thread_ns() -> Option<u64> {
    None
}

fn sample(mode: usize, engine: usize, planes: &Planes, p: &Prepared, input: &[Sphere], out: &mut [u8], window: usize, runs: usize) -> f64 {
    let start = Instant::now();
    let cpu = thread_ns();
    if mode == 0 {
        for _ in 0..runs {
            KERNELS[engine](planes, input, out, window);
        }
    } else {
        for _ in 0..runs {
            PREPARED[engine](p, input, out, window);
        }
    }
    let ns = cpu.map_or_else(|| start.elapsed().as_nanos() as u64, |t| thread_ns().unwrap() - t);
    ns as f64 / runs as f64 / input.len() as f64
}

fn median(values: &mut [f64]) -> f64 {
    values.sort_unstable_by(f64::total_cmp);
    values[values.len() / 2]
}

fn main() {
    let planes = PLANES;
    let p = Prepared::new(&planes);
    assert_eq!(frustum::Frustum::new(planes).planes(), planes);
    eprintln!(
        "clock: {}; output writes included; per_batch: each engine prepares its planes inside the timer, prepared: outside; 21 samples",
        if thread_ns().is_some() { "thread CPU" } else { "wall" }
    );
    println!("mode,distribution,count,visible,engine,median_ns_per_sphere,mad_ns_per_sphere");
    for (mode, label) in ["per_batch", "prepared"].into_iter().enumerate() {
    for (kind, name) in DISTRIBUTIONS.into_iter().enumerate() {
        let fixture = common::fixture(common::MAX, kind);
        let expected: Vec<u8> = fixture.iter().map(|&s| common::previous(&planes, s) as u8).collect();
        for n in COUNTS {
            let span = n.max(common::SPAN);
            let input = &fixture[..span];
            let mut out = vec![0; span];
            let mut runs = [1; ENGINES.len()];
            for (engine, runs) in runs.iter_mut().enumerate() {
                out.fill(2);
                if mode == 0 { KERNELS[engine](&planes, input, &mut out, n) } else { PREPARED[engine](&p, input, &mut out, n) }
                assert_eq!(out, expected[..span], "{label}/{name}/{n}/{}", ENGINES[engine]);
                // Calibration warms every loop; target >= 3ms, then 21 rotating samples.
                while sample(mode, engine, &planes, &p, input, &mut out, n, *runs) * span as f64 * (*runs as f64) < 3_000_000.0 {
                    *runs *= 2;
                }
            }
            let mut samples: [Vec<f64>; ENGINES.len()] = std::array::from_fn(|_| Vec::new());
            for round in 0..21 {
                for offset in 0..ENGINES.len() {
                    let engine = (round + offset) % ENGINES.len();
                    samples[engine].push(sample(mode, engine, &planes, &p, input, &mut out, n, runs[engine]));
                }
            }
            let visible: usize = expected[..span].iter().map(|&n| n as usize).sum();
            for engine in 0..ENGINES.len() {
                let m = median(&mut samples[engine]);
                for s in &mut samples[engine] {
                    *s = (*s - m).abs();
                }
                let mad = median(&mut samples[engine]);
                println!("{label},{name},{n},{visible},{},{m:.4},{mad:.4}", ENGINES[engine]);
            }
        }
    }
    }
}
