//! AABB overlap, point clamp and horizontal containment. See OPTIMIZATIONS.md.

#[path = "aabb_helpers/common.rs"]
mod common;

use bevy_math::{Vec2, Vec3A};
use common::{CASES, COUNTS, OPERATIONS, Query, measure, width};

struct BevyQuery {
    min: Vec3A,
    max: Vec3A,
    other_min: Vec3A,
    other_max: Vec3A,
    point: Vec3A,
}

impl From<&Query> for BevyQuery {
    fn from(q: &Query) -> Self {
        let vec = |p: integra_kernel::math::Vec3| Vec3A::from_array(p.into_array());
        Self {
            min: vec(q.bounds.min),
            max: vec(q.bounds.max),
            other_min: vec(q.other.min),
            other_max: vec(q.other.max),
            point: vec(q.point),
        }
    }
}

fn bevy(op: usize, queries: &[BevyQuery], output: &mut [u32], repeat: usize) {
    match op {
        // Bevy's Aabb3d::intersects with strict comparisons.
        0 => measure(queries, output, repeat, |q| [(q.min.cmplt(q.other_max) & q.other_min.cmplt(q.max)).all() as u32]),
        1 => measure(queries, output, repeat, |q| q.point.clamp(q.min, q.max).to_array().map(f32::to_bits)),
        // A horizontal projection of Bevy's containment comparisons.
        2 => measure(queries, output, repeat, |q| {
            let xz = |v: Vec3A| Vec2::new(v.x, v.z);
            [(xz(q.min).cmple(xz(q.point)) & xz(q.point).cmple(xz(q.max))).all() as u32]
        }),
        _ => unreachable!(),
    }
}

// Use Bevy's packed clamp on ordered-number endpoints, with the same unordered-endpoint
// check as Integra. The exceptional path retains the scalar clamp's NaN handling.
#[inline]
fn bevy_checked(q: &BevyQuery) -> [u32; 3] {
    #[cfg(target_arch = "x86_64")]
    let has_nan = {
        use core::arch::x86_64::*;
        let lo = unsafe { core::mem::transmute::<Vec3A, __m128>(q.min) };
        let hi = unsafe { core::mem::transmute::<Vec3A, __m128>(q.max) };
        // SAFETY: the native Bevy Vec3A backend has four SSE lanes and SSE2 is baseline.
        unsafe { _mm_movemask_ps(_mm_cmpunord_ps(lo, hi)) & 0b111 != 0 }
    };
    #[cfg(not(target_arch = "x86_64"))]
    let has_nan = q.min.is_nan() || q.max.is_nan();
    let point = q.point.max(q.min).min(q.max);
    let clamped = if has_nan {
        let min = q.min.to_array();
        let max = q.max.to_array();
        let p = q.point.to_array();
        std::array::from_fn(|i| p[i].max(min[i]).min(max[i]))
    } else {
        point.to_array()
    };
    clamped.map(f32::to_bits)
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
        // SAFETY: 3 selects the Linux thread CPU clock and Timespec matches its 64-bit ABI.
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
    common::verify_exceptional();
    let sample_ms = std::env::var("SAMPLE_MS").map_or(8, |value| value.parse::<u64>().unwrap());
    let mut expected = Vec::new();
    let mut output = Vec::new();
    println!("operation,case,count,kernel,median_ns,mad_ns");
    for (op, name) in OPERATIONS.into_iter().enumerate() {
        for (case, label) in CASES.into_iter().enumerate() {
            for count in COUNTS {
                let queries = common::fixture(case, count);
                let peers = queries.iter().map(BevyQuery::from).collect::<Vec<_>>();
                expected.resize(count * width(op), 0);
                output.resize(count * width(op), 0);
                common::run(op, false, &queries, &mut expected, 1);
                // Bevy's layout transplanted into integra (`aabb_helpers/layout.rs`), and containment
                // in Bevy's compiled shape on integra's box: the trade-off in aabb-helpers.md.
                let padded = common::layout::fixture(&queries);
                let names: &[&str] = match op {
                    0 => &["previous", "current", "bevy", "bevy_layout"],
                    1 => &["previous", "current", "bevy", "bevy_checked", "bevy_layout"],
                    _ => &["previous", "current", "bevy", "bevy_layout", "packed"],
                };
                let run = |output: &mut [u32], engine: usize, repeat: usize| {
                    let start = now_ns();
                    match (engine, names[engine]) {
                        (0 | 1, _) => common::run(op, engine == 1, &queries, output, repeat),
                        (_, "bevy") => bevy(op, &peers, output, repeat),
                        (_, "bevy_checked") => measure(&peers, output, repeat, bevy_checked),
                        (_, "bevy_layout") => common::layout::run(op, &padded, output, repeat),
                        _ => common::layout::run_packed(&queries, output, repeat),
                    }
                    now_ns() - start
                };
                for (i, engine) in names.iter().enumerate() {
                    run(&mut output, i, 1);
                    assert_eq!(output, expected, "{name}/{label}/{count}/{engine}");
                }
                let repeats = (0..names.len())
                    .map(|i| {
                        let mut n = 16;
                        loop {
                            let elapsed = run(&mut output, i, n);
                            if elapsed >= 1_000_000 {
                                break (n * (sample_ms * 1_000_000) as usize / elapsed as usize).max(1);
                            }
                            n *= 4;
                        }
                    })
                    .collect::<Vec<_>>();
                let mut samples = [[0.0; 11]; 5];
                for sample in 0..11 {
                    for offset in 0..names.len() {
                        let i = (sample + offset) % names.len();
                        samples[i][sample] = run(&mut output, i, repeats[i]) as f64 / (repeats[i] * count) as f64;
                    }
                }
                for (engine, results) in names.iter().zip(&mut samples) {
                    let med = median(results);
                    let mad = median(&mut results.map(|x| (x - med).abs()));
                    println!("{name},{label},{count},{engine},{med:.3},{mad:.3}");
                }
            }
        }
    }
}
