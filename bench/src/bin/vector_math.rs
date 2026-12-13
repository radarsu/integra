//! Native 3D vector math arena. See OPTIMIZATIONS.md for the WASM comparison and build commands.

#[path = "vector_math/common.rs"]
mod common;

use bevy_math::Vec3;
use common::{CASES, Input, MAX, MIN_SQUARE, Op, Runner, ZERO, fixture, map, reference};

#[inline(never)]
fn bevy(op: Op, input: &[Input], out: &mut [f32], runs: usize) {
    match op {
        Op::Normalize => {
            map(input, out.as_chunks_mut::<3>().0, runs, |[a, _]| Vec3::from_array(a).normalize_or_zero().to_array())
        }
        Op::Length => map(input, out, runs, |[a, _]| Vec3::from_array(a).length()),
        Op::Cross => map(input, out.as_chunks_mut::<3>().0, runs, |[a, b]| {
            Vec3::from_array(a).cross(Vec3::from_array(b)).to_array()
        }),
    }
}

#[inline(never)]
fn bevy_checked(_: Op, input: &[Input], out: &mut [f32], runs: usize) {
    map(input, out.as_chunks_mut::<3>().0, runs, |[a, _]| {
        let a = Vec3::from_array(a);
        let square = a.length_squared();
        if square >= MIN_SQUARE && square < f32::INFINITY { (a * square.sqrt().recip()).to_array() } else { ZERO }
    });
}

fn now_ns() -> u64 {
    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    {
        #[repr(C)]
        struct Timespec(i64, i64);
        unsafe extern "C" {
            fn clock_gettime(clock: i32, time: *mut Timespec) -> i32;
        }
        let mut time = Timespec(0, 0);
        // SAFETY: The writable Timespec matches the 64-bit ABI of Linux's thread CPU clock.
        assert_eq!(unsafe { clock_gettime(3, &mut time) }, 0);
        time.0 as u64 * 1_000_000_000 + time.1 as u64
    }
    #[cfg(not(all(target_os = "linux", target_pointer_width = "64")))]
    {
        static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
        START.get_or_init(std::time::Instant::now).elapsed().as_nanos() as u64
    }
}

fn median(values: &mut [f64]) -> f64 {
    values.sort_unstable_by(f64::total_cmp);
    values[values.len() / 2]
}

fn main() {
    if std::env::args().any(|arg| arg == "--verify") {
        println!("{:016x}", common::verify());
        return;
    }
    let (samples, sample_ns) =
        if std::env::var_os("VECTOR_QUICK").is_some() { (7, 4_000_000) } else { (15, 20_000_000) };
    let mut input = vec![[ZERO; 2]; MAX];
    let mut out = vec![0.0; MAX * 3];
    println!("dataset,vectors,engine,ns_per_vector,mad");
    let only = std::env::var("VECTOR_CASES").ok();
    for (case, (name, op)) in CASES.into_iter().enumerate() {
        if only.as_deref().is_some_and(|prefix| !name.starts_with(prefix)) {
            continue;
        }
        fixture(case, &mut input);
        let mut engines: Vec<(&str, Runner)> = vec![("integra", common::production), ("bevy", bevy)];
        if let Op::Normalize = op {
            engines.extend([("previous", common::previous as Runner), ("bevy_checked", bevy_checked)]);
            if std::env::var_os("VECTOR_RESEARCH").is_some() {
                engines.extend([
                    ("float_guard", common::float_guard as Runner),
                    ("branchless", common::branchless),
                    ("int_branch", common::int_branch),
                    ("floor_copy", common::floor_copy),
                    ("floor_div", common::floor_div),
                    ("float_hoisted", common::float_hoisted),
                    ("square_guard", common::square_guard),
                    ("signed_guard", common::signed_guard),
                ]);
            }
        }

        let width = op.width();
        let expected: Vec<_> = input.iter().copied().map(|i| reference(op, i)).collect();
        for count in [1, 32, MAX] {
            let input = &input[..count];
            let out = &mut out[..count * width];
            let mut qualified = Vec::new();
            for &(engine, run) in &engines {
                run(op, input, out, 1);
                let agrees = out.chunks_exact(width).zip(&expected).all(|(got, expected)| {
                    got.iter().zip(expected).all(|(&a, &(b, tolerance))| (f64::from(a) - b).abs() <= tolerance)
                });
                // The research floors are not normalizers: they time the loop shape only.
                if agrees || engine.starts_with("floor_") {
                    qualified.push((engine, run));
                } else {
                    assert_eq!(engine, "bevy", "{name}/{count}: {engine} differs from the oracle");
                    println!("{name},{count},{engine},invalid,invalid");
                }
            }
            let mut time = |run: Runner, runs| {
                let start = now_ns();
                run(op, input, out, runs);
                now_ns() - start
            };
            let runs: Vec<_> = qualified
                .iter()
                .map(|&(_, run)| {
                    let mut n = (MAX / count).max(32);
                    while time(run, n) < sample_ns {
                        n *= 2;
                    }
                    n
                })
                .collect();
            let mut times = vec![vec![0.0; samples]; qualified.len()];
            for sample in 0..samples {
                for offset in 0..qualified.len() {
                    let i = (sample + offset) % qualified.len();
                    times[i][sample] = time(qualified[i].1, runs[i]) as f64 / (count * runs[i]) as f64;
                }
            }
            for ((engine, _), mut values) in qualified.into_iter().zip(times) {
                let ns = median(&mut values);
                for value in &mut values {
                    *value = (*value - ns).abs();
                }
                let mad = median(&mut values);
                println!("{name},{count},{engine},{ns:.3},{mad:.3}");
            }
        }
    }
}
