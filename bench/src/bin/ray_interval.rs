//! Ray-box queries: precise intervals against frozen baselines, Bevy and research candidates.
//! Run: cargo run --release --manifest-path bench/Cargo.toml --bin ray_interval
//! Setup is timed for every query. Each API's returned entry or both interval ends are consumed.
//! Bevy's shipped API returns only an f32 entry; it is timed beside the intervals as the
//! cheaper contract, and checked against the frozen f32 entry in `ray_interval/entry_previous.rs`.
use bevy_math::{DVec3, Dir3A, Vec3A};
use bevy_shape::{Aabb3d, RayCast3d};
use integra_kernel::{
    Random,
    math::{Aabb, Vec3},
};
use std::{hint::black_box, time::Instant};
#[path = "ray_interval/interval_previous.rs"]
mod interval_previous;
#[path = "ray_interval/packed_previous.rs"]
mod packed_previous;
#[path = "ray_interval/previous.rs"]
mod previous;
#[path = "ray_interval/research.rs"]
mod research;
use integra_math::ray::intersect;
// A frozen f32 forward entry, bit-identical to `Aabb::ray_entry` before that API was removed for
// having no caller: the oracle Bevy's entry bits must match before Bevy's rows are timed.
#[path = "ray_interval/entry_previous.rs"]
mod entry_previous;
struct Input {
    b: Aabb,
    o: Vec3,
    d: Vec3,
    bevy: Aabb3d,
}
const DATASETS: [(&str, usize, usize); 19] = [
    ("miss", 0, 0),
    ("mixed", 50, 0),
    ("hit", 100, 0),
    ("parallel", 50, 2),
    ("planar", 50, 1),
    ("stationary", 50, 3),
    ("inside", 100, 0),
    ("boundary", 100, 0),
    ("tangent", 100, 0),
    ("thin", 100, 0),
    ("subnormal", 100, 0),
    ("subnormal_offset", 100, 0),
    ("subnormal_3d", 100, 0),
    ("zero_lower", 50, 0),
    ("subnormal_zero_lower", 100, 0),
    ("corner", 100, 0),
    ("edge", 100, 0),
    ("point", 100, 0),
    ("away", 0, 0),
];

