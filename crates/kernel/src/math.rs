//! The deterministic math the simulation is allowed to use.
//!
//! Only IEEE-754 basic operations (`+ - * /`, `sqrt`, comparisons) appear here: they are correctly
//! rounded on every target Rust compiles to, including `wasm32`, so the server and a browser
//! client compute bit-identical results. The platform's transcendental functions (`f32::sin`,
//! `f32::powf`, ...) vary by platform library: simulation code calls this module's instead
//! ([`sin_cos`], [`atan2`], [`powf`], ...: [`integra_math::elementary`], basic operations), and the
//! rules crates' `clippy.toml` refuses the platform's. Presentation code may use either.

use std::ops::{Add, AddAssign, Mul, MulAssign, Neg, Sub, SubAssign};

pub use integra_math::elementary::{acos, asin, atan, atan2, cos, exp, hypot, ln, powf, sin, sin_cos, tan};

use bytemuck::{Pod, Zeroable};
use integra_math::vec;
use serde::{Deserialize, Serialize};

/// A displacement larger than this between adjacent ticks is presented as a teleport.
/// Presentation and historical hit tests must use the same discontinuity threshold (metres).
pub const TELEPORT_DISTANCE: f32 = 4.0;

#[derive(Clone, Copy, PartialEq, Default, Debug, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
pub struct Vec3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl Vec3 {
    pub const ZERO: Vec3 = Vec3::new(0.0, 0.0, 0.0);
    pub const ONE: Vec3 = Vec3::new(1.0, 1.0, 1.0);
    pub const UP: Vec3 = Vec3::new(0.0, 1.0, 0.0);

    #[inline]
    pub const fn new(x: f32, y: f32, z: f32) -> Self {
        Vec3 { x, y, z }
    }

    #[inline]
    pub const fn from_array(a: [f32; 3]) -> Self {
        Vec3 { x: a[0], y: a[1], z: a[2] }
    }

    #[inline]
    pub const fn into_array(self) -> [f32; 3] {
        [self.x, self.y, self.z]
    }

    pub fn dot(self, o: Vec3) -> f32 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }

    pub fn cross(self, o: Vec3) -> Vec3 {
        Vec3::new(self.y * o.z - self.z * o.y, self.z * o.x - self.x * o.z, self.x * o.y - self.y * o.x)
    }

    pub fn length_squared(self) -> f32 {
        self.dot(self)
    }

    pub fn length(self) -> f32 {
        self.length_squared().sqrt()
    }

    /// The unit vector in this direction, or `fallback` when it has none
    /// ([`integra_math::vec::normalize_or`], the one rule).
    pub fn normalize_or(self, fallback: Vec3) -> Vec3 {
        Vec3::from_array(vec::normalize_or(self.into_array(), fallback.into_array()))
    }

    /// [`Vec3::normalize_or`] falling back to zero.
    pub fn normalize_or_zero(self) -> Vec3 {
        self.normalize_or(Vec3::ZERO)
    }

    /// This vector with its vertical component removed.
    pub fn horizontal(self) -> Vec3 {
        Vec3::new(self.x, 0.0, self.z)
    }

    pub fn lerp(self, to: Vec3, t: f32) -> Vec3 {
        self + (to - self) * t
    }

    pub fn axis(self, axis: usize) -> f32 {
        match axis {
            0 => self.x,
            1 => self.y,
            _ => self.z,
        }
    }

    pub fn set_axis(&mut self, axis: usize, value: f32) {
        match axis {
            0 => self.x = value,
            1 => self.y = value,
            _ => self.z = value,
        }
    }

    #[inline]
    pub fn min(self, o: Vec3) -> Vec3 {
        Vec3::new(self.x.min(o.x), self.y.min(o.y), self.z.min(o.z))
    }

    #[inline]
    pub fn max(self, o: Vec3) -> Vec3 {
        Vec3::new(self.x.max(o.x), self.y.max(o.y), self.z.max(o.z))
    }
}

impl Add for Vec3 {
    type Output = Vec3;
    #[inline]
    fn add(self, o: Vec3) -> Vec3 {
        Vec3::new(self.x + o.x, self.y + o.y, self.z + o.z)
    }
}

