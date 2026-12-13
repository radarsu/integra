//! Deterministic sine/cosine: the oldest production, production, Bevy's actual API and the
//! production before the folded quadrant table (`before_fold`).
//! cargo run --release --manifest-path bench/Cargo.toml --bin deterministic_trig
//! Add --verify for 2^24 full-domain samples: 1-ULP accuracy below 8192 radians, `before_fold` bits
//! everywhere, the oldest fallback bits, and a cross-target output checksum. --verify-exhaustive
//! applies the same checks to all 2^32 inputs on every core.
//! 21 rotated, warmed samples of >=100 ms, ns per angle, allocation outside timing.
//! Linux x64 uses thread CPU time; other targets use wall time.
//! TRIG_COUNTS optionally selects 1,32,65536; default: all three batch sizes.
use integra_kernel::math::sin_cos;
use std::hint::black_box;
use std::time::{Duration, Instant};
#[path = "deterministic_trig/before_fold.rs"]
mod before_fold;
#[path = "deterministic_trig/previous.rs"]
mod previous;
#[path = "deterministic_trig/samples.rs"]
mod samples;
fn fixture(scale: f32, mixed: bool) -> Vec<f32> {
    let mut seed = 17u32;
    (0..65536)
        .map(|_| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let scale = if mixed && seed & 128 == 0 { 0.5 } else { scale };
            ((seed >> 8) as f32 / 16777216.0 * 2.0 - 1.0) * scale
        })
        .collect()
}
fn checked(x: f32) -> u64 {
    let before = previous::sin_cos(x);
    let after = sin_cos(x);
    let bits = |v: (f32, f32)| [v.0.to_bits(), v.1.to_bits()];
    // The folded quadrant table returns the frozen bits everywhere, NaN payloads included.
    assert_eq!(bits(after), bits(before_fold::sin_cos(x)), "input {:08x}", x.to_bits());
    if x.abs() < 8192.0 {
        let exact = (f64::from(x).sin() as f32, f64::from(x).cos() as f32);
        let ulps = |a: f32, b: f32| if a == b { 0 } else { a.to_bits().abs_diff(b.to_bits()) };
        assert!(ulps(after.0, exact.0) <= 1 && ulps(after.1, exact.1) <= 1, "input {:08x}", x.to_bits());
        if x == 0.0 {
            assert_eq!(after.0.to_bits(), 0);
        }
    } else {
        assert_eq!(bits(before), bits(after), "input {:08x}", x.to_bits());
    }
    (u64::from(after.0.to_bits()) << 32) | u64::from(after.1.to_bits())
}
// Engine dispatch is outside the clock. Each engine has an independent compiled loop,
// including repetitions at count=1, with identical input barriers and output stores.
#[inline(never)]
fn sample<const ENGINE: usize>(input: &[f32], out: &mut [(f32, f32)], iterations: usize) -> f64 {
    let now = Instant::now();
    let cpu = thread_cpu_ns();
    for _ in 0..iterations {
        for (&x, o) in black_box(input).iter().zip(black_box(&mut *out)) {
            *o = match ENGINE {
                0 => previous::sin_cos(x),
                1 => sin_cos(x),
                2 => bevy_math::ops::sin_cos(x),
                3 => before_fold::sin_cos(x),
                _ => unreachable!(),
            };
        }
        black_box(&*out);
    }
    let spent = cpu.map_or_else(|| now.elapsed().as_nanos() as f64, |t| (thread_cpu_ns().unwrap() - t) as f64);
    spent / iterations as f64
}
fn sample_engine(e: usize, input: &[f32], out: &mut [(f32, f32)], iterations: usize) -> f64 {
    match e {
        0 => sample::<0>(input, out, iterations),
        1 => sample::<1>(input, out, iterations),
        2 => sample::<2>(input, out, iterations),
        3 => sample::<3>(input, out, iterations),
        _ => unreachable!(),
    }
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
    // SAFETY: Linux's CLOCK_THREAD_CPUTIME_ID is 3. The writable structure matches the
    // 64-bit Linux timespec ABI, and the return value is checked before using it.
    assert_eq!(unsafe { clock_gettime(3, &mut time) }, 0, "thread CPU clock");
    Some(time.seconds as u64 * 1_000_000_000 + time.nanos as u64)
}

#[cfg(not(all(target_os = "linux", target_pointer_width = "64")))]
fn thread_cpu_ns() -> Option<u64> {
    None
}

fn median(v: &mut [f64]) -> f64 {
    v.sort_unstable_by(f64::total_cmp);
    v[v.len() / 2]
}

fn measure(input: &[f32], out: &mut [(f32, f32)]) -> Vec<(f64, f64)> {
    let mut iterations = [1; 4];
    for (e, n) in iterations.iter_mut().enumerate() {
        let now = Instant::now();
        while now.elapsed() < Duration::from_millis(50) {
            sample_engine(e, input, out, 1);
        }
        while sample_engine(e, input, out, *n) * (*n as f64) < 100e6 {
            *n *= 2;
        }
    }
    let mut samples: [Vec<f64>; 4] = std::array::from_fn(|_| vec![]);
    for s in 0..21 {
        for k in 0..4 {
            let e = (s + k) % 4;
            samples[e].push(sample_engine(e, input, out, iterations[e]) / input.len() as f64);
        }
    }
    samples
        .into_iter()
        .map(|mut s| {
            let m = median(&mut s);
            let mad = median(&mut s.iter().map(|v| (v - m).abs()).collect::<Vec<_>>());
            (m, mad)
        })
        .collect()
}

fn main() {
    if std::env::args().any(|arg| arg == "--verify-exhaustive") {
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get()) as u64;
        let chunk = (1u64 << 32).div_ceil(threads);
        std::thread::scope(|scope| {
            for t in 0..threads {
                scope.spawn(move || {
                    for bits in t * chunk..((t + 1) * chunk).min(1 << 32) {
                        checked(f32::from_bits(bits as u32));
                    }
                });
            }
        });
        println!("verified,4294967296_inputs,before_fold_bits,one_ulp_below_8192");
        return;
    }
    if std::env::args().any(|arg| arg == "--verify") {
        println!("verified,16777216_full_domain_samples,checksum,{:016x}", samples::checksum(checked));
        return;
    }
    println!("timer,{}", if thread_cpu_ns().is_some() { "thread_cpu_ns" } else { "wall_ns" });
    println!("case,count,engine,ns_per_angle,mad");
    let counts = std::env::var("TRIG_COUNTS").unwrap_or_else(|_| "1,32,65536".into());
    let counts: Vec<usize> = counts.split(',').map(|n| n.parse().unwrap()).collect();
    assert!(!counts.is_empty() && counts.iter().all(|n| [1, 32, 65536].contains(n)));
    for (name, scale) in [("small", 0.5), ("yaw", std::f32::consts::PI), ("wide", 2000.0), ("mixed", 2000.0)] {
        let input = fixture(scale, name == "mixed");
        for &x in &input {
            checked(x);
            let exact = (f64::from(x).sin() as f32, f64::from(x).cos() as f32);
            let got = sin_cos(x);
            assert!((got.0 - exact.0).abs() < 1e-7 && (got.1 - exact.1).abs() < 1e-7);
        }
        let mut out = vec![(0.0, 0.0); input.len()];
        for &n in &counts {
            for (engine, (ns, mad)) in
                ["previous", "production", "bevy", "before_fold"].into_iter().zip(measure(&input[..n], &mut out[..n]))
            {
                println!("{name},{n},{engine},{ns:.3},{mad:.3}");
            }
        }
    }
}
