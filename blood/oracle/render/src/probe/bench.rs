//! The Rust's times for `blood run render -- bench`: the same work, nanoseconds an item, the best of many rounds.
use super::*;
use std::hint::black_box;
use std::time::Instant;

/// The best round of `rounds`, each `work` on a fresh `setup`, in nanoseconds an item.
fn best<T>(name: &str, items: usize, rounds: usize, mut setup: impl FnMut() -> T, mut work: impl FnMut(&mut T)) {
    let mut best = f64::MAX;
    for _ in 0..rounds {
        let mut input = setup();
        let start = Instant::now();
        work(&mut input);
        best = best.min(start.elapsed().as_nanos() as f64);
        black_box(&input);
    }
    println!("{name}: {:.2} ns", best / items as f64);
}

pub fn run() {
    let mut scratch = Vec::new();
    for (kind, name) in [(0, "spread"), (2, "eight keys"), (3, "ordered"), (5, "nearly ordered")] {
        for count in [200, 1000, 10_000] {
            let mut r = Lcg(5);
            let keys = sort::keys(kind, count, &mut r);
            best(&format!("sort {name} {count}"), count, 2000, || keys.clone(), |k| {
                crate::sort::stable_descending(k, &mut scratch)
            });
        }
    }
    let list = packed::vertices(10_000);
    let mut out = Vec::new();
    best("pack merged", list.len(), 500, || (), |_| crate::packed::merged_vertices(&list, &mut out));
    let mut streams: [Vec<u8>; 4] = Default::default();
    best("pack streams", list.len(), 500, || (), |_| crate::packed::plain_streams(&list, &mut streams));
    best("pack vertices", list.len(), 500, || (), |_| {
        black_box(list.iter().map(crate::packed::vertex).collect::<Vec<_>>());
    });
    best("pack textured", list.len(), 500, || (), |_| {
        black_box(crate::packed::textured(&list));
    });
    let (frustum, spheres) = (Frustum::new(cull::planes()), cull::spheres(10_000));
    let mut seen = vec![0u8; spheres.len()];
    best("cull spheres", spheres.len(), 2000, || (), |_| {
        frustum.cull_spheres(&spheres, &mut seen, |o, v| *o = v as u8);
        black_box(&seen);
    });
    let mut r = Lcg(1);
    let list: Vec<Mat4> = (0..1000).map(|_| math::matrix(&mut r)).collect();
    best("matrix product", 1000, 2000, || (), |_| {
        for m in &list {
            black_box(m.mul(&list[0]));
        }
    });
    best("matrix inverse", 1000, 2000, || (), |_| {
        for m in &list {
            black_box(m.inverse());
        }
    });
    effects();
}

fn effects() {
    let mut r = Lcg(77);
    let rows: Vec<crate::VfxRow> =
        (0..8).map(|_| std::array::from_fn(|_| [0.2 + r.unit(), r.unit(), r.unit(), 0.0])).collect();
    let mut e: crate::VfxEmitter = bytemuck::Zeroable::zeroed();
    e.origin = [0.0, 1.0, 0.0];
    (e.age, e.rate, e.newest, e.rates, e.life, e.speed) = (3.0, 300.0, 899, 600, [1.0, 2.0], [1.0, 3.0]);
    (e.right, e.up, e.forward) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    (e.scale, e.intensity, e.keep, e.drawn, e.size_random) = (1.0, 1.0, 1.0, u32::MAX, [1.0, 1.0]);
    (e.spread, e.gravity, e.drag, e.seed) = (0.6, [0.0, -3.0, 0.0], 0.8, 99);
    (e.turbulence, e.curl, e.curl_evolve) = ([0.3, 1.0], [0.5, 1.0], 0.3);
    (e.flags, e.radius, e.color, e.lit, e.soft, e.fps) = (crate::VfxEmitter::SPHERE, 0.5, [0.5; 3], 1.0, -1.0, -1.0);
    e.path = crate::VfxEmitter::NO_PATH;
    let mut sprites = Vec::new();
    best("expand an emitter", 600, 2000, || (), |_| {
        sprites.clear();
        e.expand(&rows, &mut sprites);
        black_box(&sprites);
    });
    let camera = crate::Camera {
        eye: [0.0, 2.0, 18.0],
        target: [0.0; 3],
        fov_y: 1.0,
        near: 0.1,
        far: 200.0,
        up: crate::Camera::UP,
    };
    let mut r = Lcg(11);
    let kinds = [
        crate::Sprite::Glow,
        crate::Sprite::Puff,
        crate::Sprite::Spark,
        crate::Sprite::Ring,
        crate::Sprite::Drop,
        crate::Sprite::Ripple,
    ];
    let particles: Vec<crate::Particle> = (0..4000)
        .map(|_| {
            let center = [r.signed() * 20.0, r.signed() * 20.0, r.signed() * 20.0];
            let size = 0.1 + r.unit();
            let sprite = kinds[(r.next() >> 16) as usize % 6];
            crate::Particle::new(center, size, [0.5, 0.4, 0.3], r.unit(), sprite).with_seed(r.unit())
        })
        .collect();
    best("fit particles", 4000, 500, || (), |_| {
        black_box(crate::fit_particles(&particles, &camera, 16.0 / 9.0, 24.0));
    });
    let a: Vec<f32> = (0..2000).map(|i| 1000.0 - i as f32 * 0.4).collect();
    let b: Vec<f32> = (0..2000).map(|i| 900.0 - i as f32 * 0.3).collect();
    let c: Vec<f32> = (0..2000).map(|i| 700.0 - (i / 64) as f32 * 10.0).collect();
    let mut order = crate::soft_order::SoftOrder::default();
    best("one order of 3 kinds", 6000, 1000, || (), |_| {
        order.order(&[&a, &[], &b, &[], &[], &c, &[], &[], &[]], crate::soft_order::MOST_RUNS);
    });
}