impl Sub for Vec3 {
    type Output = Vec3;
    #[inline]
    fn sub(self, o: Vec3) -> Vec3 {
        Vec3::new(self.x - o.x, self.y - o.y, self.z - o.z)
    }
}

impl Mul<f32> for Vec3 {
    type Output = Vec3;
    fn mul(self, s: f32) -> Vec3 {
        Vec3::new(self.x * s, self.y * s, self.z * s)
    }
}

impl Neg for Vec3 {
    type Output = Vec3;
    fn neg(self) -> Vec3 {
        Vec3::new(-self.x, -self.y, -self.z)
    }
}

impl AddAssign for Vec3 {
    fn add_assign(&mut self, o: Vec3) {
        *self = *self + o;
    }
}

impl SubAssign for Vec3 {
    fn sub_assign(&mut self, o: Vec3) {
        *self = *self - o;
    }
}

impl MulAssign<f32> for Vec3 {
    fn mul_assign(&mut self, s: f32) {
        *self = *self * s;
    }
}

/// The point of the segment `a`–`b` nearest `p`, and how far along it that is (0 at `a`, 1 at
/// `b`). A segment shorter than a few micrometres is its point `a`. For distances across the
/// ground, pass the points [`Vec3::horizontal`], or use `integra_math::plane`.
#[inline]
pub fn closest_on_segment(a: Vec3, b: Vec3, p: Vec3) -> (Vec3, f32) {
    let (q, t) = vec::closest_on_segment(a.into_array(), b.into_array(), p.into_array());
    (Vec3::from_array(q), t)
}

/// An axis-aligned box.
#[derive(Clone, Copy, PartialEq, Default, Debug, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
pub struct Aabb {
    pub min: Vec3,
    pub max: Vec3,
}

impl Aabb {
    pub fn from_center(center: Vec3, half: Vec3) -> Self {
        Aabb { min: center - half, max: center + half }
    }

    pub fn center(&self) -> Vec3 {
        (self.min + self.max) * 0.5
    }

    pub fn half_extents(&self) -> Vec3 {
        (self.max - self.min) * 0.5
    }

    /// Strict overlap: boxes that only touch do not overlap.
    #[inline]
    pub fn overlaps(&self, o: &Aabb) -> bool {
        #[cfg(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128")))]
        {
            vec::aabb::overlaps(bytemuck::cast_ref(self), bytemuck::cast_ref(o))
        }
        #[cfg(not(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128"))))]
        {
            self.min.x < o.max.x
                && self.max.x > o.min.x
                && self.min.y < o.max.y
                && self.max.y > o.min.y
                && self.min.z < o.max.z
                && self.max.z > o.min.z
        }
    }

    /// The point of the box nearest to `p` (`p` itself when inside).
    #[inline]
    pub fn closest_point(&self, p: Vec3) -> Vec3 {
        #[cfg(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128")))]
        {
            Vec3::from_array(vec::aabb::closest_point(bytemuck::cast_ref(self), p.into_array()))
        }
        #[cfg(not(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128"))))]
        {
            p.max(self.min).min(self.max)
        }
    }

    /// How far `p` is from the box: 0 inside it.
    pub fn distance_to(&self, p: Vec3) -> f32 {
        (self.closest_point(p) - p).length()
    }

    /// How far apart this box and `o` are: 0 where they touch or overlap.
    pub fn gap(&self, o: &Aabb) -> f32 {
        let apart = |a0: f32, a1: f32, b0: f32, b1: f32| (b0 - a1).max(a0 - b1).max(0.0);
        let x = apart(self.min.x, self.max.x, o.min.x, o.max.x);
        let y = apart(self.min.y, self.max.y, o.min.y, o.max.y);
        let z = apart(self.min.z, self.max.z, o.min.z, o.max.z);
        (x * x + y * y + z * z).sqrt()
    }

    /// The box moved by `offset`.
    pub fn translated(&self, offset: Vec3) -> Aabb {
        Aabb { min: self.min + offset, max: self.max + offset }
    }

