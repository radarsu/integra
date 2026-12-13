//! Native vector rotation, based on daisy-b9jw's arena.
//! From integra/: cargo run --release --locked --manifest-path bench/Cargo.toml --bin quaternion_rotate
//! Optional file argument exports the identical fixtures and native output bits for the WASM arena.
//! ROTATE_ENGINES selects comma-separated engines. ROTATE_VALIDATE_ONLY skips timing.
use integra_model::V3;
use std::{hint::black_box, time::Instant};

#[path = "quaternion_rotate/fixtures.rs"]
mod fixtures;
#[path = "quaternion_rotate/kernels.rs"]
mod kernels;
#[path = "quaternion_rotate/research.rs"]
mod research;

use fixtures::{DATASETS, edge_fixture, fixture};
use kernels::{Input, MAX, previous, production};

#[inline(always)]
fn bevy(i: Input) -> V3 {
    let q = bevy_math::Quat::from_xyzw(i.q.x, i.q.y, i.q.z, i.q.w);
    let v = bevy_math::Vec3::from_array(i.v.to_array());
    V3::from(q.mul_vec3(v).to_array())
}

fn reference(i: Input) -> [f64; 3] {
    // Expand the rotation into matrix rows in f64, independently of the f32 cross products.
    let [x, y, z, w] = [i.q.x, i.q.y, i.q.z, i.q.w].map(f64::from);
    let [vx, vy, vz] = i.v.to_array().map(f64::from);
    [
        (1.0 - 2.0 * (y * y + z * z)) * vx + 2.0 * (x * y - z * w) * vy + 2.0 * (x * z + y * w) * vz,
        2.0 * (x * y + z * w) * vx + (1.0 - 2.0 * (x * x + z * z)) * vy + 2.0 * (y * z - x * w) * vz,
        2.0 * (x * z - y * w) * vx + 2.0 * (y * z + x * w) * vy + (1.0 - 2.0 * (x * x + y * y)) * vz,
    ]
}

#[inline(never)]
fn measure(input: &[Input], output: &mut [V3], f: impl Fn(Input) -> V3, runs: usize) -> f64 {
    let start = Instant::now();
    let cpu = thread_cpu_ns();
    for _ in 0..runs {
        for (&i, out) in black_box(input).iter().zip(black_box(&mut *output)) {
            *out = f(i);
        }
        black_box(&*output);
    }
    let elapsed = cpu.map_or_else(|| start.elapsed().as_nanos() as u64, |start| thread_cpu_ns().unwrap() - start);
    elapsed as f64 / (runs * input.len()) as f64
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
    // SAFETY: Linux CLOCK_THREAD_CPUTIME_ID is 3 and `time` matches its writable 64-bit ABI.
    assert_eq!(unsafe { clock_gettime(3, &mut time) }, 0);
    Some(time.seconds as u64 * 1_000_000_000 + time.nanos as u64)
}

#[cfg(not(all(target_os = "linux", target_pointer_width = "64")))]
fn thread_cpu_ns() -> Option<u64> {
    None
}

struct Engine {
    name: &'static str,
    rotate: fn(Input) -> V3,
    sample: fn(&[Input], &mut [V3], usize) -> f64,
}

// Monomorphize once per kernel so the timer never pays per-query engine dispatch.
macro_rules! engine {
    ($name:literal, $rotate:expr) => {
        Engine { name: $name, rotate: $rotate, sample: |input, output, runs| measure(input, output, $rotate, runs) }
    };
}

const ENGINES: &[Engine] = &[
    engine!("previous", previous),
    engine!("integra", production),
    engine!("bevy", bevy),
    engine!("three_f32", research::three),
    engine!("playcanvas_f32", research::playcanvas),
    engine!("outer_cross", research::outer_cross),
    engine!("doubled_outer_axis", research::doubled_outer_axis),
    engine!("doubled_inner_axis", research::doubled_inner_axis),
    engine!("doubled_axis", research::doubled_axis),
    #[cfg(target_arch = "x86_64")]
    engine!("daisy", research::packed::<0>),
    #[cfg(target_arch = "x86_64")]
    engine!("daisy_ordered", research::packed::<1>),
    #[cfg(target_arch = "x86_64")]
    engine!("jolt", research::packed::<2>),
    #[cfg(target_arch = "x86_64")]
    engine!("jolt_ordered", research::packed::<3>),
    #[cfg(target_arch = "x86_64")]
    engine!("packed_outer_cross", research::packed::<4>),
];

