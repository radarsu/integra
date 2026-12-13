//! An upright cylinder against a box (`integra_spatial::cylinder_overlaps`, structure placement)
//! on identical inputs: the frozen previous kernel, production, and Bevy's circle-against-
//! rectangle test on the box's footprint after the same vertical test (Bevy has no cylinder).
#[path = "cylinder_overlap/common.rs"]
mod common;

use common::{DATASETS, ENGINES, MAX, Query, Runner};
use std::hint::black_box;
use std::time::Instant;

/// Bevy 0.20.1's `BoundingCircle` against `Aabb2d` on the footprint: `closest_point` clamps, then
/// `distance_squared <= radius²`. Touching counts as overlapping there, so fixtures with exact
/// tangency or a zero radius over the footprint disagree and are not timed for Bevy.
#[inline(always)]
fn bevy(q: &Query) -> bool {
    use bevy_math::Vec2;
    use bevy_shape::{Aabb2d, BoundingCircle, IntersectsVolume};

    if q.top <= q.min[1] || q.bottom >= q.max[1] {
        return false;
    }
    let footprint = Aabb2d { min: Vec2::new(q.min[0], q.min[2]), max: Vec2::new(q.max[0], q.max[2]) };
    BoundingCircle::new(Vec2::new(q.x, q.z), q.radius).intersects(&footprint)
}

/// Bevy's footprint arithmetic at integra's contract: `Aabb2d::closest_point` and
/// `distance_squared`, as `BoundingCircle::intersects` computes them, compared with a strict `<`
/// so touching does not overlap. Timed on every fixture.
#[inline(always)]
fn bevy_strict(q: &Query) -> bool {
    use bevy_math::Vec2;
    use bevy_shape::Aabb2d;

    if q.top <= q.min[1] || q.bottom >= q.max[1] {
        return false;
    }
    let footprint = Aabb2d { min: Vec2::new(q.min[0], q.min[2]), max: Vec2::new(q.max[0], q.max[2]) };
    let center = Vec2::new(q.x, q.z);
    footprint.closest_point(center).distance_squared(center) < q.radius * q.radius
}

#[inline(never)]
fn bevy_strict_run(input: &[Query], output: &mut [u8], repeats: usize) {
    for _ in 0..repeats {
        for (q, out) in black_box(input).iter().zip(output.iter_mut()) {
            *out = bevy_strict(q) as u8;
        }
        black_box(&mut *output);
    }
}

#[inline(never)]
fn bevy_run(input: &[Query], output: &mut [u8], repeats: usize) {
    for _ in 0..repeats {
        for (q, out) in black_box(input).iter().zip(output.iter_mut()) {
            *out = bevy(q) as u8;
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
    let (checks, close, digest) = common::verify();
    eprintln!("{checks} cylinder queries match the frozen kernel ({close} decided by f32 rounding), digest {digest:016x}");
    if std::env::args().any(|arg| arg == "--verify") {
        return;
    }
    let quick = std::env::var_os("CYLINDER_QUICK").is_some();
    let (samples, target) = if quick { (5, 2e6) } else { (15, 10e6) };
    let mut input = vec![Query::default(); MAX];
    let mut output = vec![0u8; MAX];
    let runners = ENGINES.iter().copied().enumerate().map(|(id, name)| (name, common::runner(id)));
    let runners: Vec<_> = runners.chain([("bevy", bevy_run as Runner), ("bevy_strict", bevy_strict_run as Runner)]).collect();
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
                if engine == "bevy_strict" {
                    assert!(input.iter().all(|q| common::previous(q) == bevy_strict(q)), "{name}/{count}: bevy_strict");
                }
                if engine == "bevy" {
                    let disagree = input.iter().filter(|q| common::previous(q) != bevy(q)).count();
                    if disagree > 0 {
                        eprintln!("{name}/{count}: bevy disagrees on {disagree} queries (touching counts as overlap there)");
                        continue;
                    }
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