    /// Whether `p` is within the box's X and Z bounds, inclusive, whatever its Y.
    #[inline]
    pub fn contains_xz(&self, p: Vec3) -> bool {
        // Natively the scalar test, which LLVM vectorizes across a batch of queries; WASM SIMD
        // compares all four bounds at once (V8 does not vectorize the scalar loop).
        #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
        {
            vec::aabb::contains_xz(bytemuck::cast_ref(self), p.into_array())
        }
        #[cfg(not(all(target_arch = "wasm32", target_feature = "simd128")))]
        {
            p.x >= self.min.x && p.x <= self.max.x && p.z >= self.min.z && p.z <= self.max.z
        }
    }

    /// Where the ray `origin + t·dir` is inside the box (the slab test): `(t_enter, t_exit)`, in
    /// multiples of `dir`, or `None` if the ray misses it or the box is entirely behind the
    /// origin (`t_exit < 0`). `t_enter` is negative when the origin is inside the box.
    #[cfg_attr(target_arch = "x86_64", inline(always))]
    #[cfg_attr(not(target_arch = "x86_64"), inline)]
    pub fn ray(&self, origin: Vec3, dir: Vec3) -> Option<(f32, f32)> {
        integra_math::ray::intersect(
            self.min.into_array(),
            self.max.into_array(),
            origin.into_array(),
            dir.into_array(),
        )
    }

