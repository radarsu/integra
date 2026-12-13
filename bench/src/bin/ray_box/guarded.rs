//! Bevy's `RayCast3d::aabb_intersection_at` held to integra's node-test contract: never cull a box
//! the exact interval (`Aabb::ray`) says the ray crosses, and take every box of a ray whose origin
//! is not finite or whose inverse is not normal on a moving axis to that exact interval (the rule
//! `slabs.rs` documents, which settles those rays exactly where the padded interval keeps boxes it
//! cannot rule out). Its arithmetic on its own types (`(bound - origin) * recip`, the largest entry
//! and smallest exit across axes), with the cheapest fixes that contract needs, which no lane of
//! `cases.rs` finds wanting (0 of 20,000,000 culled):
//!
//! - each axis's entry and exit as the minimum and maximum of its two distances, not bounds
//!   selected by the direction's sign: the exact interval crosses boxes whose bounds are in either
//!   order, and sign selection culls them (27,915 of the 20,000,000 lanes; sub-medal-yvnz). It also
//!   costs two operations where the selection took six;
//! - the classification above, once per ray, in Bevy's scalar shape;
//! - Ize's padding (the far distance stretched by the same factor), the strict start and end, and
//!   the exact interval for any box whose entry or exit is not a normal float (a contact at t = 0,
//!   an overflow, a parallel slab). Raw `RayCast3d` culls 18,416 of 1,000,000 boxes whose corner
//!   the exact interval meets (`ray_box.rs`' boundary rays).
//!
//! What a Bevy app would add to cull a BVH without losing a leaf hit. Where both are conservative it
//! may still keep or cull a box integra's packet does not (its reductions and NaN order differ).
use bevy_math::Vec3A;
use bevy_shape::Aabb3d;
use integra_kernel::math::{Aabb, Vec3};

const SLACK: f32 = 1e-5;
const FAR_PAD: f32 = (1.0 + SLACK) / (1.0 - SLACK);

pub(super) struct Guarded {
    origin: Vec3A,
    recip: Vec3A,
    exact: bool,
    start: f32,
    end: f32,
    from: Vec3,
    dir: Vec3,
    original: [f32; 2],
}

impl Guarded {
    pub(super) fn new(from: Vec3, dir: Vec3, start: f32, end: f32) -> Self {
        let direction = Vec3A::from_array(dir.into_array());
        let recip = direction.recip();
        let regular = |d: f32, r: f32| d == 0.0 || r.is_normal();
        Self {
            origin: Vec3A::from_array(from.into_array()),
            recip,
            exact: !(from.x.is_finite()
                && from.y.is_finite()
                && from.z.is_finite()
                && regular(direction.x, recip.x)
                && regular(direction.y, recip.y)
                && regular(direction.z, recip.z)),
            start: if start > 0.0 { start * (1.0 - SLACK) } else { start },
            end: if end > 0.0 { end * (1.0 + SLACK) } else { end },
            from,
            dir,
            original: [start, end],
        }
    }

    #[inline]
    pub(super) fn crosses(&self, aabb: &Aabb3d) -> bool {
        let t1 = (aabb.min - self.origin) * self.recip;
        let t2 = (aabb.max - self.origin) * self.recip;
        let near = t1.min(t2).max_element();
        let far = t1.max(t2).min_element();
        if self.exact || !near.is_normal() || !far.is_normal() {
            return self.exactly(aabb);
        }
        near <= far * FAR_PAD && far >= 0.0 && near < self.end && far > self.start
    }

    #[cold]
    #[inline(never)]
    fn exactly(&self, aabb: &Aabb3d) -> bool {
        let b = Aabb { min: Vec3::from_array(aabb.min.to_array()), max: Vec3::from_array(aabb.max.to_array()) };
        b.ray(self.from, self.dir).is_some_and(|(enter, exit)| enter < self.original[1] && exit > self.original[0])
    }
}
