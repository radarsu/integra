//! Quaternion SLERP: production (Eberly's angle-reduced polynomial), `eberly` (production frozen, the
//! reference of the research forms in slerp/previous.rs, all rejected), the older previous algorithm
//! (acos and three sines) and Bevy 0.20.1's actual `Quat::slerp` (glam 0.33.12). From integra/:
//! `cargo run --release --manifest-path bench/Cargo.toml --bin slerp` (shipping release profile).
//! With a path argument it writes the WASM arena's cases and production's bits for them instead
//! (bench/src/bin/slerp/wasm.rs, bench/js/slerp.mjs compare three.js and PlayCanvas there).
//! SLERP_ENGINES selects names, SLERP_ROUNDS the interleaved samples (default 15),
//! SLERP_VALIDATE_ONLY skips the timings.
//!
//! Checks before timing: every engine against an independent f64 oracle on 100,000 cases per
//! distribution (component and squared-norm error < 1e-6; the oracle normalizes the lerp where
//! production's dot exceeds 0.9995, a true slerp elsewhere). Timing: every engine pays the same
//! input reads and four output stores, in its own compiled loop (`measure`, never inlined), 15
//! rotated samples of at least 20 ms of thread CPU time; median and MAD in ns per quaternion.
//! Wide: both rotations uniform on the 3-sphere (both hemispheres); near: at most 0.05 radians
//! apart, either sign; mixed: three near to one wide. Rows blend each pair by its own t, or
//! (`_shared`) a whole batch by one t loaded once a run, as `Pose::blend` does.

use std::hint::black_box;
use std::time::Instant;

use integra_model::Quat;

#[path = "slerp/previous.rs"]
mod previous;

#[derive(Clone, Copy)]
struct Input {
    a: Quat,
    b: Quat,
    t: f32,
}

#[inline(always)]
fn production(i: Input) -> Quat {
    i.a.slerp(i.b, i.t)
}

#[inline(always)]
fn previous(i: Input) -> Quat {
    previous::previous(i.a, i.b, i.t)
}

#[inline(always)]
fn eberly(i: Input) -> Quat {
    previous::eberly(i.a, i.b, i.t)
}

#[inline(always)]
fn bevy(i: Input) -> Quat {
    let (a, b) = (i.a, i.b);
    let q = bevy_math::Quat::from_xyzw(a.x, a.y, a.z, a.w).slerp(bevy_math::Quat::from_xyzw(b.x, b.y, b.z, b.w), i.t);
    Quat { x: q.x, y: q.y, z: q.z, w: q.w }
}

struct Random(u32);
impl Random {
    fn unit(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1664525).wrapping_add(1013904223);
        (self.0 >> 8) as f32 / (1u32 << 24) as f32
    }

    // Shoemake's uniform distribution on the unit 3-sphere, including both hemispheres.
    fn quat(&mut self) -> Quat {
        let u = self.unit();
        let r = (1.0 - u).sqrt();
        let s = u.sqrt();
        let (x, y) = (std::f32::consts::TAU * self.unit()).sin_cos();
        let (z, w) = (std::f32::consts::TAU * self.unit()).sin_cos();
        Quat { x: r * x, y: r * y, z: s * z, w: s * w }.normalize()
    }
}

fn fixture(n: usize, kind: usize, seed: u32) -> Vec<Input> {
    let mut random = Random(seed);
    (0..n)
        .map(|i| {
            let a = random.quat();
            let mut b = random.quat();
            if kind == 1 || (kind == 2 && i % 4 != 0) {
                let axis = integra_model::V3::new(b.x, b.y, b.z).normalize();
                b = (a * Quat::from_axis_angle(axis, random.unit() * 0.05)).normalize();
                if random.unit() < 0.5 {
                    b = Quat { x: -b.x, y: -b.y, z: -b.z, w: -b.w };
                }
            }
            Input { a, b, t: random.unit() }
        })
        .collect()
}