    /// First contact along one step of `dir`, or zero if the origin starts inside.
    #[inline(always)]
    pub fn ray_step(&self, origin: Vec3, dir: Vec3) -> Option<f32> {
        integra_math::ray::intersect_step(
            self.min.into_array(),
            self.max.into_array(),
            origin.into_array(),
            dir.into_array(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ray_box_intersection_from_outside() {
        let b = Aabb { min: Vec3::new(-1.0, -1.0, -1.0), max: Vec3::new(1.0, 1.0, 1.0) };
        let hit = b.ray(Vec3::new(0.0, 0.0, -5.0), Vec3::new(0.0, 0.0, 1.0));
        assert_eq!(hit, Some((4.0, 6.0)));
    }

    #[test]
    fn ray_box_intersection_from_inside() {
        let b = Aabb { min: Vec3::new(-1.0, -1.0, -1.0), max: Vec3::new(1.0, 1.0, 1.0) };
        let hit = b.ray(Vec3::ZERO, Vec3::new(0.0, 0.0, 1.0));
        assert_eq!(hit, Some((-1.0, 1.0)));
    }

    #[test]
    fn ray_box_miss() {
        let b = Aabb { min: Vec3::new(-1.0, -1.0, -1.0), max: Vec3::new(1.0, 1.0, 1.0) };
        assert_eq!(b.ray(Vec3::new(2.0, 0.0, -5.0), Vec3::new(0.0, 0.0, 1.0)), None);
    }

    #[test]
    fn ray_box_pointing_away() {
        let b = Aabb { min: Vec3::new(-1.0, -1.0, -1.0), max: Vec3::new(1.0, 1.0, 1.0) };
        assert_eq!(b.ray(Vec3::new(0.0, 0.0, -5.0), Vec3::new(0.0, 0.0, -1.0)), None);
    }

    #[test]
    fn ray_parallel_to_slabs() {
        let b = Aabb { min: Vec3::new(-1.0, -1.0, -1.0), max: Vec3::new(1.0, 1.0, 1.0) };
        assert_eq!(b.ray(Vec3::new(0.5, -5.0, 0.0), Vec3::new(0.0, 1.0, 0.0)), Some((4.0, 6.0)));
        assert_eq!(b.ray(Vec3::new(1.5, -5.0, 0.0), Vec3::new(0.0, 1.0, 0.0)), None);
        assert_eq!(b.ray(Vec3::new(0.5, -5.0, 0.0), Vec3::new(-0.0, 1.0, 0.0)), Some((4.0, 6.0)));
    }

    #[test]
    fn ray_zero_direction() {
        let b = Aabb { min: Vec3::new(-1.0, -1.0, -1.0), max: Vec3::new(1.0, 1.0, 1.0) };
        assert_eq!(b.ray(Vec3::ZERO, Vec3::ZERO), Some((f32::NEG_INFINITY, f32::INFINITY)));
        assert_eq!(b.ray(Vec3::new(2.0, 0.0, 0.0), Vec3::ZERO), None);
    }

    #[test]
    fn ray_tiny_direction() {
        let b = Aabb { min: Vec3::new(-1.0, -1.0, -1.0), max: Vec3::new(1.0, 1.0, 1.0) };
        let hit = b.ray(Vec3::new(0.0, -1.0, 0.0), Vec3::new(0.0, f32::from_bits(1), 0.0));
        assert_eq!(hit, Some((0.0, f32::INFINITY)));
    }

    #[test]
    fn ray_negative_direction() {
        let b = Aabb { min: Vec3::new(-1.0, -1.0, -1.0), max: Vec3::new(1.0, 1.0, 1.0) };
        assert_eq!(b.ray(Vec3::new(0.0, 0.0, 5.0), Vec3::new(0.0, 0.0, -1.0)), Some((4.0, 6.0)));
        assert_eq!(b.ray(Vec3::new(0.0, 0.0, 5.0), Vec3::new(0.0, 0.0, 1.0)), None);
    }

    #[test]
    fn ray_corner_touching() {
        let b = Aabb { min: Vec3::new(-1.0, -1.0, -1.0), max: Vec3::new(1.0, 1.0, 1.0) };
        assert_eq!(b.ray(Vec3::new(1.0, 1.0, 1.0), Vec3::new(1.0, 1.0, 1.0)), Some((-2.0, 0.0)));
        assert_eq!(b.ray(Vec3::new(2.0, 2.0, 2.0), Vec3::new(-1.0, -1.0, -1.0)), Some((1.0, 3.0)));
        assert_eq!(b.ray(Vec3::new(1.001, 1.0, 1.0), Vec3::new(1.0, 1.0, 1.0)), None);
    }

    #[test]
    fn ray_subnormal_axes() {
        let b = Aabb { min: Vec3::new(-1.0, -1.0, -1.0), max: Vec3::new(1.0, 1.0, 1.0) };
        let hit_x = b.ray(Vec3::new(-1.0, 0.0, 0.0), Vec3::new(f32::from_bits(1), 0.0, 0.0));
        assert_eq!(hit_x, Some((0.0, f32::INFINITY)));
        let hit_z = b.ray(Vec3::new(0.0, 0.0, -1.0), Vec3::new(0.0, 0.0, f32::from_bits(1)));
        assert_eq!(hit_z, Some((0.0, f32::INFINITY)));
    }

    #[test]
    fn ray_nan_components_rejected() {
        let b = Aabb { min: Vec3::new(-1.0, -1.0, -1.0), max: Vec3::new(1.0, 1.0, 1.0) };
        assert_eq!(b.ray(Vec3::ZERO, Vec3::new(f32::NAN, 0.0, 0.0)), None);
        assert_eq!(b.ray(Vec3::ZERO, Vec3::new(0.0, f32::NAN, 0.0)), None);
        assert_eq!(b.ray(Vec3::ZERO, Vec3::new(0.0, 0.0, f32::NAN)), None);
        assert_eq!(b.ray(Vec3::new(f32::NAN, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0)), None);
        assert_eq!(b.ray(Vec3::new(0.0, f32::NAN, 0.0), Vec3::new(0.0, 1.0, 0.0)), None);
        assert_eq!(b.ray(Vec3::new(0.0, 0.0, f32::NAN), Vec3::new(0.0, 1.0, 0.0)), None);
    }

    #[test]
    fn ray_extreme_coordinates_no_overflow() {
        let b = Aabb { min: Vec3::new(0.0, -1.0, -1.0), max: Vec3::new(4.5e37, 1.0, 1.0) };
        let origin = Vec3::new(-3.0e38, 0.0, 0.0);
        let dir = Vec3::new(1.0e38, 0.0, 0.0);
        assert_eq!(b.ray(origin, dir), Some((3.0, 3.45)));
    }
}
