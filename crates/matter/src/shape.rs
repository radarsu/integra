//! Shapes that dig, fill and stamp matter. Every operation goes column by column: what a shape
//! covers of one vertical line through the ground is an interval of heights ([`Shape::interval`]).

use integra_kernel::math::{Aabb, Vec3, closest_on_segment};
use integra_math::hash::Fnv64;
use integra_math::plane;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    Sphere { center: Vec3, radius: f32 },
    /// An axis-aligned box.
    Box { min: Vec3, max: Vec3 },
    /// An upright cylinder standing on `base` (its bottom centre).
    Cylinder { base: Vec3, radius: f32, height: f32 },
    /// Every point within `radius` of the segment from `a` to `b` (a tunnel, a trench).
    Capsule { a: Vec3, b: Vec3, radius: f32 },
    /// An upright band along a line, any way round (a wall, a ridge, a ravine, a causeway, a
    /// ramp): every point within `radius` across the ground of the segment between `a`'s and
    /// `b`'s footprints, from `bottom` up to its top, which is `a.y` at `a`'s end and `b.y` at
    /// `b`'s, rising evenly between (round ends keep their end's height). `a` and `b` at one spot
    /// make an upright disc.
    Slab { a: Vec3, b: Vec3, radius: f32, bottom: f32 },
}

fn lo(a: f32, b: f32) -> f32 {
    if b < a { b } else { a }
}

fn hi(a: f32, b: f32) -> f32 {
    if b > a { b } else { a }
}

impl Shape {
    pub fn check(&self) -> Result<(), String> {
        let ok = match *self {
            Shape::Sphere { radius, .. } => radius > 0.0,
            Shape::Box { min, max } => min.x < max.x && min.y < max.y && min.z < max.z,
            Shape::Cylinder { radius, height, .. } => radius > 0.0 && height > 0.0,
            Shape::Capsule { radius, .. } => radius > 0.0,
            Shape::Slab { a, b, radius, bottom } => radius > 0.0 && a.y > bottom && b.y > bottom,
        };
        if ok { Ok(()) } else { Err(format!("{self:?} is empty")) }
    }

    /// The box it fits in.
    pub fn bounds(&self) -> Aabb {
        match *self {
            Shape::Sphere { center, radius } => Aabb::from_center(center, Vec3::ONE * radius),
            Shape::Box { min, max } => Aabb { min, max },
            Shape::Cylinder { base, radius, height } => Aabb {
                min: Vec3::new(base.x - radius, base.y, base.z - radius),
                max: Vec3::new(base.x + radius, base.y + height, base.z + radius),
            },
            Shape::Capsule { a, b, radius } => Aabb {
                min: a.min(b) - Vec3::ONE * radius,
                max: a.max(b) + Vec3::ONE * radius,
            },
            Shape::Slab { a, b, radius, bottom } => Aabb {
                min: Vec3::new(lo(a.x, b.x) - radius, bottom, lo(a.z, b.z) - radius),
                max: Vec3::new(hi(a.x, b.x) + radius, hi(a.y, b.y), hi(a.z, b.z) + radius),
            },
        }
    }

    /// Its middle (where what it digs out is said to come from).
    pub fn center(&self) -> Vec3 {
        self.bounds().center()
    }

    /// The heights the shape covers on the vertical line through `(x, z)`, shrunk about its middle
    /// by `scale` (0..1; 1 is the shape itself): `(bottom, top)`, or `None` if it misses the line.
    /// Shrinking is how a carve's strength falls off towards its edge, harder matter giving way
    /// over less of it.
    pub fn interval(&self, x: f32, z: f32, scale: f32) -> Option<(f32, f32)> {
        match *self {
            Shape::Sphere { center, radius } => {
                let r = radius * scale;
                let (dx, dz) = (x - center.x, z - center.z);
                let d2 = dx * dx + dz * dz;
                if d2 >= r * r {
                    return None;
                }
                let dy = (r * r - d2).sqrt();
                Some((center.y - dy, center.y + dy))
            }
            Shape::Box { min, max } => {
                let c = (min + max) * 0.5;
                let h = (max - min) * (0.5 * scale);
                if x < c.x - h.x || x > c.x + h.x || z < c.z - h.z || z > c.z + h.z {
                    return None;
                }
                Some((c.y - h.y, c.y + h.y))
            }
            Shape::Cylinder { base, radius, height } => {
                let r = radius * scale;
                let (dx, dz) = (x - base.x, z - base.z);
                if dx * dx + dz * dz >= r * r {
                    return None;
                }
                Some((base.y, base.y + height))
            }
            Shape::Capsule { a, b, radius } => capsule_interval(a, b, radius * scale, x, z),
            Shape::Slab { a, b, radius, bottom } => {
                let r = radius * scale;
                let (q, t) = plane::closest_on_segment([x, z], [a.x, a.z], [b.x, b.z]);
                let (dx, dz) = (x - q[0], z - q[1]);
                if dx * dx + dz * dz >= r * r {
                    return None;
                }
                let top = a.y + (b.y - a.y) * t;
                let (mid, half) = ((bottom + top) * 0.5, (top - bottom) * 0.5 * scale);
                Some((mid - half, mid + half))
            }
        }
    }

