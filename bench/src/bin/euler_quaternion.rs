//! Euler angles → quaternion (Rz·Ry·Rx: rotations about the fixed X, then Y, then Z axes),
//! natively: `Quat::from_euler` against the code it replaced, the composition WASM production
//! runs, the direct formula native production runs, Bevy 0.20.1's actual
//! `Quat::from_euler(EulerRot::ZYX, z, y, x)`, binary32 ports of three.js `setFromEuler` ('ZYX')
//! and PlayCanvas `setFromEulerAngles` (their actual JavaScript is timed in
//! `../js/euler_quaternion.mjs`), and the candidates in `euler_quaternion/candidates.rs`: among them
//! `creek` (production before sub-napkin-dfwf, a call of its own) and `three_portable` (the three.js
//! port on glibc's `sincosf` ported to portable Rust: the three.js algorithm at integra's native = WASM
//! contract). Every engine's outputs are checked against an f64 product of the axis quaternions
//! before timing. The ports and Bevy call glibc's `sincosf`, which glibc picks at run time: its FMA
//! build on CPUs with FMA and AVX2, else its SSE2 build (`GLIBC_TUNABLES=glibc.cpu.hwcaps=-AVX2,-FMA`
//! forces the latter).
//!
//! Thread CPU time, 15 interleaved samples of at least 20 ms after calibration, medians ± MAD in
//! ns per rotation. `--verify` runs the proof corpus (oracle error, bits changed against
//! production, output digests to compare with the WASM arena); `--exhaustive` compares the half-angle
//! pair with the platform `sin_cos` below 2^29, `--exhaustive-glibc` the glibc port with it (and with
//! production) below 240 rad. Environment: `EULER_ENGINES`
//! (comma-separated names), `EULER_DATASETS`, `EULER_QUICK=1` (5 samples of 3 ms),
//! `EULER_PROBE=x,y,z` (one input, every selected engine beside the oracle), `EULER_COUNTERS=1` (a
//! `counters,…` line per engine and row after its timing: user-space instructions, cycles and branch
//! misses per rotation, the minimum of 7 calibrated passes; needs a PMU, see `counters.rs`).
//! The standalone arena (release, the engine's shipping profile) is in the header of
//! `euler_quaternion/wasm.rs`.

