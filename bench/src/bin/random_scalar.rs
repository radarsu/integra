//! Native scalar-draw arena: `Rng::below`, `unit`, `signed` and `range` against rand 0.10.3 (as
//! Bevy 0.20.1 pins it) on the same SplitMix64 words through an adapter (`rand`, and
//! `rand_prepared` with its `Uniform` built once), against rand with its own `SmallRng` (the full
//! API, another generator: `rand_small`), a frozen copy of the previous production code and the
//! candidates in `random_scalar/common.rs`; the family `loop` times the generator candidates of
//! `random_scalar/generators.rs` (production's draws, the state step changed) in the loop shapes
//! of `random_scalar/loops.rs`, rand on its own `SmallRng` among them. `RANDOM_QUICK` takes
//! fewer, shorter samples; `RANDOM_ENGINES` and `RANDOM_CASES` (comma-separated names) keep some
//! rows, `RANDOM_SAMPLES` sets the sample count, `RANDOM_ONLY=int`, `float` or `loop` times one
//! family, `RANDOM_ADDRESSES` prints each runner's offset from `main` (to find its loop in a
//! disassembly) instead of timing, and `RANDOM_COUNTERS` adds a `counters,…` line per engine
//! and row: instructions, cycles and branch misses per element (`perf_event_open`, user space).
//! Method and verdicts: `optimizations/random.md` (WASM side: `random_scalar/wasm.rs`,
//! `js/random_scalar.mjs`).

#![allow(dead_code)]

#[path = "random_scalar/common.rs"]
mod common;
#[path = "random_scalar/generators.rs"]
mod generators;
#[path = "random_scalar/loops.rs"]
mod loops;
#[path = "../../../crates/math/src/random.rs"]
mod random;

// `random.rs` asks for the macro at its crate root.
use integra_math::fault;
use std::{cell::RefCell, convert::Infallible, hint::black_box};

use common::{
    Bounds, COUNTS, FLOAT_CASES, FloatRunner, INT_CASES, IntRunner, Kind, MAX, float_engine, floats, int_engine,
    ints,
};
use generators::Xoshiro;
use loops::{Draws, LOOP_CASES, LoopRunner};
use rand::{
    Rng as _, RngExt, SeedableRng,
    distr::{Distribution, Uniform},
    rngs::SmallRng,
};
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

#[inline(never)]
fn rand_prepared_int(rng: &mut Rng, bounds: &Bounds, out: &mut [u32], runs: usize) {
    match *bounds {
        // `ints`' lone draw with the prepared distribution loaded from memory where the others
        // load their bound; a batch keeps it in registers.
        Bounds::Fixed(n) if out.len() == 1 => {
            let uniform = Uniform::new(0, n).unwrap();
            for _ in 0..runs {
                let rng = black_box(&mut *rng);
                *black_box(&mut out[0]) = black_box(&uniform).sample(&mut Words(rng));
            }
        }
        Bounds::Fixed(n) => {
            let uniform = Uniform::new(0, n).unwrap();
            ints(rng, bounds, out, runs, |rng, _| uniform.sample(&mut Words(rng)));
        }
        Bounds::Each(_) => ints(rng, bounds, out, runs, |rng, n| Uniform::new(0, n).unwrap().sample(&mut Words(rng))),
    }
}

#[inline(never)]
fn rand_small_int(_: &mut Rng, bounds: &Bounds, out: &mut [u32], runs: usize) {
    SMALL.with_borrow_mut(|small| ints(small, bounds, out, runs, |small, n| small.random_range(0..n)));
}

/// rand's `SmallRng` behind the loop shapes' draws: rand's own API (`signed` is
/// `random_range(-1.0..1.0)`).
#[derive(Clone)]
struct Small(SmallRng);

impl Draws for Small {
    #[inline(always)]
    fn word(&mut self) -> u64 {
        self.0.next_u64()
    }
    #[inline(always)]
    fn unit(&mut self) -> f32 {
        self.0.random::<f32>()
    }
    #[inline(always)]
    fn signed(&mut self) -> f32 {
        self.0.random_range(-1.0..1.0)
    }
    #[inline(always)]
    fn range(&mut self, low: f32, high: f32) -> f32 {
        self.0.random_range(low..high)
    }
    fn direction(&mut self) -> [f32; 3] {
        unreachable!("random_direction.rs times Bevy's directions on rand")
    }
}