    /// Whether `p` is inside.
    pub fn contains(&self, p: Vec3) -> bool {
        self.interval(p.x, p.z, 1.0).is_some_and(|(b, t)| p.y >= b && p.y <= t)
    }

    pub(crate) fn hash_into(&self, h: &mut Fnv64) {
        let (tag, values): (u8, [f32; 8]) = match *self {
            Shape::Sphere { center, radius } => (1, [center.x, center.y, center.z, radius, 0.0, 0.0, 0.0, 0.0]),
            Shape::Box { min, max } => (2, [min.x, min.y, min.z, max.x, max.y, max.z, 0.0, 0.0]),
            Shape::Cylinder { base, radius, height } => (3, [base.x, base.y, base.z, radius, height, 0.0, 0.0, 0.0]),
            Shape::Capsule { a, b, radius } => (4, [a.x, a.y, a.z, b.x, b.y, b.z, radius, 0.0]),
            Shape::Slab { a, b, radius, bottom } => (5, [a.x, a.y, a.z, b.x, b.y, b.z, radius, bottom]),
        };
        h.write(&[tag]);
        for v in values {
            h.write_f32(v);
        }
    }
}

/// A capsule's interval on a vertical line, found numerically: the squared distance to the
/// segment is convex along the line, so its least is found by ternary search and the edges by
/// bisection on either side. Basic arithmetic only, so it is the same everywhere.
fn capsule_interval(a: Vec3, b: Vec3, r: f32, x: f32, z: f32) -> Option<(f32, f32)> {
    let bottom = lo(a.y, b.y) - r;
    let top = hi(a.y, b.y) + r;
    let r2 = r * r;
    // On a horizontal segment the projection is constant along the column. Keep the
    // distance's addition order, including in the test that rejects the entire column.
    // The bounds also keep the search's midpoint arithmetic finite.
    if a.y == b.y && r >= 0.0 && bottom >= -f32::MAX * 0.5 && top <= f32::MAX * 0.5 {
        let q = closest_on_segment(a, b, Vec3::new(x, a.y, z)).0;
        let dx = x - q.x;
        let dz = z - q.z;
        let (x2, z2) = (dx * dx, dz * dz);
        if x2 + z2 >= r2 {
            return None;
        }
        return capsule_search(bottom, top, r2, |y| {
            let dy = y - q.y;
            x2 + dy * dy + z2
        });
    }
    // Keep all projection intermediates finite before relying on its clamped
    // parameter. The limit leaves room for squared differences and dot products.
    const LIMIT: f32 = 1e18;
    if r >= 0.0
        && bottom >= -LIMIT
        && top <= LIMIT
        && b.y.is_finite()
        && x.abs() + z.abs() + a.x.abs() + a.z.abs() + b.x.abs() + b.z.abs() <= LIMIT
    {
        // a + (b - a) * t is monotone on each axis for 0 <= t <= 1.
        // Use the rounded endpoint from that expression, which can differ from b.
        let end = a + (b - a);
        let dx = x - x.clamp(lo(a.x, end.x), hi(a.x, end.x));
        let dz = z - z.clamp(lo(a.z, end.z), hi(a.z, end.z));
        if dx * dx + dz * dz >= r2 {
            return None;
        }
    }
    let d2 = |y: f32| {
        let p = Vec3::new(x, y, z);
        (p - closest_on_segment(a, b, p).0).length_squared()
    };
    capsule_search(bottom, top, r2, d2)
}

fn capsule_search(bottom: f32, top: f32, r2: f32, d2: impl Fn(f32) -> f32) -> Option<(f32, f32)> {
    let (mut y0, mut y1) = (bottom, top);
    for _ in 0..40 {
        let m0 = y0 + (y1 - y0) / 3.0;
        let m1 = y1 - (y1 - y0) / 3.0;
        // Neither comparison can advance its bound once both thirds round to the ends.
        if m0.to_bits() == y0.to_bits() && m1.to_bits() == y1.to_bits() {
            break;
        }
        if d2(m0) < d2(m1) {
            y1 = m1;
        } else {
            y0 = m0;
        }
    }
    let mid = (y0 + y1) * 0.5;
    if d2(mid) >= r2 {
        return None;
    }
    let edge = |mut inside: f32, mut outside: f32| {
        for _ in 0..24 {
            let m = (inside + outside) * 0.5;
            if d2(m) < r2 {
                if m.to_bits() == inside.to_bits() {
                    break;
                }
                inside = m;
            } else {
                if m.to_bits() == outside.to_bits() {
                    break;
                }
                outside = m;
            }
        }
        inside
    };
    let bottom = edge(mid, bottom - 1e-3);
    let top = edge(mid, top + 1e-3);
    Some((bottom, top))
}
