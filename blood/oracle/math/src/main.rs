use integra_kernel::math as k;
use integra_math::*;
struct H(hash::Fnv64);
impl H {
    fn new() -> H { H(hash::Fnv64::new()) }
    fn f(&mut self, x: f32) { let b = if x.is_nan() { 0x7fc0_0000 } else { x.to_bits() }; self.0.write_u64(b as u64) }
    fn v(&mut self, v: [f32; 3]) { for x in v { self.f(x) } }
    fn p(&mut self, v: [f32; 2]) { for x in v { self.f(x) } }
    fn d(&mut self, x: f64) { let b = if x.is_nan() { 0x7ff8 << 48 } else { x.to_bits() }; self.0.write_u64(b) }
    fn n(&mut self, x: u64) { self.0.write_u64(x) }
    fn done(self, name: &str) { println!("{name} 0x{:016x}", self.0.finish()) }
}
// Every bit pattern class: raw words, and angles in a playable range.
fn sweep(name: &str, f: impl Fn(f32) -> f32) {
    let mut h = H::new();
    let mut r = random::Rng::seeded(7);
    for _ in 0..200_000 { h.f(f(f32::from_bits(r.next_u64() as u32))); h.f(f(r.range(-20.0, 20.0))); h.f(f(r.range(-1.1, 1.1))); }
    for x in [0.0, -0.0, 1.0, -1.0, f32::INFINITY, f32::NEG_INFINITY, f32::NAN, f32::MIN_POSITIVE, 1e-45] { h.f(f(x)) }
    h.done(name);
}
fn sweep2(name: &str, f: impl Fn(f32, f32) -> f32) {
    let mut h = H::new();
    let mut r = random::Rng::seeded(11);
    for _ in 0..200_000 {
        let w = r.next_u64(); h.f(f(f32::from_bits(w as u32), f32::from_bits((w >> 32) as u32)));
        let (a, b) = (r.range(0.0, 9.0), r.range(-6.0, 6.0)); h.f(f(a, b));
    }
    let edge = [0.0, -0.0, 1.0, -1.0, f32::INFINITY, f32::NEG_INFINITY, f32::NAN, f32::MIN_POSITIVE, 1e-45, 2.0, 1e30];
    for a in edge { for b in edge { h.f(f(a, b)) } }
    h.done(name);
}
fn main() {
    sweep("sin", k::sin); sweep("cos", k::cos); sweep("tan", k::tan); sweep("asin", k::asin); sweep("acos", k::acos);
    sweep("atan", k::atan); sweep("exp", k::exp); sweep("ln", k::ln); sweep("wrap_angle", trig::wrap_angle);
    sweep("srgb_to_linear", color::srgb_to_linear); sweep("linear_to_srgb", color::linear_to_srgb);
    sweep("linear_to_srgb8", |x| color::linear_to_srgb8(x) as f32);
    sweep("smoother", ease::smoother); sweep("ease_out_back", ease::ease_out_back);
    sweep2("atan2", k::atan2); sweep2("powf", k::powf); sweep2("hypot", k::hypot);
    { let mut h = H::new(); for b in 0..=255 { h.f(color::srgb8_to_linear(b)) } h.done("srgb8_table"); }
    let mut r = random::Rng::seeded(13);
    let c = |r: &mut random::Rng| -> [f32; 3] { std::array::from_fn(|_| { let v = r.range(-3.0, 3.0); if r.below(5) == 0 { v.round() } else { v } }) };
    { let mut h = H::new(); for _ in 0..200_000 {
        let (a, b, o, mut d) = (c(&mut r), c(&mut r), c(&mut r), c(&mut r));
        for x in &mut d { if r.below(4) == 0 { *x = 0.0 } }
        let (lo, hi): ([f32; 3], [f32; 3]) = (std::array::from_fn(|i| lo(a[i], b[i])), std::array::from_fn(|i| hi(a[i], b[i])));
        match ray::intersect(lo, hi, o, d) { None => h.n(1), Some((x, y)) => { h.f(x); h.f(y) } }
        match ray::intersect_step(lo, hi, o, d) { None => h.n(1), Some(x) => h.f(x) }
        let (p, q) = (k::Aabb { min: k::Vec3::from_array(lo), max: k::Vec3::from_array(hi) }, k::Aabb::from_center(k::Vec3::from_array(o), k::Vec3::new(0.5, 0.75, 1.0)));
        h.n(p.overlaps(&q) as u64); h.f(p.gap(&q)); h.v(p.closest_point(k::Vec3::from_array(d)).into_array()); h.f(p.distance_to(k::Vec3::from_array(d))); h.n(p.contains_xz(k::Vec3::from_array(o)) as u64);
    } h.done("boxes"); }
    { let mut h = H::new(); for _ in 0..100_000 {
        let (a, b, d, e) = (c(&mut r), c(&mut r), c(&mut r), c(&mut r));
        h.v(vec::normalize_or(a, vec::UP)); h.v(vec::perpendicular(vec::normalize_or(a, vec::UP))); h.v(vec::face_normal(a, b, d));
        let (q, t) = vec::closest_on_segment(a, b, d); h.v(q); h.f(t);
        h.v(r.direction());
        let (a, b, d, e) = ([a[0], a[1]], [b[0], b[1]], [d[0], d[1]], [e[0], e[1]]);
        h.f(plane::turn(a, b, d)); h.n(plane::segments_cross(a, b, d, e) as u64); h.f(plane::segments_distance(a, b, d, e)); h.f(plane::segment_distance(a, b, d));
    } h.done("vectors"); }
    { let mut h = H::new(); for _ in 0..200 {
        let pts: Vec<[f32; 2]> = (0..3 + r.below(20)).map(|_| [r.range(-9.0, 9.0), r.range(-9.0, 9.0)]).collect();
        let p = [r.range(-9.0, 9.0), r.range(-9.0, 9.0)];
        h.n(plane::inside_polygon(&pts, p) as u64);
        let (d, e, q) = plane::polygon_edge_distance(&pts, p).unwrap(); h.f(d); h.n(e as u64); h.p(q);
        for closed in [false, true] { for p in polyline::chaikin(&pts, closed, 2) { h.p(p) } }
        for t in [0.5, 2.0] { for p in polyline::simplify(&pts, t) { h.p(p) } for p in polyline::resample(&pts, t) { h.p(p) } }
        let view = view::View::looking([p[0], 2.0, p[1]], [0.0; 3], [0.1, 1.0, 0.0], 1.0, 1.6);
        for q in &pts { match view.project([q[0], 0.5, q[1]]) { None => h.n(1), Some((uv, d)) => { h.p(uv); h.f(d) } } }
    } h.done("plane"); }
    { let mut h = H::new(); for _ in 0..200 {
        let (nx, ny) = (2 + r.below(9) as usize, 2 + r.below(9) as usize);
        let f: Vec<f32> = (0..nx * ny).map(|_| r.signed()).collect();
        for [a, b] in contour::segments(nx, ny, 0.1, |i, j| f[j * nx + i]) { h.p(a); h.p(b) }
        for l in contour::lines(nx, ny, 0.1, |i, j| f[j * nx + i]) { h.n(l.closed as u64); for p in l.points { h.p(p) } }
        for l in contour::fill(nx, ny, 0.1, |i, j| f[j * nx + i]) { h.n(l.len() as u64); for p in l { h.p(p) } }
    } h.done("contours"); }
    { let mut h = H::new(); for _ in 0..200 {
        let (cols, rows) = (2 + r.below(6) as usize, 2 + r.below(6) as usize);
        let pts: Vec<[f32; 3]> = (0..cols * rows).map(|_| std::array::from_fn(|_| (r.range(-2.0, 2.0) * 2.0).round() * 0.5)).collect();
        let tris: Vec<[u32; 3]> = (0..40).map(|_| std::array::from_fn(|_| r.below((cols * rows) as u32))).collect();
        let mut out = vec![[0.0; 3]; pts.len()];
        vec::vertex_normals(&pts, &tris, &mut out); for n in &out { h.v(*n) }
        for n in vec::welded_vertex_normals(&pts, &tris) { h.v(n) }
        for (c, v) in [(false, false), (false, true), (true, false), (true, true)] { vec::grid_vertex_normals(&pts, &mut out, cols, c, v); for n in &out { h.v(*n) } }
    } h.done("normals"); }
    { let mut h = H::new(); for _ in 0..200 {
        let mut s = spring::Spring::new(r.range(0.1, 4.0), r.range(0.1, 2.0)); s.impulse(3.0); h.f(s.peak_gain()); for _ in 0..30 { s.update(0.016); h.f(s.value()); }
    } h.done("spring"); }
    let _ = |h: &mut H| h.d(0.0);
}
// Zeros ordered by sign, as Blood's min and max have them.
fn lo(a: f32, b: f32) -> f32 { if a == b { if a.is_sign_negative() { a } else { b } } else { a.min(b) } }
fn hi(a: f32, b: f32) -> f32 { if a == b { if a.is_sign_negative() { b } else { a } } else { a.max(b) } }
