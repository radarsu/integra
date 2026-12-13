//! Arbitrary-axis twist extraction, native benchmark and shared native/WASM fixtures.
//! From integra/: cargo run --release --manifest-path bench/Cargo.toml --bin quaternion_twist
//! TWIST_VALIDATE_ONLY=1 skips timing. Pass a fixture path as the first argument to also write
//! frozen expected outputs for the WASM arena (see quaternion_twist/wasm.rs).
//! Bevy has no twist API. The Bevy row composes its pinned projection and normalization APIs.

#[path = "quaternion_twist/kernels.rs"]
mod kernels;

use integra_model::Quat;
use kernels::*;
use std::{
    fs::File,
    hint::black_box,
    io::{BufWriter, Write},
    time::Instant,
};

const DATASETS: [&str; 8] =
    ["wide", "near_identity", "cardinal_x", "cardinal", "half_turn", "cutoff", "singular", "mixed"];
const CHUNK: usize = 4096;
const VALIDATION: usize = 100_000;
const SAMPLES: usize = 15;
const SAMPLE_NS: f64 = 20_000_000.0;

struct Random(u64);
impl Random {
    fn word(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1);
        (self.0 >> 32) as u32
    }

    fn signed(&mut self) -> f64 {
        2.0 * f64::from(self.word()) / 4294967296.0 - 1.0
    }

    fn unit<const N: usize>(&mut self) -> [f32; N] {
        let p: [f64; N] = std::array::from_fn(|_| self.signed());
        let length = p.iter().map(|x| x * x).sum::<f64>().sqrt();
        p.map(|x| (x / length) as f32)
    }
}

fn fixture(dataset: usize, n: usize, seed: u64) -> Vec<Input> {
    let mut r = Random(seed);
    (0..n)
        .map(|_| {
            let dataset = if dataset == 7 { (r.word() % 7) as usize } else { dataset };
            let [mut ax, mut ay, mut az] = r.unit::<3>();
            let [mut x, mut y, mut z, mut w] = r.unit::<4>();
            match dataset {
                1 => {
                    let [a, b, c] = r.unit::<3>();
                    let s = 0.025 * r.signed() as f32;
                    [x, y, z, w] = [a * s, b * s, c * s, (1.0 - s * s).sqrt()];
                }
                2 => [ax, ay, az] = [1.0, 0.0, 0.0],
                3 => {
                    let mut a = [0.0; 3];
                    a[(r.word() % 3) as usize] = if r.word() % 2 == 0 { -1.0 } else { 1.0 };
                    [ax, ay, az] = a;
                }
                4 => {
                    let [a, b, c] = r.unit::<3>();
                    [x, y, z, w] = [a, b, c, 1e-8 * r.signed() as f32];
                    // Near-orthogonal projection. f32 cancellation is part of the frozen result.
                    [ax, ay, az] = orthogonal(x, y, z);
                }
                5 => {
                    let [u, v] = r.unit::<2>();
                    let offset = ((r.word() % 41) as i32) - 20;
                    let boundary = f32::from_bits(MIN_LENGTH.to_bits().wrapping_add_signed(offset));
                    [x, y, z, w] = [boundary * u, 1.0, 0.0, boundary * v];
                    [ax, ay, az] = [1.0, 0.0, 0.0];
                }
                6 => {
                    let [a, b, c] = r.unit::<3>();
                    [x, y, z, w] = [a, b, c, -0.0];
                    [ax, ay, az] = orthogonal(x, y, z);
                }
                _ => {}
            }
            [x, y, z, w, ax, ay, az]
        })
        .collect()
}

fn orthogonal(x: f32, y: f32, z: f32) -> [f32; 3] {
    let [x, y, z] = [x, y, z].map(f64::from);
    let [a, b, c] = if z.abs() < 0.8 { [-y, x, 0.0] } else { [0.0, -z, y] };
    let r = 1.0 / (a * a + b * b + c * c).sqrt();
    [(a * r) as f32, (b * r) as f32, (c * r) as f32]
}

