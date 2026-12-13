//! Scaling a unit rotation, q^t = slerp(identity, q, t), natively: `Quat::scale` against the code it
//! replaced, today's rotation-vector round trip, Bevy 0.20.1's actual APIs (`Quat::IDENTITY.slerp`
//! and the short-way `from_scaled_axis(to_scaled_axis() * t)`), binary32 ports of three.js and
//! PlayCanvas `slerp` (their actual JavaScript is timed in `../js/quaternion_scale.mjs`), and the
//! candidates in `quaternion_scale/candidates.rs`. Every engine's outputs are checked against an
//! f64 power before anything is timed.
//!
//! Thread CPU time, 15 interleaved samples of at least 20 ms after calibration, medians ± MAD in
//! ns per rotation. `--verify` runs the proof corpus (oracle error, bits changed against
//! production, output digests to compare with the WASM arena). Environment: `SCALE_ENGINES`
//! (comma-separated names), `SCALE_DATASETS`, `SCALE_QUICK=1` (5 samples of 3 ms).
//! The standalone arena (release, the engine's shipping profile) is in the header of
//! `quaternion_scale/wasm.rs`.

#[path = "quaternion_scale/common.rs"]
mod common;

use std::time::Instant;

use bevy_math as comparison;
use common::{COUNTS, DATASETS, ENGINES, MAX, Runner, TOLERANCE};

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
    assert_eq!(unsafe { clock_gettime(3, &mut time) }, 0);
    Some(time.seconds as u64 * 1_000_000_000 + time.nanos as u64)
}

#[cfg(not(all(target_os = "linux", target_pointer_width = "64")))]
fn thread_cpu_ns() -> Option<u64> {
    None
}

fn main() {
    let selection = std::env::var("SCALE_ENGINES").ok();
    let selected = |name: &str| {
        selection.as_ref().map_or(
            matches!(
                name,
                "previous" | "production" | "proposal_unit" | "bevy" | "bevy_scaled" | "three_port" | "playcanvas_port"
            ),
            |s| s.split(',').any(|item| item == name),
        )
    };
    let engines = ENGINES.iter().copied().enumerate().filter(|(_, name)| selected(name)).collect::<Vec<_>>();
    if let Ok(probe) = std::env::var("SCALE_PROBE") {
        // One input, "x,y,z,w,t": each selected engine's output beside the oracle.
        let s: Vec<f32> = probe.split(',').map(|v| v.parse().unwrap()).collect();
        let s = [s[0], s[1], s[2], s[3], s[4]];
        println!("oracle {:?}", common::oracle(s));
        for (id, name) in engines {
            let mut out = [[0.0; 4]];
            common::runner(id)(&[s], &mut out, 1);
            println!("{name} {:?} error {:.3e}", out[0], common::error(&[s], &out));
        }
        return;
    }
    if std::env::args().any(|arg| arg == "--verify") {
        for (id, name) in engines {
            let (error, changed, worst, regions, norm) = common::verify(id);
            println!(
                "{name}: max error {error:.3e} at {worst:?} (small, large, extrapolated: {:?}), max |q·q - 1| {norm:.3e}, outputs differing from production {changed}, digest {:016x}",
                regions.map(|e| format!("{e:.3e}")),
                common::digest(id)
            );
        }
        return;
    }
    let quick = std::env::var_os("SCALE_QUICK").is_some();
    let (samples, target_ns) = if quick { (5, 3e6) } else { (15, 20e6) };
    let mut input = vec![[0.0; 5]; MAX];
    let mut output = vec![[0.0; 4]; MAX];
    println!("dataset,count,engine,ns_per_rotation,mad,error");
    for (dataset, name) in DATASETS.into_iter().enumerate() {
        if std::env::var("SCALE_DATASETS").is_ok_and(|value| !value.split(',').any(|selected| selected == name)) {
            continue;
        }
        common::fixture(dataset, &mut input);
        for count in COUNTS {
            let input = &input[..count];
            let output = &mut output[..count];
            // Check every engine before timing; an engine outside production's tolerance is
            // still timed, and its error is printed beside it (`FAIL`).
            let measurements = engines
                .iter()
                .map(|&(id, engine)| {
                    let run = common::runner(id);
                    run(input, output, 1);
                    let error = common::error(input, output);
                    if id == 0 {
                        assert!(error < TOLERANCE, "{name}/{count}/{engine}: {error}");
                    }
                    (engine, run, error)
                })
                .collect::<Vec<_>>();
            let mut time = |run: Runner, n| {
                let start = Instant::now();
                let cpu = thread_cpu_ns();
                run(input, output, n);
                cpu.map_or_else(|| start.elapsed().as_nanos() as f64, |t| (thread_cpu_ns().unwrap() - t) as f64)
            };
            let runs = measurements
                .iter()
                .map(|&(_, run, _)| {
                    let mut n = (MAX / count).max(32);
                    while time(run, n) < target_ns {
                        n *= 2;
                    }
                    n
                })
                .collect::<Vec<_>>();
            let mut times = vec![vec![0.0; samples]; measurements.len()];
            for s in 0..samples {
                for k in 0..measurements.len() {
                    let i = (s + k) % measurements.len();
                    times[i][s] = time(measurements[i].1, runs[i]) / (runs[i] * count) as f64;
                }
            }
            for ((engine, _, error), mut times) in measurements.into_iter().zip(times) {
                let ns = median(&mut times);
                times.iter_mut().for_each(|t| *t = (*t - ns).abs());
                let mad = median(&mut times);
                let flag = if error < TOLERANCE { "" } else { " FAIL" };
                println!("{name},{count},{engine},{ns:.3},{mad:.3},{error:.3e}{flag}");
            }
        }
    }
}
