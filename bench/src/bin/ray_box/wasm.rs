//! The ray/box comparisons in WASM. The whole query: `HullIndex::clear`, the three-mesh-bvh port
//! and brute force on the native bin's scenes, timed by `run` from `bench/js/ray_box_hierarchy.mjs`.
//! The node test: the previous production packet, production's packet and its single box on the
//! native bin's rows, timed by `node_run` from `bench/js/ray_box.mjs` beside three.js and
//! PlayCanvas; `identity` checks production against the previous packet lane for lane.
#[path = "binary.rs"]
mod binary;
#[path = "cases.rs"]
mod cases;
#[path = "packet.rs"]
mod previous;
#[allow(dead_code)]
#[path = "../../../../crates/spatial/src/slabs.rs"]
mod production;
#[path = "rays.rs"]
mod rays;
#[path = "scene.rs"]
mod scene;

use integra_kernel::math::{Aabb, Vec3};
use integra_spatial::{Hull, HullIndex, Segment};
use rays::ones;
use std::cell::RefCell;
use std::hint::black_box;

struct Scene {
    hulls: Vec<Hull>,
    lines: Vec<Segment>,
    index: HullIndex,
    binary: binary::Binary,
    expected: Vec<bool>,
}

thread_local! {
    static SCENE: RefCell<Option<Scene>> = const { RefCell::new(None) };
}

const SCENES: [(usize, &str); 6] =
    [(1024, "long"), (1024, "short"), (1024, "axis"), (8192, "long"), (8192, "short"), (8192, "axis")];

fn clear(s: &Scene, engine: usize, line: &Segment) -> bool {
    match engine {
        0 => s.index.clear(line),
        1 => s.binary.clear(line),
        _ => line.clear_of(&s.hulls),
    }
}

/// Builds scene `k`; returns how many lines are clear, or -1 when an engine disagrees with brute
/// force on any line.
#[unsafe(no_mangle)]
pub extern "C" fn load(k: usize) -> i32 {
    let (hull_count, kind) = SCENES[k];
    let (hulls, lines) = scene::scene(hull_count, kind);
    let index = HullIndex::new(hulls.clone());
    let binary = binary::Binary::new(&hulls, 1e-3);
    let mut s = Scene { hulls, lines, index, binary, expected: Vec::new() };
    s.expected = s.lines.iter().map(|l| clear(&s, 2, l)).collect();
    let agree = (0..2).all(|e| s.lines.iter().zip(&s.expected).all(|(l, &x)| clear(&s, e, l) == x));
    let count = s.expected.iter().filter(|&&x| x).count() as i32;
    SCENE.with(|cell| *cell.borrow_mut() = Some(s));
    if agree { count } else { -1 }
}

/// Engine 0 index, 1 binary, 2 brute force, over every line, `repeats` times.
#[unsafe(no_mangle)]
pub extern "C" fn run(engine: usize, repeats: usize) -> u32 {
    SCENE.with(|cell| {
        let s = cell.borrow();
        let s = s.as_ref().unwrap();
        let mut total = 0;
        for _ in 0..repeats {
            total += black_box(&s.lines).iter().filter(|l| clear(s, engine, l)).count() as u32;
        }
        total
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn lines() -> usize {
    SCENE.with(|cell| cell.borrow().as_ref().map_or(0, |s| s.lines.len()))
}

struct Ray {
    origin: Vec3,
    direction: Vec3,
    old: previous::Slabs,
    new: production::Slabs,
    one: production::Ray,
    boxes: Vec<Aabb>,
    old_packets: Vec<(previous::Bounds4, u8)>,
    packets: Vec<(production::Bounds4, u8)>,
}

thread_local! {
    static RAYS: RefCell<Vec<Ray>> = const { RefCell::new(Vec::new()) };
}

/// Builds node-test row `k` of [`rays::ROWS`]; returns its hits, or -1 when an engine disagrees
/// with the exact interval on any box.
#[unsafe(no_mangle)]
pub extern "C" fn node_load(k: usize) -> i32 {
    let (boxes, hit, parallel) = rays::ROWS[k];
    let input: Vec<Ray> = rays::rays(rays::count(boxes), boxes, hit, parallel)
        .into_iter()
        .map(|(origin, direction, boxes)| Ray {
            origin,
            direction,
            old: previous::Slabs::new(origin, direction, 0.0, 100.0),
            new: production::Slabs::new(origin, direction, 0.0, 100.0),
            one: production::Ray::new(origin, direction, 0.0, 100.0),
            old_packets: rays::packets(&boxes, previous::Bounds4::new),
            packets: rays::packets(&boxes, production::Bounds4::new),
            boxes,
        })
        .collect();
    let mut hits = 0;
    for r in &input {
        for (k, b) in r.boxes.iter().enumerate() {
            let exact = b.ray(r.origin, r.direction).is_some_and(|(enter, exit)| enter < 100.0 && exit > 0.0);
            let lane = 1 << (k % 4);
            let old = r.old.mask(&r.old_packets[k / 4].0) & lane != 0;
            let new = r.new.mask(&r.packets[k / 4].0, 15) & lane != 0;
            if old != exact || new != exact || r.new.crosses(b) != exact || r.one.crosses(b) != exact {
                return -1;
            }
            hits += exact as i32;
        }
    }
    RAYS.with(|cell| *cell.borrow_mut() = input);
    hits
}

/// Boxes in the loaded row.
#[unsafe(no_mangle)]
pub extern "C" fn node_boxes() -> usize {
    RAYS.with(|cell| cell.borrow().iter().map(|r| r.boxes.len()).sum())
}

/// Engine 0 previous packet, 1 production packet, 2 production single box, over every box of
/// the loaded row, `repeats` times; `setup` sets each ray up inside the timed loop.
#[unsafe(no_mangle)]
pub extern "C" fn node_run(engine: usize, setup: bool, repeats: usize) -> u32 {
    RAYS.with(|cell| {
        let input = cell.borrow();
        let mut total = 0;
        for _ in 0..repeats {
            let input = black_box(&input[..]);
            total += match (engine, setup) {
                (0, false) => previous_loop::<false>(input),
                (0, true) => previous_loop::<true>(input),
                (1, false) => production_loop::<false>(input),
                (1, true) => production_loop::<true>(input),
                (_, false) => one_box_loop::<false>(input),
                (_, true) => one_box_loop::<true>(input),
            } as u32;
        }
        total
    })
}

#[inline(never)]
fn previous_loop<const SETUP: bool>(input: &[Ray]) -> usize {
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
fn production_loop<const SETUP: bool>(input: &[Ray]) -> usize {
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
fn one_box_loop<const SETUP: bool>(input: &[Ray]) -> usize {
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

/// Production against the previous packet on `count` cases of every kind ([`cases::identity`]):
/// the lanes compared (a difference traps).
#[unsafe(no_mangle)]
pub extern "C" fn identity(count: usize) -> u32 {
    cases::identity(count)[0] as u32
}
