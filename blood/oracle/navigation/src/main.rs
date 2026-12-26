//! One hash per question over a seeded town; `navigation/golden_tests.blood` repeats each. With `bench`,
//! times instead: what `navigation/bench_tests.blood` measures.
use integra_kernel::Random;
use integra_kernel::math::{Aabb, Vec3};
use integra_math::hash;
use integra_navigation::Flow;
use integra_navigation::source::{hull_words, surface};
use integra_navigation::steer::{self, Agent};
use integra_navigation::*;
use integra_spatial::{Hull, Plane};
mod bench;
struct H(hash::Fnv64);
impl H {
    fn new() -> H { H(hash::Fnv64::new()) }
    fn f(&mut self, x: f32) { self.n(if x.is_nan() { 0x7fc0_0000 } else { x.to_bits() } as u64) }
    fn v(&mut self, v: Vec3) { for x in v.into_array() { self.f(x) } }
    fn n(&mut self, x: u64) { self.0.write_u64(x) }
    fn o(&mut self, x: Option<f32>) { match x { None => self.n(1), Some(x) => self.f(x) } }
    fn path(&mut self, p: &Path) { self.n(p.whole as u64); self.n(p.expanded as u64); self.n(p.corners.len() as u64); for c in &p.corners { self.v(c.at); self.n(c.link as u64) } }
    fn done(self, name: &str) { println!("{name} 0x{:016x}", self.0.finish()) }
}
pub fn v(x: f32, y: f32, z: f32) -> Vec3 { Vec3::new(x, y, z) }
/// Walls, platforms, storeys, steps and ramps strewn over 80 m, off the clearing at (36, 36).
pub struct Town { hulls: Vec<Hull>, epoch: u64 }
fn town(seed: u64, epoch: u64) -> Town {
    let mut r = Random::seeded(seed);
    let mut hulls = vec![];
    for k in 0..220u64 {
        let (x, z) = (r.range(-40.0, 40.0), r.range(-40.0, 40.0));
        let (a, b) = (r.range(0.0, 1.0), r.range(0.0, 1.0));
        let (at, half) = match k % 6 {
            0 => (v(x, 1.5, z), v(1.0 + a * 5.0, 1.5, 0.1 + b * 0.1)),
            1 => (v(x, 1.5, z), v(0.05 + b * 0.1, 1.5, 1.0 + a * 5.0)),
            2 => (v(x, a, z), v(1.0 + b * 2.0, a, 2.5)),
            3 => (v(x, 3.0, z), v(2.0 + a * 2.0, 0.15, 2.0 + b * 2.0)),
            4 => (v(x, 0.2 + a * 0.3, z), v(0.5 + b, 0.2 + a * 0.3, 0.8)),
            _ => (v(x, 1.0, z), v(2.5, 1.0, 1.0 + b)),
        };
        let bounds = Aabb::from_center(at, half);
        if bounds.max.x > 29.0 && bounds.max.z > 29.0 { continue }
        hulls.push(if k % 6 == 5 { let n = v(if k % 4 == 1 { -0.5 } else { 0.5 }, 1.0, 0.0).normalize_or_zero(); Hull::cut(bounds, &[Plane { normal: n, offset: n.dot(at) }]).unwrap() } else { Hull::boxed(bounds) });
    }
    Town { hulls, epoch }
}
/// Up and down between 0 and 1, every two metres.
fn wave(x: f32) -> f32 { let t = x * 0.25 - (x * 0.25).floor(); if t < 0.5 { t * 2.0 } else { 2.0 - t * 2.0 } }
fn land(x: f32, z: f32) -> Option<f32> {
    if x > -30.0 && x < -28.9 { return None }
    if x > 29.0 && z > 29.0 { return Some(0.0) }
    if x > -20.0 && x < -14.0 && z > -20.0 && z < -14.0 { return Some(-4.0) }
    if z > 25.0 { return Some(-1.0) }
    Some(if x > 10.0 { wave(x) * 1.2 + wave(z * 0.7) } else { 0.0 })
}
impl Source for Town {
    fn epoch(&self) -> u64 { self.epoch }
    fn inputs(&self, area: Area, out: &mut Vec<u64>) { let mut h = vec![]; self.solids(area, &mut h); for h in &h { hull_words(h, out) } }
    fn solids(&self, a: Area, out: &mut Vec<Hull>) {
        out.extend(self.hulls.iter().filter(|h| { let b = h.bounds; b.max.x >= a.min[0] && b.min.x <= a.max[0] && b.max.z >= a.min[1] && b.min.z <= a.max[1] }).copied())
    }
    fn ground(&self, columns: &Columns, out: &mut Vec<(u32, Run)>) {
        for c in 0..columns.len() {
            let (x, z) = columns.middle(c);
            let Some(top) = land(x, z) else { continue };
            out.push((c, Run { bottom: f32::NEG_INFINITY, top, surface: surface::LAND }));
            if top == -1.0 { out.push((c, Run { bottom: -1.0, top: -0.2, surface: surface::WATER })) }
            if x.abs() <= 6.0 && z >= 4.75 && z <= 5.25 { out.push((c, Run { bottom: 0.0, top: 6.0, surface: surface::BARRIER })) }
        }
    }
}
pub const WALKER: Profile = Profile { radius: 0.4, berth: 0.0, height: 1.8, step: 0.5, slope: 1.0, drop: 3.0, climb: 0.0, cling: false, jump: 0.0 };
pub const PROFILES: [Profile; 5] = [
    WALKER,
    Profile { radius: 0.95, height: 2.5, step: 1.1, climb: 10.0, ..WALKER },
    Profile { jump: 1.5, drop: 0.0, berth: 0.65, ..WALKER },
    Profile { radius: 0.2, height: 1.2, slope: f32::INFINITY, cling: true, drop: 8.0, ..WALKER },
    Profile { radius: 1.25, height: 3.0, step: 0.4, slope: 0.5, drop: 1.5, ..WALKER },
];
pub fn spot(r: &mut Random, q: &Query, size: f32) -> Vec3 {
    let (x, z) = (r.range(-size, size), r.range(-size, size));
    let up = r.range(0.0, 6.0);
    v(x, q.floor(v(x, up, z), 0.0, 20.0).unwrap_or(0.0), z)
}
/// The port writes a point as `[x,y,z]` where the engine writes its fields' names.
fn points_as_arrays(json: &str) -> String {
    let mut parts = json.split("{\"x\":");
    let mut out = parts.next().unwrap().to_owned();
    for part in parts { out += "["; out += &part.replacen(",\"y\":", ",", 1).replacen(",\"z\":", ",", 1).replacen('}', "]", 1); }
    out
}
fn main() {
    if std::env::args().any(|a| a == "bench") { return bench::run() }
    let mesh = Mesh::new(DEFAULT);
    let (whole, wrecked) = (town(17, 1), { let mut t = town(17, 2); t.hulls.retain({ let mut i = 0; move |_| { i += 1; i % 9 != 0 } }); t });
    let towns = [&whole, &wrecked];
    { let mut r = Random::seeded(1); let mut h = H::new(); for t in towns { let q = mesh.query(t, WALKER); for _ in 0..5000 { let at = v(r.range(-42.0, 42.0), r.range(-5.0, 7.0), r.range(-42.0, 42.0)); h.o(q.floor(at, 0.5, 3.0)) } } h.done("floor"); }
    { let mut r = Random::seeded(2); let mut h = H::new(); for t in towns { for p in PROFILES { let q = mesh.query(t, p); for k in 0..500 { let a = spot(&mut r, &q, 42.0);
        match q.nearest(a, (k % 4) as f32) { None => h.n(1), Some(p) => h.v(p) } let ray = q.raycast(a, v(a.x + r.range(-9.0, 9.0), a.y, a.z + r.range(-9.0, 9.0))); h.n(ray.clear as u64); h.v(ray.reached) } } } h.done("rays"); }
    for (name, seed, limits) in [("whole", 3, Limits::default()), ("first", 8, Limits { nodes: 64, refine: 12.0, corners: 2, snap: 1.0, room: 20.0 }), ("some", 9, Limits { nodes: 512, refine: 24.0, corners: 5, snap: 2.0, room: 40.0 })] {
        let mut r = Random::seeded(seed); let mut h = H::new(); let mut n = [0; 3];
        for t in towns { for p in PROFILES { let q = mesh.query(t, p); for _ in 0..80 { let (a, b) = (spot(&mut r, &q, 41.0), spot(&mut r, &q, 41.0)); let path = q.path(a, b, limits); n[0] += path.whole as u32; n[1] += path.corners.iter().filter(|c| c.link != Link::Walk).count() as u32; n[2] += path.expanded; h.path(&path) } } }
        eprintln!("{name}: {n:?} of 800"); h.done(name);
    }
    { let mut r = Random::seeded(4); let mut h = H::new(); for t in towns { for p in PROFILES { let q = mesh.query(t, p); for k in 0..4 { let goal = spot(&mut r, &q, 38.0); let mut flow = Flow::default(); q.flow(goal, 10.0, if k == 0 { 300 } else { 100_000 }, &mut flow); h.n(flow.len() as u64);
        for _ in 0..400 { let a = v(goal.x + r.range(-10.0, 10.0), goal.y, goal.z + r.range(-10.0, 10.0)); match flow.way(&q, a) { None => h.n(1), Some((w, left)) => { h.v(w); h.n(left as u64) } } } } } } h.done("flow"); }
    { let mut r = Random::seeded(5); let mut h = H::new(); let mut n = 0; for t in towns { for p in PROFILES { let q = mesh.query(t, p); for most in [40, usize::MAX] { let goal = spot(&mut r, &q, 38.0); let beacon = q.beacon(goal, 80.0, most); h.n(beacon.len() as u64); h.n(q.holds(&beacon) as u64);
        for k in 0..40 { let a = spot(&mut r, &q, 41.0); let path = q.lead(&beacon, a, if k % 2 == 0 { Limits::default() } else { Limits { refine: 12.0, corners: 2, ..Limits::default() } }); n += path.whole as u32; h.path(&path) } } } } eprintln!("led: {n} of 800"); h.done("beacon"); }
    { let mut r = Random::seeded(6); let mut h = H::new(); for k in 0..2000u32 { let agent = |r: &mut Random, size: f32| Agent { pos: v(r.range(-size, size), r.range(0.0, 1.0), r.range(-size, size)), vel: v(r.range(-4.0, 4.0), 0.5, r.range(-4.0, 4.0)), radius: r.range(0.2, 1.0) };
        let me = agent(&mut r, 1.0); let others: Vec<Agent> = (0..k % 12).map(|_| agent(&mut r, 8.0)).collect(); let wanted = if k % 50 == 0 { Vec3::ZERO } else { v(r.range(-5.0, 5.0), 1.0, r.range(-5.0, 5.0)) }; h.v(steer::avoid(&me, wanted, &others, 1.5)) } h.done("avoid"); }
    { let mut r = Random::seeded(7); let mut h = H::new(); let mut kept = H::new(); let q = mesh.query(&whole, WALKER); let plan = Replan { every: 30, moved: 2.0, share: 0.25 }; let mut route = Route::default(); let mut feet = spot(&mut r, &q, 38.0); let mut goal = spot(&mut r, &q, 38.0); let mut plans = 0;
        for tick in 0..5000u64 { if tick % 97 == 0 { goal = spot(&mut r, &q, 38.0) } goal.x += r.range(-0.2, 0.2);
            if plan.due(&route, tick + (1 << 32) - 5, feet, goal) { plans += 1; route.set(tick + (1 << 32) - 5, goal, &q.path(feet, goal, Limits { nodes: 200, refine: 12.0, corners: 3, ..Limits::default() })) }
            kept.0.write(bytemuck::bytes_of(&route)); if tick % 10 == 0 { kept.0.write(points_as_arrays(&serde_json::to_string(&route).unwrap()).as_bytes()) }
            route.advance(feet, 0.4, 1.0);
            if let Some((at, link)) = route.next() { feet = feet + (at - feet).normalize_or_zero() * 0.3; h.n(link as u64) }
            h.v(feet); h.n(route.count as u64 | (route.flags as u64) << 8 | (route.planned as u64) << 32); if let Some((at, link)) = route.after() { h.v(at); h.n(link as u64) } }
        eprintln!("planned {plans}"); h.done("route"); kept.done("route as kept"); }
}
