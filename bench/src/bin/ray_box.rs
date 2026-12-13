//! Conservative BVH ray/box tests: the previous production packet, production (four boxes a
//! packet, and one box), Bevy's actual API, and Bevy held to integra's contract; then the whole
//! `HullIndex::clear` query against a three-mesh-bvh port, a Bevy-picking-style scan and brute
//! force (`ray_box/wasm.rs`, `js/ray_box.mjs` and `js/ray_box_hierarchy.mjs` time both in WASM).
//! `cargo run --release --manifest-path bench/Cargo.toml --bin ray_box`
//! Interleaved warmed samples; setup+query and retained-ray costs measured separately. Each
//! engine and setup mode is its own loop, so no engine's loop carries another's code.
//! No GPU, allocation, direction normalization, or fixture generation in the timed queries.
//! Linux x64 uses thread CPU time to exclude time descheduled on a busy shared machine;
//! other targets use wall time. Output identifies the timer used.

use std::hint::black_box;
use std::time::{Duration, Instant};

use bevy_math::{Dir3A, Vec3A};
use bevy_shape::{Aabb3d, RayCast3d};
use integra_kernel::Random;
use integra_kernel::math::{Aabb, Vec3};
use integra_spatial::{HullIndex, Segment};
use rays::ones;
use scene::scene;

#[path = "ray_box/binary.rs"]
mod binary;
#[path = "ray_box/cases.rs"]
mod cases;
#[path = "ray_box/guarded.rs"]
mod guarded;
#[path = "ray_box/packet.rs"]
mod previous;
#[allow(dead_code)]
#[path = "../../../crates/spatial/src/slabs.rs"]
mod production;
#[path = "ray_box/rays.rs"]
mod rays;
#[path = "ray_box/scene.rs"]
mod scene;

struct Ray {
    origin: Vec3,
    direction: Vec3,
    old: previous::Slabs,
    new: production::Slabs,
    one: production::Ray,
    bevy: RayCast3d,
    guarded: guarded::Guarded,
    boxes: Vec<Aabb>,
    old_packets: Vec<(previous::Bounds4, u8)>,
    packets: Vec<(production::Bounds4, u8)>,
    bevy_boxes: Vec<Aabb3d>,
}

fn fixture(count: usize, boxes: usize, hit_percent: usize, parallel: bool) -> Vec<Ray> {
    rays::rays(count, boxes, hit_percent, parallel)
        .into_iter()
        .map(|(origin, direction, boxes)| Ray {
            origin,
            direction,
            old: previous::Slabs::new(origin, direction, 0.0, 100.0),
            new: production::Slabs::new(origin, direction, 0.0, 100.0),
            one: production::Ray::new(origin, direction, 0.0, 100.0),
            bevy: bevy_ray(origin, direction),
            guarded: guarded::Guarded::new(origin, direction, 0.0, 100.0),
            old_packets: rays::packets(&boxes, previous::Bounds4::new),
            packets: rays::packets(&boxes, production::Bounds4::new),
            bevy_boxes: boxes.iter().map(bevy_box).collect(),
            boxes,
        })
        .collect()
}

fn bevy_ray(o: Vec3, d: Vec3) -> RayCast3d {
    RayCast3d::new(Vec3A::from_array(o.into_array()), Dir3A::new_unchecked(Vec3A::from_array(d.into_array())), 100.0)
}

fn bevy_box(b: &Aabb) -> Aabb3d {
    Aabb3d { min: Vec3A::from_array(b.min.into_array()), max: Vec3A::from_array(b.max.into_array()) }
}

fn validate(input: &[Ray]) {
    for r in input {
        for (k, (a, b)) in r.boxes.iter().zip(&r.bevy_boxes).enumerate() {
            let exact = a.ray(r.origin, r.direction).is_some_and(|(enter, exit)| enter < 100.0 && exit > 0.0);
            let lane = 1 << (k % 4);
            assert_eq!(r.old.mask(&r.old_packets[k / 4].0) & lane != 0, exact, "fixture too close to a boundary");
            assert_eq!(r.new.mask(&r.packets[k / 4].0, 15) & lane != 0, exact);
            assert_eq!(r.new.crosses(a), exact);
            assert_eq!(r.one.crosses(a), exact);
            assert_eq!(r.bevy.aabb_intersection_at(b).is_some(), exact);
            assert_eq!(r.guarded.crosses(b), exact);
        }
        for ((old, valid), (new, _)) in r.old_packets.iter().zip(&r.packets) {
            assert_eq!(r.old.mask(old) & valid, r.new.mask(new, *valid), "production and previous packets");
        }
    }
}

