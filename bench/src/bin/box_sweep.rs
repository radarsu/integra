//! Moving AABB against moving AABB on identical inputs, including growth and relative motion.
#[path = "box_sweep/common.rs"]
mod common;

use common::{DATASETS, ENGINES, MAX, Query, Runner};
use std::hint::black_box;
use std::time::Instant;

#[inline(always)]
fn bevy(q: &Query) -> Option<f32> {
    use bevy_math::{Dir3A, Vec3A};
    use bevy_shape::{Aabb3d, RayCast3d};

    let (bounds, dir) = q.ray();
    let dir = Vec3A::from_array(dir.into_array());
    let (direction, length) = Dir3A::new_and_length(dir).ok()?;
    let box_ =
        Aabb3d { min: Vec3A::from_array(bounds.min.into_array()), max: Vec3A::from_array(bounds.max.into_array()) };
    let ray = RayCast3d::new(Vec3A::from_array(q.from.into_array()), direction, length);
    ray.aabb_intersection_at(&box_).map(|distance| distance / length)
}

#[inline(never)]
fn bevy_run(input: &[Query], output: &mut [f32], repeats: usize) {
    for _ in 0..repeats {
        for (q, out) in black_box(input).iter().zip(output.iter_mut()) {
            *out = bevy(q).unwrap_or(-1.0);
        }
        black_box(&mut *output);
    }
}

fn median(values: &mut [f64]) -> f64 {
    values.sort_unstable_by(f64::total_cmp);
    values[values.len() / 2]
}

#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
fn clock() -> Option<u64> {
    #[repr(C)]
    struct Timespec {
        seconds: i64,
        nanos: i64,
    }
    unsafe extern "C" {
        fn clock_gettime(id: i32, out: *mut Timespec) -> i32;
    }
    let mut out = Timespec { seconds: 0, nanos: 0 };
    // SAFETY: CLOCK_THREAD_CPUTIME_ID is 3 and Timespec matches the 64-bit Linux ABI.
    assert_eq!(unsafe { clock_gettime(3, &mut out) }, 0);
    Some(out.seconds as u64 * 1_000_000_000 + out.nanos as u64)
}

#[cfg(not(all(target_os = "linux", target_pointer_width = "64")))]
fn clock() -> Option<u64> {
    None
}

fn main() {
    let (checks, digest) = common::verify();
    eprintln!("{checks} bit-exact sweep queries, digest {digest:016x}");
    if std::env::args().any(|arg| arg == "--verify") {
        return;
    }
    let quick = std::env::var_os("SWEEP_QUICK").is_some();
    let (samples, target) = if quick { (5, 2e6) } else { (15, 10e6) };
    let mut input = vec![Query::default(); MAX];
    let mut output = vec![-1.0; MAX];
    let runners = ENGINES.iter().copied().enumerate().map(|(id, name)| (name, common::runner(id)));
    let runners: Vec<_> = runners.chain([("bevy", bevy_run as Runner)]).collect();
    println!("dataset,count,engine,ns_per_query,mad");
    for (dataset, name) in DATASETS.iter().enumerate() {
        common::fixture(dataset, &mut input);
        for count in [1, 32, MAX] {
            let input = &input[..count];
            let output = &mut output[..count];
            let mut elapsed = |run: Runner, reps| {
                let wall = Instant::now();
                let cpu = clock();
                run(input, output, reps);
                cpu.map_or_else(|| wall.elapsed().as_nanos() as f64, |start| (clock().unwrap() - start) as f64)
            };
            let mut runs = Vec::new();
            for &(engine, run) in &runners {
                if engine == "bevy"
                    && input.iter().any(|q| match (common::previous(q), bevy(q)) {
                        (Some(a), Some(b)) => (a - b).abs() > 4e-7 || !b.is_finite(),
                        (None, None) => false,
                        _ => true,
                    })
                {
                    eprintln!("{name}/{count}: Bevy failed agreement");
                    continue;
                }
                let mut reps = 32;
                while elapsed(run, reps) < target {
                    reps *= 2;
                }
                runs.push((engine, run, reps));
            }
            let mut times = vec![vec![0.0; samples]; runs.len()];
            for sample in 0..samples {
                for j in 0..runs.len() {
                    let i = (sample + j) % runs.len();
                    let (_, run, reps) = runs[i];
                    times[i][sample] = elapsed(run, reps) / (count * reps) as f64;
                }
            }
            for ((engine, _, _), mut times) in runs.into_iter().zip(times) {
                let time = median(&mut times);
                times.iter_mut().for_each(|sample| *sample = (*sample - time).abs());
                println!("{name},{count},{engine},{time:.3},{:.3}", median(&mut times));
            }
        }
    }
}
