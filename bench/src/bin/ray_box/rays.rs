//! The node-test fixtures, shared by the native bin and the WASM arena: rays, each with a list of
//! boxes ahead of it, a given percentage of them on the ray and the rest beside it.

use integra_kernel::Random;
use integra_kernel::math::{Aabb, Vec3};

/// The rows: boxes per ray, percentage of them hit, axis-parallel directions.
pub const ROWS: [(usize, usize, bool); 6] =
    [(1000, 0, false), (1000, 50, false), (1000, 100, false), (8, 50, false), (1, 50, false), (1000, 50, true)];

/// Rays for a row: one box per ray takes 2,048 rays, every other row 64.
pub fn count(boxes: usize) -> usize {
    if boxes == 1 { 2048 } else { 64 }
}

/// Origin, unit direction and boxes of each ray; every box lies 2 to 90 units ahead, so a ray
/// limited to 100 units reaches each one on it.
pub fn rays(count: usize, boxes: usize, hit_percent: usize, parallel: bool) -> Vec<(Vec3, Vec3, Vec<Aabb>)> {
    let mut rng = Random::seeded(0x1234);
    (0..count)
        .map(|i| {
            let origin = Vec3::new(rng.range(-100.0, 100.0), rng.range(-100.0, 100.0), rng.range(-100.0, 100.0));
            let direction = if parallel {
                let mut d = Vec3::ZERO;
                d.set_axis(i % 3, if i % 2 == 0 { 1.0 } else { -1.0 });
                d
            } else {
                Vec3::new(rng.range(-1.0, 1.0), rng.range(-1.0, 1.0), rng.range(-1.0, 1.0)).normalize_or_zero()
            };
            let perpendicular = direction
                .cross(if direction.y.abs() < 0.9 { Vec3::UP } else { Vec3::new(1.0, 0.0, 0.0) })
                .normalize_or_zero();
            let list = (0..boxes)
                .map(|j| {
                    let center = origin
                        + direction * rng.range(2.0, 90.0)
                        + perpendicular * if (i * boxes + j) % 100 < hit_percent { 0.0 } else { 10.0 };
                    Aabb::from_center(center, Vec3::ONE * rng.range(0.05, 1.5))
                })
                .collect();
            (origin, direction, list)
        })
        .collect()
}

/// A ray's boxes four to a packet: the last packet repeats its last box, and `valid` says which
/// lanes hold boxes of the list.
pub fn packets<T>(boxes: &[Aabb], pack: impl Fn([Aabb; 4]) -> T) -> Vec<(T, u8)> {
    boxes
        .chunks(4)
        .map(|chunk| (pack(std::array::from_fn(|k| chunk[k.min(chunk.len() - 1)])), (1u8 << chunk.len()) - 1))
        .collect()
}

/// Hits in a four-lane mask, by table: popcnt is not baseline x86-64, where `count_ones` emulates
/// it in a dozen instructions. Every packet engine counts this way.
#[inline(always)]
pub fn ones(mask: u8) -> usize {
    ((0x4332_3221_3221_2110u64 >> (4 * (mask & 15))) & 15) as usize
}
