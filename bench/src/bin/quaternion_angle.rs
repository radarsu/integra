//! Shortest rotation angle, in radians: 2 acos(min(|w|, 1)), against Bevy 0.20.1's actual
//! `Quat::IDENTITY.angle_between(q)` (glam 0.33.12: DirectXMath's degree-7 `XMScalarAcos`
//! estimate). three.js and PlayCanvas are f32 Rust ports of `angleTo` and `getAxisAngle`,
//! comparing algorithms; their actual APIs run in the WASM/V8 arena
//! (bench/js/quaternion_angle.mjs). Every engine gets the same preallocated inputs and outputs
//! and is checked against an f64 oracle before timing; timed loops have no allocation,
//! dispatch or per-element black_box.
//!
//! `--verify` checks production against the f64 contract on every binary32 w in [0, 1] and
//! prints the output digest over every third one (compare with the WASM arena's).
//! `QANGLE_ENGINES` selects engines, `QANGLE_QUICK=1` screens.
//! Build commands: bench/optimizations/quaternions.md, *Quaternion angle*.

#[path = "quaternion_angle/common.rs"]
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
        let (_, worst, ulps) = common::verify(1, true);
        println!("every binary32 w in [0, 1]: largest error {worst:.6e} rad, {ulps} ulp");
        assert!(worst < 1.3e-7 && ulps <= 1);
        let (digest, _, _) = common::verify(3, false);
        println!("output digest {digest:016x}");
        return;
    }
    let selected = std::env::var("QANGLE_ENGINES").ok();
    let selected = selected.as_deref().map(|s| s.split(',').collect::<Vec<_>>());
    let defaults = ["production", "previous", "bevy", "three_port", "playcanvas_port"];
    let quick = std::env::var_os("QANGLE_QUICK").is_some();
    let (samples, target_ns) = if quick { (5, 3e6) } else { (15, 20e6) };
    let engines = ENGINES
        .iter()
        .enumerate()
        .filter(|(_, name)| selected.as_ref().map_or(defaults.contains(name), |s| s.contains(name)))
        .map(|(id, &name)| (id, name, common::runner(id)))
        .collect::<Vec<_>>();
    assert!(!engines.is_empty());
    let mut input = vec![[0.0; 4]; MAX];
    let mut output = vec![0.0; MAX];
    println!("dataset,count,engine,ns_per_angle,mad,error,geometric_error");
    for (dataset, name) in DATASETS.into_iter().enumerate() {
        common::fixture(dataset, &mut input);
        for count in [1, 32, MAX] {
            let input = &input[..count];
            let output = &mut output[..count];
            let errors = engines
                .iter()
                .map(|&(id, engine, run)| {
                    run(input, output, 1);
                    let error = common::error(id, input, output);
                    assert!(error < common::tolerance(id), "{engine} {name}/{count}: {error}");
                    if id == 0 {
                        assert!(error < 1.3e-7 && common::ulps(input, output) <= 1, "{name}/{count}: {error}");
                    }
                    (error, common::geometric_error(input, output))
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
                .map(|&(_, _, run)| {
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
                    times[i][s] = time(engines[i].2, runs[i]) / (runs[i] * count) as f64;
                }
            }
            for (((_, engine, _), mut times), (error, geometric)) in engines.iter().zip(times).zip(errors) {
                let ms = median(&mut times);
                times.iter_mut().for_each(|t| *t = (*t - ms).abs());
                let mad = median(&mut times);
                println!("{name},{count},{engine},{ms:.3},{mad:.3},{error:.3e},{geometric:.3e}");
            }
        }
    }
}