#[path = "euler_quaternion/common.rs"]
mod common;
#[path = "euler_quaternion/counters.rs"]
mod counters;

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
    let selection = std::env::var("EULER_ENGINES").ok();
    let selected = |name: &str| {
        selection.as_ref().map_or(
            matches!(name, "previous" | "production" | "paired" | "vector" | "bevy" | "three_port" | "playcanvas_port"),
            |s| s.split(',').any(|item| item == name),
        )
    };
    let engines = ENGINES.iter().copied().enumerate().filter(|(_, name)| selected(name)).collect::<Vec<_>>();
    if let Ok(probe) = std::env::var("EULER_PROBE") {
        let s: Vec<f32> = probe.split(',').map(|v| v.parse().unwrap()).collect();
        let s = [s[0], s[1], s[2]];
        println!("oracle {:?}", common::oracle(s));
        for (id, name) in engines {
            let mut out = [[0.0; 4]];
            common::runner(id)(&[s], &mut out, 1);
            println!("{name} {:?} error {:.3e}", out[0], common::error(&[s], &out));
        }
        return;
    }
    if std::env::args().any(|arg| arg == "--exhaustive") {
        // Every binary32 angle below 2^29 in magnitude, both signs: the half-angle pair of
        // `Quat::from_axis_angle` (`half_angle_sin_cos`, what `paired` uses) against the platform's
        // `sin_cos` (what native production uses), bit for bit.
        let mut differing = 0u64;
        let mut first = None;
        for bits in 0..536_870_912.0f32.to_bits() {
            for angle in [f32::from_bits(bits), -f32::from_bits(bits)] {
                let q = integra_model::Quat::from_axis_angle(integra_model::V3::X, angle);
                let (s, c) = (angle * 0.5).sin_cos();
                if q.x.to_bits() != s.to_bits() || q.w.to_bits() != c.to_bits() {
                    differing += 1;
                    first.get_or_insert(angle);
                    // Which pair is nearer the f64 values.
                    let (es, ec) = (f64::from(angle) * 0.5).sin_cos();
                    let off = |a: f32, b: f64| (f64::from(a) - b).abs();
                    println!(
                        "{angle:e}: half-angle ({:e}, {:e}) off ({:.3e}, {:.3e}); platform ({s:e}, {c:e}) off ({:.3e}, {:.3e})",
                        q.x,
                        q.w,
                        off(q.x, es),
                        off(q.w, ec),
                        off(s, es),
                        off(c, ec)
                    );
                }
            }
        }
        println!("half-angle pairs differing from the platform sin_cos below 2^29: {differing} (first {first:?})");
        return;
    }
    if std::env::args().any(|arg| arg == "--exhaustive-glibc") {
        // Every binary32 angle below 240 (half-angles below 120, glibc's fast reduction), both
        // signs: the portable port of glibc's `sincosf` (`three_portable`'s pair) against the
        // platform's `sin_cos` (glibc natively), and against production's half-angle pair.
        let (mut platform, mut production) = (0u64, 0u64);
        let mut shown = 0;
        for bits in 0..240.0f32.to_bits() {
            for angle in [f32::from_bits(bits), -f32::from_bits(bits)] {
                let (s, c) = common::candidates::glibc::half(angle);
                let (ps, pc) = (angle * 0.5).sin_cos();
                let q = integra_model::Quat::from_axis_angle(integra_model::V3::X, angle);
                platform += u64::from(s.to_bits() != ps.to_bits() || c.to_bits() != pc.to_bits());
                production += u64::from(s.to_bits() != q.x.to_bits() || c.to_bits() != q.w.to_bits());
                if (s.to_bits() != ps.to_bits() || c.to_bits() != pc.to_bits()) && shown < 4 {
                    shown += 1;
                    println!(
                        "{angle:e}: port ({s:e}, {c:e}), platform ({ps:e}, {pc:e}), production ({:e}, {:e})",
                        q.x, q.w
                    );
                }
            }
        }
        println!(
            "glibc port below 240 rad: {platform} pairs differ from the platform sin_cos, {production} from production"
        );
        return;
    }
    if std::env::args().any(|arg| arg == "--verify") {
        for (id, name) in engines {
            let (error, changed, worst) = common::verify(id);
            println!(
                "{name}: max error {error:.3e} at {worst:?}, outputs differing from production {changed}, digest {:016x}, below 2^29 {:016x}",
                common::digest(id, false),
                common::digest(id, true)
            );
        }
        return;
    }
    let counters = std::env::var_os("EULER_COUNTERS").map(|spec| counters::Counters::open(&spec));
    let quick = std::env::var_os("EULER_QUICK").is_some();
    let (samples, target_ns) = if quick { (5, 3e6) } else { (15, 20e6) };
    let mut input = vec![[0.0; 3]; MAX];
    let mut output = vec![[0.0; 4]; MAX];
    println!("dataset,count,engine,ns_per_rotation,mad,error");
    for (dataset, name) in DATASETS.into_iter().enumerate() {
        if std::env::var("EULER_DATASETS").is_ok_and(|value| !value.split(',').any(|selected| selected == name)) {
            continue;
        }
        common::fixture(dataset, &mut input);
        for count in COUNTS {
            let input = &input[..count];
            let output = &mut output[..count];
            // Check every engine before timing; one outside the tolerance is still timed, and its
            // error is printed beside it (`FAIL`).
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
            for ((engine, run, error), (mut times, &runs)) in measurements.into_iter().zip(times.into_iter().zip(&runs))
            {
                let ns = median(&mut times);
                times.iter_mut().for_each(|t| *t = (*t - ns).abs());
                let mad = median(&mut times);
                let flag = if error < TOLERANCE { "" } else { " FAIL" };
                println!("{name},{count},{engine},{ns:.3},{mad:.3},{error:.3e}{flag}");
                if let Some(counters) = &counters {
                    let [instructions, cycles, misses] =
                        counters.per_element(7, runs * count, || run(input, output, runs));
                    println!("counters,{name},{count},{engine},{instructions:.2},{cycles:.2},{misses:.3}");
                }
            }
        }
    }
}
