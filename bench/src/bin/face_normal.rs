//! Native triangle-normal arena: integra's `vec::face_normal` against Bevy's own
//! `bevy_mesh::triangle_normal` and a Bevy `Vec3` adapter at integra's contract (the `1e-6`
//! length cutoff and an `UP` fallback). See `optimizations/vector-math.md` for the method and the
//! WASM side (`face_normal/wasm.rs`, `js/face_normal.mjs`).

#[path = "face_normal/common.rs"]
mod common;

use bevy_math::Vec3;
use common::{CASES, Input, MAX, MIN_SQUARE, Runner, agrees, fixture, map, reference};

/// Bevy's API: the cross of the edges, `normalize_or_zero` (zero for a degenerate triangle).
#[inline(never)]
fn bevy(input: &[Input], out: &mut [[f32; 3]], runs: usize) {
    map(input, out, runs, |[a, b, c]| bevy_mesh::triangle_normal(a, b, c));
}

/// Bevy's vector operations held to integra's contract.
#[inline(never)]
fn bevy_checked(input: &[Input], out: &mut [[f32; 3]], runs: usize) {
    map(input, out, runs, |[a, b, c]| {
        let (a, b, c) = (Vec3::from_array(a), Vec3::from_array(b), Vec3::from_array(c));
        let n = (b - a).cross(c - a);
        let square = n.length_squared();
        if square >= MIN_SQUARE && square < f32::INFINITY { (n * square.sqrt().recip()).to_array() } else { [0.0, 1.0, 0.0] }
    });
}

fn now_ns() -> u64 {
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

fn median(values: &mut [f64]) -> f64 {
    values.sort_unstable_by(f64::total_cmp);
    values[values.len() / 2]
}

fn main() {
    let checksum = common::verify();
    println!("# checksum={checksum:016x}");
    let quick = std::env::var_os("FACE_QUICK").is_some();
    let (samples, sample_ns) = if quick { (7, 4_000_000) } else { (15, 20_000_000) };
    let engines: [(&str, Runner); 4] =
        [("integra", common::production), ("previous", common::previous), ("bevy", bevy), ("bevy_checked", bevy_checked)];
    let mut input = vec![[[0.0; 3]; 3]; MAX];
    let mut out = vec![[0.0; 3]; MAX];
    println!("dataset,triangles,engine,ns_per_triangle,mad");
    for (case, name) in CASES.into_iter().enumerate() {
        fixture(case, &mut input);
        let expected: Vec<_> = input.iter().copied().map(reference).collect();
        for count in [1, 32, MAX] {
            let (input, out) = (&input[..count], &mut out[..count]);
            let mut qualified = Vec::new();
            for &(engine, run) in &engines {
                run(input, out, 1);
                if out.iter().zip(&expected).all(|(&got, &e)| agrees(got, e)) {
                    qualified.push((engine, run));
                } else {
                    assert_eq!(engine, "bevy", "{name}/{count}: {engine} differs from the oracle");
                    println!("{name},{count},{engine},invalid,invalid");
                }
            }
            let mut time = |run: Runner, runs| {
                let start = now_ns();
                run(input, out, runs);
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
                values.iter_mut().for_each(|v| *v = (*v - ns).abs());
                println!("{name},{count},{engine},{ns:.3},{:.3}", median(&mut values));
            }
        }
    }
}