macro_rules! on_small {
    ($shape:ident) => {{
        #[inline(never)]
        fn runner(_: &mut Rng, out: &mut [f32], count: usize, runs: usize) {
            SMALL.with_borrow_mut(|small| {
                let mut g = Small(small.clone());
                loops::shapes::$shape(&mut g, out, count, runs);
                *small = g.0;
            });
        }
        runner as LoopRunner
    }};
}

/// rand's own keyed stream: `SmallRng::seed_from_u64` (its 32 bytes from the key by PCG32) and one
/// `random::<f32>()`, for the key `pair` folds.
#[inline(always)]
fn rand_keyed(a: u64, b: u64) -> f32 {
    SmallRng::seed_from_u64(random::mix(a) ^ b).random::<f32>()
}

#[inline(never)]
fn rand_keyed_pair(rng: &mut Rng, out: &mut [f32], count: usize, runs: usize) {
    loops::keyed_batch(rng.state, &mut out.as_chunks_mut::<1>().0[..count], runs, |s, i, o| o[0] = rand_keyed(s, i));
}

#[inline(never)]
fn rand_keyed_particle(rng: &mut Rng, out: &mut [f32], count: usize, runs: usize) {
    loops::keyed_batch(rng.state, &mut out.as_chunks_mut::<4>().0[..count], runs, |s, i, o| {
        o[0] += (rand_keyed(i, s) - 0.5) * 0.5;
        o[1] += rand_keyed(i, s ^ 1) * 1.5;
        o[2] += (rand_keyed(i, s ^ 2) - 0.5) * 0.5;
        o[3] = 0.8 * (0.8 + 0.4 * rand_keyed(i, s ^ 3));
    });
}

fn loop_engines(case: usize) -> Vec<(&'static str, LoopRunner)> {
    let mut engines = loops::loop_engines(case);
    match LOOP_CASES[case] {
        "pair" => engines.push(("rand_keyed", rand_keyed_pair as LoopRunner)),
        "pair_particle" => engines.push(("rand_keyed", rand_keyed_particle as LoopRunner)),
        _ => {}
    }
    match LOOP_CASES[case] {
        "words" => engines.push(("rand_small", on_small!(words))),
        "colour" => engines.push(("rand_small", on_small!(colour))),
        "jitter" => engines.push(("rand_small", on_small!(jitter))),
        "particle" => engines.push(("rand_small", on_small!(particle))),
        _ => {}
    }
    engines
}

fn int_engines() -> Vec<(&'static str, IntRunner)> {
    let mut engines = common::int_engines();
    engines.extend([
        int_engine!("rand", |rng: &mut Rng, n| Words(rng).random_range(0..n)),
        int_engine!("rand_uniform", |rng: &mut Rng, n| Uniform::new(0, n).unwrap().sample(&mut Words(rng))),
        ("rand_prepared", rand_prepared_int as IntRunner),
        ("rand_small", rand_small_int as IntRunner),
    ]);
    engines
}

#[inline(never)]
fn rand_prepared_float(rng: &mut Rng, [low, high]: [f32; 2], out: &mut [f32], runs: usize) {
    let uniform = Uniform::new(low, high).unwrap();
    // `floats`' lone draw with the prepared distribution loaded from memory where the others load
    // their bounds; a batch keeps it in registers.
    if out.len() == 1 {
        for _ in 0..runs {
            let rng = black_box(&mut *rng);
            *black_box(&mut out[0]) = black_box(&uniform).sample(&mut Words(rng));
        }
    } else {
        floats(rng, [low, high], out, runs, |rng, _, _| uniform.sample(&mut Words(rng)));
    }
}

fn float_engines(kind: Kind) -> Vec<(&'static str, FloatRunner)> {
    #[inline(never)]
    fn small_unit(_: &mut Rng, bounds: [f32; 2], out: &mut [f32], runs: usize) {
        SMALL.with_borrow_mut(|small| floats(small, bounds, out, runs, |small, _, _| small.random::<f32>()));
    }
    #[inline(never)]
    fn small_signed(_: &mut Rng, bounds: [f32; 2], out: &mut [f32], runs: usize) {
        SMALL.with_borrow_mut(|small| floats(small, bounds, out, runs, |small, _, _| small.random_range(-1.0..1.0)));
    }
    #[inline(never)]
    fn small_range(_: &mut Rng, bounds: [f32; 2], out: &mut [f32], runs: usize) {
        SMALL.with_borrow_mut(|small| floats(small, bounds, out, runs, |small, low, high| small.random_range(low..high)));
    }
    let mut engines = common::float_engines(kind);
    engines.extend(match kind {
        Kind::Unit => vec![
            float_engine!("rand", |rng: &mut Rng, _, _| Words(rng).random::<f32>()),
            ("rand_small", small_unit as FloatRunner),
        ],
        Kind::Signed => vec![
            float_engine!("rand", |rng: &mut Rng, _, _| Words(rng).random_range(-1.0..1.0)),
            ("rand_prepared", rand_prepared_float as FloatRunner),
            ("rand_small", small_signed as FloatRunner),
        ],
        Kind::Range => vec![
            float_engine!("rand", |rng: &mut Rng, low, high| Words(rng).random_range(low..high)),
            ("rand_prepared", rand_prepared_float as FloatRunner),
            ("rand_small", small_range as FloatRunner),
        ],
    });
    engines
}

