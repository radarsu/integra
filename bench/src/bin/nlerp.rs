//! Normalized quaternion interpolation: production, actual Bevy API (and Bevy at production's
//! guarantee), the previous production kernel and rejected research.
//! cargo run --release --manifest-path bench/Cargo.toml --bin nlerp
//! NLERP_ENGINES selects names; NLERP_VALIDATE_ONLY skips timings; NLERP_ROUNDS sets the
//! interleaved samples (default 15). Rows blend each pair by its own t, then (`_shared`) a whole
//! batch by one t passed by value, as `Sample::blend` does. With a path argument it writes the WASM arena's cases and
//! production's bits for them instead (see nlerp/wasm.rs).
//! All engines pay input packing and output stores. Independent compiled loops,
//! 15 rotated samples of >=20ms thread CPU time, median and MAD in ns/quaternion.
//! Practice surveyed: Unity.Mathematics quaternion.nlerp (hemisphere XOR + normalize),
//! pinned glam 0.33.12 Quat::lerp / Vec4::normalize_or, PlayCanvas Quat.lerp and
//! AnimBlend.blendQuat, three.js Quaternion.slerpFlat's lerp branch, and Frechette's
//! normalization accuracy analysis: https://nfrechette.github.io/2017/08/30/math_accuracy_quat/
//! Per call, x86 nlerp is bound by its vector adds and shuffles (they share two ports on the
//! measured cores; multiplies, logic, the divider's issue and stores do not), so production keeps
//! them at 11 (Bevy: 12) and shortens the chain; the identity guard is the rest. With a shared t
//! the broadcasts leave the loop: production 10, Bevy 9 (its a·(1 − t) needs no subtract). See
//! bench/optimizations/quaternions.md for the port probes and every form below.
use integra_model::{Quat, V3};
use std::{hint::black_box, time::Instant};

#[derive(Clone, Copy)]
struct Input {
    a: Quat,
    b: Quat,
    t: f32,
}

#[inline(always)]
fn production(i: Input) -> Quat {
    i.a.nlerp(i.b, i.t)
}

// The previous production kernel (van-2w64, snail-cmwe): lerp as a + (±b − a)·t, guard before
// the division. Frozen as the baseline.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
fn previous(i: Input) -> Quat {
    use std::arch::x86_64::*;
    // SAFETY: SSE2 is baseline on x86_64; loads and stores go through local arrays.
    unsafe {
        let a = _mm_loadu_ps([i.a.x, i.a.y, i.a.z, i.a.w].as_ptr());
        let b = _mm_loadu_ps([i.b.x, i.b.y, i.b.z, i.b.w].as_ptr());
        let b = _mm_xor_ps(b, _mm_and_ps(sum(_mm_mul_ps(a, b)), _mm_set1_ps(-0.0)));
        let q = _mm_add_ps(a, _mm_mul_ps(_mm_sub_ps(b, a), _mm_set1_ps(i.t)));
        let square = sum(_mm_mul_ps(q, q));
        if !normalizable(_mm_cvtsi128_si32(_mm_castps_si128(square)) as u32) {
            return Quat::IDENTITY;
        }
        unpack(_mm_div_ps(q, _mm_sqrt_ps(square)))
    }
}

#[cfg(target_arch = "x86_64")]
use std::arch::x86_64::__m128;

/// Pairwise sum, (x + z) + (y + w), broadcast to every lane.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
unsafe fn sum(v: __m128) -> __m128 {
    use std::arch::x86_64::*;
    unsafe {
        let s = _mm_add_ps(v, _mm_shuffle_ps::<0x4e>(v, v));
        _mm_add_ps(s, _mm_shuffle_ps::<0xb1>(s, s))
    }
}

#[cfg(target_arch = "x86_64")]
#[inline(always)]
unsafe fn unpack(v: __m128) -> Quat {
    let mut out = [0.0f32; 4];
    unsafe { std::arch::x86_64::_mm_storeu_ps(out.as_mut_ptr(), v) };
    Quat { x: out[0], y: out[1], z: out[2], w: out[3] }
}

/// `normalize()`'s rule on a squared length's bits (production's `normalizable`, pinned there).
#[inline(always)]
fn normalizable(square: u32) -> bool {
    const LOW: u32 = 0x2b8c_bcce;
    square.wrapping_sub(LOW) < f32::INFINITY.to_bits() - LOW
}

