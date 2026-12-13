//! The whole-query scenes, shared by the native bin and the WASM arena.

use integra_kernel::Random;
use integra_kernel::math::{Aabb, Vec3};
use integra_spatial::{Hull, Segment};

pub fn scene(hull_count: usize, kind: &str) -> (Vec<Hull>, Vec<Segment>) {
    let mut rng = Random::seeded(91);
    let hulls: Vec<_> = (0..hull_count)
        .map(|_| {
            Hull::boxed(Aabb::from_center(
                Vec3::new(rng.range(-100.0, 100.0), rng.range(-10.0, 10.0), rng.range(-100.0, 100.0)),
                Vec3::new(0.5, 2.0, 0.5),
            ))
        })
        .collect();
    let lines = (0..4096)
        .map(|i| {
            let point = |r: &mut Random| Vec3::new(r.range(-120.0, 120.0), r.range(-15.0, 15.0), r.range(-120.0, 120.0));
            let from = point(&mut rng);
            let to = match kind {
                // Sight lines between neighbours, up to 8 m.
                "short" => {
                    let way = Vec3::new(rng.range(-1.0, 1.0), rng.range(-0.3, 0.3), rng.range(-1.0, 1.0));
                    from + way.normalize_or_zero() * rng.range(0.5, 8.0)
                }
                // Level lines along x or z: two zero direction axes.
                "axis" => {
                    let length = rng.range(-60.0, 60.0);
                    from + if i % 2 == 0 { Vec3::new(length, 0.0, 0.0) } else { Vec3::new(0.0, 0.0, length) }
                }
                _ => point(&mut rng),
            };
            Segment::new(from, to, 1e-3, 1e-4)
        })
        .collect();
    (hulls, lines)
}