fn fixture(n: usize, hit: usize, zero_axes: usize) -> Vec<Input> {
    let mut r = Random::seeded(12345);
    let mut v: Vec<_> = (0..n)
        .map(|i| {
            let o = Vec3::new(r.range(-100.0, 100.0), r.range(-100.0, 100.0), r.range(-100.0, 100.0));
            let d = if zero_axes == 2 {
                let mut d = Vec3::ZERO;
                d.set_axis(i % 3, if i % 2 == 0 { 1.0 } else { -1.0 });
                d
            } else if zero_axes == 3 {
                Vec3::ZERO
            } else {
                let mut d = Vec3::new(r.range(-1.0, 1.0), r.range(-1.0, 1.0), r.range(-1.0, 1.0));
                if zero_axes == 1 {
                    d.set_axis(i % 3, 0.0);
                }
                d.normalize_or_zero()
            };
            let side = if zero_axes == 3 {
                Vec3::new(1.0, 0.0, 0.0)
            } else {
                d.cross(if d.y.abs() < 0.9 { Vec3::UP } else { Vec3::new(1.0, 0.0, 0.0) }).normalize_or_zero()
            };
            let c = o + d * r.range(2.0, 90.0) + side * if i * 100 / n < hit { 0.0 } else { 10.0 };
            let b = Aabb::from_center(c, Vec3::ONE * r.range(0.05, 1.5));
            let bevy =
                Aabb3d { min: Vec3A::from_array(b.min.into_array()), max: Vec3A::from_array(b.max.into_array()) };
            Input { b, o, d, bevy }
        })
        .collect();
    // Unpredictable hit/miss order, independent of timing order.
    for k in (1..n).rev() {
        let j = r.next_u64() as usize % (k + 1);
        v.swap(k, j);
    }
    v
}
fn inputs(n: usize, name: &str, hit: usize, zero_axes: usize) -> Vec<Input> {
    let mut v = fixture(n, hit, zero_axes);
    for (index, i) in v.iter_mut().enumerate() {
        match name {
            "inside" => {
                i.b = Aabb { min: Vec3::ONE * -1.0, max: Vec3::ONE };
                i.o = Vec3::ZERO;
            }
            "boundary" => {
                i.b = Aabb { min: Vec3::ONE * -1.0, max: Vec3::ONE };
                i.o = Vec3::ZERO;
                i.o.set_axis(index % 3, if index & 1 == 0 { 1.0 } else { -1.0 });
                i.d.set_axis(index % 3, if index & 1 == 0 { 0.0 } else { -0.0 });
                i.d = i.d.normalize_or_zero();
            }
            "tangent" => {
                i.b = Aabb { min: Vec3::ONE * -1.0, max: Vec3::ONE };
                i.o = Vec3::new(-2.0, if index & 1 == 0 { 1.0 } else { -1.0 }, 0.0);
                i.d = Vec3::new(1.0, if index & 1 == 0 { 0.0 } else { -0.0 }, 0.0);
            }
            "thin" => {
                i.b = Aabb { min: Vec3::new(0.0, -1.0, -1.0), max: Vec3::new(0.0, 1.0, 1.0) };
                i.o = Vec3::new(-1.0, 0.0, 0.0);
                i.d = Vec3::new(1.0, 0.0, -0.0);
            }
            "subnormal" => {
                let t = f32::from_bits(1 + (index % 64) as u32);
                i.b = Aabb { min: Vec3::new(t, -1.0, -1.0), max: Vec3::new(t * 4.0, 1.0, 1.0) };
                i.o = Vec3::ZERO;
                i.d = Vec3::new(1.0, -0.0, 0.0);
            }
            "subnormal_offset" => {
                let t = f32::from_bits(1 + (index % 64) as u32);
                i.b = Aabb { min: Vec3::new(t * 2.0, -1.0, -1.0), max: Vec3::new(t * 5.0, 1.0, 1.0) };
                i.o = Vec3::new(t, 0.0, 0.0);
                i.d = Vec3::new(1.0, 0.0, -0.0);
            }
            "subnormal_3d" => {
                let t = f32::from_bits(1 + (index % 64) as u32);
                i.b = Aabb { min: Vec3::ONE * t, max: Vec3::ONE * (t * 4.0) };
                i.o = Vec3::ZERO;
                i.d = Vec3::ONE.normalize_or_zero();
            }
            "zero_lower" => {
                i.b = Aabb { min: Vec3::ZERO, max: Vec3::ONE };
                i.o = Vec3::new(-1.0, 0.25, 0.75);
            }
            "subnormal_zero_lower" => {
                let t = f32::from_bits(1 + (index % 64) as u32);
                i.b = Aabb { min: Vec3::ZERO, max: Vec3::ONE * (t * 4.0) };
                i.o = Vec3::ONE * -t;
                i.d = Vec3::ONE.normalize_or_zero();
            }
            "corner" => {
                i.b = Aabb { min: Vec3::ONE * -1.0, max: Vec3::ONE };
                i.o = Vec3::ONE * -2.0;
                i.d = Vec3::ONE.normalize_or_zero();
            }
            "edge" => {
                i.b = Aabb { min: Vec3::ONE * -1.0, max: Vec3::ONE };
                i.o = Vec3::new(-2.0, -2.0, 0.0);
                i.d = Vec3::new(1.0, 1.0, 0.0).normalize_or_zero();
            }
            "point" => {
                i.b = Aabb { min: Vec3::ZERO, max: Vec3::ZERO };
                i.o = Vec3::new(-1.0, 0.0, 0.0);
                i.d = Vec3::new(1.0, 0.0, 0.0);
            }
            "away" => {
                i.b = Aabb { min: Vec3::ONE * -1.0, max: Vec3::ONE };
                i.o = Vec3::ONE * 2.0;
                i.d = Vec3::ONE.normalize_or_zero();
            }
            _ => {}
        }
        i.bevy = Aabb3d { min: Vec3A::from_array(i.b.min.into_array()), max: Vec3A::from_array(i.b.max.into_array()) };
    }
    v
}
#[inline(always)]
fn bevy(i: &Input) -> Option<f32> {
    let ray = RayCast3d::new(
        Vec3A::from_array(i.o.into_array()),
        Dir3A::new_unchecked(Vec3A::from_array(i.d.into_array())),
        f32::INFINITY,
    );
    ray.aabb_intersection_at(&i.bevy)
}
// Also charge construction from the same six bounds floats on each query. The
// prepacked comparison above remains the floor for callers storing native API bounds.
#[inline(always)]
fn bevy_repack(i: &Input) -> Option<f32> {
    let ray = RayCast3d::new(
        Vec3A::from_array(i.o.into_array()),
        Dir3A::new_unchecked(Vec3A::from_array(i.d.into_array())),
        f32::INFINITY,
    );
    ray.aabb_intersection_at(&Aabb3d {
        min: Vec3A::from_array(i.b.min.into_array()),
        max: Vec3A::from_array(i.b.max.into_array()),
    })
}