/// Production's split lerp, before normalization.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
unsafe fn split(i: Input) -> __m128 {
    use std::arch::x86_64::*;
    unsafe {
        let a = _mm_loadu_ps([i.a.x, i.a.y, i.a.z, i.a.w].as_ptr());
        let b = _mm_loadu_ps([i.b.x, i.b.y, i.b.z, i.b.w].as_ptr());
        let t = _mm_set1_ps(i.t);
        let near = _mm_sub_ps(a, _mm_mul_ps(a, t));
        _mm_add_ps(near, _mm_xor_ps(_mm_mul_ps(b, t), _mm_and_ps(sum(_mm_mul_ps(a, b)), _mm_set1_ps(-0.0))))
    }
}

// Research, all on production's split lerp. `unguarded`: no identity fallback (Bevy's contract),
// the floor the guard is measured against. `guard_first`: the guard before the division (the
// compiler then selects between two registers on every call). `branchless`: the rule as a
// biased signed compare on the lanes, blended with the identity. `ordered`: one comiss on
// s·((s·0) | 1), NaN for every non-finite s. `fenced`: production's guard with a compiler fence on
// the identity path, which keeps the guard a branch with no select copies (level with production
// in the quiet run). `complement`: Bevy's lerp shape a·(1 − t) + ±(b·t) (other bits; one add fewer
// when t is shared, one shuffle and a subtract more when it is not). `complement_lanes`
// (sub-phone-xvnq): `complement` with 1 − t taken in the lanes after the broadcast; LLVM folds it
// back into a scalar subtract and a second broadcast, so it compiles to `complement`'s loop.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
fn research<const FORM: u32>(i: Input) -> Quat {
    use std::arch::x86_64::*;
    // SAFETY: SSE2 is baseline on x86_64.
    unsafe {
        let q = if FORM == 5 {
            // `complement`: Bevy's lerp shape, a·(1 − t) + ±(b·t), so a shared t hoists both factors.
            let a = _mm_loadu_ps([i.a.x, i.a.y, i.a.z, i.a.w].as_ptr());
            let b = _mm_loadu_ps([i.b.x, i.b.y, i.b.z, i.b.w].as_ptr());
            let t = _mm_set1_ps(i.t);
            let u = _mm_set1_ps(1.0 - i.t);
            _mm_add_ps(
                _mm_mul_ps(a, u),
                _mm_xor_ps(_mm_mul_ps(b, t), _mm_and_ps(sum(_mm_mul_ps(a, b)), _mm_set1_ps(-0.0))),
            )
        } else if FORM == 6 {
            // `complement_lanes`: as `complement`, 1 − t taken in the lanes after the broadcast, so an
            // own t needs one broadcast (LLVM may fold it back to a scalar subtract and two).
            let a = _mm_loadu_ps([i.a.x, i.a.y, i.a.z, i.a.w].as_ptr());
            let b = _mm_loadu_ps([i.b.x, i.b.y, i.b.z, i.b.w].as_ptr());
            let t = _mm_set1_ps(i.t);
            let u = _mm_sub_ps(_mm_set1_ps(1.0), t);
            _mm_add_ps(
                _mm_mul_ps(a, u),
                _mm_xor_ps(_mm_mul_ps(b, t), _mm_and_ps(sum(_mm_mul_ps(a, b)), _mm_set1_ps(-0.0))),
            )
        } else {
            split(i)
        };
        let square = sum(_mm_mul_ps(q, q));
        let bits = _mm_cvtsi128_si32(_mm_castps_si128(square)) as u32;
        match FORM {
            0 => unpack(_mm_div_ps(q, _mm_sqrt_ps(square))),
            1 => {
                if !normalizable(bits) {
                    return Quat::IDENTITY;
                }
                unpack(_mm_div_ps(q, _mm_sqrt_ps(square)))
            }
            2 => {
                const LOW: u32 = 0x2b8c_bcce;
                let biased =
                    _mm_add_epi32(_mm_castps_si128(square), _mm_set1_epi32(0x8000_0000u32.wrapping_sub(LOW) as i32));
                let limit = _mm_set1_epi32(((0x7f80_0000 - LOW) ^ 0x8000_0000) as i32);
                let valid = _mm_castsi128_ps(_mm_cmpgt_epi32(limit, biased));
                let out = _mm_div_ps(q, _mm_sqrt_ps(square));
                unpack(_mm_or_ps(_mm_and_ps(out, valid), _mm_andnot_ps(valid, _mm_setr_ps(0.0, 0.0, 0.0, 1.0))))
            }
            4 | 5 | 6 => {
                let out = unpack(_mm_div_ps(q, _mm_sqrt_ps(square)));
                if !normalizable(bits) {
                    core::hint::cold_path();
                    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
                    return Quat::IDENTITY;
                }
                out
            }
            _ => {
                let finite = _mm_or_ps(_mm_mul_ss(square, _mm_setzero_ps()), _mm_set_ss(1.0));
                let out = unpack(_mm_div_ps(q, _mm_sqrt_ps(square)));
                if _mm_comige_ss(_mm_mul_ss(square, finite), _mm_set_ss(f32::from_bits(0x2b8c_bcce))) == 0 {
                    return Quat::IDENTITY;
                }
                out
            }
        }
    }
}