fn edges() -> Vec<Input> {
    let values = [
        0.0,
        -0.0,
        f32::from_bits(1),
        -f32::from_bits(1),
        f32::MIN_POSITIVE,
        -1.0,
        1.0,
        MIN_LENGTH,
        -MIN_LENGTH,
        f32::MAX,
        f32::MIN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NAN,
    ];
    let mut cases = Vec::new();
    for i in 0..7 {
        for j in 0..7 {
            if i == j {
                continue;
            }
            for &a in &values {
                for &b in &values {
                    let mut input = [0.0, 1.0, -0.0, -1.0, 1.0, 0.0, -0.0];
                    input[i] = a;
                    input[j] = b;
                    cases.push(input);
                }
            }
        }
    }
    for offset in -2048..=2048 {
        let x = f32::from_bits(MIN_LENGTH.to_bits().wrapping_add_signed(offset));
        cases.push([x, 1.0, -0.0, 0.0, 1.0, 0.0, -0.0]);
        cases.push([0.0, 1.0, -0.0, -x, 1.0, -0.0, 0.0]);
    }
    let mut r = Random(0xca25_fa17_6891_eb32);
    for _ in 0..VALIDATION {
        cases.push(std::array::from_fn(|_| f32::from_bits(r.word())));
    }
    cases
}

fn same_bits(a: Quat, b: Quat) -> bool {
    components(a).into_iter().zip(components(b)).all(|(a, b)| a.is_nan() && b.is_nan() || a.to_bits() == b.to_bits())
}

fn oracle(input: Input, output: Quat) -> (f64, f64, bool) {
    let [x, y, z, w, ax, ay, az] = input.map(f64::from);
    let terms = [x * ax, y * ay, z * az];
    let dot = terms.iter().sum::<f64>();
    let projected = [dot * ax, dot * ay, dot * az, w];
    let l = projected.iter().fold(0.0_f64, |n, v| n.hypot(*v));
    let t = f64::from(MIN_LENGTH);
    // f32 projection can cancel at half turns. The uncertainty bounds the rounding of
    // its three products and two adds, the reprojection, and the norm calculation.
    let sum = terms.map(f64::abs).iter().sum::<f64>();
    let uncertainty = 5e-7 * (sum + w.abs());
    if output == Quat::IDENTITY && l <= t + uncertainty {
        return (0.0, 0.0, true);
    }
    let out = components(output).map(f64::from);
    let err = out.into_iter().zip(projected).map(|(a, b)| (a - b / l).abs()).fold(0.0, f64::max);
    let norm = (out.iter().map(|x| x * x).sum::<f64>() - 1.0).abs();
    // Independently check the rotation axis even if the projection is ill-conditioned.
    let [tx, ty, tz, _] = out;
    let across = (ty * az - tz * ay).hypot(tz * ax - tx * az).hypot(tx * ay - ty * ax);
    let valid = l + uncertainty >= t && norm < 5e-7 && across < 2e-7 && err <= 5e-7 + uncertainty / l.max(t);
    (err, norm, valid)
}

#[derive(Clone, Copy)]
struct Engine {
    name: &'static str,
    run: fn(Input) -> Quat,
    exact: bool,
    fixed_x: bool,
}

#[inline(always)]
fn fix_x(mut i: Input) -> Input {
    i[4..].copy_from_slice(&[1.0, 0.0, 0.0]);
    i
}

#[cfg(not(target_arch = "wasm32"))]
#[inline(always)]
fn bevy_composed([x, y, z, w, ax, ay, az]: Input) -> Quat {
    use bevy_math::{Quat as BevyQuat, Vec3};

    let axis = Vec3::new(ax, ay, az);
    let p = axis * Vec3::new(x, y, z).dot(axis);
    let projected = Quat { x: p.x, y: p.y, z: p.z, w };
    if projected.dot(projected) < MIN_SQUARE {
        return Quat::IDENTITY;
    }
    let [x, y, z, w] = BevyQuat::from_xyzw(p.x, p.y, p.z, w).normalize().to_array();
    Quat { x, y, z, w }
}

