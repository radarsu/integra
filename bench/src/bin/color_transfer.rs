//! Compare the CPU sRGB transfer curves and byte decoder on equal RGB batches. See OPTIMIZATIONS.md.

#[path = "color_transfer/common.rs"]
mod common;

use bevy_color::Srgba;
use common::{CASES, ENGINES, MAX, Op, Spread, fixture, map, reference, repeat, saturate, verify};

fn cpu_ns() -> u64 {
    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    {
        #[repr(C)]
        struct Timespec(i64, i64);
        unsafe extern "C" {
            fn clock_gettime(clock: i32, time: *mut Timespec) -> i32;
        }
        let mut time = Timespec(0, 0);
        // SAFETY: Linux's thread CPU clock is 3, and Timespec matches its 64-bit ABI.
        assert_eq!(unsafe { clock_gettime(3, &mut time) }, 0);
        time.0 as u64 * 1_000_000_000 + time.1 as u64
    }
    #[cfg(not(all(target_os = "linux", target_pointer_width = "64")))]
    {
        static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
        START.get_or_init(std::time::Instant::now).elapsed().as_nanos() as u64
    }
}

/// Bevy's own transfer functions. Bevy does not clamp, so the clamped cases charge it the same
/// saturation integra's contract applies.
#[inline(never)]
fn bevy(op: Op, clamp: bool, input: &[[u32; 3]], out: &mut [[f32; 3]], runs: usize) {
    match (op, clamp) {
        (Op::Decode, false) => map(input, out, runs, |x| Srgba::gamma_function(f32::from_bits(x))),
        (Op::Decode, true) => map(input, out, runs, |x| Srgba::gamma_function(saturate(f32::from_bits(x)))),
        (Op::Encode, false) => map(input, out, runs, |x| Srgba::gamma_function_inverse(f32::from_bits(x))),
        (Op::Encode, true) => map(input, out, runs, |x| Srgba::gamma_function_inverse(saturate(f32::from_bits(x)))),
        (Op::Bytes, _) => map(input, out, runs, |x| Srgba::gamma_function(f32::from(x as u8) / 255.0)),
    }
}

fn median(values: &mut [f64; 15]) -> f64 {
    values.sort_unstable_by(f64::total_cmp);
    values[7]
}

fn main() {
    if std::env::args().any(|arg| arg == "--verify") {
        println!("{:016x}", verify());
        return;
    }

    let mut input = vec![[0; 3]; MAX];
    let mut out = vec![[0.0; 3]; MAX];
    println!("dataset,pixels,engine,ns_per_pixel,mad");
    for (case, (name, op, spread)) in CASES.into_iter().enumerate() {
        let clamp = spread == Spread::Clamped;
        fixture(case, &mut input);
        // The integra engines, then Bevy.
        let engines = ENGINES.len() + 1;
        let run = |engine: usize, input: &[[u32; 3]], out: &mut [[f32; 3]], runs| {
            if engine == ENGINES.len() {
                bevy(op, clamp, input, out, runs)
            } else {
                repeat(op, engine, input, out, runs)
            }
        };
        for engine in 0..engines {
            run(engine, &input, &mut out, 1);
            for (&word, &got) in input.as_flattened().iter().zip(out.as_flattened()) {
                assert!(
                    got.to_bits().abs_diff(reference(op, word).to_bits())
                        <= if engine == 0 || engine == ENGINES.len() { 8 } else { 1 },
                    "{name}/{engine}: {got:?} for {word:08x}"
                );
            }
        }
        for count in [1, 32, MAX] {
            let mut time = |engine, runs| {
                let start = cpu_ns();
                run(engine, &input[..count], &mut out[..count], runs);
                (cpu_ns() - start) as f64
            };
            let runs: Vec<usize> = (0..engines)
                .map(|engine| {
                    let mut runs = (MAX / count).max(32);
                    while time(engine, runs) < 20e6 {
                        runs *= 2;
                    }
                    runs
                })
                .collect();
            let mut rounds = vec![[0.0; 15]; engines];
            for round in 0..15 {
                for offset in 0..engines {
                    let engine = (round + offset) % engines;
                    rounds[engine][round] = time(engine, runs[engine]) / (runs[engine] * count) as f64;
                }
            }
            for (engine, mut values) in ENGINES.into_iter().chain(["bevy"]).zip(rounds) {
                let ns = median(&mut values);
                let mad = median(&mut values.map(|value| (value - ns).abs()));
                println!("{name},{count},{engine},{ns:.3},{mad:.3}");
            }
        }
    }
}
