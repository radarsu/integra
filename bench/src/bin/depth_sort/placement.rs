//! Where the lists land (`DEPTH_PLACEMENT=<placements>`): integra against the previous kernel on
//! fresh pages, the stack drawn anew for each placement. The radix passes read one list and scatter
//! into the other; when their page offsets match (two allocations of 4 KiB capacity side by side),
//! a load meets older stores with its low 12 address bits, and on some pairs of physical pages that
//! costs ~45 cycles a key, for as long as the lists keep those pages. A process draws its pages once,
//! so the arena's processes split into fast and slow; this mode draws hundreds of placements in
//! one. Layouts: `aliased`, the scratch 16 bytes past the keys modulo 4 KiB (the arena's own lists
//! at 257 keys), and `apart`, about 2 KiB away. Each row prints the mean and the tail of each
//! kernel's times over the placements, relative to the pooled median; with `DEPTH_COUNTERS=1` the
//! counters a key of the placements above 1.6× it and of the rest.

use crate::common::{Key, Rng, Scratch, fixture_seeded, oracle, same};
use crate::{deeper, measure_counters, median, now_ns, previous, production};
use std::mem::ManuallyDrop;

unsafe extern "C" {
    fn mmap(addr: *mut u8, len: usize, prot: i32, flags: i32, fd: i32, offset: i64) -> *mut u8;
    fn madvise(addr: *mut u8, len: usize, advice: i32) -> i32;
}

const PAGES: usize = 6;
/// The longest list this mode places (its pages hold it and the radix's 512 pairs of slack, in either
/// list: a kernel may swap the two).
const MOST: usize = 1024;

/// Six fresh 4 KiB pages, each its own frame (no huge page), touched.
fn pages() -> *mut u8 {
    let len = PAGES * 4096;
    // SAFETY: an anonymous private mapping (PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS),
    // checked, advised MADV_NOHUGEPAGE and written whole before use.
    unsafe {
        let base = mmap(std::ptr::null_mut(), len, 3, 0x22, -1, 0);
        assert!(base as isize != -1, "mmap");
        madvise(base, len, 15);
        base.write_bytes(1, len);
        base
    }
}

/// A list of up to `capacity` pairs at `offset` bytes into fresh pages. Never dropped nor grown:
/// the pages are leaked with it.
fn placed(offset: usize, capacity: usize) -> ManuallyDrop<Vec<Key>> {
    assert!(offset + capacity * size_of::<Key>() <= PAGES * 4096);
    // SAFETY: the pages are writable, 4-byte aligned at `offset` and outlive the program; the Vec
    // is never dropped and its capacity covers every length it reaches (`MOST` plus the radix's
    // slack), so it never reallocates or frees them.
    ManuallyDrop::new(unsafe { Vec::from_raw_parts(pages().add(offset).cast::<Key>(), 0, capacity) })
}

fn integra(keys: &mut Vec<Key>, scratch: &mut Scratch) {
    production::stable_descending(keys, &mut scratch.pairs);
}

fn previous(keys: &mut Vec<Key>, scratch: &mut Scratch) {
    previous::stable_descending(keys, &mut scratch.pairs);
}

const ENGINES: [(&str, crate::common::Sorter); 2] = [("integra", integra), ("previous", previous)];
const LAYOUTS: [(&str, usize); 2] = [("aliased", 0x850), ("apart", 0x050)];

pub fn run(distributions: &[usize], sizes: &[usize], seed: u64, placements: usize, counting: bool) {
    println!("distribution,keys,layout,engine,mean,p90,p99,above_1.3x,above_1.6x,above_2.2x,placements");
    let mut input = Vec::new();
    let mut rng = Rng::new(seed ^ 0x9ace);
    for &distribution in distributions {
        let name = crate::common::DISTRIBUTIONS[distribution];
        for &n in sizes {
            assert!(n <= MOST, "DEPTH_PLACEMENT places up to {MOST} keys");
            fixture_seeded(distribution, n, seed, &mut input);
            let expected = oracle(&input);
            for (layout, offset) in LAYOUTS {
                let mut times = vec![Vec::new(); ENGINES.len()];
                let mut counts = vec![Vec::new(); ENGINES.len()];
                let mut runs = 0;
                for placement in 0..placements {
                    // Both lists hold `MOST` keys and the radix's slack: a kernel may swap them.
                    let mut keys = placed(0x840, MOST + 512);
                    let mut scratch = ManuallyDrop::new(Scratch {
                        pairs: ManuallyDrop::into_inner(placed(offset, MOST + 512)),
                        wide: Vec::new(),
                    });
                    keys.extend_from_slice(&input);
                    for (_, sort) in ENGINES {
                        sort(&mut keys, &mut scratch);
                        assert!(same(&keys, &expected), "{name}/{n}");
                    }
                    let depth = rng.next() as usize % 256;
                    let mut time = |sort: crate::common::Sorter, runs: usize| {
                        deeper(depth, &mut || {
                            let start = now_ns();
                            crate::common::run(sort, &input, &mut keys, &mut scratch, runs);
                            now_ns() - start
                        })
                    };
                    if runs == 0 {
                        runs = 1;
                        while time(integra, runs) < 2_000_000 {
                            runs *= 2;
                        }
                    }
                    for offset in 0..ENGINES.len() {
                        let e = (placement + offset) % ENGINES.len();
                        let mut samples: Vec<f64> =
                            (0..3).map(|_| time(ENGINES[e].1, runs) as f64 / (n * runs) as f64).collect();
                        times[e].push(median(&mut samples));
                        if counting {
                            counts[e].push(measure_counters(n, runs, || time(ENGINES[e].1, runs)));
                        }
                    }
                }
                let pooled = median(&mut times.concat());
                for (e, (engine, _)) in ENGINES.iter().enumerate() {
                    let mut sorted = times[e].clone();
                    sorted.sort_by(f64::total_cmp);
                    let at = |q: f64| sorted[((sorted.len() - 1) as f64 * q) as usize] / pooled;
                    let above = |r: f64| sorted.iter().filter(|&&t| t > r * pooled).count();
                    let mean = sorted.iter().sum::<f64>() / sorted.len() as f64 / pooled;
                    println!(
                        "{name},{n},{layout},{engine},{mean:.3},{:.2},{:.2},{},{},{},{placements}",
                        at(0.9),
                        at(0.99),
                        above(1.3),
                        above(1.6),
                        above(2.2)
                    );
                    if counting {
                        for (group, slow) in [("slow", true), ("typical", false)] {
                            let rows: Vec<&Vec<Option<f64>>> = counts[e]
                                .iter()
                                .zip(&times[e])
                                .filter(|(_, t)| (**t > 1.6 * pooled) == slow)
                                .map(|(c, _)| c)
                                .collect();
                            if rows.is_empty() {
                                continue;
                            }
                            let cells: Vec<String> = (1..rows[0].len())
                                .map(|column| {
                                    let mut values: Vec<f64> = rows.iter().filter_map(|row| row[column]).collect();
                                    if values.is_empty() { "-".into() } else { format!("{:.3}", median(&mut values)) }
                                })
                                .collect();
                            println!(
                                "#counters a key,{name},{n},{layout},{engine},{group} ({}),{}",
                                rows.len(),
                                cells.join(",")
                            );
                        }
                    }
                }
            }
        }
    }
}
