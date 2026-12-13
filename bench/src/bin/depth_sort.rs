//! Native render-order sorting arena: integra's stable descending sort of (depth, index) pairs
//! against Bevy's phase sort (`sort_unstable_by_key` on `FloatOrd`; `sort_by_key`, and the
//! unstable sort with the index as a tiebreak, at the stable contract), the standard stable sort
//! at integra's exact order, and `radsort` (the radix sort Bevy's sprite picking uses). See
//! `bench/optimizations/sorting.md` for the build commands, the V8 side (`js/depth_sort.mjs`),
//! and the counters (`DEPTH_COUNTERS`), phases (`DEPTH_PHASES`), other draws (`DEPTH_SEED`) and list
//! placements (`DEPTH_PLACEMENT`).

#[path = "depth_sort/common.rs"]
mod common;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[path = "depth_sort/counters.rs"]
mod counters;
#[path = "depth_sort/engines.rs"]
mod engines;
#[path = "depth_sort/kernels.rs"]
mod kernels;
#[path = "depth_sort/lab.rs"]
mod lab;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[path = "depth_sort/placement.rs"]
mod placement;
#[path = "depth_sort/previous.rs"]
mod previous;
#[path = "../../../crates/render/src/sort.rs"]
mod production;

use common::{DISTRIBUTIONS, SIZES, Scratch, fixture, fixture_seeded, oracle, special};
use engines::{Contract, check};

fn engines() -> Vec<(&'static str, common::Sorter, Contract)> {
    let mut engines = engines::BASE.to_vec();
    if std::env::var_os("DEPTH_RESEARCH").is_some() {
        engines.extend(engines::RESEARCH);
    }
    if let Ok(only) = std::env::var("DEPTH_ENGINES") {
        let only: Vec<&str> = only.split(',').collect();
        engines.retain(|(name, ..)| only.contains(name));
    }
    engines
}