fn reference(p: &Input) -> [f64; 4] {
    fn unit(q: Quat) -> [f64; 4] {
        let q = [q.x, q.y, q.z, q.w].map(f64::from);
        let length = q.iter().map(|v| v * v).sum::<f64>().sqrt();
        q.map(|v| v / length)
    }
    let a = unit(p.a);
    let mut b = unit(p.b);
    let mut d = a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
    if d < 0.0 {
        d = -d;
        b = b.map(|v| -v);
    }
    let t = f64::from(p.t);
    if p.a.dot(p.b).abs() > 0.9995 {
        let q = std::array::from_fn::<_, 4, _>(|i| a[i] + (b[i] - a[i]) * t);
        let length = q.iter().map(|v| v * v).sum::<f64>().sqrt();
        q.map(|v| v / length)
    } else {
        let theta = d.clamp(0.0, 1.0).acos();
        let x = ((1.0 - t) * theta).sin() / theta.sin();
        let y = (t * theta).sin() / theta.sin();
        std::array::from_fn(|i| a[i] * x + b[i] * y)
    }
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

/// The blend factor of the shared rows.
const SHARED_T: f32 = 0.37;

/// A batch blended by one `t`, taken as an argument (in a register, as `Sample::blend` has it).
#[inline(never)]
fn blend(input: &[Input], output: &mut [Quat], t: f32, f: &impl Fn(Input) -> Quat) {
    for (&i, o) in input.iter().zip(output) {
        *o = f(Input { t, ..i });
    }
}

#[inline(never)]
fn measure<const SHARED: bool>(input: &[Input], output: &mut [Quat], runs: usize, f: impl Fn(Input) -> Quat) -> f64 {
    let start = Instant::now();
    let clock = cpu();
    for _ in 0..runs {
        if SHARED {
            blend(black_box(input), black_box(&mut *output), black_box(SHARED_T), &f);
        } else {
            for (&i, o) in black_box(input).iter().zip(black_box(&mut *output)) {
                *o = f(i);
            }
        }
        black_box(&*output);
    }
    clock.map_or_else(|| start.elapsed().as_nanos() as f64, |t| (cpu().unwrap() - t) as f64)
        / runs as f64
        / input.len() as f64
}

const NAMES: [&str; 9] = [
    "production",
    "previous",
    "bevy",
    "eberly",
    "flip_first",
    "flip_select",
    "eberly_select",
    "near_select",
    "near_sign",
];

fn sample(e: usize, i: &[Input], o: &mut [Quat], runs: usize, shared: bool) -> f64 {
    macro_rules! measure {
        ($f:expr) => {
            if shared { measure::<true>(i, o, runs, $f) } else { measure::<false>(i, o, runs, $f) }
        };
    }
    match e {
        0 => measure!(production),
        1 => measure!(previous),
        2 => measure!(bevy),
        3 => measure!(eberly),
        4 => measure!(|i: Input| previous::form::<1>(i.a, i.b, i.t)),
        5 => measure!(|i: Input| previous::form::<2>(i.a, i.b, i.t)),
        6 => measure!(|i: Input| previous::form::<3>(i.a, i.b, i.t)),
        7 => measure!(|i: Input| previous::form::<4>(i.a, i.b, i.t)),
        8 => measure!(|i: Input| previous::form::<5>(i.a, i.b, i.t)),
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
    let selection = std::env::var("SLERP_ENGINES").ok();
    if let Some(s) = &selection {
        for n in s.split(',') {
            assert!(NAMES.contains(&n), "unknown engine {n}");
        }
    }
    let selected: Vec<_> =
        (0..NAMES.len()).filter(|&e| selection.as_ref().is_none_or(|s| s.split(',').any(|n| n == NAMES[e]))).collect();
    let rounds: usize = std::env::var("SLERP_ROUNDS").map_or(15, |r| r.parse().expect("SLERP_ROUNDS"));
    println!("dataset,count,engine,median_ns,mad_ns,max_component_error,max_norm2_error");
    for (kind, name) in ["wide", "near", "mixed"].into_iter().enumerate() {
        let validation = fixture(100_000, kind, 42);
        let mut errors = [[0.0f64; 2]; NAMES.len()];
        for &e in &selected {
            let mut output = vec![Quat::IDENTITY; validation.len()];
            sample(e, &validation, &mut output, 1, false);
            for (p, q) in validation.iter().zip(&output) {
                let q = [q.x, q.y, q.z, q.w].map(f64::from);
                for (actual, expected) in q.into_iter().zip(reference(p)) {
                    let error = (actual - expected).abs();
                    assert!(error < 1e-6, "{name}, {}: {actual} != {expected}", NAMES[e]);
                    errors[e][0] = errors[e][0].max(error);
                }
                let norm = (q.iter().map(|v| v * v).sum::<f64>() - 1.0).abs();
                assert!(norm < 1e-6, "{name}, {}: norm² error {norm}", NAMES[e]);
                errors[e][1] = errors[e][1].max(norm);
            }
        }
        for p in &validation {
            let bits = |q: Quat| [q.x, q.y, q.z, q.w].map(f32::to_bits);
            assert_eq!(bits(production(*p)), bits(eberly(*p)), "{name}: production bits changed");
            for f in [
                previous::form::<1>,
                previous::form::<2>,
                previous::form::<3>,
                previous::form::<4>,
                previous::form::<5>,
            ] {
                assert_eq!(bits(f(p.a, p.b, p.t)), bits(eberly(*p)), "{name}: research bits");
            }
        }
        eprintln!(
            "{name}: {} independent f64 oracle cases checked, production bit-identical to eberly",
            validation.len()
        );
        if std::env::var_os("SLERP_VALIDATE_ONLY").is_some() {
            continue;
        }
        let fixtures = fixture(4096, kind, 7);
        for (count, shared) in [(1, false), (32, false), (4096, false), (32, true), (4096, true)] {
            let input = &fixtures[..count];
            let mut output = vec![Quat::IDENTITY; count];
            let mut runs = [1; NAMES.len()];
            for &e in &selected {
                while sample(e, input, &mut output, runs[e], shared) * ((count * runs[e]) as f64) < 20e6 {
                    runs[e] *= 2;
                }
            }
            let mut times = vec![Vec::new(); NAMES.len()];
            for round in 0..rounds {
                for k in 0..selected.len() {
                    let e = selected[(k + round) % selected.len()];
                    times[e].push(sample(e, input, &mut output, runs[e], shared));
                }
            }
            let label = if shared { format!("{name}_shared") } else { name.to_owned() };
            for &e in &selected {
                let m = median(&mut times[e]);
                let mad = median(&mut times[e].iter().map(|v| (v - m).abs()).collect::<Vec<_>>());
                println!("{label},{count},{},{m:.3},{mad:.3},{:.3e},{:.3e}", NAMES[e], errors[e][0], errors[e][1]);
            }
        }
    }
}

/// The WASM arena's cases and production's bits for them (bench/js/slerp.mjs reads the file):
/// sections of `[tag, n, n × (a, b, t, slerp bits)]` as little-endian u32. Tag 0: validation (the
/// three distributions, 100,000 each); 1–3: the wide, near and mixed timing fixtures.
fn export(path: &std::ffi::OsStr) {
    let mut bytes = Vec::new();
    let mut section = |tag: u32, cases: &[Input]| {
        bytes.extend([tag, cases.len() as u32].iter().flat_map(|v| v.to_le_bytes()));
        for &i in cases {
            let q = production(i);
            let words = [i.a.x, i.a.y, i.a.z, i.a.w, i.b.x, i.b.y, i.b.z, i.b.w, i.t, q.x, q.y, q.z, q.w];
            bytes.extend(words.iter().flat_map(|v| v.to_bits().to_le_bytes()));
        }
    };
    let validation: Vec<_> = (0..3).flat_map(|kind| fixture(100_000, kind, 42)).collect();
    section(0, &validation);
    for kind in 0..3 {
        section(kind as u32 + 1, &fixture(4096, kind, 7));
    }
    std::fs::write(path, bytes).unwrap();
    eprintln!("exported {} validation cases and three timing fixtures", validation.len());
}