#[inline(always)]
fn bevy(i: Input) -> Quat {
    let a = bevy_math::Quat::from_xyzw(i.a.x, i.a.y, i.a.z, i.a.w);
    let b = bevy_math::Quat::from_xyzw(i.b.x, i.b.y, i.b.z, i.b.w);
    let q = a.lerp(b, i.t);
    Quat { x: q.x, y: q.y, z: q.z, w: q.w }
}

// Bevy at production's guarantee: `Quat::lerp`'s own arithmetic (glam's hemisphere bias and
// `self·(1 − s) + end·s`), normalized by glam's `Vec4::normalize_or` with the identity.
#[inline(always)]
fn bevy_guarded(i: Input) -> Quat {
    use bevy_math::Vec4;
    let a = Vec4::new(i.a.x, i.a.y, i.a.z, i.a.w);
    let b = Vec4::new(i.b.x, i.b.y, i.b.z, i.b.w);
    let b = if a.dot(b).is_sign_negative() { -b } else { b };
    let q = (a * (1.0 - i.t) + b * i.t).normalize_or(Vec4::W);
    Quat { x: q.x, y: q.y, z: q.z, w: q.w }
}

struct Random(u64);
impl Random {
    fn unit(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1);
        (self.0 >> 40) as f32 * (1.0 / 16777216.0)
    }

    fn quat(&mut self) -> Quat {
        Quat {
            x: 2.0 * self.unit() - 1.0,
            y: 2.0 * self.unit() - 1.0,
            z: 2.0 * self.unit() - 1.0,
            w: 2.0 * self.unit() - 1.0,
        }
        .normalize()
    }
}

fn fixture(n: usize, kind: usize, seed: u64) -> Vec<Input> {
    let mut r = Random(seed);
    (0..n)
        .map(|j| {
            let a = r.quat();
            let b = match kind {
                1 => {
                    let axis = V3::new(2.0 * r.unit() - 1.0, 2.0 * r.unit() - 1.0, 2.0 * r.unit() - 1.0).normalize();
                    let q = (a * Quat::from_axis_angle(axis, r.unit() * 0.05)).normalize();
                    let sign = if j & 1 == 0 { 1.0 } else { -1.0 };
                    Quat { x: q.x * sign, y: q.y * sign, z: q.z * sign, w: q.w * sign }
                }
                2 => Quat { x: -a.x, y: -a.y, z: -a.z, w: -a.w },
                _ => r.quat(),
            };
            Input { a, b, t: r.unit() }
        })
        .collect()
}

fn reference(i: Input) -> [f64; 4] {
    let a = [i.a.x, i.a.y, i.a.z, i.a.w].map(f64::from);
    let b = [i.b.x, i.b.y, i.b.z, i.b.w].map(f64::from);
    // Follow production's f32 hemisphere decision: the sign bit of the pairwise dot.
    let dot = (i.a.x * i.b.x + i.a.z * i.b.z) + (i.a.y * i.b.y + i.a.w * i.b.w);
    let sign = if dot.is_sign_negative() { -1.0 } else { 1.0 };
    let q: [f64; 4] = std::array::from_fn(|k| a[k] + (sign * b[k] - a[k]) * f64::from(i.t));
    let length = q.iter().map(|v| v * v).sum::<f64>().sqrt();
    q.map(|v| v / length)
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
    // SAFETY: 64-bit Linux timespec ABI, writable structure, checked return code.
    assert_eq!(unsafe { clock_gettime(3, &mut t) }, 0);
    Some(t.seconds as u64 * 1_000_000_000 + t.nanos as u64)
}

#[cfg(not(all(target_os = "linux", target_pointer_width = "64")))]
fn cpu() -> Option<u64> {
    None
}

/// One run times every quaternion of `input`; with `SHARED`, all of them blend by one `t` (loaded once a
/// run, as `Sample::blend` does), otherwise each by its own.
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

