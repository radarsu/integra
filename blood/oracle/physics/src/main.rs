//! One hash per sweep over seeded scenes; `physics/golden_tests.blood` repeats each. With `bench`, times
//! instead: what `physics/bench_tests.blood` measures.
mod bench;
mod rigid;
mod walk;
use integra_kernel::Random;
use integra_kernel::math::{Aabb, Vec3};
use integra_math::hash;
use integra_spatial::{Hull, Plane};
pub struct H(hash::Fnv64);
impl H {
    pub fn new() -> H { H(hash::Fnv64::new()) }
    pub fn f(&mut self, x: f32) { let b = if x.is_nan() { 0x7fc0_0000 } else { x.to_bits() }; self.n(b as u64) }
    pub fn v(&mut self, v: Vec3) { for x in v.into_array() { self.f(x) } }
    pub fn b(&mut self, b: Aabb) { self.v(b.min); self.v(b.max) }
    pub fn n(&mut self, x: u64) { self.0.write_u64(x) }
    pub fn done(self, name: &str) { println!("{name} 0x{:016x}", self.0.finish()) }
}
pub fn v(x: f32, y: f32, z: f32) -> Vec3 { Vec3::new(x, y, z) }
pub fn within(r: &mut Random, x: f32, y: f32, z: f32) -> Vec3 { v(r.range(-x, x), r.range(-y, y), r.range(-z, z)) }
/// A box at the origin cut by up to three planes.
pub fn stone(r: &mut Random, half: Vec3, cuts: u64) -> Hull {
    let bounds = Aabb::from_center(Vec3::ZERO, half);
    let cuts: Vec<Plane> = (0..cuts).map(|i| {
        let n = v(r.range(-1.0, 1.0), if i == 2 { 0.0 } else { r.range(-1.0, 1.0) }, r.range(-1.0, 1.0)).normalize_or_zero();
        Plane { normal: n, offset: half.dot(v(n.x.abs(), n.y.abs(), n.z.abs())) * r.range(0.4, 0.9) }
    }).collect();
    Hull::cut(bounds, &cuts).unwrap_or(Hull::boxed(bounds))
}
fn main() {
    if std::env::args().any(|a| a == "bench") { return bench::run(); }
    rigid::run();
    walk::run();
}