const ENGINES: &[Engine] = &[
    Engine { name: "previous", run: previous, exact: true, fixed_x: false },
    Engine { name: "integra", run: production, exact: true, fixed_x: false },
    Engine { name: "square_guard", run: square_guard, exact: true, fixed_x: false },
    Engine { name: "square_guard_float", run: square_guard_float, exact: true, fixed_x: false },
    Engine { name: "zero_first", run: zero_first, exact: true, fixed_x: false },
    Engine { name: "divide_first", run: divide_first, exact: true, fixed_x: false },
    Engine { name: "reciprocal", run: reciprocal, exact: false, fixed_x: false },
    Engine { name: "unit_axis", run: unit_axis, exact: false, fixed_x: false },
    Engine { name: "jolt_raw", run: jolt::<false>, exact: false, fixed_x: false },
    Engine { name: "jolt_checked", run: jolt::<true>, exact: false, fixed_x: false },
    Engine { name: "wide_dot", run: wide_dot, exact: false, fixed_x: false },
    #[cfg(not(target_arch = "wasm32"))]
    Engine { name: "bevy_composed", run: bevy_composed, exact: false, fixed_x: false },
    #[cfg(target_arch = "x86_64")]
    Engine { name: "refined_rsqrt", run: refined_rsqrt, exact: false, fixed_x: false },
    #[cfg(target_arch = "x86_64")]
    Engine { name: "packed", run: packed, exact: true, fixed_x: false },
    Engine { name: "previous_fixed_x", run: |i| previous(fix_x(i)), exact: true, fixed_x: true },
    Engine { name: "integra_fixed_x", run: |i| production(fix_x(i)), exact: true, fixed_x: true },
    Engine { name: "reynolds_fixed_x", run: cardinal_x, exact: true, fixed_x: true },
    Engine { name: "cardinal_axis", run: cardinal_axis, exact: true, fixed_x: false },
    Engine { name: "zero_float", run: zero_float, exact: true, fixed_x: false },
    Engine { name: "integra_unvectorized", run: production_unvectorized, exact: true, fixed_x: false },
    Engine { name: "zero_cold", run: zero_cold, exact: true, fixed_x: false },
];

fn applies(engine: &Engine, dataset: usize) -> bool {
    if engine.name == "cardinal_axis" { matches!(dataset, 2 | 3 | 5) } else { !engine.fixed_x || dataset == 2 }
}

#[inline(never)]
fn measure(input: &[Input], output: &mut [Quat], f: impl Fn(Input) -> Quat, runs: usize) -> f64 {
    let start = Instant::now();
    if input.len() == 1 {
        // A lone call, as `twist`'s callers make one (sub-phone-xvnq): a loop over one input
        // charged a kernel that vectorizes across inputs its vector loop's dispatch, which an
        // inlined call never pays. Every engine gets this same loop.
        for _ in 0..runs {
            output[0] = f(*black_box(&input[0]));
            black_box(&*output);
        }
        return start.elapsed().as_nanos() as f64 / runs as f64;
    }
    for _ in 0..runs {
        for (&i, out) in black_box(input).iter().zip(black_box(&mut *output)) {
            *out = f(i);
        }
        black_box(&*output);
    }
    start.elapsed().as_nanos() as f64 / runs as f64
}

fn sample(name: &str, input: &[Input], out: &mut [Quat], runs: usize) -> f64 {
    match name {
        "previous" => measure(input, out, previous, runs),
        "integra" => measure(input, out, production, runs),
        "square_guard" => measure(input, out, square_guard, runs),
        "square_guard_float" => measure(input, out, square_guard_float, runs),
        "zero_first" => measure(input, out, zero_first, runs),
        "divide_first" => measure(input, out, divide_first, runs),
        "reciprocal" => measure(input, out, reciprocal, runs),
        "unit_axis" => measure(input, out, unit_axis, runs),
        "jolt_raw" => measure(input, out, jolt::<false>, runs),
        "jolt_checked" => measure(input, out, jolt::<true>, runs),
        "wide_dot" => measure(input, out, wide_dot, runs),
        #[cfg(not(target_arch = "wasm32"))]
        "bevy_composed" => measure(input, out, bevy_composed, runs),
        #[cfg(target_arch = "x86_64")]
        "refined_rsqrt" => measure(input, out, refined_rsqrt, runs),
        #[cfg(target_arch = "x86_64")]
        "packed" => measure(input, out, packed, runs),
        "previous_fixed_x" => measure(input, out, |i| previous(fix_x(i)), runs),
        "integra_fixed_x" => measure(input, out, |i| production(fix_x(i)), runs),
        "reynolds_fixed_x" => measure(input, out, cardinal_x, runs),
        "cardinal_axis" => measure(input, out, cardinal_axis, runs),
        "zero_float" => measure(input, out, zero_float, runs),
        "integra_unvectorized" => measure(input, out, production_unvectorized, runs),
        "zero_cold" => measure(input, out, zero_cold, runs),
        _ => unreachable!(),
    }
}

fn median(xs: &mut [f64]) -> f64 {
    xs.sort_by(f64::total_cmp);
    xs[xs.len() / 2]
}

fn write_cases(out: &mut BufWriter<File>, tag: usize, input: &[Input]) -> std::io::Result<()> {
    out.write_all(&(tag as u32).to_le_bytes())?;
    out.write_all(&(input.len() as u32).to_le_bytes())?;
    for &i in input {
        for value in i.into_iter().chain(components(previous(i))) {
            out.write_all(&value.to_le_bytes())?;
        }
    }
    Ok(())
}

