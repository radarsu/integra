//! Linear light → sRGB8 on equal RGB batches, and the model baker's colour mip filter.
//! See OPTIMIZATIONS.md and optimizations/color-transfer.md for the method and the V8 side
//! (`color_encoding/wasm.rs`, `js/color_encoding.mjs`).
//!
//! `--verify` checks every f32 bit pattern against the f64 inverse curve and prints the hash of
//! production's outputs, which the V8 arena must reproduce. Otherwise: median/MAD of 15
//! interleaved samples of >= 20 ms, ns per RGB pixel (mips: per output pixel), on Linux x64 in
//! thread CPU time. Allocation is included for mips.

#[path = "color_encoding/common.rs"]
mod common;

use std::hint::black_box;

use bevy_color::{ColorToPacked, LinearRgba, Srgba};
use common::{CASES, COUNTS, ENGINES, MAX, fixture, previous, reference, repeat, verify};
use integra_math::color::srgb8_to_linear;
use integra_model::tiers::{Texels, resize_map};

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

/// Bevy's own conversion and byte packing: `Srgba::from(LinearRgba)`, `to_u8_array_no_alpha`.
#[inline(never)]
fn bevy(input: &[[f32; 3]], out: &mut [[u8; 3]], runs: usize) {
    for _ in 0..runs {
        for (&[r, g, b], slot) in black_box(input).iter().zip(black_box(&mut *out)) {
            *slot = Srgba::from(LinearRgba::rgb(r, g, b)).to_u8_array_no_alpha();
        }
    }
}

fn run(engine: usize, input: &[[f32; 3]], out: &mut [[u8; 3]], runs: usize) {
    if engine == ENGINES.len() { bevy(input, out, runs) } else { repeat(engine, input, out, runs) }
}

fn median(values: &mut [f64]) -> f64 {
    values.sort_unstable_by(f64::total_cmp);
    values[values.len() / 2]
}

/// Calibrates each engine to >= 20 ms a sample, then takes 15 samples rotated across engines.
fn measure(engines: usize, units: usize, mut time: impl FnMut(usize, usize) -> u64) -> Vec<(f64, f64)> {
    let runs: Vec<usize> = (0..engines)
        .map(|engine| {
            let mut runs = 1;
            while time(engine, runs) < 20_000_000 {
                runs *= 2;
            }
            runs
        })
        .collect();
    let mut samples = vec![[0.0; 15]; engines];
    for round in 0..15 {
        for offset in 0..engines {
            let engine = (round + offset) % engines;
            samples[engine][round] = time(engine, runs[engine]) as f64 / (runs[engine] * units) as f64;
        }
    }
    samples
        .into_iter()
        .map(|mut values| {
            let ns = median(&mut values);
            (ns, median(&mut values.map(|value| (value - ns).abs())))
        })
        .collect()
}

// The original area-weighted colour filter from model::tiers::resize_map, specialized to Color.
// Keep its indexing, f64 accumulation, weights, allocation and alpha rounding in both timings.
fn previous_mip(rgba: &[u8], from: (u32, u32), to: (u32, u32)) -> Vec<u8> {
    let (sw, sh) = (from.0 as usize, from.1 as usize);
    let (dw, dh) = ((to.0 as usize).clamp(1, sw), (to.1 as usize).clamp(1, sh));
    let mut out = vec![0u8; dw * dh * 4];
    for y in 0..dh {
        let (lo_y, hi_y) = (y * sh, (y + 1) * sh);
        for x in 0..dw {
            let (lo_x, hi_x) = (x * sw, (x + 1) * sw);
            let (mut sum, mut weight) = ([0f64; 4], 0f64);
            for sy in lo_y / dh..hi_y.div_ceil(dh) {
                let wy = (hi_y.min((sy + 1) * dh) - lo_y.max(sy * dh)) as f64;
                for sx in lo_x / dw..hi_x.div_ceil(dw) {
                    let wx = (hi_x.min((sx + 1) * dw) - lo_x.max(sx * dw)) as f64;
                    let w = wx * wy;
                    let texel = &rgba[(sy * sw + sx) * 4..][..4];
                    for (i, (s, &v)) in sum.iter_mut().zip(texel).enumerate() {
                        let value = if i < 3 { f64::from(srgb8_to_linear(v)) } else { f64::from(v) };
                        *s += value * w;
                    }
                    weight += w;
                }
            }
            let texel = &mut out[(y * dw + x) * 4..][..4];
            for i in 0..3 {
                texel[i] = previous((sum[i] / weight) as f32);
            }
            texel[3] = (sum[3] / weight).round() as u8;
        }
    }
    out
}

fn main() {
    if std::env::args().any(|arg| arg == "--verify") {
        println!("{:016x}", verify());
        return;
    }

    let mut input = vec![[0.0; 3]; MAX];
    let mut out = vec![[0; 3]; MAX];
    let names: Vec<&str> = ENGINES.iter().copied().chain(["bevy"]).collect();
    println!("dataset,pixels,engine,ns_per_pixel,mad");
    for (case, name) in CASES.into_iter().enumerate() {
        fixture(case, &mut input);
        let mut strays = vec![0; names.len()];
        for (engine, strayed) in strays.iter_mut().enumerate() {
            run(engine, &input, &mut out, 1);
            for (&x, &got) in input.as_flattened().iter().zip(out.as_flattened()) {
                let want = reference(x);
                assert!(
                    got.abs_diff(want) <= u8::from(engine < 1 || engine == ENGINES.len()),
                    "{name}/{engine}: {x:?}"
                );
                *strayed += usize::from(got != want);
            }
        }
        eprintln!(
            "{name}: channels off the f64 byte, {}",
            names.iter().zip(&strays).map(|(n, s)| format!("{n} {s}")).collect::<Vec<_>>().join(", ")
        );
        for count in COUNTS {
            let times = measure(names.len(), count, |engine, runs| {
                let start = cpu_ns();
                run(engine, &input[..count], &mut out[..count], runs);
                cpu_ns() - start
            });
            for (engine, (ns, mad)) in names.iter().zip(times) {
                println!("{name},{count},{engine},{ns:.3},{mad:.3}");
            }
        }
    }

    fixture(0, &mut input);
    let rgba: Vec<_> = input.iter().flat_map(|v| [previous(v[0]), previous(v[1]), previous(v[2]), 255]).collect();
    let size = (256, 256);
    for to in [(128, 128), (127, 127)] {
        let old = previous_mip(&rgba, size, to);
        let new = resize_map(&rgba, size, to, Texels::Color);
        assert_eq!(old.len(), new.len());
        assert!(old.iter().zip(&new).all(|(a, b)| a.abs_diff(*b) <= 1));
        let changed = old.iter().zip(&new).filter(|(a, b)| a != b).count();
        eprintln!("mip {}x{}: {changed} channels changed by one", to.0, to.1);
        let times = measure(2, to.0 as usize * to.1 as usize, |engine, runs| {
            let start = cpu_ns();
            for _ in 0..runs {
                black_box(if engine == 0 {
                    previous_mip(black_box(&rgba), size, to)
                } else {
                    resize_map(black_box(&rgba), size, to, Texels::Color)
                });
            }
            cpu_ns() - start
        });
        for (engine, (ns, mad)) in ["previous", "integra"].into_iter().zip(times) {
            println!("mip_{}x{},{},{engine},{ns:.3},{mad:.3}", to.0, to.1, to.0 * to.1);
        }
    }
}