// Bevy's sign-selected slab kernel, adapted to the SAME numerical contract: f64
// subtraction and division, both unclamped endpoints, zero axes and exceptional inputs.
// The shipped f32, reciprocal, entry-only API above remains a separate measurement.
#[inline(always)]
fn bevy64_interval(i: &Input) -> Option<(f32, f32)> {
    let d = DVec3::new(i.d.x as f64, i.d.y as f64, i.d.z as f64);
    let o = DVec3::new(i.o.x as f64, i.o.y as f64, i.o.z as f64);
    if d.cmpeq(DVec3::ZERO).any() || !d.is_finite() || !o.is_finite() {
        return previous::ray(&i.b, i.o, i.d);
    }
    let positive = d.cmpgt(DVec3::ZERO);
    let min = DVec3::new(i.b.min.x as f64, i.b.min.y as f64, i.b.min.z as f64);
    let max = DVec3::new(i.b.max.x as f64, i.b.max.y as f64, i.b.max.z as f64);
    let near = (DVec3::select(positive, min, max) - o) / d;
    let far = (DVec3::select(positive, max, min) - o) / d;
    if near.is_nan() || far.is_nan() {
        return previous::ray(&i.b, i.o, i.d);
    }
    let enter = near.max_element();
    let exit = far.min_element();
    let canonical = |v: f64| {
        let v = v as f32;
        if v == 0.0 { 0.0 } else { v }
    };
    std::hint::select_unpredictable(enter <= exit && exit >= 0.0, Some((canonical(enter), canonical(exit))), None)
}

