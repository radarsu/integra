//! Projecting a world point onto the picture through a camera's basis.
//!
//! One rule for everything placed over the picture where something in the world is (a label over a
//! head, a pulse where a blow struck, the point speed streams from, whether a cut-scene's actor is
//! in frame), so it lands where the renderer draws that thing:
//!
//! - **The basis** is the drawn one ([`View::looking`]): rolled so the camera's up points up the
//!   picture; looking along that up, or with an up of no usable length (zero, infinite, NaN),
//!   about world up instead, and looking along that too, about −z. Never NaN.
//! - **One near cutoff** ([`NEAR`]): a point nearer the eye than that along the view, or behind it,
//!   has no place on the picture.
//! - **Guarded lenses**: a field of view or an aspect squeezed to nothing (or NaN) is taken as the
//!   narrowest one projected through ([`LEAST_TAN`], [`LEAST_ASPECT`]), so nothing divides by
//!   zero.
//! - **One output**: the picture's uv from its top left, y down (0..1 across and down it; beyond,
//!   off it), and how far in front of the eye the point is. A caller that wants another frame
//!   (clamped near the picture, the screen's middle for what is behind) says so itself.

use crate::vec::{self, UP, cross, dot, sub};

/// How far in front of the eye a point must be, metres along the view, to have a place on the
/// picture.
pub const NEAR: f32 = 0.05;

/// The narrowest half field of view's tangent, and the narrowest aspect (width over height), a
/// view projects through.
pub const LEAST_TAN: f32 = 1e-3;
pub const LEAST_ASPECT: f32 = 0.1;

/// A camera as the picture is drawn: where the eye is, its axes (world space, unit and at right
/// angles: where it looks, the picture's right and its up), with its lens prepared once.
/// Reuse the view for every point drawn through the same camera and aspect.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub eye: [f32; 3],
    pub forward: [f32; 3],
    pub right: [f32; 3],
    pub up: [f32; 3],
    // The picture's right and up side by side, world axis by world axis (`[right[k], up[k], 0,
    // 0]`), and half the lens scale beside them (`[x, y, 0, 0]`, y flipped for picture
    // coordinates), so both picture coordinates are one packed product and sum per world axis;
    // and the tangent of half the vertical field of view the scale is made from (as guarded).
    // Changing the lens requires preparing a new view rather than leaving stale derived values.
    across: [[f32; 4]; 3],
    scale: [f32; 4],
    tan: f32,
}

impl View {
    /// The view from `eye` looking at `target`, rolled so `up` (world space, any length) points up
    /// the picture as near as it can (see the module docs for an unusable `up`). With `eye` at
    /// `target` it looks nowhere: its axes are zero and nothing projects.
    pub fn looking(eye: [f32; 3], target: [f32; 3], up: [f32; 3], fov_y: f32, aspect: f32) -> View {
        let forward = vec::normalize_or_zero(sub(target, eye));
        let wanted = vec::normalize_or(up, UP);
        let side = cross(forward, wanted);
        let reference = if vec::length_squared(side) < 1e-6 {
            if forward[1].abs() > 0.9 { [0.0, 0.0, -1.0] } else { UP }
        } else {
            wanted
        };
        let right = vec::normalize_or_zero(cross(forward, reference));
        let up = cross(right, forward);
        let tan = (fov_y * 0.5).tan().max(LEAST_TAN);
        let vertical = 0.5 / tan;
        let scale = [vertical / aspect.max(LEAST_ASPECT), -vertical, 0.0, 0.0];
        View { eye, forward, right, up, across: std::array::from_fn(|k| [right[k], up[k], 0.0, 0.0]), scale, tan }
    }

    /// The lens: the tangent of half the vertical field of view, as guarded ([`LEAST_TAN`]).
    #[inline]
    pub fn half_tan(&self) -> f32 {
        self.tan
    }

    /// How far a picture `height` pixels tall is from the eye, in pixels (the lens's focal
    /// length): a point at angle `θ` off the view's axis is `focal · tan θ` pixels from the
    /// picture's middle. For what is placed by angle rather than projected (an arrow on a ring
    /// pointing at what is out of view).
    #[inline]
    pub fn focal(&self, height: f32) -> f32 {
        0.5 * height / self.tan
    }