fn selected(env: &str, name: &str) -> bool {
    std::env::var(env).map_or(true, |value| value.split(',').any(|s| s == name))
}

fn main() -> std::io::Result<()> {
    let mut wasm_cases = std::env::args_os().nth(1).map(File::create).transpose()?.map(BufWriter::new);
    let edges = edges();
    for &i in &edges {
        let expected = previous(i);
        for engine in ENGINES.iter().filter(|e| e.exact && !e.fixed_x && e.name != "cardinal_axis") {
            assert!(same_bits((engine.run)(i), expected), "{} IEEE edge {i:?}", engine.name);
        }
    }
    eprintln!("{} signed-zero, cutoff, non-finite and arbitrary-bit inputs match the frozen result", edges.len());
    if let Some(out) = &mut wasm_cases {
        write_cases(out, 0, &edges)?;
    }
    let quick = std::env::var_os("TWIST_QUICK").is_some();
    let (samples, sample_ns) = if quick { (5, 3_000_000.0) } else { (SAMPLES, SAMPLE_NS) };
    let timing = std::env::var_os("TWIST_VALIDATE_ONLY").is_none();
    println!("dataset,n,engine,ns,mad,oracle_failures,identity_differences,max_component_error,max_norm_error");
    for (d, name) in DATASETS.into_iter().enumerate() {
        if !selected("TWIST_DATASETS", name) && wasm_cases.is_none() {
            continue;
        }
        let validation = fixture(d, VALIDATION, 0x687a_8f8d_03a2_bf37);
        let input = fixture(d, CHUNK, 0x547a_8f28_c375_0513);
        if let Some(out) = &mut wasm_cases {
            write_cases(out, 1 + d, &validation)?;
            write_cases(out, 1 + DATASETS.len() + d, &input)?;
        }
        let engines: Vec<_> =
            ENGINES.iter().filter(|e| applies(e, d) && (e.exact || selected("TWIST_ENGINES", e.name))).collect();
        let mut stats = Vec::new();
        for engine in &engines {
            let (mut failed, mut boundary, mut component, mut norm) = (0, 0, 0.0_f64, 0.0_f64);
            for &i in validation.iter().chain(&input) {
                let q = (engine.run)(i);
                let expected = previous(i);
                if engine.exact {
                    assert!(same_bits(q, expected), "{} {name} {i:?}: {q:?} vs {expected:?}", engine.name);
                }
                let (e, n, valid) = oracle(i, q);
                component = component.max(e);
                norm = norm.max(n);
                failed += usize::from(!valid);
                if q == Quat::IDENTITY && expected != Quat::IDENTITY
                    || q != Quat::IDENTITY && expected == Quat::IDENTITY
                {
                    boundary += 1;
                }
            }
            assert!(!engine.exact || failed == 0, "{} {name} failed the f64 oracle on {failed} inputs", engine.name);
            stats.push((failed, boundary, component, norm));
        }
        for n in [1, 32, CHUNK] {
            let mut out = vec![Quat::IDENTITY; n];
            let mut measurements = vec![Vec::new(); engines.len()];
            if timing && selected("TWIST_DATASETS", name) {
                let mut runs = vec![1; engines.len()];
                for (engine, count) in engines.iter().zip(&mut runs) {
                    if selected("TWIST_ENGINES", engine.name) {
                        while sample(engine.name, &input[..n], &mut out, *count) * (*count as f64) < sample_ns {
                            *count *= 2;
                        }
                    }
                }
                for s in 0..samples {
                    for k in 0..engines.len() {
                        let e = (s + k) % engines.len();
                        if selected("TWIST_ENGINES", engines[e].name) {
                            measurements[e].push(sample(engines[e].name, &input[..n], &mut out, runs[e]) / n as f64);
                        }
                    }
                }
            }
            for ((engine, values), &(failed, boundary, component, norm)) in
                engines.iter().zip(&mut measurements).zip(&stats)
            {
                if !selected("TWIST_ENGINES", engine.name) {
                    continue;
                }
                if values.is_empty() {
                    if n == 1 {
                        println!("{name},0,{},,,{failed},{boundary},{component:.3e},{norm:.3e}", engine.name);
                    }
                    continue;
                }
                let med = median(values);
                values.iter_mut().for_each(|x| *x = (*x - med).abs());
                let mad = median(values);
                println!("{name},{n},{},{med:.3},{mad:.3},{failed},{boundary},{component:.3e},{norm:.3e}", engine.name);
            }
        }
    }
    if let Some(mut out) = wasm_cases {
        out.flush()?;
    }
    Ok(())
}