/// The WASM arena's ports of rand draw what rand's own code draws from the same words.
fn verify_ports() {
    for n in [1, 2, 3, 6, 1000, 65_537, 0x8000_0001, 0xfffe_0001, u32::MAX] {
        let (mut port, mut real) = (Rng::seeded(u64::from(n)), Rng::seeded(u64::from(n)));
        for _ in 0..100_000 {
            assert_eq!(common::rand_canon(&mut port, n), Words(&mut real).random_range(0..n), "rand port, bound {n}");
        }
        assert_eq!(port, real, "rand port's words, bound {n}");
    }
    for &(name, _, [low, high]) in &FLOAT_CASES {
        let (low, high) = if name == "unit" { (0.0, 1.0) } else { (low, high) };
        if !(low < high) {
            continue;
        }
        let (mut port, mut real) = (Rng::seeded(7), Rng::seeded(7));
        for _ in 0..100_000 {
            let (a, b) = (common::rand_range(&mut port, low, high), Words(&mut real).random_range(low..high));
            assert_eq!(a.to_bits(), b.to_bits(), "rand port, {name}");
        }
    }
    let (mut a, mut b) = (Rng::seeded(9), Rng::seeded(9));
    for _ in 0..100_000 {
        assert_eq!(a.unit().to_bits(), Words(&mut b).random::<f32>().to_bits(), "rand's f32 is unit's arithmetic");
    }
    // The WASM arena's Xoshiro256++ is rand's `SmallRng`, constructions included.
    let state = [0x9e37_79b9_7f4a_7c15u64, 0xbf58_476d_1ce4_e5b9, 0x94d0_49bb_1331_11eb, 37];
    let mut seed = [0u8; 32];
    for (chunk, word) in seed.chunks_mut(8).zip(state) {
        chunk.copy_from_slice(&word.to_le_bytes());
    }
    let (mut port, mut real) = (Xoshiro::from_words(state), Small(SmallRng::from_seed(seed)));
    for i in 0..300_000 {
        match i % 3 {
            0 => assert_eq!(port.next_u64(), real.word(), "xoshiro port: words"),
            1 => assert_eq!(Draws::unit(&mut port).to_bits(), real.unit().to_bits(), "xoshiro port: unit"),
            _ => assert_eq!(
                Draws::range(&mut port, -7.5, 2.0).to_bits(),
                real.range(-7.5, 2.0).to_bits(),
                "xoshiro port: range"
            ),
        }
    }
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

/// This thread's instructions, cycles and branch misses in user space (`perf_event_open`), for
/// `RANDOM_COUNTERS`.
struct Counters([i32; 3]);

impl Counters {
    fn open() -> Counters {
        unsafe extern "C" {
            fn syscall(number: i64, ...) -> i64;
        }
        Counters([1u64, 0, 5].map(|config| {
            // perf_event_attr: PERF_TYPE_HARDWARE, size 128, `config` (1 instructions, 0 cycles,
            // 5 branch misses), exclude_kernel and exclude_hv; enabled, this thread on any core.
            let mut attr = [0u64; 16];
            attr[0] = 128 << 32;
            attr[1] = config;
            attr[5] = (1 << 5) | (1 << 6);
            // SAFETY: a zeroed perf_event_attr of the declared size, read by the kernel only.
            let fd = unsafe { syscall(298, attr.as_ptr(), 0i32, -1i32, -1i32, 0u64) };
            assert!(fd >= 0, "perf_event_open: no hardware counters here");
            fd as i32
        }))
    }

    fn read(&self) -> [u64; 3] {
        unsafe extern "C" {
            fn read(fd: i32, buf: *mut core::ffi::c_void, n: usize) -> isize;
        }
        self.0.map(|fd| {
            let mut value = 0u64;
            // SAFETY: an open counter's descriptor and an 8-byte buffer.
            assert_eq!(unsafe { read(fd, (&raw mut value).cast(), 8) }, 8);
            value
        })
    }
}

struct Timing {
    samples: usize,
    sample_ns: u64,
    counters: Option<Counters>,
}

impl Timing {
    /// Calibrates each engine to a sample of at least `sample_ns`, then takes the samples
    /// interleaved across engines (A B C, B C A, …) and prints each one's median and MAD.
    fn report(&self, family: &str, case: &str, count: usize, engines: &mut [(&str, &mut dyn FnMut(usize))]) {
        let runs: Vec<usize> = engines
            .iter_mut()
            .map(|(_, run)| {
                let mut n = (MAX / count).max(32);
                loop {
                    let start = now_ns();
                    run(n);
                    if now_ns() - start >= self.sample_ns {
                        return n;
                    }
                    n *= 2;
                }
            })
            .collect();
        let mut times = vec![vec![0.0; self.samples]; engines.len()];
        for sample in 0..self.samples {
            for offset in 0..engines.len() {
                let i = (sample + offset) % engines.len();
                let start = now_ns();
                (engines[i].1)(runs[i]);
                times[i][sample] = (now_ns() - start) as f64 / (count * runs[i]) as f64;
            }
        }
        for ((engine, _), mut values) in engines.iter().zip(times) {
            let ns = median(&mut values);
            values.iter_mut().for_each(|v| *v = (*v - ns).abs());
            println!("{family},{case},{count},{engine},{ns:.3},{:.3}", median(&mut values));
        }
        let Some(counters) = &self.counters else { return };
        // The same calibrated passes again, counted: medians per element.
        for (i, (engine, run)) in engines.iter_mut().enumerate() {
            let mut counts = [(); 3].map(|_| vec![0.0; self.samples]);
            for sample in 0..self.samples {
                let start = counters.read();
                run(runs[i]);
                let end = counters.read();
                for k in 0..3 {
                    counts[k][sample] = (end[k] - start[k]) as f64 / (count * runs[i]) as f64;
                }
            }
            let [instructions, cycles, misses] = counts.map(|mut c| median(&mut c));
            println!("counters,{family},{case},{count},{engine},{instructions:.2},{cycles:.2},{misses:.3}");
        }
    }
}

/// `RANDOM_ENGINES` / `RANDOM_CASES`: comma-separated names to keep (all when unset).
fn kept(variable: &str, name: &str) -> bool {
    std::env::var(variable).map_or(true, |names| names.split(',').any(|n| n == name))
}

fn main() {
    println!("# checksum={:016x}", common::checksum());
    verify_ports();
    common::verify_exact();
    common::verify_floats();
    generators::verify();
    println!("# loops={:016x}", loops::verify());
    let quick = std::env::var_os("RANDOM_QUICK").is_some();
    let counters = std::env::var_os("RANDOM_COUNTERS").map(|_| Counters::open());
    let mut timing = if quick {
        Timing { samples: 7, sample_ns: 3_000_000, counters }
    } else {
        Timing { samples: 15, sample_ns: 10_000_000, counters }
    };
    if let Some(samples) = std::env::var("RANDOM_SAMPLES").ok().and_then(|s| s.parse().ok()) {
        timing.samples = samples;
    }
    let only = std::env::var("RANDOM_ONLY").ok();
    if std::env::var_os("RANDOM_ADDRESSES").is_some() {
        // Each runner's offset from `main`, to find its loop in a disassembly of this binary.
        let main = main as fn() as usize;
        for (engine, run) in int_engines() {
            eprintln!("int {engine} {:x}", (run as usize).wrapping_sub(main));
        }
        for kind in [Kind::Unit, Kind::Signed, Kind::Range] {
            for (engine, run) in float_engines(kind) {
                eprintln!("{kind:?} {engine} {:x}", (run as usize).wrapping_sub(main));
            }
        }
        for (case, name) in LOOP_CASES.iter().enumerate() {
            for (engine, run) in loop_engines(case) {
                eprintln!("loop {name} {engine} {:x}", (run as usize).wrapping_sub(main));
            }
        }
        return;
    }
    println!("family,case,count,engine,ns,mad");
    let mut bounds = vec![0u32; MAX];
    let mut out = vec![0u32; MAX];
    let family = |name: &str| only.as_deref().is_none_or(|only| only == name);
    if family("int") {
        let engines: Vec<_> = int_engines().into_iter().filter(|(engine, _)| kept("RANDOM_ENGINES", engine)).collect();
        for (case, name) in INT_CASES.into_iter().enumerate().filter(|(_, name)| kept("RANDOM_CASES", name)) {
            common::int_bounds(case, &mut bounds);
            for count in COUNTS {
                let workload = match common::int_fixed(case) {
                    Some(n) => Bounds::Fixed(n),
                    None => Bounds::Each(&bounds[..count]),
                };
                let mut rngs: Vec<Rng> = engines.iter().map(|_| Rng::seeded(37)).collect();
                for (&(engine, run), rng) in engines.iter().zip(&mut rngs) {
                    run(rng, &workload, &mut out[..count], 1);
                    assert!(common::ints_agree(&bounds[..count], &out[..count]), "{name}/{count}: {engine} out of bounds");
                }
                let mut slots: Vec<Vec<u32>> = engines.iter().map(|_| vec![0; count]).collect();
                let mut closures: Vec<(&str, Box<dyn FnMut(usize) + '_>)> = engines
                    .iter()
                    .zip(rngs.iter_mut().zip(slots.iter_mut()))
                    .map(|(&(engine, run), (rng, slot))| {
                        let workload = &workload;
                        let f: Box<dyn FnMut(usize)> = Box::new(move |runs| run(rng, workload, slot, runs));
                        (engine, f)
                    })
                    .collect();
                let mut refs: Vec<(&str, &mut dyn FnMut(usize))> =
                    closures.iter_mut().map(|(engine, f)| (*engine, &mut **f as &mut dyn FnMut(usize))).collect();
                timing.report("int", name, count, &mut refs);
            }
        }
    }
    if family("float") {
        let mut out = vec![0f32; MAX];
        for (name, kind, bounds) in FLOAT_CASES.into_iter().filter(|(name, _, _)| kept("RANDOM_CASES", name)) {
            let engines: Vec<_> =
                float_engines(kind).into_iter().filter(|(engine, _)| common::float_valid(engine, bounds) && kept("RANDOM_ENGINES", engine)).collect();
            for count in COUNTS {
                for &(engine, run) in &engines {
                    run(&mut Rng::seeded(37), bounds, &mut out[..count], 1);
                    assert!(common::floats_agree(bounds, &out[..count]), "{name}/{count}: {engine} out of its interval");
                }
                let mut rngs: Vec<Rng> = engines.iter().map(|_| Rng::seeded(37)).collect();
                let mut slots: Vec<Vec<f32>> = engines.iter().map(|_| vec![0.0; count]).collect();
                let mut closures: Vec<(&str, Box<dyn FnMut(usize) + '_>)> = engines
                    .iter()
                    .zip(rngs.iter_mut().zip(slots.iter_mut()))
                    .map(|(&(engine, run), (rng, slot))| {
                        let f: Box<dyn FnMut(usize)> = Box::new(move |runs| run(rng, bounds, slot, runs));
                        (engine, f)
                    })
                    .collect();
                let mut refs: Vec<(&str, &mut dyn FnMut(usize))> =
                    closures.iter_mut().map(|(engine, f)| (*engine, &mut **f as &mut dyn FnMut(usize))).collect();
                timing.report("float", name, count, &mut refs);
            }
        }
    }
    if family("loop") {
        for (case, name) in LOOP_CASES.into_iter().enumerate().filter(|(_, name)| kept("RANDOM_CASES", name)) {
            let engines: Vec<_> =
                loop_engines(case).into_iter().filter(|(engine, _)| kept("RANDOM_ENGINES", engine)).collect();
            for count in COUNTS {
                let mut rngs: Vec<Rng> = engines.iter().map(|_| Rng::seeded(37)).collect();
                let mut slots: Vec<Vec<f32>> = engines
                    .iter()
                    .map(|_| {
                        let mut slot = vec![0.0; MAX * loops::WIDTH];
                        loops::reset(&mut slot);
                        slot
                    })
                    .collect();
                let mut closures: Vec<(&str, Box<dyn FnMut(usize) + '_>)> = engines
                    .iter()
                    .zip(rngs.iter_mut().zip(slots.iter_mut()))
                    .map(|(&(engine, run), (rng, slot))| {
                        let f: Box<dyn FnMut(usize)> = Box::new(move |runs| run(rng, slot, count, runs));
                        (engine, f)
                    })
                    .collect();
                let mut refs: Vec<(&str, &mut dyn FnMut(usize))> =
                    closures.iter_mut().map(|(engine, f)| (*engine, &mut **f as &mut dyn FnMut(usize))).collect();
                timing.report("loop", name, count, &mut refs);
            }
        }
    }
}
