//! Quaternion to shortest rotation vector, in native code.
#[path = "quaternion_log/common.rs"]
mod common;

use std::time::Instant;

use bevy_math as comparison;
use common::{DATASETS, ENGINES, MAX, Runner};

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
    let selection = std::env::var("QUAT_LOG_ENGINES").ok();
    let selected = |name: &str| {
        selection
            .as_ref()
            .map_or(matches!(name, "production" | "previous" | "previous_call" | "bevy" | "bevy_checked"), |s| {
                s.split(',').any(|item| item == name)
            })
    };
    let engines = ENGINES.iter().copied().enumerate().filter(|(_, name)| selected(name)).collect::<Vec<_>>();
    if std::env::args().any(|arg| arg == "--verify") {
        for (id, name) in engines {
            if !matches!(id, common::BEVY | 12) {
                println!("{name}, max absolute error: {:.9e}", common::verify(id));
            }
        }
        return;
    }
    let quick = std::env::var_os("QUAT_LOG_QUICK").is_some();
    let (samples, target_ns) = if quick { (5, 3e6) } else { (15, 20e6) };
    let mut input = vec![[0.0; 4]; MAX];
    let mut output = vec![[0.0; 3]; MAX];
    println!("dataset,count,engine,ns_per_rotation,mad,error");
    for (dataset, name) in DATASETS.into_iter().enumerate() {
        common::fixture(dataset, &mut input);
        if std::env::var("QUAT_LOG_DATASET").is_ok_and(|value| !value.split(',').any(|selected| selected == name)) {
            continue;
        }
        for count in [1, 32, MAX] {
            let input = &input[..count];
            let output = &mut output[..count];
            let measurements = engines
                .iter()
                .filter_map(|&(id, engine)| {
                    if id == common::BEVY && !common::raw_comparable(input) {
                        return None;
                    }
                    let run = common::runner(id);
                    run(input, output, 1);
                    let error = common::error(input, output);
                    assert!(error < common::TOLERANCE, "{name}/{count}/{engine}: {error}");
                    Some((engine, run, error))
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
                    let mut n = 32;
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
                println!("{name},{count},{engine},{ns:.3},{mad:.3},{error:.6e}");
            }
        }
    }
}