/// The blend factor of the shared rows.
const SHARED_T: f32 = 0.37;

/// A batch blended by one `t`, taken as an argument (in a register, as `Sample::blend` has it).
#[inline(never)]
fn blend(input: &[Input], output: &mut [Quat], t: f32, f: &impl Fn(Input) -> Quat) {
    for (&i, o) in input.iter().zip(output) {
        *o = f(Input { t, ..i });
    }
}

fn sample(e: usize, i: &[Input], o: &mut [Quat], runs: usize, shared: bool) -> f64 {
    macro_rules! measure {
        ($i:expr, $o:expr, $runs:expr, $f:expr) => {
            if shared { measure::<true>($i, $o, $runs, $f) } else { measure::<false>($i, $o, $runs, $f) }
        };
    }
    match e {
        0 => measure!(i, o, runs, production),
        1 => measure!(i, o, runs, bevy),
        2 => measure!(i, o, runs, bevy_guarded),
        #[cfg(target_arch = "x86_64")]
        3 => measure!(i, o, runs, previous),
        #[cfg(target_arch = "x86_64")]
        4 => measure!(i, o, runs, research::<0>),
        #[cfg(target_arch = "x86_64")]
        5 => measure!(i, o, runs, research::<1>),
        #[cfg(target_arch = "x86_64")]
        6 => measure!(i, o, runs, research::<2>),
        #[cfg(target_arch = "x86_64")]
        7 => measure!(i, o, runs, research::<3>),
        #[cfg(target_arch = "x86_64")]
        8 => measure!(i, o, runs, research::<4>),
        #[cfg(target_arch = "x86_64")]
        9 => measure!(i, o, runs, research::<5>),
        #[cfg(target_arch = "x86_64")]
        10 => measure!(i, o, runs, research::<6>),
        _ => unreachable!(),
    }
}

fn median(v: &mut [f64]) -> f64 {
    v.sort_unstable_by(f64::total_cmp);
    v[v.len() / 2]
}

fn bits(q: Quat) -> [u32; 4] {
    [q.x, q.y, q.z, q.w].map(f32::to_bits)
}