/// Every engine's loop, one function per engine and setup mode.
const ENGINES: [&str; 5] = ["previous", "production", "one_box", "bevy", "bevy_guarded"];

#[inline(never)]
fn previous<const SETUP: bool>(input: &[Ray]) -> usize {
    let mut hits = 0;
    for r in input {
        let prepared;
        let ray = if SETUP {
            prepared = previous::Slabs::new(r.origin, r.direction, 0.0, 100.0);
            &prepared
        } else {
            &r.old
        };
        for (packet, valid) in &r.old_packets {
            hits += ones(ray.mask(packet) & valid);
        }
    }
    hits
}

#[inline(never)]
fn production<const SETUP: bool>(input: &[Ray]) -> usize {
    let mut hits = 0;
    for r in input {
        let prepared;
        let ray = if SETUP {
            prepared = production::Slabs::new(r.origin, r.direction, 0.0, 100.0);
            &prepared
        } else {
            &r.new
        };
        for (packet, valid) in &r.packets {
            hits += ones(ray.mask(packet, *valid));
        }
    }
    hits
}

#[inline(never)]
fn one_box<const SETUP: bool>(input: &[Ray]) -> usize {
    let mut hits = 0;
    for r in input {
        let prepared;
        let ray = if SETUP {
            prepared = production::Ray::new(r.origin, r.direction, 0.0, 100.0);
            &prepared
        } else {
            &r.one
        };
        for b in &r.boxes {
            hits += ray.crosses(b) as usize;
        }
    }
    hits
}

#[inline(never)]
fn bevy<const SETUP: bool>(input: &[Ray]) -> usize {
    let mut hits = 0;
    for r in input {
        let prepared;
        let ray = if SETUP {
            prepared = bevy_ray(r.origin, r.direction);
            &prepared
        } else {
            &r.bevy
        };
        for b in &r.bevy_boxes {
            hits += ray.aabb_intersection_at(b).is_some() as usize;
        }
    }
    hits
}

#[inline(never)]
fn bevy_guarded<const SETUP: bool>(input: &[Ray]) -> usize {
    let mut hits = 0;
    for r in input {
        let prepared;
        let ray = if SETUP {
            prepared = guarded::Guarded::new(r.origin, r.direction, 0.0, 100.0);
            &prepared
        } else {
            &r.guarded
        };
        for b in &r.bevy_boxes {
            hits += ray.crosses(b) as usize;
        }
    }
    hits
}

fn query<const SETUP: bool>(input: &[Ray], engine: usize) -> usize {
    match engine {
        0 => previous::<SETUP>(input),
        1 => production::<SETUP>(input),
        2 => one_box::<SETUP>(input),
        3 => bevy::<SETUP>(input),
        _ => bevy_guarded::<SETUP>(input),
    }
}

