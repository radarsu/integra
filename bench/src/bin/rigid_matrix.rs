//! Rigid transform (unit quaternion + translation) → column-major 4×4 matrix: production
//! `Rigid::to_cols`, the previous production path (three `Quat::rotate` calls on the basis
//! vectors) and Bevy 0.20.1's actual `Mat4::from_rotation_translation` (glam 0.33.12), whose
//! columns are stored with `to_cols_array_2d`. From integra/:
//! `cargo run --release --manifest-path bench/Cargo.toml --bin rigid_matrix` (shipping release
//! profile). With a path argument it writes the WASM arena's cases and production's bits instead
//! (bench/src/bin/rigid_matrix/wasm.rs, bench/js/rigid_matrix.mjs: three.js Matrix4.compose,
//! PlayCanvas Mat4.setTRS). MATRIX_ROUNDS sets the interleaved samples (default 15).
//!
//! Checks before timing: every entry of every engine's matrix against an f64 matrix of the
//! normalized quaternion (< 1e-6; the translation and the last row exact), on 100,000 transforms
//! per distribution. Timing: each engine in its own compiled loop (`measure`, never inlined) reads
//! the same transforms and stores sixteen floats each; 15 rotated samples of at least 20 ms of
//! thread CPU time, median and MAD in ns per matrix. Wide: rotations uniform on the 3-sphere,
//! translations within ±100; near: within about 0.004 radians of the identity; identity.

use std::hint::black_box;
use std::time::Instant;

use integra_model::{Quat, Rigid, V3};

type Matrix = [[f32; 4]; 4];

// Rigid::to_cols before sharing products across its three rotated basis vectors.
#[inline(always)]
fn previous(t: &Rigid) -> Matrix {
    let x = t.rotation.rotate(V3::X);
    let y = t.rotation.rotate(V3::Y);
    let z = t.rotation.rotate(V3::Z);
    let t = t.translation;
    [[x.x, x.y, x.z, 0.0], [y.x, y.y, y.z, 0.0], [z.x, z.y, z.z, 0.0], [t.x, t.y, t.z, 1.0]]
}

#[inline(always)]
fn production(t: &Rigid) -> Matrix {
    t.to_cols()
}

#[inline(always)]
fn bevy(t: &Rigid) -> Matrix {
    let q = t.rotation;
    let p = t.translation;
    bevy_math::Mat4::from_rotation_translation(
        bevy_math::Quat::from_xyzw(q.x, q.y, q.z, q.w),
        bevy_math::Vec3::new(p.x, p.y, p.z),
    )
    .to_cols_array_2d()
}

fn fixture(n: usize, kind: usize, seed: u32) -> Vec<Rigid> {
    let mut seed = seed;
    let mut random = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0
    };
    (0..n)
        .map(|_| {
            let q = Quat { x: random(), y: random(), z: random(), w: random() };
            let q = match kind {
                1 => Quat { x: q.x * 0.002, y: q.y * 0.002, z: q.z * 0.002, w: 1.0 },
                2 => Quat::IDENTITY,
                _ => q,
            };
            Rigid::new(q.normalize(), V3::new(random() * 100.0, random() * 100.0, random() * 100.0))
        })
        .collect()
}

fn reference(t: &Rigid) -> [[f64; 4]; 4] {
    let q = [t.rotation.x, t.rotation.y, t.rotation.z, t.rotation.w].map(f64::from);
    let l = q.iter().map(|v| v * v).sum::<f64>().sqrt();
    let [x, y, z, w] = q.map(|v| v / l);
    let p = t.translation.to_array().map(f64::from);
    [
        [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y + w * z), 2.0 * (x * z - w * y), 0.0],
        [2.0 * (x * y - w * z), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z + w * x), 0.0],
        [2.0 * (x * z + w * y), 2.0 * (y * z - w * x), 1.0 - 2.0 * (x * x + y * y), 0.0],
        [p[0], p[1], p[2], 1.0],
    ]
}

#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
fn cpu() -> Option<u64> {
    #[repr(C)]
    struct Timespec {
        seconds: i64,
        nanos: i64,
    }
    unsafe extern "C" {
        fn clock_gettime(clock: i32, time: *mut Timespec) -> i32;
    }
    let mut t = Timespec { seconds: 0, nanos: 0 };
    // SAFETY: 3 is CLOCK_THREAD_CPUTIME_ID; the structure matches the 64-bit Linux ABI.
    assert_eq!(unsafe { clock_gettime(3, &mut t) }, 0);
    Some(t.seconds as u64 * 1_000_000_000 + t.nanos as u64)
}

#[cfg(not(all(target_os = "linux", target_pointer_width = "64")))]
fn cpu() -> Option<u64> {
    None
}