// Keep each engine's hot loop separate. Otherwise LLVM merges common blocks across match
// arms, so adding a research candidate can change another engine's branch layout and timing.
struct Output {
    intervals: Vec<Option<(f32, f32)>>,
    entries: Vec<Option<f32>>,
}
#[inline(never)]
fn fill(input: &[Input], out: &mut [Option<(f32, f32)>], f: impl Fn(&Input) -> Option<(f32, f32)>) {
    for (i, o) in black_box(input).iter().zip(black_box(out)) {
        *o = f(i);
    }
}
// Entry APIs consume just the entry. Duplicating it into a fabricated two-ended interval
// changes Option lowering and can hide the cost of the actual return type.
#[inline(never)]
fn fill_entry(input: &[Input], out: &mut [Option<f32>], f: impl Fn(&Input) -> Option<f32>) {
    for (i, o) in black_box(input).iter().zip(black_box(out)) {
        *o = f(i);
    }
}
fn run(e: usize, input: &[Input], out: &mut Output) {
    match e {
        0 => fill(input, &mut out.intervals, |i| previous::ray(&i.b, i.o, i.d)),
        1 => fill_entry(input, &mut out.entries, bevy),
        2 => fill(input, &mut out.intervals, |i| i.b.ray(i.o, i.d)),
        3 => fill(input, &mut out.intervals, |i| research::reciprocal(&i.b, i.o, i.d)),
        4 => fill(input, &mut out.intervals, |i| research::float_slabs(&i.b, i.o, i.d)),
        5 => fill(input, &mut out.intervals, |i| research::normalized(&i.b, i.o, i.d)),
        6 => fill(input, &mut out.intervals, |i| research::rational_filtered(&i.b, i.o, i.d)),
        7 => fill(input, &mut out.intervals, |i| {
            packed_previous::intersect(i.b.min.into_array(), i.b.max.into_array(), i.o.into_array(), i.d.into_array())
        }),
        8 => fill(input, &mut out.intervals, bevy64_interval),
        9 => fill(input, &mut out.intervals, |i| research::direct(&i.b, i.o, i.d)),
        10 => fill(input, &mut out.intervals, |i| research::axis_pairs(&i.b, i.o, i.d)),
        11 => fill_entry(input, &mut out.entries, bevy_repack),
        12 => fill(input, &mut out.intervals, |i| research::zero_axes(&i.b, i.o, i.d)),
        13 => fill(input, &mut out.intervals, |i| research::active_axes(&i.b, i.o, i.d)),
        14 => fill(input, &mut out.intervals, |i| research::zero_direct(&i.b, i.o, i.d)),
        15 => fill(input, &mut out.intervals, |i| research::lean::<false, 1>(&i.b, i.o, i.d)),
        16 => fill(input, &mut out.intervals, |i| research::lean::<true, 1>(&i.b, i.o, i.d)),
        17 => fill(input, &mut out.intervals, |i| research::lean::<false, 2>(&i.b, i.o, i.d)),
        18 => fill(input, &mut out.intervals, |i| research::lean::<true, 2>(&i.b, i.o, i.d)),
        19 => fill(input, &mut out.intervals, |i| research::lean::<false, 0>(&i.b, i.o, i.d)),
        20 => fill(input, &mut out.intervals, |i| research::lean::<true, 0>(&i.b, i.o, i.d)),
        21 => fill(input, &mut out.intervals, |i| research::lean_split::<false, 0, 1>(&i.b, i.o, i.d)),
        22 => fill(input, &mut out.intervals, |i| {
            interval_previous::intersect(i.b.min.into_array(), i.b.max.into_array(), i.o.into_array(), i.d.into_array())
        }),
        _ => unreachable!(),
    }
    black_box(out);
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

fn time(e: usize, input: &[Input], out: &mut Output, runs: usize) -> f64 {
    let wall = Instant::now();
    let cpu = thread_cpu_ns();
    for _ in 0..runs {
        run(e, input, out);
    }
    let ns = cpu.map_or_else(|| wall.elapsed().as_nanos() as u64, |v| thread_cpu_ns().unwrap() - v);
    ns as f64 / runs as f64 / input.len() as f64
}
fn median(v: &mut [f64]) -> f64 {
    v.sort_unstable_by(f64::total_cmp);
    v[v.len() / 2]
}


fn validate() {
    let mut rng = Random::seeded(0x25ab_66cd);
    for sample in 0..400_000 {
        let mut finite = || {
            let bits = rng.next_u64() as u32;
            f32::from_bits(if bits & 0x7f800000 == 0x7f800000 { bits ^ 0x00800000 } else { bits })
        };
        let a = Vec3::from_array(std::array::from_fn(|_| finite()));
        let z = Vec3::from_array(std::array::from_fn(|_| finite()));
        let b = Aabb { min: a.min(z), max: a.max(z) };
        let o = Vec3::from_array(std::array::from_fn(|_| finite()));
        let mut directions = std::array::from_fn(|_| finite());
        for (axis, d) in directions.iter_mut().enumerate() {
            if sample & (1 << axis) != 0 {
                *d = if sample & 8 == 0 { 0.0 } else { -0.0 };
            }
        }
        let d = Vec3::from_array(directions);
        let expected = previous::ray(&b, o, d);
        assert_eq!(b.ray(o, d), expected, "{b:?}, {o:?}, {d:?}");
        assert_eq!(research::zero_axes(&b, o, d), expected, "zero-axis candidate: {b:?}, {o:?}, {d:?}");
        assert_eq!(research::active_axes(&b, o, d), expected, "active-axis candidate: {b:?}, {o:?}, {d:?}");
        assert_eq!(research::zero_direct(&b, o, d), expected, "zero-axis running interval: {b:?}, {o:?}, {d:?}");
        assert_eq!(research::lean::<false, 1>(&b, o, d), expected, "lean: {b:?}, {o:?}, {d:?}");
        assert_eq!(research::lean::<true, 1>(&b, o, d), expected, "lean early: {b:?}, {o:?}, {d:?}");
        assert_eq!(research::lean::<false, 2>(&b, o, d), expected, "lean pair: {b:?}, {o:?}, {d:?}");
        assert_eq!(research::lean::<true, 2>(&b, o, d), expected, "lean pair early: {b:?}, {o:?}, {d:?}");
        assert_eq!(research::lean::<false, 0>(&b, o, d), expected, "lean select: {b:?}, {o:?}, {d:?}");
        assert_eq!(research::lean::<true, 0>(&b, o, d), expected, "lean select early: {b:?}, {o:?}, {d:?}");
        assert_eq!(research::lean_split::<false, 0, 1>(&b, o, d), expected, "lean hybrid: {b:?}, {o:?}, {d:?}");
        let arrays = (b.min.into_array(), b.max.into_array(), o.into_array(), d.into_array());
        assert_eq!(interval_previous::intersect(arrays.0, arrays.1, arrays.2, arrays.3), expected);
        let bevy = Aabb3d { min: Vec3A::from_array(b.min.into_array()), max: Vec3A::from_array(b.max.into_array()) };
        assert_eq!(bevy64_interval(&Input { b, o, d, bevy }), expected);
    }
    let h = f32::MAX;
    let b = Aabb { min: Vec3::new(h * 0.5, h * 0.9, -1.0), max: Vec3::new(h * 0.6, h, 1.0) };
    let o = Vec3::new(-h, -h, 0.0);
    let d = Vec3::new(1.0, 1.0, 0.0).normalize_or_zero();
    let bevy_bounds = Aabb3d { min: Vec3A::from_array(b.min.into_array()), max: Vec3A::from_array(b.max.into_array()) };
    let i = Input { b, o, d, bevy: bevy_bounds };
    assert_eq!(i.b.ray(i.o, i.d), None);
    assert_eq!(bevy64_interval(&i), None);
    let (lo, hi, origin, dir) = (b.min.into_array(), b.max.into_array(), o.into_array(), d.into_array());
    assert_eq!(entry_previous::intersect(lo, hi, origin, dir), None);
    assert!(bevy(&i).is_some(), "f32 subtraction overflows and merges disjoint slabs");
    eprintln!(
        "400000 finite full-exponent cases: production matches the original scalar intervals, including all zero-axis masks"
    );
}

fn main() {
    validate();

    const NAMES: [&str; 23] = [
        "scalar_original",
        "bevy_f32_entry",
        "integra",
        "reciprocal64",
        "unfiltered32",
        "normalized2025",
        "rational_filtered64",
        "packed_previous",
        "bevy64_interval",
        "direct64",
        "axis_pairs64",
        "bevy_repack_entry",
        "zero_axes64",
        "active_axes64",
        "zero_direct64",
        "lean64",
        "lean_early64",
        "lean_pair64",
        "lean_pair_early64",
        "lean_select64",
        "lean_select_early64",
        "lean_hybrid64",
        "interval_previous",
    ];
    for (key, allowed) in [("RAY_ENGINES", NAMES.as_slice()), ("RAY_DATASETS", &DATASETS.map(|d| d.0))] {
        if let Ok(selected) = std::env::var(key) {
            for name in selected.split(',') {
                assert!(allowed.contains(&name), "unknown {key}: {name}");
            }
        }
    }
    let selected_engines = std::env::var("RAY_ENGINES").ok();
    let sizes: Vec<usize> = std::env::var("RAY_SIZES")
        .unwrap_or_else(|_| "1,32,4096".into())
        .split(',')
        .map(|s| s.parse().unwrap())
        .collect();
    assert!(!sizes.is_empty() && sizes.iter().all(|&n| n > 0), "RAY_SIZES must be positive");
    if let Some(path) = std::env::args().nth(1) {
        let mut groups = Vec::new();
        for &n in &sizes {
            for (name, hit, zero_axes) in DATASETS {
                let input = inputs(n, name, hit, zero_axes);
                let queries: Vec<_> = input.iter().map(|i| serde_json::json!({"origin":i.o.into_array(),"direction":i.d.into_array(),"boxes":[{"min":i.b.min.into_array(),"max":i.b.max.into_array()}],"expected_bits":previous::ray(&i.b,i.o,i.d).map(|(a,b)|[a.to_bits(),b.to_bits()])})).collect();
                groups.push(serde_json::json!({"dataset":name,"size":n,"queries":queries}));
            }
        }
        std::fs::write(path, serde_json::to_vec(&groups).unwrap()).unwrap();
    }
    if std::env::var_os("RAY_VALIDATE_ONLY").is_some() {
        return;
    }
    println!("dataset,size,engine,median_ns,mad_ns");
    let selected_datasets = std::env::var("RAY_DATASETS").ok();
    for n in sizes {
        for (name, hit, zero_axes) in DATASETS {
            if selected_datasets.as_ref().is_some_and(|v| !v.split(',').any(|s| s == name)) {
                continue;
            }
            let input = inputs(n, name, hit, zero_axes);
            let entry_bits = |i: &Input| {
                entry_previous::intersect(i.b.min.into_array(), i.b.max.into_array(), i.o.into_array(), i.d.into_array())
                    .map(f32::to_bits)
            };
            let bevy_passes =
                name != "stationary" && input.iter().all(|i| bevy(i).map(f32::to_bits) == entry_bits(i));
            if name != "stationary" && !bevy_passes {
                eprintln!("Bevy excluded from {name}/{n}: returned entry disagrees with the f32 contract");
            }
            let active: Vec<_> = (0..NAMES.len())
                .filter(|e| name != "stationary" || ![4, 5].contains(e))
                .filter(|e| bevy_passes || ![1, 11].contains(e))
                .filter(|&e| selected_engines.as_ref().is_none_or(|names| names.split(',').any(|name| name == NAMES[e])))
                .collect();
            let mut out = Output { intervals: vec![None; input.len()], entries: vec![None; input.len()] };
            for i in &input {
                let old = previous::ray(&i.b, i.o, i.d);
                assert_eq!(i.b.ray(i.o, i.d), old);
                assert_eq!(bevy64_interval(i), old);
                assert_eq!(research::direct(&i.b, i.o, i.d), old);
                assert_eq!(research::axis_pairs(&i.b, i.o, i.d), old);
                assert_eq!(research::zero_axes(&i.b, i.o, i.d), old);
                assert_eq!(research::active_axes(&i.b, i.o, i.d), old);
                assert_eq!(research::zero_direct(&i.b, i.o, i.d), old);
                assert_eq!(research::lean::<false, 1>(&i.b, i.o, i.d), old);
                assert_eq!(research::lean::<true, 1>(&i.b, i.o, i.d), old);
                assert_eq!(research::lean::<false, 2>(&i.b, i.o, i.d), old);
                assert_eq!(research::lean::<true, 2>(&i.b, i.o, i.d), old);
                assert_eq!(research::lean::<false, 0>(&i.b, i.o, i.d), old);
                assert_eq!(research::lean::<true, 0>(&i.b, i.o, i.d), old);
                assert_eq!(research::lean_split::<false, 0, 1>(&i.b, i.o, i.d), old);
                assert_eq!(
                    interval_previous::intersect(
                        i.b.min.into_array(),
                        i.b.max.into_array(),
                        i.o.into_array(),
                        i.d.into_array()
                    ),
                    old
                );
                if bevy_passes {
                    assert_eq!(bevy(i).map(f32::to_bits), entry_bits(i), "Bevy entry bits in {name}/{n}");
                    assert_eq!(bevy_repack(i).map(f32::to_bits), bevy(i).map(f32::to_bits));
                    // The f32 entry and the exact interval agree on every hit decision here.
                    assert_eq!(bevy(i).is_some(), old.is_some(), "Bevy hit decision in {name}/{n}");
                    if let (Some(entry), Some((near, _))) = (bevy(i), old) {
                        let expected = near.max(0.0);
                        assert!((entry - expected).abs() <= 4e-6 * expected.max(1.0), "Bevy entry in {name}/{n}");
                    }
                }
                for (engine, candidate) in [
                    (3, research::reciprocal(&i.b, i.o, i.d)),
                    (4, research::float_slabs(&i.b, i.o, i.d)),
                    (5, research::normalized(&i.b, i.o, i.d)),
                    (6, research::rational_filtered(&i.b, i.o, i.d)),
                ] {
                    if active.contains(&engine) {
                        assert_eq!(
                            candidate.is_some(),
                            old.is_some(),
                            "research candidate disagrees on timing fixture"
                        );
                    }
                }
            }
            let mut runs = [1; NAMES.len()];
            for &e in &active {
                while time(e, &input, &mut out, runs[e]) * ((runs[e] * input.len()) as f64) < 20e6 {
                    runs[e] *= 2;
                }
            }
            let mut times: [Vec<f64>; NAMES.len()] = std::array::from_fn(|_| Vec::new());
            for s in 0..15 {
                for k in 0..active.len() {
                    let e = active[(s + k) % active.len()];
                    times[e].push(time(e, &input, &mut out, runs[e]));
                }
            }
            for &e in &active {
                let t = &mut times[e];
                let med = median(t);
                let mad = median(&mut t.iter().map(|x| (x - med).abs()).collect::<Vec<_>>());
                println!("{name},{n},{},{med:.3},{mad:.3}", NAMES[e]);
            }
        }
    }
}
