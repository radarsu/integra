//! Hamilton product of two quaternions (rotation composition), against Bevy 0.20.1's actual
//! `Quat * Quat` (glam 0.33.12 `mul_quat`, rtm's SSE2 schedule). three.js and PlayCanvas are f32
//! Rust ports of `multiplyQuaternions` and `mul2`, comparing algorithms; their actual APIs run in
//! the WASM/V8 arena (bench/js/quaternion_multiply.mjs). Every engine gets the same
//! preallocated inputs and outputs and is checked against an f64 oracle before timing; timed
//! loops have no allocation, dispatch or per-element black_box.
//! Includes the eight-multiplication Hadamard algorithm from Cariow et al. (2024),
//! doi:10.3390/app14188123, equations 9–13.
//!
//! `--verify` prints production's output digest (compare with the WASM arena's) and its largest
//! error relative to |a||b|. `QMUL_ENGINES` selects engines, `QMUL_QUICK=1` screens.
//! `vs_production` is the median, over interleaved rounds, of each engine's time over
//! production's in the same round (`ratio_mad` its MAD): above 1, production is faster.
//! Build commands: bench/optimizations/quaternions.md, *Quaternion product*.

#[path = "quaternion_multiply/common.rs"]
mod common;

use bevy_math as comparison;
use common::{DATASETS, ENGINES, MAX};
use std::time::Instant;

fn median(values: &mut [f64]) -> f64 {
    values.sort_unstable_by(f64::total_cmp);
    values[values.len() / 2]
}

#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
fn thread_cpu_ns() -> Option<u64> {
    #[repr(C)]
    struct Timespec {
        seconds: i64,
        nanos: i64,
    }
    unsafe extern "C" {
        fn clock_gettime(clock: i32, time: *mut Timespec) -> i32;
    }
    let mut time = Timespec { seconds: 0, nanos: 0 };
    // SAFETY: 3 is CLOCK_THREAD_CPUTIME_ID. Timespec matches the 64-bit Linux ABI.
    assert_eq!(unsafe { clock_gettime(3, &mut time) }, 0, "thread CPU clock");
    Some(time.seconds as u64 * 1_000_000_000 + time.nanos as u64)
}

#[cfg(not(all(target_os = "linux", target_pointer_width = "64")))]
fn thread_cpu_ns() -> Option<u64> {
    None
}

fn main() {
    if std::env::args().any(|arg| arg == "--verify") {
        let (digest, worst) = common::verify();
        println!("output digest {digest:016x}");
        println!("largest component error / (|a||b|): {worst:.6e} (bound {:.6e})", common::PRODUCTION_BOUND);
        assert!(worst <= common::PRODUCTION_BOUND);
        return;
    }
    let selected = std::env::var("QMUL_ENGINES").ok();
    let selected = selected.as_deref().map(|s| s.split(',').collect::<Vec<_>>());
    let defaults = ["production", "previous", "bevy", "three_port", "playcanvas_port"];
    let quick = std::env::var_os("QMUL_QUICK").is_some();
    let (samples, target_ns) = if quick { (5, 3e6) } else { (31, 20e6) };
    let engines = ENGINES
        .iter()
        .enumerate()
        .filter(|(_, name)| selected.as_ref().map_or(defaults.contains(name), |s| s.contains(name)))
        .map(|(id, &name)| (name, common::runner(id)))
        .collect::<Vec<_>>();
    assert!(!engines.is_empty());
    let mut input = vec![[0.0; 8]; MAX];
    let mut output = vec![[0.0; 4]; MAX];
    println!("dataset,count,engine,ns_per_product,mad,error,vs_production,ratio_mad");
    for (dataset, name) in DATASETS.into_iter().enumerate() {
        common::fixture(dataset, &mut input);
        for count in [1, 32, MAX] {
            let input = &input[..count];
            let output = &mut output[..count];
            let errors = engines
                .iter()
                .map(|&(engine, run)| {
                    run(input, output, 1);
                    let error = common::error(input, output);
                    assert!(error <= common::TOLERANCE, "{engine} {name}/{count}: {error}");
                    if engine == "production" {
                        assert!(error <= common::PRODUCTION_BOUND, "{name}/{count}: {error}");
                    }
                    error
                })
                .collect::<Vec<_>>();
            let mut time = |run: common::Runner, n| {
                let start = Instant::now();
                let cpu = thread_cpu_ns();
                run(input, output, n);
                cpu.map_or_else(|| start.elapsed().as_nanos() as f64, |t| (thread_cpu_ns().unwrap() - t) as f64)
            };
            let runs = engines
                .iter()
                .map(|&(_, run)| {
                    let mut n = 32;
                    while time(run, n) < target_ns {
                        n *= 2;
                    }
                    n
                })
                .collect::<Vec<_>>();
            let mut times = vec![vec![0.0; samples]; engines.len()];
            for s in 0..samples {
                for k in 0..engines.len() {
                    let i = (s + k) % engines.len();
                    times[i][s] = time(engines[i].1, runs[i]) / (runs[i] * count) as f64;
                }
            }
            // Each engine's time over production's in the same interleaved round: drift in clock
            // or load between rounds cancels, where it widens the per-engine MADs.
            let reference = engines.iter().position(|&(engine, _)| engine == "production");
            let spread = |values: &mut Vec<f64>| {
                let m = median(values);
                values.iter_mut().for_each(|t| *t = (*t - m).abs());
                (m, median(values))
            };
            let ratios = (0..engines.len())
                .map(|i| reference.map(|p| spread(&mut (0..samples).map(|s| times[i][s] / times[p][s]).collect())))
                .collect::<Vec<_>>();
            for ((((engine, _), mut times), error), ratio) in engines.iter().zip(times).zip(errors).zip(ratios) {
                let (ms, mad) = spread(&mut times);
                let (ratio, ratio_mad) = ratio.unwrap_or((f64::NAN, f64::NAN));
                println!("{name},{count},{engine},{ms:.3},{mad:.3},{error:.3e},{ratio:.4},{ratio_mad:.4}");
            }
        }
    }
}
