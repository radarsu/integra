//! One hash per query over a seeded sweep; `spatial/golden_tests.blood` repeats each. With `bench`,
//! times instead: what `spatial/benches.blood` measures.
use integra_kernel::Random;
use integra_kernel::math::{Aabb, Vec3};
use integra_math::hash;
use integra_spatial::*;
struct H(hash::Fnv64);
impl H {
    fn new() -> H { H(hash::Fnv64::new()) }
    fn f(&mut self, x: f32) { let b = if x.is_nan() { 0x7fc0_0000 } else { x.to_bits() }; self.n(b as u64) }
    fn v(&mut self, v: Vec3) { for x in v.into_array() { self.f(x) } }
    fn b(&mut self, b: Aabb) { self.v(b.min); self.v(b.max) }
    fn n(&mut self, x: u64) { self.0.write_u64(x) }
    fn h(&mut self, h: &Hull) { self.b(h.bounds); for c in h.cuts() { self.v(c.normal); self.f(c.offset) } }
    fn done(self, name: &str) { println!("{name} 0x{:016x}", self.0.finish()) }
}
fn v(x: f32, y: f32, z: f32) -> Vec3 { Vec3::new(x, y, z) }
fn within(r: &mut Random, x: f32, y: f32, z: f32) -> Vec3 { v(r.range(-x, x), r.range(-y, y), r.range(-z, z)) }
fn town(r: &mut Random, n: u64) -> Vec<Hull> {
    (0..n).map(|k| {
        let c = within(r, 60.0, 12.0, 60.0);
        let c = if k % 5 == 0 { v(c.x.round(), c.y.round(), c.z.round()) } else { c };
        let h = v(r.range(0.05, 4.0), r.range(0.05, 3.0), r.range(0.05, 4.0));
        let h = if k % 7 == 0 { v(h.x * 20.0, 0.1, h.z) } else { h };
        let bounds = Aabb::from_center(c, h);
        let cuts: Vec<Plane> = (0..k % 4).map(|i| {
            let n = v(r.range(-1.0, 1.0), if i == 2 { 0.0 } else { 1.0 }, r.range(-1.0, 1.0)).normalize_or_zero();
            Plane { normal: n, offset: n.dot(c) + r.range(0.0, 0.5) }
        }).collect();
        Hull::cut(bounds, &cuts).unwrap_or(Hull::boxed(bounds))
    }).collect()
}
fn probe(k: u64) -> Probe {
    match k % 4 { 0 => Probe::Point, 1 => Probe::Ball(0.35), 2 => Probe::Box(v(0.2, 0.3, 0.4)), _ => Probe::Walker { half: v(0.4, 0.9, 0.4), walkable: 0.7 } }
}
fn body_box(r: &mut Random) -> Aabb {
    let c = within(r, 60.0, 2.0, 60.0);
    let (kind, a, b) = (r.range(0.0, 1.0), r.range(0.0, 1.0), r.range(0.0, 1.0));
    let half = if kind < 0.8 { v(0.1 + a, 0.6, 0.1 + b) } else if kind < 0.95 { v(a * 12.0, b, b * 3.0) } else { v(20.0 + a * 70.0, 0.5, 20.0 + b * 70.0) };
    Aabb::from_center(c, half)
}
fn shape(r: &mut Random, k: u64) -> Reach {
    let (at, eye) = (within(r, 9.0, 1.0, 9.0), v(0.0, 1.6, 0.0));
    let turn = |r: &mut Random| { let d = within(r, 1.0, 0.0, 1.0).normalize_or_zero(); if d == Vec3::ZERO { v(1.0, 0.0, 0.0) } else { d } };
    let (facing, to) = (turn(r), turn(r));
    let (radius, spread, half) = (r.range(0.2, 4.0), r.range(0.0, 3.5), v(0.3, 0.9, 0.3));
    let far = at + within(r, 6.0, 1.0, 6.0);
    let side = if k % 16 < 8 { Side::Round } else { Side::Box };
    let band = match k % 3 { 0 => Band::ANY, 1 => Band::feet(1.2), _ => Band::Meets { low: -0.5, high: 1.5 } };
    match k % 8 {
        0 => Reach::Sector { apex: at, half, facing, radius, spread, height: 1.0, eye },
        1 => Reach::Arc { apex: at, half, from: facing, to, radius, spread: spread * 0.1, height: 1.0, eye },
        2 => Reach::Disc { centre: at, radius, band, side, eye },
        3 => Reach::Ball { centre: at, radius, eye },
        4 => Reach::Swipe { centre: at + facing * 1.5, radius, from: at, facing, back: 0.3, eye },
        5 => Reach::Lane { from: at, way: facing, length: radius * 2.0, half: 0.5, height: 1.0, tall: 0.9 },
        6 => Reach::Strip { from: at, to: far, radius: radius * 0.4, band, side },
        _ => Reach::Capsule { from: at, to: far, radius: radius * 0.3 },
    }
}
struct Dunes;
impl sight::Relief for Dunes {
    fn under(&self, start: Vec3, dir: Vec3, length: f32) -> Option<f32> {
        (0..200).map(|i| i as f32 * 0.5).take_while(|&t| t <= length).find(|&t| { let p = start + dir * t; p.y < (p.x * 0.2).abs() % 3.0 - 1.0 })
    }
    fn solid_at(&self, p: Vec3) -> bool { p.x.abs() % 5.0 > 1.0 }
    fn shaped_across(&self, a: Vec3, b: Vec3, margin: f32) -> bool { a.z.min(b.z) + margin < 30.0 && a.z.max(b.z) - margin > 30.5 }
}
impl sight::Cover for Dunes { fn across(&self, a: Vec3, b: Vec3, margin: f32) -> bool { a.x.min(b.x) + margin < -30.0 && a.x.max(b.x) - margin > -29.5 } }
impl sight::Veil for Dunes { fn hides(&self, a: Vec3, b: Vec3, margin: f32, depth: f32) -> bool { (a.z.max(b.z) - margin).min(13.0) - (a.z.min(b.z) + margin).max(10.0) >= depth } }
fn bodies(r: &mut Random, n: u32) -> Vec<Candidate<u32>> {
    (0..n).map(|i| {
        let centre = within(r, 9.0, 1.2, 9.0);
        let half = match i % 5 { 0 => v(1.6, 0.4, 0.2), 1 => v(0.2, 1.2, 1.4), _ => v(0.3, 0.9, 0.3) };
        Candidate { key: i.wrapping_mul(7919) % 1009, centre, half, aim: centre }
    }).collect()
}
mod bench;
mod parts;
/// The port writes a point as `[x,y,z]` where the engine writes its fields' names.
fn points_as_arrays(json: &str) -> String {
    let mut parts = json.split("{\"x\":");
    let mut out = parts.next().unwrap().to_owned();
    for part in parts { out += "["; out += &part.replacen(",\"y\":", ",", 1).replacen(",\"z\":", ",", 1).replacen('}', "]", 1); }
    out
}
fn main() {
    if std::env::args().any(|a| a == "bench") { return bench::run() }
    let mut r = Random::seeded(1);
    let hulls = town(&mut r, 1500);
    { let mut h = H::new(); for (k, hull) in hulls.iter().enumerate() { h.h(hull); h.h(&hull.turned(k as u32)); h.h(&hull.translated(v(1.5, -2.25, 0.1))); h.f(hull.volume());
        hull.each_face(|p, points| { h.v(p.normal); h.f(p.offset); for &q in points { h.v(q) } }); for q in hull.corners() { h.v(q) } } h.done("hulls"); }
    { let mut h = H::new(); for k in 0..300_000u64 {
        let hull = &hulls[(k % 1500) as usize]; let c = hull.bounds.center(); let e = hull.bounds.half_extents(); let p = probe(k / 3);
        let at = c + within(&mut r, 1.0, 1.0, 1.0).into_scaled(e * 1.6);
        let mut way = within(&mut r, 6.0, 6.0, 6.0);
        if k % 5 == 0 { way.y = 0.0 } if k % 7 == 0 { way.x = 0.0 }
        if k % 11 == 0 { if let Some(cut) = hull.cuts().first() { way = way - cut.normal * cut.normal.dot(way) } }
        h.f(hull.depth(at, p)); h.n(hull.holds(at, p, 1e-3) as u64); h.n(hull.contains(at) as u64);
        h.n(hull.overlaps(&Aabb::from_center(at, v(0.3, 0.4, 0.5))) as u64);
        match hull.ray_probe(at, way, p) { None => h.n(1), Some((a, b, n)) => { h.f(a); h.f(b); h.v(n) } }
        match hull.sweep(at, way, p, 1e-3) { None => h.n(1), Some(c) => { h.f(c.t); h.v(c.normal) } }
        h.f(hull.exit(at, way.normalize_or_zero(), p, 1e-3));
        match hull.column(at.x, at.z) { None => h.n(1), Some((a, b)) => { h.f(a); h.f(b) } }
    } h.done("probes"); }
    { let mut h = H::new(); for k in 0..300_000u64 {
        let b = Aabb::from_center(within(&mut r, 3.0, 3.0, 3.0), v(1.0, 0.75, 0.5)); let half = within(&mut r, 0.5, 0.5, 0.5); let half = v(half.x.abs(), half.y.abs(), half.z.abs());
        let from = within(&mut r, 5.0, 5.0, 5.0); let mut to = within(&mut r, 5.0, 5.0, 5.0);
        if k % 4 == 0 { to.x = from.x } if k % 6 == 0 { to.y = from.y }
        let other = within(&mut r, 1.0, 1.0, 1.0);
        match sweep(from, to, half, &b, other) { None => h.n(1), Some(t) => h.f(t) }
        match entry_face(&b, from, to, half) { None => h.n(1), Some((a, n)) => { h.v(a); h.v(n) } }
        h.n(cylinder_overlaps(&b, from.x, from.z, 1.0 + half.x, to.y, to.y + 1.0) as u64);
        match ray_cylinder(from, to - from, b.min, 1.0 + half.x, 1.5) { None => h.n(1), Some((t, n)) => { h.f(t); h.v(n) } }
    } h.done("shapes"); }
    { let mut h = H::new(); let index = HullIndex::new(hulls.clone()); let mut found = vec![]; for k in 0..60_000u64 {
        let from = within(&mut r, 70.0, 14.0, 70.0); let mut to = from + within(&mut r, 30.0, 6.0, 30.0); if k % 4 == 0 { to.y = from.y; to.x = from.x } if k % 9 == 0 { to = hulls[(k % 1500) as usize].bounds.max }
        h.n(index.clear(&Segment::new(from, to, 1e-3, if k % 2 == 0 { 0.0 } else { 1e-4 })) as u64);
        found.clear(); index.overlapping(&Aabb::from_center(from, v(3.0, 2.0, 1.0)), &mut found); h.n(found.len() as u64); for &i in &found { h.n(i as u64) }
    } h.done("index"); }
    { let mut h = H::new(); let mut index = BodyIndex::new(4.0); let mut found = vec![]; for _ in 0..500 { index.push(body_box(&mut r)); } for _ in 0..40_000 {
        let slot = r.below(500); index.set(slot, body_box(&mut r));
        let at = within(&mut r, 70.0, 3.0, 70.0); let radius = r.range(0.0, 9.0); found.clear(); index.near(at, radius, &mut found); h.n(found.len() as u64); for &i in &found { h.n(i as u64) }
    } h.done("bodies"); }
    { let mut h = H::new(); let mut grid: Grid<u32> = Grid::new(3.0); for i in 0..2000u32 { let p = within(&mut r, 40.0, 0.0, 40.0); if i % 3 == 0 { grid.insert_box([p.x, p.z], [p.x + r.range(0.0, 9.0), p.z + 2.0], i % 700) } else { grid.insert([p.x, p.z], i) } }
        for _ in 0..5000 { let p = within(&mut r, 45.0, 0.0, 45.0); let radius = r.range(0.0, 7.0); for &i in grid.candidates([p.x, p.z], radius) { h.n(i as u64) } for i in grid.gathered([p.x, p.z], [p.x + radius, p.z + 1.0], 1, |&i| i) { h.n(i as u64) } } h.done("grid"); }
    { let mut h = H::new(); for (n, rounds) in [(60, 20_000), (600, 20_000)] { let targets = Targets::new(bodies(&mut r, n)); let wall = |a: Vec3, b: Vec3| !(a.z < 1.0 && b.z > 1.0);
        for k in 0..rounds { let shapes: Vec<Reach> = (0..1 + k % 3).map(|i| shape(&mut r, k + i * 3)).collect();
            for (key, d) in targets.reach_any(&shapes, |c| c.key % 13 != 0, &wall) { h.n(key as u64); h.f(d) } h.b(shapes[0].bounds()); } } h.done("reach"); }
    // Its own draws: a body thrown past where whole millimetres end, both ways, and walking on from there.
    { let mut r = Random::seeded(2); let mut h = H::new(); let mut past = History::default(); let mut at = Vec3::ZERO; for t in 1..20_000u64 {
        at = if t % 7 == 0 { within(&mut r, 3e6, 3e6, 3e6) } else { at + within(&mut r, 0.6, 0.1, 0.9) };
        past.keep(t, at, v(0.3, 0.9, 0.3), 8);
        h.n(past.len as u64); match past.at(past.newest as f64 - r.range(0.0, 9.0) as f64, 4.0) { None => h.n(1), Some(b) => h.b(b) }
    } h.done("history far out"); }
    { let mut h = H::new(); let world = std::sync::Arc::new(Dunes); let index = std::sync::Arc::new(HullIndex::new(hulls.clone()));
        let rules = sight::Rules { margin: 1e-3, touching: 1.0, probe: 0.05, depth: 2.5 };
        let lines = Sightlines::new(rules).with_solid(index).with_relief(world.clone()).with_cover(world.clone()).with_veil(world);
        for _ in 0..60_000 { let eye = within(&mut r, 60.0, 8.0, 60.0); let at = eye + within(&mut r, 25.0, 4.0, 25.0); let t = Aabb::from_center(at, v(0.4, 0.9, 0.4)); let motion = within(&mut r, 2.0, 0.0, 2.0);
            h.n(lines.clear(eye, at) as u64 | (lines.sees(eye, &t, 20.0) as u64) << 1 | (lines.sees_ahead(eye, motion, &t, motion, 20.0) as u64) << 2) } h.done("sight"); }
    { let mut h = H::new(); let mut kept = hash::Fnv64::new(); let mut past = History::default(); let mut at = Vec3::ZERO; for t in 1..60_000u64 {
        at = if t % 997 == 0 { within(&mut r, 300.0, 9.0, 300.0) } else { at + within(&mut r, 0.6, 0.1, 0.9) };
        past.keep(t + t / 500, at, v(0.3, 0.9, 0.3), 1 + (t / 3000) as u32);
        kept.write(bytemuck::bytes_of(&past)); if t % 50 == 0 { kept.write(points_as_arrays(&serde_json::to_string(&past).unwrap()).as_bytes()) }
        h.n(past.len as u64); let when = past.newest as f64 - r.range(0.0, 40.0) as f64;
        match past.at(when, 4.0) { None => h.n(1), Some(b) => h.b(b) }
    } h.done("history"); H(kept).done("history as kept"); }
    parts::run();
}
trait Scaled { fn into_scaled(self, by: Vec3) -> Vec3; }
impl Scaled for Vec3 { fn into_scaled(self, by: Vec3) -> Vec3 { v(self.x * by.x, self.y * by.y, self.z * by.z) } }
