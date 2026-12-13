//! Rotation constructors, compared with Bevy's actual quaternion APIs.

#[path = "rotation_vector/common.rs"]
mod common;
#[path = "rotation_vector/research.rs"]
mod research;

use bevy_math::{Quat, Vec3};
use common::{COUNTS, DATASETS, MAX, Op, Runner, run};
use std::time::Instant;

fn bevy(op: Op) -> impl IntoIterator<Item = (&'static str, Runner)> {
    fn unpack(q: Quat) -> integra_model::Quat {
        let [x, y, z, w] = q.to_array();
        integra_model::Quat { x, y, z, w }
    }
    let default: Runner = match op {
        Op::Axis => |i, o, n| run(i, o, n, |v, a| unpack(Quat::from_axis_angle(Vec3::from_array(v.to_array()), a))),
        Op::Scaled => |i, o, n| run(i, o, n, |v, _| unpack(Quat::from_scaled_axis(Vec3::from_array(v.to_array())))),
    };
    let checked: Runner = |i, o, n| {
        run(i, o, n, |v, _| {
            if v.length() < 1e-7 {
                research::construct(v, (0.5, 1.0))
            } else {
                unpack(Quat::from_scaled_axis(Vec3::from_array(v.to_array())))
            }
        })
    };
    [("bevy", default)].into_iter().chain(matches!(op, Op::Scaled).then_some(("bevy_checked", checked)))
}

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
    if std::env::args().any(|arg| arg == "--exhaustive") {
        // Every binary32 angle below 2^29 in magnitude, both signs: production against
        // plane-abwz's kernel below 2^19 and the platform's sincosf (glibc here) above.
        let below = research::exhaustive_angle("production", research::production_pair);
        let above = research::exhaustive("production vs sincosf from 2^19", 536_870_912.0f32.to_bits(), research::production_pair, |a| {
            if a.abs() >= 524_288.0 { (a * 0.5).sin_cos() } else { research::production_pair(a) }
        });
        assert_eq!(below + above, 0);
        research::exhaustive("table23_estrin", 536_870_912.0f32.to_bits(), research::angle_table23_estrin, research::production_pair);
        research::accuracy("production", 1.0 / 2048.0, 536_870_912.0, research::production_pair);
        return;
    }
    if std::env::args().any(|arg| arg == "--verify") {
        println!("output digest {:016x}", common::digest());
        let stats = common::verify();
        println!("verified axis angles, scaled axes: {stats:?}");
        return;
    }
    let selected = std::env::var("ROTATION_VECTOR_ENGINES").ok();
    let selected = selected.as_deref().map(|s| s.split(',').collect::<Vec<_>>());
    let quick = std::env::var_os("ROTATION_VECTOR_QUICK").is_some();
    let (samples, target_ns) = if quick { (5, 3e6) } else { (15, 20e6) };
    let mut input = vec![[0.0; 4]; MAX];
    let mut output = input.clone();
    println!("operation,dataset,count,engine,ns_per_rotation,mad,error");
    for op in Op::ALL {
        let engines = common::names(op)
            .iter()
            .enumerate()
            .map(|(i, &name)| (name, common::runner(op, i)))
            .chain(bevy(op))
            .filter(|(name, _)| {
                selected.as_ref().map_or(
                    matches!(*name, "production" | "previous" | "previous_call" | "bevy" | "bevy_checked"),
                    |s| s.contains(name),
                )
            })
            .collect::<Vec<_>>();
        assert!(!engines.is_empty());
        for (dataset, name) in DATASETS.into_iter().enumerate() {
            common::fixture(op, dataset, &mut input);
            for count in COUNTS {
                let input = &input[..count];
                let output = &mut output[..count];
                let errors = engines
                    .iter()
                    .map(|&(engine, run)| {
                        run(input, output, 1);
                        let error = common::error(op, input, output);
                        assert!(error < common::tolerance(op), "{engine} {}/{name}/{count}: {error}", op.name());
                        error
                    })
                    .collect::<Vec<_>>();
                let mut time = |run: Runner, n| {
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
                for (((engine, _), mut times), error) in engines.iter().zip(times).zip(errors) {
                    let ms = median(&mut times);
                    times.iter_mut().for_each(|t| *t = (*t - ms).abs());
                    let mad = median(&mut times);
                    println!("{},{name},{count},{engine},{ms:.3},{mad:.3},{error:.6e}", op.name());
                }
            }
        }
    }
}