fn now_ns() -> u64 {
    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    {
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
    #[cfg(not(all(target_os = "linux", target_pointer_width = "64")))]
    {
        static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
        START.get_or_init(std::time::Instant::now).elapsed().as_nanos() as u64
    }
}

fn median(values: &mut [f64]) -> f64 {
    values.sort_unstable_by(f64::total_cmp);
    values[values.len() / 2]
}

fn main() {
    if std::env::args().any(|arg| arg == "--verify") {
        let mut scratch = Vec::new();
        println!("{:016x}", common::checksum(|keys| production::stable_descending(keys, &mut scratch)));
        let reference = common::checksum(|keys| keys.sort_by(|a, b| b.0.total_cmp(&a.0)));
        assert_eq!(common::checksum(|keys| production::stable_descending(keys, &mut scratch)), reference);
        let mut keys = Vec::new();
        for n in SIZES {
            fixture(3, n, &mut keys);
            eprintln!(
                "nearly/{n}: {:.3} inversions, {:.4} descents per key",
                common::inversions(&keys) as f64 / n as f64,
                common::descents(&keys) as f64 / n as f64
            );
        }
        return;
    }
    let quick = std::env::var_os("DEPTH_QUICK").is_some();
    let (samples, sample_ns) = if quick { (7, 4_000_000) } else { (15, 20_000_000) };
    let sizes: Vec<usize> = match std::env::var("DEPTH_SIZES") {
        Ok(list) => list.split(',').map(|n| n.parse().unwrap()).collect(),
        Err(_) => SIZES.to_vec(),
    };
    let distributions: Vec<usize> = match std::env::var("DEPTH_DISTRIBUTIONS") {
        Ok(list) => list.split(',').map(|d| DISTRIBUTIONS.iter().position(|x| x == &d).unwrap()).collect(),
        Err(_) => (0..DISTRIBUTIONS.len()).collect(),
    };
    let seed = std::env::var("DEPTH_SEED").map_or(0, |seed| seed.parse().unwrap());
    let counting = std::env::var_os("DEPTH_COUNTERS").is_some();
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    if let Ok(placements) = std::env::var("DEPTH_PLACEMENT") {
        placement::run(&distributions, &sizes, seed, placements.parse().unwrap(), counting);
        return;
    }
    let engines = engines();
    let mut input = Vec::new();
    let mut keys = Vec::new();
    let mut scratches: Vec<Scratch> = engines.iter().map(|_| Scratch::new()).collect();
    if counting {
        print_counter_header();
    } else {
        println!("distribution,keys,engine,ns_per_key,mad,order");
    }
    for &distribution in &distributions {
        let name = DISTRIBUTIONS[distribution];
        for &n in &sizes {
            fixture_seeded(distribution, n, seed, &mut input);
            let expected = oracle(&input);
            let mut orders = Vec::new();
            for (i, &(engine, sort, contract)) in engines.iter().enumerate() {
                keys.clear();
                keys.extend_from_slice(&input);
                sort(&mut keys, &mut scratches[i]);
                match check(contract, &input, &expected, &keys, special(distribution)) {
                    Ok(exact) => orders.push(if exact { "exact" } else { "own" }),
                    Err(why) => panic!("{name}/{n}: {engine} {why}"),
                }
            }
            // A sample `depth` frames further down the stack (see `deeper`).
            let mut time_with = |sort: common::Sorter, i: usize, runs: usize, depth: usize| {
                deeper(depth, &mut || {
                    let start = now_ns();
                    common::run(sort, &input, &mut keys, &mut scratches[i], runs);
                    now_ns() - start
                })
            };
            let runs: Vec<usize> = (0..engines.len())
                .map(|i| {
                    let mut runs = 1;
                    while time_with(engines[i].1, i, runs, 0) < sample_ns {
                        runs *= 2;
                    }
                    runs
                })
                .collect();
            if counting {
                // The fixture's restore alone first, which every engine's counts include; the samples
                // interleaved as the timings are, each column's median printed.
                let restore = runs[0];
                let mut rows = vec![Vec::new(); engines.len() + 1];
                for sample in 0..samples {
                    rows[0].push(measure_counters(n, restore, || time_with(|_, _| {}, 0, restore, sample * 17 % 64)));
                    for offset in 0..engines.len() {
                        let i = (sample + offset) % engines.len();
                        rows[i + 1].push(measure_counters(n, runs[i], || {
                            time_with(engines[i].1, i, runs[i], (sample * 17 + i * 7) % 64)
                        }));
                    }
                }
                let names = std::iter::once("restore").chain(engines.iter().map(|engine| engine.0));
                for (engine, row) in names.zip(rows) {
                    print_counters(name, n, engine, row);
                }
                continue;
            }
            let mut times = vec![vec![0.0; samples]; engines.len()];
            for sample in 0..samples {
                for offset in 0..engines.len() {
                    let i = (sample + offset) % engines.len();
                    times[i][sample] =
                        time_with(engines[i].1, i, runs[i], (sample * 17 + i * 7) % 64) as f64 / (n * runs[i]) as f64;
                }
            }
            for (i, mut values) in times.into_iter().enumerate() {
                let ns = median(&mut values);
                for value in &mut values {
                    *value = (*value - ns).abs();
                }
                let mad = median(&mut values);
                println!("{name},{n},{},{ns:.3},{mad:.3},{}", engines[i].0, orders[i]);
            }
            if std::env::var_os("DEPTH_PHASES").is_some() {
                use std::sync::atomic::Ordering::Relaxed;
                let keys = lab::PHASES[4].swap(0, Relaxed).max(1) as f64;
                let phases: Vec<String> = (lab::PHASE_NAMES[..4].iter().zip(&lab::PHASES))
                    .map(|(phase, ticks)| format!("{phase} {:.2}", ticks.swap(0, Relaxed) as f64 / keys))
                    .collect();
                eprintln!("{name}/{n}: lab8_timed ticks a key: {}", phases.join(", "));
            }
        }
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn print_counter_header() {
    let names: Vec<&str> = counters::EVENTS.iter().map(|event| event.2).collect();
    println!("distribution,keys,engine,ns_per_key,{}", names.join(","));
}

/// Nanoseconds and counters per key over `runs` sorts of `n` keys (`None`: unavailable here).
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn measure_counters(n: usize, runs: usize, mut sorts: impl FnMut() -> u64) -> Vec<Option<f64>> {
    let counters = counters::Counters::open();
    let before = counters.read();
    let ns = sorts();
    let after = counters.read();
    let per_key = |count: u64| count as f64 / (n * runs) as f64;
    std::iter::once(Some(per_key(ns)))
        .chain(before.iter().zip(&after).map(|pair| match pair {
            (Some(a), Some(b)) => Some(per_key(b - a)),
            _ => None,
        }))
        .collect()
}

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
fn measure_counters(_: usize, _: usize, _: impl FnMut() -> u64) -> Vec<Option<f64>> {
    panic!("DEPTH_COUNTERS needs perf_event_open (Linux, x86-64)");
}

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
fn print_counter_header() {}

/// Each column's median over the samples (`DEPTH_COUNTERS=1`); `-` where unavailable.
fn print_counters(name: &str, n: usize, engine: &str, samples: Vec<Vec<Option<f64>>>) {
    let cells: Vec<String> = (0..samples[0].len())
        .map(|column| {
            let mut values: Vec<f64> = samples.iter().filter_map(|sample| sample[column]).collect();
            if values.is_empty() { "-".into() } else { format!("{:.3}", median(&mut values)) }
        })
        .collect();
    println!("{name},{n},{engine},{}", cells.join(","));
}

/// Runs `f` `levels` frames deeper, about 80 bytes each. The engines keep histograms and packed
/// words on the stack and the lists on the heap; how far apart the two are modulo 4 KiB decides
/// how often a load waits on an unrelated store (4K aliasing), and it is fixed for a process by
/// where the stack happens to start. Each sample of an engine taken at another depth, the medians
/// cover the offsets instead of whichever one a process drew (one process's times swung 1.5×).
#[inline(never)]
fn deeper(levels: usize, f: &mut dyn FnMut() -> u64) -> u64 {
    let pad = std::hint::black_box([0u8; 48]);
    let ns = if levels == 0 { f() } else { deeper(levels - 1, f) };
    std::hint::black_box(&pad);
    ns
}
