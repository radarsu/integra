//! Shared fixtures and pre-change kernels for both arenas.

use std::hint::black_box;

use integra_kernel::math::{Aabb, Vec3};

#[path = "layout.rs"]
pub mod layout;

pub const COUNTS: [usize; 3] = [1, 32, 4096];
pub const CASES: [&str; 4] = ["hit", "separated", "touching", "mixed"];
pub const OPERATIONS: [&str; 3] = ["overlaps", "closest_point", "contains_xz"];

#[derive(Clone, Copy)]
#[repr(C)]
pub struct Query {
    pub bounds: Aabb,
    pub other: Aabb,
    pub point: Vec3,
}

pub fn fixture(case: usize, count: usize) -> Vec<Query> {
    let mut seed = 37u32;
    let mut draw = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        seed >> 16
    };
    (0..count)
        .map(|_| {
            let centre = Vec3::from_array(std::array::from_fn(|_| (draw() as i32 % 4096 - 2048) as f32 * 0.25));
            let half = Vec3::from_array(std::array::from_fn(|_| 0.5 + (draw() % 8) as f32 * 0.25));
            let bounds = Aabb::from_center(centre, half);
            let kind = if case == 3 { (draw() % 3) as usize } else { case };
            let box_axis = (draw() % 3) as usize;
            let point_axis = [0, 2][(draw() % 2) as usize];
            let mut other_centre = centre;
            let mut point = centre;
            if kind != 0 {
                let gap = if kind == 1 { (1 + draw() % 16) as f32 * 0.25 } else { 0.0 };
                let sign = if draw() & 1 == 0 { 1.0 } else { -1.0 };
                point.set_axis(point_axis, centre.axis(point_axis) + sign * (half.axis(point_axis) + gap));
                other_centre.set_axis(box_axis, centre.axis(box_axis) + sign * (half.axis(box_axis) + gap + 0.5));
            }
            // The horizontal test deliberately ignores altitude, even far outside the box.
            point.y += (draw() % 61) as f32 - 30.0;
            Query { bounds, other: Aabb::from_center(other_centre, Vec3::ONE * 0.5), point }
        })
        .collect()
}

// Keep the old kernels out of line, as in the cross-crate dev build.
#[inline(never)]
fn previous_overlap(b: &Aabb, o: &Aabb) -> bool {
    b.min.x < o.max.x
        && b.max.x > o.min.x
        && b.min.y < o.max.y
        && b.max.y > o.min.y
        && b.min.z < o.max.z
        && b.max.z > o.min.z
}

#[inline(never)]
fn previous_closest(b: &Aabb, p: Vec3) -> Vec3 {
    // The kernel crate inlined Vec3::max and Vec3::min into the old out-of-line clamp.
    Vec3::new(p.x.max(b.min.x).min(b.max.x), p.y.max(b.min.y).min(b.max.y), p.z.max(b.min.z).min(b.max.z))
}

#[inline(never)]
fn previous_contains(b: &Aabb, p: Vec3) -> bool {
    p.x >= b.min.x && p.x <= b.max.x && p.z >= b.min.z && p.z <= b.max.z
}

pub fn run(op: usize, current: bool, queries: &[Query], output: &mut [u32], repeat: usize) {
    match (op, current) {
        (0, false) => measure(queries, output, repeat, |q| [previous_overlap(&q.bounds, &q.other) as u32]),
        (0, true) => measure(queries, output, repeat, |q| [q.bounds.overlaps(&q.other) as u32]),
        (1, false) => {
            measure(queries, output, repeat, |q| previous_closest(&q.bounds, q.point).into_array().map(f32::to_bits))
        }
        (1, true) => {
            measure(queries, output, repeat, |q| q.bounds.closest_point(q.point).into_array().map(f32::to_bits))
        }
        (2, false) => measure(queries, output, repeat, |q| [previous_contains(&q.bounds, q.point) as u32]),
        (2, true) => measure(queries, output, repeat, |q| [q.bounds.contains_xz(q.point) as u32]),
        _ => unreachable!(),
    }
}

pub fn measure<Q, const N: usize>(queries: &[Q], output: &mut [u32], repeat: usize, apply: impl Fn(&Q) -> [u32; N]) {
    let (output, tail) = output.as_chunks_mut::<N>();
    assert_eq!(output.len(), queries.len());
    assert!(tail.is_empty());
    for _ in 0..repeat {
        for (q, out) in black_box(queries).iter().zip(black_box(&mut *output)) {
            *out = apply(q);
        }
    }
}

pub const fn width(op: usize) -> usize {
    if op == 1 { 3 } else { 1 }
}

pub fn verify_exceptional() {
    let check = |q: Query| {
        let expected = previous_closest(&q.bounds, q.point).into_array();
        for (a, b) in q.bounds.closest_point(q.point).into_array().into_iter().zip(expected) {
            assert!(a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan()), "{a:?} != {b:?}");
        }
        let overlap = previous_overlap(&q.bounds, &q.other);
        assert_eq!(q.bounds.overlaps(&q.other), overlap);
        let contains = previous_contains(&q.bounds, q.point);
        assert_eq!(q.bounds.contains_xz(q.point), contains);
    };
    let extreme =
        [f32::NEG_INFINITY, f32::MIN, -1.0, -0.0, 0.0, f32::from_bits(1), 1.0, f32::MAX, f32::INFINITY, f32::NAN];
    for lo in extreme {
        for hi in extreme {
            for p in extreme {
                let point = Vec3::new(p, p, p);
                check(Query {
                    bounds: Aabb { min: Vec3::new(lo, lo, lo), max: Vec3::new(hi, hi, hi) },
                    other: Aabb { min: point, max: point },
                    point,
                });
            }
        }
    }
    let mut seed = 79u32;
    let mut vector = || {
        Vec3::from_array(std::array::from_fn(|_| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            f32::from_bits(seed)
        }))
    };
    for _ in 0..200_000 {
        check(Query {
            bounds: Aabb { min: vector(), max: vector() },
            other: Aabb { min: vector(), max: vector() },
            point: vector(),
        });
    }
}