    /// Where `point` is on the picture (uv from its top left, y down: 0..1 across and down it,
    /// beyond it off the picture) and how far in front of the eye (metres along the view); none
    /// nearer than [`NEAR`], or behind the eye.
    #[inline]
    pub fn project(&self, point: [f32; 3]) -> Option<([f32; 2], f32)> {
        // Camera-relative coordinates retain precision far from the world origin.
        let d = sub(point, self.eye);
        let depth = dot(d, self.forward);
        // One comparison: false for NaN too. A point behind is rejected before anything else.
        if !(depth >= NEAR) {
            return None;
        }
        // Only the perspective divide varies per point; both picture coordinates share its
        // reciprocal, in two lanes: `0.5 + dot(d, axis) * (scale * (1 / depth))`, the products and
        // sums of `dot` in its order, so the same bits as computing each coordinate alone.
        Some((lanes::picture(&self.across, &self.scale, d, 1.0 / depth), depth))
    }
}

/// [`View::project`]'s two picture coordinates side by side.
mod lanes {
    #[cfg(target_arch = "x86_64")]
    #[inline(always)]
    pub fn picture(across: &[[f32; 4]; 3], scale: &[f32; 4], d: [f32; 3], inverse: f32) -> [f32; 2] {
        use core::arch::x86_64::*;
        // SAFETY: SSE2 is baseline on x86-64; the lane casts preserve every bit.
        unsafe {
            let lanes = |a: [f32; 4]| core::mem::transmute::<[f32; 4], __m128>(a);
            let x = _mm_mul_ps(_mm_set1_ps(d[0]), lanes(across[0]));
            let y = _mm_mul_ps(_mm_set1_ps(d[1]), lanes(across[1]));
            let z = _mm_mul_ps(_mm_set1_ps(d[2]), lanes(across[2]));
            let lens = _mm_mul_ps(lanes(*scale), _mm_set1_ps(inverse));
            let at = _mm_add_ps(_mm_set1_ps(0.5), _mm_mul_ps(_mm_add_ps(_mm_add_ps(x, y), z), lens));
            let [u, v, _, _] = core::mem::transmute::<__m128, [f32; 4]>(at);
            [u, v]
        }
    }

    #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
    #[inline(always)]
    pub fn picture(across: &[[f32; 4]; 3], scale: &[f32; 4], d: [f32; 3], inverse: f32) -> [f32; 2] {
        use core::arch::wasm32::*;
        // SAFETY: the lane casts preserve every bit.
        let lanes = |a: [f32; 4]| unsafe { core::mem::transmute::<[f32; 4], v128>(a) };
        let x = f32x4_mul(f32x4_splat(d[0]), lanes(across[0]));
        let y = f32x4_mul(f32x4_splat(d[1]), lanes(across[1]));
        let z = f32x4_mul(f32x4_splat(d[2]), lanes(across[2]));
        let lens = f32x4_mul(lanes(*scale), f32x4_splat(inverse));
        let at = f32x4_add(f32x4_splat(0.5), f32x4_mul(f32x4_add(f32x4_add(x, y), z), lens));
        [f32x4_extract_lane::<0>(at), f32x4_extract_lane::<1>(at)]
    }

    #[cfg(not(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128"))))]
    #[inline(always)]
    pub fn picture(across: &[[f32; 4]; 3], scale: &[f32; 4], d: [f32; 3], inverse: f32) -> [f32; 2] {
        let [x, y, z] = across;
        std::array::from_fn(|i| 0.5 + (d[0] * x[i] + d[1] * y[i] + d[2] * z[i]) * (scale[i] * inverse))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: [f32; 2], b: [f32; 2]) -> bool {
        (a[0] - b[0]).abs() < 1e-4 && (a[1] - b[1]).abs() < 1e-4
    }

    #[test]
    fn a_point_ahead_lands_in_the_middle_and_one_up_and_right_lands_up_and_right() {
        let view = View::looking([0.0, 2.0, 8.0], [0.0, 2.0, 0.0], UP, 1.0, 1.5);
        let (at, depth) = view.project([0.0, 2.0, 0.0]).expect("ahead");
        assert!(close(at, [0.5, 0.5]) && (depth - 8.0).abs() < 1e-4, "{at:?} {depth}");
        let ([x, y], _) = view.project([1.0, 3.0, 0.0]).expect("ahead");
        assert!(x > 0.5 && y < 0.5, "right is right, up is up the picture: {x} {y}");
        // At the edge of the field of view: the picture's top edge.
        let top = 8.0 * 0.5f32.tan();
        assert!(close(view.project([0.0, 2.0 + top, 0.0]).unwrap().0, [0.5, 0.0]));
    }