#[inline(never)]
fn measure(input: &[Rigid], output: &mut [Matrix], runs: usize, f: impl Fn(&Rigid) -> Matrix) -> f64 {
    let start = Instant::now();
    let clock = cpu();
    for _ in 0..runs {
        for (t, o) in black_box(input).iter().zip(black_box(&mut *output)) {
            *o = f(t);
        }
        black_box(&*output);
    }
    clock.map_or_else(|| start.elapsed().as_nanos() as f64, |t| (cpu().unwrap() - t) as f64)
        / runs as f64
        / input.len() as f64
}

const NAMES: [&str; 3] = ["production", "previous", "bevy"];

fn sample(e: usize, i: &[Rigid], o: &mut [Matrix], runs: usize) -> f64 {
    match e {
        0 => measure(i, o, runs, production),
        1 => measure(i, o, runs, previous),
        2 => measure(i, o, runs, bevy),
        _ => unreachable!(),
    }
}

fn median(v: &mut [f64]) -> f64 {
    v.sort_unstable_by(f64::total_cmp);
    v[v.len() / 2]
}

fn main() {
    if let Some(path) = std::env::args_os().nth(1) {
        return export(&path);
    }
    let rounds: usize = std::env::var("MATRIX_ROUNDS").map_or(15, |r| r.parse().expect("MATRIX_ROUNDS"));
    println!("dataset,count,engine,median_ns,mad_ns,max_entry_error");
    for (kind, name) in ["wide", "near", "identity"].into_iter().enumerate() {
        let validation = fixture(100_000, kind, 42);
        let mut errors = [0.0f64; NAMES.len()];
        for (e, error) in errors.iter_mut().enumerate() {
            let mut output = vec![[[0.0; 4]; 4]; validation.len()];
            sample(e, &validation, &mut output, 1);
            for (t, m) in validation.iter().zip(&output) {
                let r = reference(t);
                for (c, (column, expected)) in m.iter().zip(r).enumerate() {
                    for (k, (&actual, expected)) in column.iter().zip(expected).enumerate() {
                        let difference = (f64::from(actual) - expected).abs();
                        if c == 3 || k == 3 {
                            assert_eq!(f64::from(actual), expected, "{} {name}: column {c} row {k}", NAMES[e]);
                        } else {
                            assert!(difference < 1e-6, "{} {name}: {actual} != {expected}", NAMES[e]);
                            *error = error.max(difference);
                        }
                    }
                }
            }
        }
        eprintln!("{name}: {} transforms checked against f64", validation.len());
        let fixtures = fixture(4096, kind, 7);
        for count in [1, 32, 4096] {
            let input = &fixtures[..count];
            let mut output = vec![[[0.0; 4]; 4]; count];
            let mut runs = [1; NAMES.len()];
            for (e, runs) in runs.iter_mut().enumerate() {
                while sample(e, input, &mut output, *runs) * ((count * *runs) as f64) < 20e6 {
                    *runs *= 2;
                }
            }
            let mut times = vec![Vec::new(); NAMES.len()];
            for round in 0..rounds {
                for k in 0..NAMES.len() {
                    let e = (k + round) % NAMES.len();
                    times[e].push(sample(e, input, &mut output, runs[e]));
                }
            }
            for (e, times) in times.iter_mut().enumerate() {
                let m = median(times);
                let mad = median(&mut times.iter().map(|v| (v - m).abs()).collect::<Vec<_>>());
                println!("{name},{count},{},{m:.3},{mad:.3},{:.3e}", NAMES[e], errors[e]);
            }
        }
    }
}

/// The WASM arena's cases and production's bits: sections of `[tag, n, n × (q, t, 16 matrix
/// entries)]` as little-endian u32; tags 1–3 are the wide, near and identity fixtures (4,096
/// each), tag 0 their validation sets (100,000 each).
fn export(path: &std::ffi::OsStr) {
    let mut bytes = Vec::new();
    let mut section = |tag: u32, cases: &[Rigid]| {
        bytes.extend([tag, cases.len() as u32].iter().flat_map(|v| v.to_le_bytes()));
        for t in cases {
            let words = t.to_array().into_iter().chain(t.to_cols().into_iter().flatten());
            bytes.extend(words.flat_map(|v| v.to_bits().to_le_bytes()));
        }
    };
    let validation: Vec<_> = (0..3).flat_map(|kind| fixture(100_000, kind, 42)).collect();
    section(0, &validation);
    for kind in 0..3 {
        section(kind as u32 + 1, &fixture(4096, kind, 7));
    }
    std::fs::write(path, bytes).unwrap();
}