fn median(values: &mut [f64]) -> f64 {
    values.sort_unstable_by(f64::total_cmp);
    values[values.len() / 2]
}

fn validate(input: &[Input], dataset: &str) {
    let mut worst = vec![0.0f64; ENGINES.len()];
    for &i in input {
        let expected = reference(i);
        for (engine, max) in ENGINES.iter().zip(&mut worst) {
            let got = (engine.rotate)(i).to_array();
            for (got, expected) in got.into_iter().zip(expected) {
                let error = (f64::from(got) - expected).abs();
                assert!(
                    error <= 1.5e-6 * f64::from(i.v.abs().max_element()),
                    "{dataset}/{}: {i:?} {error}",
                    engine.name
                );
                *max = max.max(error);
            }
        }
        assert_eq!(production(i).to_array().map(f32::to_bits), previous(i).to_array().map(f32::to_bits));
    }
    eprintln!("{dataset} max abs errors: {worst:?}");
}

fn export_fixture(file: &mut impl std::io::Write, inputs: &[Input]) {
    for &i in inputs {
        for f in [i.q.x, i.q.y, i.q.z, i.q.w].into_iter().chain(i.v.to_array()).chain(production(i).to_array()) {
            file.write_all(&f.to_le_bytes()).unwrap();
        }
    }
}

fn main() {
    let names = std::env::var("ROTATE_ENGINES").ok();
    let selected: Vec<_> = match &names {
        Some(names) => names.split(',').map(|name| ENGINES.iter().find(|e| e.name == name).expect(name)).collect(),
        None => ENGINES.iter().collect(),
    };
    let require_win = std::env::var_os("ROTATE_REQUIRE_WIN").is_some();
    if require_win {
        assert!(["integra", "bevy"].into_iter().all(|name| selected.iter().any(|e| e.name == name)));
    }
    let validate_only = std::env::var_os("ROTATE_VALIDATE_ONLY").is_some();
    assert!(!validate_only || !require_win);
    let mut export = std::env::args().nth(1).map(|path| std::io::BufWriter::new(std::fs::File::create(path).unwrap()));
    let mut losses = Vec::new();
    println!("dataset,count,engine,median_ns,mad_ns");
    for (distribution, dataset) in DATASETS.into_iter().enumerate() {
        validate(&fixture(200_000, distribution, 0x123456789), dataset);
        let inputs = fixture(MAX, distribution, 0x987654321);
        validate(&inputs, dataset);
        if let Some(file) = &mut export {
            export_fixture(file, &inputs);
        }
        if validate_only {
            continue;
        }
        for count in [1, 32, 4096, MAX] {
            let input = &inputs[..count];
            let mut output = vec![V3::ZERO; count];
            let mut runs = vec![1; selected.len()];
            for (engine, n) in selected.iter().zip(&mut runs) {
                while (engine.sample)(input, &mut output, *n) * ((*n * count) as f64) < 20e6 {
                    *n *= 2;
                }
            }
            let mut times = vec![Vec::new(); selected.len()];
            for round in 0..15 {
                for offset in 0..selected.len() {
                    let e = (round + offset) % selected.len();
                    times[e].push((selected[e].sample)(input, &mut output, runs[e]));
                }
            }
            let mut medians = Vec::with_capacity(selected.len());
            for (engine, ts) in selected.iter().zip(&mut times) {
                let m = median(ts);
                let mad = median(&mut ts.iter().map(|x| (x - m).abs()).collect::<Vec<_>>());
                medians.push((engine.name, m));
                println!("{dataset},{count},{},{m:.3},{mad:.3}", engine.name);
            }
            if require_win {
                let get = |name| medians.iter().find(|(engine, _)| *engine == name).unwrap().1;
                if get("integra") >= get("bevy") {
                    losses.push(format!("{dataset}/{count}: {:.3} >= {:.3} ns", get("integra"), get("bevy")));
                }
            }
        }
    }
    let edges = edge_fixture(MAX);
    for &i in &edges {
        for (got, before) in production(i).to_array().into_iter().zip(previous(i).to_array()) {
            assert!(got.is_nan() && before.is_nan() || got.to_bits() == before.to_bits(), "{i:?}: {got} vs {before}");
        }
    }
    if let Some(mut file) = export {
        use std::io::Write;
        export_fixture(&mut file, &edges);
        file.flush().unwrap();
    }
    assert!(losses.is_empty(), "native losses:\n{}", losses.join("\n"));
}
