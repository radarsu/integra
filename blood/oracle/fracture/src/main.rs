//! One hash per sweep; `fracture/golden_tests.blood` repeats each. With `bench`, times instead: what
//! `fracture/bench_tests.blood` measures.
use integra_fracture::{shapes::*, *};
use integra_kernel::math::{Aabb, Vec3};
use integra_math::{hash::Fnv64, random::Rng};
mod bench;
/// A vertex as a renderer's carries it.
#[derive(Clone, Copy)]
pub struct Vertex { position: [f32; 3], normal: [f32; 3], color: [f32; 3], occlusion: f32, params: [f32; 3] }
impl Attributes for Vertex {
    fn position(&self) -> [f32; 3] { self.position }
    fn lerp(&self, to: &Self, t: f32) -> Self {
        let mix = |a: [f32; 3], b: [f32; 3]| std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t);
        Vertex { position: mix(self.position, to.position), normal: mix(self.normal, to.normal), color: mix(self.color, to.color), occlusion: self.occlusion + (to.occlusion - self.occlusion) * t, params: mix(self.params, to.params) }
    }
}
pub fn fresh(p: Point) -> Vertex { Vertex { position: p.position, normal: p.normal, color: [0.5; 3], occlusion: 1.0, params: [p.broken as u8 as f32; 3] } }
pub fn skin(points: &[[f32; 3]]) -> Vec<Vertex> { points.iter().map(|&p| Vertex { position: p, normal: p, color: [p[1], p[0], 0.5], occlusion: p[2], params: [0.0; 3] }).collect() }
struct H(Fnv64);
impl H {
    fn new() -> H { H(Fnv64::new()) }
    fn n(&mut self, x: u64) { self.0.write_u64(x) }
    fn f(&mut self, x: f32) { self.n(x.to_bits() as u64) }
    fn v(&mut self, v: [f32; 3]) { for x in v { self.f(x) } }
    fn pieces(&mut self, f: &Fractured<Vertex>) {
        for g in &f.fragments { self.v(g.centroid); self.f(g.volume); self.f(g.radius); for x in [g.vertices.start, g.vertices.end, g.indices.start, g.indices.end] { self.n(x as u64) } }
        for v in &f.vertices { self.v(v.position); self.v(v.normal); self.v(v.color); self.f(v.occlusion); self.v(v.params) }
        for &i in &f.indices { self.n(i as u64) }
    }
    fn region(&mut self, r: &Region) { self.f(r.volume()); for p in r.planes() { self.v(p.normal.into_array()); self.f(p.offset) } }
    fn done(self, name: &str) { println!("{name} 0x{:016x}", self.0.finish()) }
}
fn draw(r: &mut Rng, s: f32) -> [f32; 3] { let x = r.range(-s, s); let y = r.range(-s, s); [x, y, r.range(-s, s)] }
/// A box, cut `k % 4` ways.
fn region(r: &mut Rng, k: u32) -> Region {
    let c = draw(r, 20.0); let h = draw(r, 1.5);
    let lo: [f32; 3] = std::array::from_fn(|i| c[i] - h[i].abs() - 0.05); let hi: [f32; 3] = std::array::from_fn(|i| c[i] + h[i].abs() + 0.05);
    let cuts: Vec<Plane> = (0..k % 4).map(|_| { let n = Vec3::from_array(r.direction()); Plane { normal: n, offset: n.dot(Vec3::from_array(c)) + r.range(0.0, 0.5) } }).collect();
    if k % 2 == 0 { Region::of_planes(lo, hi, &cuts) } else { Region::of_hull(&Hull::cut(Aabb { min: Vec3::from_array(lo), max: Vec3::from_array(hi) }, &cuts).unwrap()) }
}
/// Meshes of every kind the fracture meets.
fn mesh(r: &mut Rng, k: u32) -> (Vec<[f32; 3]>, Vec<u32>) {
    let (mut p, mut i) = match k % 8 {
        0 => cuboid([-0.5, 0.0, -0.4], [0.5, 1.0, 0.4]),
        1 => torus(1.0, 0.35, 24, 12),
        _ => icosphere(0.8, 1 + k % 3),
    };
    match k % 8 {
        // Dented.
        3 => for q in &mut p { let s = r.range(0.6, 1.2); for x in q { *x *= s } },
        // Two shells overlapping, their corners split.
        4 => { let n = p.len() as u32; let more: Vec<_> = p.iter().map(|q| [q[0] + 0.7, q[1], q[2]]).collect(); p.extend(more); let more: Vec<_> = i.iter().map(|k| k + n).collect(); i.extend(more) }
        // Hollow: a smaller one inside, inside out.
        5 => { let n = p.len() as u32; let more: Vec<_> = p.iter().map(|q| q.map(|x| x * 0.6)).collect(); p.extend(more); let more: Vec<_> = i.iter().rev().map(|k| k + n).collect(); i.extend(more) }
        // Open.
        6 => i.truncate(i.len() / 9 * 6),
        // On a lattice: faces flat together, triangles flat to nothing.
        7 => for q in &mut p { for x in q { *x = (*x * 4.0).round() * 0.25 } },
        _ => {}
    }
    (p, i)
}
fn main() {
    if std::env::args().any(|a| a == "bench") { return bench::run() }
    let mut r = Rng::seeded(1);
    let mut h = H::new();
    for (p, i) in [icosphere(0.7, 3), cuboid([-1.0, 0.0, 2.0], [0.5, 1.5, 3.0]), torus(1.0, 0.3, 20, 9)] { for q in p { h.v(q) } for k in i { h.n(k as u64) } }
    h.done("shapes");
    let mut h = H::new();
    for k in 0..400 { h.region(&region(&mut r, k)) }
    for k in 0..40 { let (p, _) = mesh(&mut r, k); let g = Region::hull_of(p); h.region(&g); for _ in 0..50 { h.n(g.contains(draw(&mut r, 1.2), 0.01) as u64) } }
    h.done("regions");
    let mut h = H::new();
    for k in 0..400 {
        let g = region(&mut r, k); let (lo, hi) = g.bounds();
        let impact = (k % 3 > 0).then(|| std::array::from_fn(|i| if i as u32 == k % 3 { hi[i] } else { (lo[i] + hi[i]) * 0.5 }));
        let s = Sites::scatter(&g, (1 + k % 70) as usize, k as u64, impact);
        for p in s.iter() { h.v(p) }
        let n = s.nearest(&g);
        for _ in 0..200 { let p = draw(&mut r, 2.0); h.n(n.nearest(std::array::from_fn(|i| (lo[i] + hi[i]) * 0.5 + p[i])) as u64) }
    }
    h.done("sites");
    let mut f = Fracturer::new();
    let mut h = H::new();
    for k in 0..400 { let g = region(&mut r, k); let s = Sites::scatter(&g, (1 + k % 70) as usize, k as u64, None); h.pieces(&f.hull(&g, &s, fresh)) }
    for k in 0..40 { let (p, _) = mesh(&mut r, k); let g = Region::hull_of(p); let s = Sites::scatter(&g, 60, k as u64, Some([0.0, 0.8, 0.0])); h.pieces(&f.hull(&g, &s, fresh)) }
    h.done("hulls");
    for kind in 0..8 {
        let mut h = H::new();
        for j in 0..40 {
            let (p, i) = mesh(&mut r, kind + 8 * j);
            let g = Region::hull_of(p.iter().copied());
            // Scattered; or anywhere at all, some outside and some on one another.
            let s = if j % 4 < 3 { Sites::scatter(&g, 2 + 3 * j as usize % 62, j as u64, (j % 2 == 0).then_some([0.0, 0.8, 0.0])) } else { let mut q: Vec<_> = (0..20).map(|_| draw(&mut r, 1.1)).collect(); q[9] = q[4]; q[15] = q[2]; Sites::of(q) };
            h.pieces(&f.mesh(&s, &skin(&p), &i, fresh));
        }
        h.done(["crates", "rings", "balls", "dented", "shells", "hollow", "open", "lattice"][kind as usize]);
    }
    let mut h = H::new();
    let mut out = Fractured::default();
    for k in 0..16 { let (p, i) = mesh(&mut r, k); out.push(&skin(&p), &i) }
    h.pieces(&out);
    h.done("pushed");
}