fn sample(mut run: impl FnMut(), iterations: usize) -> f64 {
    let now = Instant::now();
    let cpu = thread_cpu_ns();
    for _ in 0..iterations {
        run();
    }
    let spent = cpu.map_or_else(|| now.elapsed().as_nanos(), |start| (thread_cpu_ns().unwrap() - start) as u128);
    spent as f64 / iterations as f64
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

fn measure(mut run: impl FnMut(usize), engines: usize, units: usize) -> Vec<(f64, f64)> {
    let mut iterations = vec![1; engines];
    for (e, count) in iterations.iter_mut().enumerate() {
        let now = Instant::now();
        while now.elapsed() < Duration::from_millis(50) {
            run(e);
        }
        while sample(|| run(e), *count) * (*count as f64) < 20e6 {
            *count *= 2;
        }
    }
    let mut samples = vec![Vec::new(); engines];
    for s in 0..21 {
        for k in 0..engines {
            let e = (s + k) % engines;
            samples[e].push(sample(|| run(e), iterations[e]) / units as f64);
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

// The whole query, `HullIndex::clear`, against a three-mesh-bvh binary BVH (`ray_box/binary.rs`)
// and what a Bevy app does without a BVH: bevy_picking's ray-cast backend walks every entity,
// culls it with `RayCast3d::aabb_intersection_at` on its `Aabb3d`, and runs the exact test on
// survivors. The brute-force row is the exact test on every hull (`Segment::clear_of`). Every
// engine must give each line the brute-force answer before timing.
const WHOLE: [&str; 4] = ["index", "binary", "bevy_scan", "brute"];

fn hierarchy() {
    println!("scene,hulls,lines,clear,{}", WHOLE.map(|e| format!("{e}_ns,{e}_mad")).join(","));
    for (hull_count, kind) in
        [(1024, "long"), (1024, "short"), (1024, "axis"), (8192, "long"), (8192, "short"), (8192, "axis")]
    {
        let (hulls, lines) = scene(hull_count, kind);
        let index = HullIndex::new(hulls.clone());
        let binary = binary::Binary::new(&hulls, 1e-3);
        let bevy_boxes: Vec<_> = hulls.iter().map(|h| bevy_box(&h.bounds)).collect();
        let bevy_scan = |l: &Segment| {
            let delta = l.to() - l.from();
            let Ok((direction, length)) = Dir3A::new_and_length(Vec3A::from_array(delta.into_array())) else {
                return l.clear_of(&hulls);
            };
            let ray = RayCast3d::new(Vec3A::from_array(l.from().into_array()), direction, length);
            !hulls.iter().zip(&bevy_boxes).any(|(h, b)| ray.aabb_intersection_at(b).is_some() && l.crosses(h))
        };
        let clear = |e: usize, l: &Segment| match e {
            0 => index.clear(l),
            1 => binary.clear(l),
            2 => bevy_scan(l),
            _ => l.clear_of(&hulls),
        };
        let expected: Vec<bool> = lines.iter().map(|l| clear(3, l)).collect();
        for e in 0..3 {
            let wrong = lines.iter().zip(&expected).filter(|&(l, &x)| clear(e, l) != x).count();
            assert_eq!(wrong, 0, "{kind}/{hull_count}: {} differs from brute force on {wrong} lines", WHOLE[e]);
        }
        let times = measure(
            |e| {
                black_box(black_box(&lines).iter().filter(|l| clear(e, l)).count());
            },
            WHOLE.len(),
            lines.len(),
        );
        let cells: Vec<_> = times.iter().map(|(t, m)| format!("{t:.3},{m:.3}")).collect();
        println!("{kind},{hull_count},{},{},{}", lines.len(), expected.iter().filter(|&&x| x).count(), cells.join(","));
    }
}

fn main() {
    if let Some(path) = std::env::args().nth(1) {
        export(&path);
        return;
    }
    println!("timer,{}", if thread_cpu_ns().is_some() { "thread_cpu_ns" } else { "wall_ns" });
    boundary_checks();
    identity_checks(1_000_000);
    guarded_checks(1_000_000);
    println!(
        "mode,boxes_per_ray,hit_percent,parallel,{},{}",
        ENGINES.map(|e| format!("{e}_ns")).join(","),
        ENGINES.map(|e| format!("{e}_mad")).join(",")
    );
    for (boxes, hit, parallel) in rays::ROWS {
        let input = fixture(rays::count(boxes), boxes, hit, parallel);
        validate(&input);
        for setup in [false, true] {
            let times = measure(
                |e| {
                    black_box(if setup {
                        query::<true>(black_box(&input), e)
                    } else {
                        query::<false>(black_box(&input), e)
                    });
                },
                ENGINES.len(),
                input.len() * boxes,
            );
            let (ns, mad): (Vec<_>, Vec<_>) = times.iter().map(|(t, m)| (format!("{t:.3}"), format!("{m:.3}"))).unzip();
            println!(
                "{},{boxes},{hit},{parallel},{},{}",
                if setup { "setup+query" } else { "retained" },
                ns.join(","),
                mad.join(",")
            );
        }
    }
    hierarchy();
}

// Optional path argument exports every row's fixture for the reference JS engines.
fn export(path: &str) {
    use std::fmt::Write;
    let mut json = String::from("[");
    for (row, (boxes, hit, parallel)) in rays::ROWS.into_iter().enumerate() {
        if row > 0 {
            json.push(',');
        }
        write!(json, "{{\"boxes\":{boxes},\"hit\":{hit},\"parallel\":{parallel},\"rays\":[").unwrap();
        for (i, (origin, direction, list)) in rays::rays(rays::count(boxes), boxes, hit, parallel).iter().enumerate() {
            if i > 0 {
                json.push(',');
            }
            write!(
                json,
                "{{\"origin\":{:?},\"direction\":{:?},\"boxes\":[",
                origin.into_array(),
                direction.into_array()
            )
            .unwrap();
            for (j, b) in list.iter().enumerate() {
                if j > 0 {
                    json.push(',');
                }
                write!(json, "{{\"min\":{:?},\"max\":{:?}}}", b.min.into_array(), b.max.into_array()).unwrap();
            }
            json.push_str("]}");
        }
        json.push_str("]}");
    }
    json.push(']');
    std::fs::write(path, json).unwrap();
}

fn boundary_checks() {
    let mut rng = Random::seeded(1729);
    let (mut touched, mut bevy_misses) = (0, 0);
    for _ in 0..100_000 {
        // The ray touches the corner at exactly t=1, entering the x slab as it leaves y.
        let point = Vec3::new(rng.range(1.0, 100.0), rng.range(-100.0, -1.0), rng.range(1.0, 100.0));
        let bounds = Aabb { min: point, max: point + Vec3::ONE };
        assert_eq!(bounds.ray(Vec3::ZERO, point), Some((1.0, 1.0)));
        let ray = production::Slabs::new(Vec3::ZERO, point, 0.0, 100.0);
        assert_ne!(ray.mask(&production::Bounds4::new([bounds; 4]), 1), 0);
        assert!(ray.crosses(&bounds));
        assert!(production::Ray::new(Vec3::ZERO, point, 0.0, 100.0).crosses(&bounds));
        // Bevy takes a unit direction: the same corner on the normalized ray, wherever the exact
        // interval still meets it.
        let dir = point.normalize_or_zero();
        if bounds.ray(Vec3::ZERO, dir).is_some_and(|(enter, exit)| enter < 100.0 && exit > 0.0) {
            touched += 1;
            assert!(production::Ray::new(Vec3::ZERO, dir, 0.0, 100.0).crosses(&bounds));
            assert!(guarded::Guarded::new(Vec3::ZERO, dir, 0.0, 100.0).crosses(&bevy_box(&bounds)));
            bevy_misses += bevy_ray(Vec3::ZERO, dir).aabb_intersection_at(&bevy_box(&bounds)).is_none() as usize;
        }
    }
    println!(
        "boundary_checks,100000,production_misses,0,unit_rays_touching,{touched},bevy_guarded_misses,0,bevy_misses,{bevy_misses}"
    );
}

/// Bevy held to the contract never culls a box of `cases.rs` the exact interval says is crossed;
/// sign-selected bounds would (boxes whose bounds come in either order).
fn guarded_checks(count: usize) {
    let mut cases = cases::Cases::new(0x5eed);
    let mut crossed = 0;
    for _ in 0..count {
        let cases::Case { origin, dir, start, end, boxes, .. } = cases.next();
        let ray = guarded::Guarded::new(origin, dir, start, end);
        for b in &boxes {
            if b.ray(origin, dir).is_some_and(|(enter, exit)| enter < end && exit > start) {
                crossed += 1;
                assert!(ray.crosses(&bevy_box(b)), "Bevy guarded culls {b:?}: {origin:?} {dir:?} {start}..{end}");
            }
        }
    }
    println!("guarded_checks,{count},lanes,{},crossed,{crossed},bevy_guarded_misses,0", 4 * count);
}

fn identity_checks(count: usize) {
    let [lanes, hits, parallel, irregular] = cases::identity(count);
    println!("identity_checks,{count},lanes,{lanes},hits,{hits},parallel_rays,{parallel},non_finite_rays,{irregular}");
}