    #[test]
    fn nothing_behind_or_at_the_lens_projects() {
        let view = View::looking([0.0, 2.0, 8.0], [0.0, 2.0, 0.0], UP, 1.0, 1.5);
        assert!(view.project([0.0, 2.0, 20.0]).is_none(), "behind");
        assert!(view.project([3.0, 2.0, 8.0 - NEAR * 0.5]).is_none(), "nearer than the cutoff");
        assert!(view.project([0.0, 2.0, 8.0 - NEAR * 2.0]).is_some(), "just past it");
        let nowhere = View::looking([1.0; 3], [1.0; 3], UP, 1.0, 1.5);
        assert!(nowhere.project([0.0; 3]).is_none(), "an eye at its target looks nowhere");
    }

    #[test]
    fn the_picture_rolls_with_its_up() {
        // Rolled a quarter turn: the picture's up is world +x, so a point to world +x is up it.
        let view = View::looking([0.0, 0.0, 5.0], [0.0; 3], [1.0, 0.0, 0.0], 1.0, 1.0);
        let ([x, y], _) = view.project([1.0, 0.0, 0.0]).unwrap();
        assert!((x - 0.5).abs() < 1e-4 && y < 0.5, "{x} {y}");
    }

    #[test]
    fn looking_along_up_or_with_an_unusable_up_never_gives_nan() {
        let level = View::looking([0.0, 5.0, 0.0], [0.0, 4.0, -3.0], UP, 1.0, 1.0);
        for up in [[0.0, f32::INFINITY, 0.0], [f32::NAN, 1.0, 0.0], [0.0; 3]] {
            assert_eq!(View::looking([0.0, 5.0, 0.0], [0.0, 4.0, -3.0], up, 1.0, 1.0), level, "{up:?}");
        }
        // Straight down, along world up: about −z instead.
        let down = View::looking([0.0, 5.0, 0.0], [0.0, 0.0, 0.0], UP, 1.0, 1.0);
        assert!(down.right.iter().chain(&down.up).all(|v| v.is_finite()) && dot(down.right, down.right) > 0.99);
        let (at, _) = down.project([0.0, 0.0, -1.0]).expect("below");
        assert!(at.iter().all(|v| v.is_finite()) && at[1] < 0.5, "−z is up the picture: {at:?}");
    }

    #[test]
    fn a_lens_squeezed_to_nothing_divides_by_nothing() {
        for (fov_y, aspect) in [(0.0, 1.0), (1.0, 0.0), (f32::NAN, f32::NAN), (-1.0, -2.0)] {
            let view = View::looking([0.0, 0.0, 5.0], [0.0; 3], UP, fov_y, aspect);
            let (at, _) = view.project([1.0, 1.0, 0.0]).expect("ahead");
            assert!(at.iter().all(|v| v.is_finite()), "{fov_y} {aspect}: {at:?}");
        }
    }

