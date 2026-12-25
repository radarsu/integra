//! Spheres against frusta and view cones.
use super::*;

pub fn planes() -> [[f32; 4]; 6] {
    [
        [0.8, 0.0, -0.6, 0.0], [-0.8, 0.0, -0.6, 0.0], [0.0, 0.8, -0.6, 0.0], [0.0, -0.8, -0.6, 0.0],
        [0.0, 0.0, -1.0, -0.1], [0.0, 0.0, 1.0, 1000.0],
    ]
}

pub fn spheres(count: usize) -> Vec<[f32; 4]> {
    let mut r = Lcg(47);
    (0..count).map(|_| [r.signed() * 1200.0, r.signed() * 1200.0, r.signed() * 1200.0, r.unit() * 50.0]).collect()
}

/// Whether each of `spheres` is seen, told four at a time.
pub fn seen<'a>(frustum: &'a Frustum, spheres: &'a [[f32; 4]]) -> impl Iterator<Item = u8> + 'a {
    spheres.chunks(4).flat_map(|list| {
        let told = frustum.intersects_spheres4(&std::array::from_fn(|i| list[i.min(list.len() - 1)]));
        (0..list.len()).map(move |i| told >> i & 1)
    })
}

pub fn run() {
    let frustum = Frustum::new(planes());
    let mut h = H::new();
    h.bytes(&seen(&frustum, &spheres(4099)).collect::<Vec<_>>());
    h.done("ordinary");
    // Any bits at all: huge, tiny, infinite and not numbers.
    let mut r = Lcg(83);
    let mut h = H::new();
    for _ in 0..20_000 {
        let planes = std::array::from_fn(|_| std::array::from_fn(|_| f32::from_bits(r.next())));
        let s: [[f32; 4]; 4] = std::array::from_fn(|_| std::array::from_fn(|_| f32::from_bits(r.next())));
        h.bytes(&[Frustum::new(planes).intersects_spheres4(&s)]);
    }
    h.done("bits");
    let mut h = H::new();
    let mut r = Lcg(11);
    for _ in 0..20_000 {
        let cone = ViewCone::new(
            [r.signed() * 10.0, r.signed() * 10.0, r.signed() * 10.0],
            [r.signed(), r.signed(), r.signed()],
            r.unit() * 3.3, 0.5 + r.unit() * 3.0, r.unit() * 0.2,
        );
        h.bytes(&[cone.sees([r.signed() * 60.0, r.signed() * 60.0, r.signed() * 60.0], r.signed() * 6.0) as u8]);
    }
    h.done("cone");
}
