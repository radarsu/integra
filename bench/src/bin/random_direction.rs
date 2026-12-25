//! Uniform random unit directions, generator cost and output stores included: `Rng::direction`
//! against Bevy 0.20.1's own `Dir3::from_rng` on the same SplitMix64 words (rand's adapter view:
//! `next_u32` is a word's top half), Bevy's `Dir3::from_rng` on rand's `SmallRng` (the full API
//! on another generator), the frozen previous kernels and the research samplers in
//! `random_direction/kernels.rs`. Before timing, every sampler's outputs are checked for unit
//! length and screened for equal-area uniformity, and the WASM arena's Bevy port is checked
//! against Bevy's own outputs bit for bit. `RANDOM_QUICK` takes fewer, shorter samples. Method
//! and verdicts: `optimizations/random.md` (WASM: `random_direction/wasm.rs`,
//! `js/random_direction.mjs`).
#![allow(dead_code)]

#[path = "random_scalar/generators.rs"]
mod generators;
#[path = "random_direction/kernels.rs"]
mod kernels;
#[path = "../../../crates/math/src/random.rs"]
mod random;

// `random.rs` asks for the macro at its crate root.
use integra_math::fault;
use std::{cell::RefCell, convert::Infallible};

use bevy_math::{Dir3, sampling::FromRng};
use kernels::{ENGINES, fill};
use rand::{SeedableRng, rngs::SmallRng};
use random::Rng;

/// rand's view of production SplitMix64: `next_u32` is a word's top half.
struct Words<'a>(&'a mut Rng);

impl rand::TryRng for Words<'_> {
    type Error = Infallible;
    #[inline]
    fn try_next_u32(&mut self) -> Result<u32, Infallible> {
        Ok((self.0.next_u64() >> 32) as u32)
    }
    #[inline]
    fn try_next_u64(&mut self) -> Result<u64, Infallible> {
        Ok(self.0.next_u64())
    }
    fn try_fill_bytes(&mut self, out: &mut [u8]) -> Result<(), Infallible> {
        for chunk in out.chunks_mut(8) {
            chunk.copy_from_slice(&self.0.next_u64().to_le_bytes()[..chunk.len()]);
        }
        Ok(())
    }
}

thread_local! {
    static SMALL: RefCell<SmallRng> = RefCell::new(SmallRng::seed_from_u64(37));
}

type Runner = fn(&mut Rng, &mut [[f32; 3]], usize);

#[inline(never)]
fn shared<const ENGINE: usize>(rng: &mut Rng, out: &mut [[f32; 3]], runs: usize) {
    fill(rng, out, runs, kernels::direction::<ENGINE>);
}

#[inline(never)]
fn bevy(rng: &mut Rng, out: &mut [[f32; 3]], runs: usize) {
    fill(rng, out, runs, |rng| Dir3::from_rng(&mut Words(rng)).to_array());
}

#[inline(never)]
fn bevy_small(_: &mut Rng, out: &mut [[f32; 3]], runs: usize) {
    SMALL.with_borrow_mut(|small| fill(small, out, runs, |small| Dir3::from_rng(small).to_array()));
}

fn engines() -> Vec<(&'static str, Runner)> {
    let shared: [Runner; 12] = [
        shared::<0>,
        shared::<1>,
        shared::<2>,
        shared::<3>,
        shared::<4>,
        shared::<5>,
        shared::<6>,
        shared::<7>,
        shared::<8>,
        shared::<9>,
        shared::<10>,
        shared::<11>,
    ];
    let mut engines: Vec<(&str, Runner)> = ENGINES.into_iter().zip(shared).collect();
    engines.extend([("bevy", bevy as Runner), ("bevy_small", bevy_small as Runner)]);
    engines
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

/// Unit length, equal-area uniformity, and the port's agreement with Bevy's own sampler.
fn verify(engines: &[(&str, Runner)]) {
    let (mut port, mut real) = (Rng::seeded(5), Rng::seeded(5));
    for _ in 0..100_000 {
        let (a, b) = (kernels::bevy_port(&mut port), Dir3::from_rng(&mut Words(&mut real)).to_array());
        assert_eq!(a.map(f32::to_bits), b.map(f32::to_bits), "Bevy port");
    }
    let mut out = vec![[0.0; 3]; 1 << 12];
    for &(engine, run) in engines {
        let mut rng = Rng::seeded(11);
        let mut batches = std::iter::repeat_with(|| {
            run(&mut rng, &mut out, 1);
            out.clone()
        })
        .flatten();
        let chi2 = kernels::chi_squared(|| {
            let d = batches.next().unwrap();
            let norm = d.iter().map(|&v| f64::from(v).powi(2)).sum::<f64>();
            assert!((norm - 1.0).abs() < 1e-6, "{engine}: squared norm {norm}");
            d
        });
        assert!(chi2 < 1250.0, "{engine}: equal-area χ² {chi2}");
        eprintln!("{engine:18} χ² {chi2:7.1} over 2^20 directions (1,023 degrees of freedom)");
    }
}

fn main() {
    println!("# checksum={:016x}", kernels::checksum());
    let engines = engines();
    verify(&engines);
    let quick = std::env::var_os("RANDOM_QUICK").is_some();
    let (samples, sample_ns) = if quick { (7, 3_000_000) } else { (15, 10_000_000) };
    println!("count,engine,ns,mad");
    let mut slots: Vec<Vec<[f32; 3]>> = engines.iter().map(|_| vec![[0.0; 3]; 4096]).collect();
    for count in [1, 32, 4096] {
        let mut rngs: Vec<Rng> = engines.iter().map(|_| Rng::seeded(37)).collect();
        let mut time = |i: usize, runs: usize| {
            let start = now_ns();
            (engines[i].1)(&mut rngs[i], &mut slots[i][..count], runs);
            now_ns() - start
        };
        let runs: Vec<usize> = (0..engines.len())
            .map(|i| {
                let mut n = (4096 / count).max(32);
                while time(i, n) < sample_ns {
                    n *= 2;
                }
                n
            })
            .collect();
        let mut times = vec![vec![0.0; samples]; engines.len()];
        for sample in 0..samples {
            for offset in 0..engines.len() {
                let i = (sample + offset) % engines.len();
                times[i][sample] = time(i, runs[i]) as f64 / (count * runs[i]) as f64;
            }
        }
        for ((engine, _), mut values) in engines.iter().zip(times) {
            let ns = median(&mut values);
            values.iter_mut().for_each(|v| *v = (*v - ns).abs());
            println!("{count},{engine},{ns:.3},{:.3}", median(&mut values));
        }
    }
}
