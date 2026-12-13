//! Unit perpendicular-vector construction, native: integra's `vec::perpendicular` against Bevy's
//! `Vec3::any_orthonormal_vector` (glam's Duff et al. form), the frozen previous production and
//! the published candidates, all in f32. Fixtures, kernels and the bit-identity check live in
//! `perpendicular/common.rs`; the SIMD128 side is `perpendicular/wasm.rs` and
//! `js/perpendicular.mjs`. Method and tables: `optimizations/vector-math.md`.
//! Bevy 0.20.1 / glam 0.33.12; reference Bevy snapshot 76295a0d2.
//! Direct calls, preallocated inputs/outputs, rotating order; median/MAD of 21 samples.

#[path = "perpendicular/common.rs"]
mod common;

use common::{KINDS, MAX, V, cross_axis, duff, errors, fixture, frisvad, map, negated_abs, previous, specialized};
use integra_math::vec;
use std::time::Instant;

#[inline]
fn bevy(d: V) -> V {
    bevy_math::Vec3::from_array(d).any_orthonormal_vector().to_array()
}

fn measure(input: &[V], output: &mut [V], f: impl Fn(V) -> V, runs: usize) -> f64 {
    let start = Instant::now();
    map(input, output, runs, f);
    start.elapsed().as_nanos() as f64 / runs as f64 / input.len() as f64
}

fn sample(e: usize, input: &[V], output: &mut [V], runs: usize) -> f64 {
    match e {
        0 => measure(input, output, previous, runs),
        1 => measure(input, output, bevy, runs),
        2 => measure(input, output, vec::perpendicular, runs),
        3 => measure(input, output, cross_axis, runs),
        4 => measure(input, output, specialized, runs),
        5 => measure(input, output, duff, runs),
        6 => measure(input, output, frisvad, runs),
        7 => measure(input, output, negated_abs, runs),
        _ => unreachable!(),
    }
}

fn median(v: &mut [f64]) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

fn main() {
    const NAMES: [&str; 8] =
        ["previous", "bevy", "integra", "cross_axis", "specialized_cross", "duff", "frisvad", "negated_abs"];
    println!("# checksum={:016x}", common::verify());
    println!("dataset,count,engine,median_ns,mad_ns,max_dot,max_squared_norm_error");
    for (kind, name) in KINDS.into_iter().enumerate() {
        let mut validation = vec![[0.0; 3]; 200_000];
        fixture(&mut validation, kind, 0xa1b2c3d4);
        let error: Vec<_> = (0..NAMES.len())
            .map(|e| {
                let mut output = vec![[0.0; 3]; validation.len()];
                sample(e, &validation, &mut output, 1);
                let error = errors(&validation, &output);
                assert!(error.iter().all(|e| e.is_finite()), "nonfinite result from {}", NAMES[e]);
                assert!(e != 2 || error.iter().all(|&e| e < 1e-6), "production lost orthonormality");
                error
            })
            .collect();
        for n in [1, 32, MAX] {
            let mut input = vec![[0.0; 3]; n];
            fixture(&mut input, kind, 0x12345678);
            let mut output = vec![[0.0; 3]; n];
            let runs: Vec<_> = (0..NAMES.len())
                .map(|e| {
                    let mut r = 1;
                    while sample(e, &input, &mut output, r) * r as f64 * (n as f64) < 5e6 {
                        r *= 2;
                    }
                    r
                })
                .collect();
            let mut times: [Vec<f64>; NAMES.len()] = std::array::from_fn(|_| Vec::new());
            for round in 0..21 {
                for k in 0..NAMES.len() {
                    let e = (round + k) % NAMES.len();
                    times[e].push(sample(e, &input, &mut output, runs[e]));
                }
            }
            for e in 0..NAMES.len() {
                let med = median(&mut times[e]);
                let mad = median(&mut times[e].iter().map(|v| (v - med).abs()).collect::<Vec<_>>());
                println!("{name},{n},{},{med:.3},{mad:.3},{:.9e},{:.9e}", NAMES[e], error[e][0], error[e][1]);
            }
        }
    }
}
