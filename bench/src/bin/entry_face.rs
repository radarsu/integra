//! Swept AABB contact position and face normal on identical inputs. See OPTIMIZATIONS.md.
#[path = "entry_face/common.rs"]
mod common;

use common::{CASES, COUNTS, Hit, Output, Query, contact, face_axis};
use integra_kernel::math::Vec3;
use std::time::Instant;

fn bevy(q: &Query) -> Hit {
    use bevy_math::{Dir3A, Vec3A};
    use bevy_shape::{Aabb3d, RayCast3d};

    let (grown, dir) = q.ray();
    let pack = |v: Vec3| Vec3A::from_array(v.into_array());
    let (direction, length) = Dir3A::new_and_length(pack(dir)).ok()?;
    let ray = RayCast3d::new(pack(q.from), direction, length);
    let bounds = Aabb3d { min: pack(grown.min), max: pack(grown.max) };
    let t = ray.aabb_intersection_at(&bounds)? / length;
    contact(q, dir, face_axis(&grown, q.from, dir), t.min(1.0))
}

// Parry's one-pass near-side tracking, with Integra's first-axis ties and interior face.
// The f32 reciprocal path is a comparison for finite fixtures, rather than the f64 oracle.
fn parry(q: &Query) -> Hit {
    let (grown, dir) = q.ray();
    if dir == Vec3::ZERO {
        return None;
    }
    let (mut enter, mut exit, mut face) = (f32::NEG_INFINITY, 1.0f32, 0);
    for axis in 0..3 {
        let origin = q.from.axis(axis);
        let d = dir.axis(axis);
        let lo = grown.min.axis(axis);
        let hi = grown.max.axis(axis);
        if d == 0.0 {
            if origin < lo || origin > hi {
                return None;
            }
            continue;
        }
        let inv = d.recip();
        let a = (lo - origin) * inv;
        let b = (hi - origin) * inv;
        let near = a.min(b);
        if near > enter {
            enter = near;
            face = axis;
        }
        exit = exit.min(a.max(b));
        if enter > exit || exit < 0.0 {
            return None;
        }
    }
    contact(q, dir, face, enter.max(0.0))
}

fn clock() -> Option<u64> {
    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    {
        #[repr(C)]
        struct Timespec {
            seconds: i64,
            nanos: i64,
        }
        unsafe extern "C" {
            fn clock_gettime(id: i32, time: *mut Timespec) -> i32;
        }
        let mut time = Timespec { seconds: 0, nanos: 0 };
        // SAFETY: 3 is CLOCK_THREAD_CPUTIME_ID and Timespec matches the 64-bit Linux ABI.
        assert_eq!(unsafe { clock_gettime(3, &mut time) }, 0);
        Some(time.seconds as u64 * 1_000_000_000 + time.nanos as u64)
    }
    #[cfg(not(all(target_os = "linux", target_pointer_width = "64")))]
    None
}

fn median(samples: &mut [f64]) -> f64 {
    samples.sort_unstable_by(f64::total_cmp);
    samples[samples.len() / 2]
}

fn agrees(expected: &Output, actual: &Output) -> bool {
    expected[0] == actual[0]
        && expected[4..] == actual[4..]
        && expected[1..4].iter().zip(&actual[1..4]).all(|(&a, &b)| (a - b).abs() <= 1e-5)
}

fn main() {
    let (count, digest) = common::verify();
    eprintln!("{count} exact contact checks, digest {digest:016x}");
    if std::env::args().any(|arg| arg == "--verify") {
        return;
    }
    type Runner = fn(&[Query], &mut [Output], usize);
    let runners: [(&str, Runner); 4] = [
        ("previous", |input, out, repeat| common::run(input, out, repeat, false)),
        ("production", |input, out, repeat| common::run(input, out, repeat, true)),
        ("bevy", |input, out, repeat| common::measure(input, out, repeat, bevy)),
        ("parry_port", |input, out, repeat| common::measure(input, out, repeat, parry)),
    ];
    let sample_ns = std::env::var("SAMPLE_MS").map_or(8.0, |v| v.parse::<f64>().unwrap()) * 1e6;
    println!("dataset,count,engine,ns_per_query,mad");
    for (case, name) in CASES.into_iter().enumerate() {
        for count in COUNTS {
            let input = common::fixture(case, count);
            let expected: Vec<_> = input.iter().map(|q| common::write(common::previous(q))).collect();
            let mut output = vec![[0.0; 7]; count];
            let elapsed = |run: Runner, output: &mut [Output], repeat| {
                let wall = Instant::now();
                let cpu = clock();
                run(&input, output, repeat);
                cpu.map_or_else(|| wall.elapsed().as_nanos() as f64, |start| (clock().unwrap() - start) as f64)
            };
            let mut runs = Vec::new();
            for (index, (engine, run)) in runners.into_iter().enumerate() {
                elapsed(run, &mut output, 1);
                let same = expected
                    .iter()
                    .zip(&output)
                    .all(|(a, b)| if index < 2 { a.map(f32::to_bits) == b.map(f32::to_bits) } else { agrees(a, b) });
                if !same {
                    assert!(index >= 2, "{name}/{count}: {engine} failed exact agreement");
                    eprintln!("{name}/{count}: {engine} failed agreement");
                    continue;
                }
                let mut repeat = 32;
                while elapsed(run, &mut output, repeat) < sample_ns {
                    repeat *= 2;
                }
                runs.push((engine, run, repeat));
            }
            let mut times = vec![[0.0; 11]; runs.len()];
            for sample in 0..11 {
                for offset in 0..runs.len() {
                    let i = (sample + offset) % runs.len();
                    let (_, run, repeat) = runs[i];
                    times[i][sample] = elapsed(run, &mut output, repeat) / (repeat * count) as f64;
                }
            }
            for ((engine, _, _), mut times) in runs.into_iter().zip(times) {
                let med = median(&mut times);
                let mad = median(&mut times.map(|t| (t - med).abs()));
                println!("{name},{count},{engine},{med:.3},{mad:.3}");
            }
        }
    }
}