    #[test]
    fn prepared_lens_matches_the_previous_projection() {
        let mut seed = 42u32;
        let mut random = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0
        };
        for i in 0..20_000 {
            let offset = if i % 2 == 0 { 1e6 } else { 0.0 };
            let eye = [offset + random() * 100.0, random() * 100.0, -offset + random() * 100.0];
            let target = vec::add(eye, [random() * 10.0, random() * 10.0, random() * 10.0]);
            let up = [random(), random(), random()];
            let (fov_y, aspect) = match i % 7 {
                0 => (0.0, 0.0),
                1 => (f32::NAN, f32::NAN),
                2 => (-1.0, -2.0),
                _ => (0.2 + (random() + 1.0) * 1.2, 0.1 + (random() + 1.0) * 2.0),
            };
            let view = View::looking(eye, target, up, fov_y, aspect);
            for _ in 0..4 {
                let point = vec::add(eye, [random() * 100.0, random() * 100.0, random() * 100.0]);
                let d = sub(point, eye);
                let depth = dot(d, view.forward);
                let actual = view.project(point);
                if depth.is_nan() || depth < NEAR {
                    assert!(actual.is_none());
                    continue;
                }
                // The old scalar projection, before moving the lens work out of the point loop.
                let tan = (fov_y * 0.5).tan().max(LEAST_TAN);
                let x = dot(d, view.right) / (depth * tan * aspect.max(LEAST_ASPECT));
                let y = dot(d, view.up) / (depth * tan);
                let expected = [0.5 + 0.5 * x, 0.5 - 0.5 * y];
                let (at, z) = actual.unwrap();
                assert_eq!(z.to_bits(), depth.to_bits());
                for axis in 0..2 {
                    let error = (at[axis] - expected[axis]).abs() / (1.0 + expected[axis].abs());
                    assert!(error < 5e-7, "{eye:?} {point:?}: {at:?} != {expected:?}");
                }
            }
        }
    }

    #[test]
    fn the_lanes_give_the_bits_of_each_coordinate_alone() {
        let mut rng = crate::random::Rng::seeded(0x1a7e);
        let edges = [0.0, -0.0, NEAR, 1e30, f32::INFINITY, f32::NEG_INFINITY, f32::NAN];
        for i in 0..4_000 {
            let offset = [0.0, 1e3, 1_048_576.0][i % 3];
            let eye = [offset + rng.signed() * 100.0, rng.signed() * 100.0, rng.signed() * 100.0 - offset];
            let target = vec::add(eye, [rng.signed(), rng.signed(), rng.signed()]);
            let (fov_y, aspect) =
                if i % 5 == 0 { (0.0, 0.0) } else { (0.2 + rng.unit() * 2.0, 0.2 + rng.unit() * 3.0) };
            let view = View::looking(eye, target, [rng.signed(), rng.signed(), rng.signed()], fov_y, aspect);
            let vertical = 0.5 / view.half_tan();
            for j in 0..32 {
                let mut point = vec::add(eye, [rng.signed() * 50.0, rng.signed() * 50.0, rng.signed() * 50.0]);
                if j % 8 == 0 {
                    point[j % 3] = edges[rng.below(edges.len() as u32) as usize];
                }
                let d = sub(point, view.eye);
                let depth = dot(d, view.forward);
                let expected = (!(depth.is_nan() || depth < NEAR)).then(|| {
                    let inverse = 1.0 / depth;
                    let x = dot(d, view.right) * (vertical / aspect.max(LEAST_ASPECT) * inverse);
                    let y = dot(d, view.up) * (-vertical * inverse);
                    ([0.5 + x, 0.5 + y].map(f32::to_bits), depth.to_bits())
                });
                assert_eq!(
                    view.project(point).map(|(at, z)| (at.map(f32::to_bits), z.to_bits())),
                    expected,
                    "{point:?}"
                );
            }
        }
    }

    #[test]
    fn the_focal_length_places_a_point_by_its_angle_as_projecting_does() {
        let view = View::looking([0.0; 3], [0.0, 0.0, -1.0], UP, 1.0, 1.5);
        assert_eq!(view.half_tan(), 0.5f32.tan());
        // 1080 pixels tall: a point 10° up the view is focal · tan 10° over the middle.
        let focal = view.focal(1080.0);
        let angle = 10f32.to_radians();
        let ([_, y], _) = view.project([0.0, angle.tan(), -1.0]).unwrap();
        assert!(((0.5 - y) * 1080.0 - focal * angle.tan()).abs() < 1e-3, "{y} {focal}");
        let squeezed = View::looking([0.0; 3], [0.0, 0.0, -1.0], UP, 0.0, 1.5);
        assert_eq!(squeezed.half_tan(), LEAST_TAN, "guarded as the projection is");
    }

    #[test]
    fn prepared_projection_keeps_the_exact_near_cutoff_and_rejects_nan_depth() {
        let view = View::looking([0.0; 3], [0.0, 0.0, -1.0], UP, 1.0, 1.5);
        for bits in NEAR.to_bits() - 1..=NEAR.to_bits() + 1 {
            let depth = f32::from_bits(bits);
            assert_eq!(view.project([0.0, 0.0, -depth]).is_some(), depth >= NEAR);
        }
        assert!(view.project([f32::NAN, 0.0, -1.0]).is_none());
        assert!(view.project([0.0, 0.0, f32::NAN]).is_none());
    }

    #[test]
    fn moving_the_camera_and_points_together_keeps_the_same_picture() {
        let direction = [1.0, 0.5, -2.0];
        let base = View::looking([0.0; 3], direction, UP, 1.0, 16.0 / 9.0);
        let points = [direction, [3.0, 1.0, -4.0], [1.0, 1.5, -2.0], [0.0; 3], [-1.0, -0.5, 2.0]];
        for offset in [1024.0, 1_048_576.0] {
            let eye = [offset; 3];
            let moved = View::looking(eye, vec::add(eye, direction), UP, 1.0, 16.0 / 9.0);
            for point in points {
                // These offsets and coordinates are exactly representable as f32. Folding the
                // world's translation into a view-projection matrix would lose that precision.
                assert_eq!(moved.project(vec::add(eye, point)), base.project(point));
            }
        }
    }
}