fn main() {
    if let Some(path) = std::env::args_os().nth(1) {
        return export(&path);
    }
    const NAMES: &[&str] = &[
        "production",
        "bevy",
        "bevy_guarded",
        #[cfg(target_arch = "x86_64")]
        "previous",
        #[cfg(target_arch = "x86_64")]
        "unguarded",
        #[cfg(target_arch = "x86_64")]
        "guard_first",
        #[cfg(target_arch = "x86_64")]
        "branchless",
        #[cfg(target_arch = "x86_64")]
        "ordered",
        #[cfg(target_arch = "x86_64")]
        "fenced",
        #[cfg(target_arch = "x86_64")]
        "complement",
        #[cfg(target_arch = "x86_64")]
        "complement_lanes",
    ];
    let selection = std::env::var("NLERP_ENGINES").ok();
    if let Some(s) = &selection {
        for n in s.split(',') {
            assert!(NAMES.contains(&n), "unknown engine {n}");
        }
    }
    let rounds: usize = std::env::var("NLERP_ROUNDS").map_or(15, |r| r.parse().expect("NLERP_ROUNDS"));
    let selected: Vec<_> =
        (0..NAMES.len()).filter(|&e| selection.as_ref().is_none_or(|s| s.split(',').any(|n| n == NAMES[e]))).collect();
    assert!(!selected.is_empty());
    println!("dataset,count,engine,median_ns,mad_ns,max_component_error,max_norm_error");
    for (kind, name) in ["wide", "near", "opposed"].into_iter().enumerate() {
        let validation = fixture(200_000, kind, 0xc4578);
        let mut errors = vec![[0.0f64; 2]; NAMES.len()];
        for &e in &selected {
            let mut output = vec![Quat::IDENTITY; validation.len()];
            sample(e, &validation, &mut output, 1, false);
            for (&i, &q) in validation.iter().zip(&output) {
                let values = [q.x, q.y, q.z, q.w].map(f64::from);
                let norm = (values.iter().map(|v| v * v).sum::<f64>() - 1.0).abs();
                let component = values.into_iter().zip(reference(i)).map(|(v, r)| (v - r).abs()).fold(0.0f64, f64::max);
                assert!(norm < 5e-7 && component < 4e-7, "{} {name}: norm {norm} component {component}", NAMES[e]);
                if (4..9).contains(&e) {
                    // These research forms differ from production only in the guard.
                    assert_eq!(bits(q), bits(production(i)), "{} bits", NAMES[e]);
                }
                errors[e][0] = errors[e][0].max(component);
                errors[e][1] = errors[e][1].max(norm);
            }
        }
        eprintln!("{name}: 200000 independent f64 oracle cases checked");
        if std::env::var_os("NLERP_VALIDATE_ONLY").is_some() {
            continue;
        }
        let fixtures = fixture(4096, kind, 0xb8513);
        // Each quaternion by its own t, then (`shared`) a whole batch by one, as `Sample::blend` does.
        for (count, shared) in [(1, false), (32, false), (4096, false), (32, true), (4096, true)] {
            let input = &fixtures[..count];
            let mut output = vec![Quat::IDENTITY; count];
            let mut runs = vec![1; NAMES.len()];
            for &e in &selected {
                while sample(e, input, &mut output, runs[e], shared) * count as f64 * (runs[e] as f64) < 20e6 {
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
            for &e in &selected {
                let m = median(&mut times[e]);
                let mad = median(&mut times[e].iter().map(|v| (v - m).abs()).collect::<Vec<_>>());
                let label = if shared { format!("{name}_shared") } else { name.to_owned() };
                println!("{label},{count},{},{m:.3},{mad:.3},{:.3e},{:.3e}", NAMES[e], errors[e][0], errors[e][1]);
            }
        }
    }
}

/// The WASM arena's cases and production's bits for them (bench/js/nlerp.mjs reads the file):
/// sections of `[tag, n, n × (a, b, t, nlerp bits)]` as little-endian u32. Tag 0: validation (the
/// three distributions, and them scaled by one power of two in 2^-60..2^60 with t in [0, 1.5));
/// 1–3: the wide, near and opposed timing fixtures; 4: degenerate inputs whose result must be
/// exactly the identity; 5: a and b scaled independently, where any f32 lerp cancels (a ≫ b,
/// t ≈ 1), so the JS oracle bounds the error relative to the inputs' size.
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
    let mut validation: Vec<_> = (0..3).flat_map(|kind| fixture(200_000, kind, 0xc4578)).collect();
    let scale = |q: Quat, s: f32| Quat { x: q.x * s, y: q.y * s, z: q.z * s, w: q.w * s };
    let mut independent = Vec::new();
    for (j, mut i) in (0..3).flat_map(|kind| fixture(100_000, kind, 0x5ca1e + kind as u64)).enumerate() {
        let sa = 2.0f32.powi((j % 121) as i32 - 60);
        let sb = if j % 2 == 0 { sa } else { 2.0f32.powi(((j * 17) % 121) as i32 - 60) };
        i.a = scale(i.a, sa);
        i.b = scale(i.b, sb);
        i.t *= 1.5;
        if j % 2 == 0 { validation.push(i) } else { independent.push(i) }
    }
    section(0, &validation);
    section(5, &independent);
    for kind in 0..3 {
        section(kind as u32 + 1, &fixture(4096, kind, 0xb8513));
    }
    let q = Quat::from_axis_angle(V3::new(0.6, 0.0, 0.8), 1.0);
    let splat = |v: f32, n: usize| {
        let c = |k: usize| if k < n { v } else { 0.0 };
        Quat { x: c(0), y: c(1), z: c(2), w: c(3) }
    };
    let mut degenerate = Vec::new();
    for t in [0.0, 0.5, 1.0, 1.5] {
        for n in 1..=4 {
            for v in [0.0, 1e-20, -1e-20] {
                degenerate.push(Input { a: splat(v, n), b: splat(v, n), t });
            }
            for v in [3e38, -3e38, f32::INFINITY, -f32::INFINITY, f32::NAN] {
                // A finite 3e38 drops out of a − a·1 and of b·0, leaving q.
                if v.is_nan() || v.is_infinite() || t != 1.0 {
                    degenerate.push(Input { a: splat(v, n), b: q, t });
                }
                if v.is_nan() || v.is_infinite() || t != 0.0 {
                    degenerate.push(Input { a: q, b: splat(v, n), t });
                }
                degenerate.push(Input { a: splat(v, n), b: splat(v, n), t });
            }
        }
    }
    degenerate.push(Input { a: q, b: q, t: f32::NAN });
    degenerate.push(Input { a: q, b: Quat::IDENTITY, t: f32::NAN });
    section(4, &degenerate);
    std::fs::write(path, bytes).unwrap();
    eprintln!(
        "exported {} validation, {} independently scaled and {} degenerate cases",
        validation.len(),
        independent.len(),
        degenerate.len()
    );
}
