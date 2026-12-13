//! Cascaded shadow maps for the sun: the camera's view out to the shadow distance is cut into
//! slices, each covered by its own orthographic view from the sun, drawn into one tile of a
//! 2×2 depth atlas. Each cascade is the bounding sphere of its slice (so its size does not
//! change as the camera turns) and its centre snaps to whole shadow texels (so edges do not
//! crawl as the camera moves).
//!
//! **Holding** ([`Settings::shadow_stagger`](crate::Settings::shadow_stagger)): a far cascade (the
//! farther half of them, where a texel is far off) is made a share larger than its slice needs
//! ([`STAGGER_ROOM`]) and keeps the projection it was last drawn with for as long as the camera's
//! slice (and the shadow lookups' margin round it, [`HOLD_MARGIN`]) stays inside it, the sun and
//! the cascade's size unchanged. The near ones are the tightest spheres round their slices,
//! with no room to hold anything in; they follow the camera as without holding. Its centre is snapped to its own texels, so a held projection puts every texel
//! where a fresh one would: what is sampled is the same, only a cascade that stays put can
//! keep what it drew (shadow_cache.rs). One that is nearly out of room ([`STAGGER_SLACK`]) is
//! re-centred early, at most one a frame and only on a frame no other cascade had to move, so
//! the cascades' redraws are spread over frames rather than falling on the same one.

use integra_math::vec::{add, cross, dot, normalize_or_zero, scale, sub};

use crate::math::{Mat4, Vec3};

/// How far behind a cascade (towards the sun) casters are still drawn, metres.
const CASTER_REACH: f32 = 60.0;
/// Blend between logarithmic (1) and even (0) slice distances: mostly logarithmic, so the nearest
/// cascade stays tight however far the shadows reach (`Settings::shadow_distance`), yet each
/// cascade's texels only a few times the size of the one before it.
const LOG_SPLIT: f32 = 0.7;
/// Where the slices' logarithmic progression starts, metres from the camera (or the shadow
/// distance's half, when that is nearer), rather than at its near plane: there is next to
/// nothing to shadow between the lens and the figure it follows. Counted from the near plane,
/// the nearest cascade was spent on the first few metres and the last one began a stone's throw
/// away, its texels six times the size of the one before it: a fence, a low wall or a lamp post
/// lost its shadow past there, and cast it again only once the camera came close.
const SPLIT_NEAR: f32 = 2.0;
/// Texels of a held cascade's edge the camera's slice keeps clear of: what shadow lookups reach
/// past a receiver (its normal and sun offsets, the filter's taps, the clamp at the tile's edge).
pub(crate) const HOLD_MARGIN: f32 = 8.0;
/// How much larger than its slice's sphere a far cascade is made to be held (a share of its
/// radius): what the camera may move or turn before it must be re-centred.
pub(crate) const STAGGER_ROOM: f32 = 0.125;
/// A held cascade whose room left (the slice's least distance to its edge, a share of its radius)
/// falls below this is re-centred early, when no other cascade moves that frame.
pub(crate) const STAGGER_SLACK: f32 = 0.1;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Cascade {
    pub(crate) view_proj: Mat4,
    /// Where the camera's view slice ends (view distance).
    pub(crate) split: f32,
    /// World size of one shadow texel.
    pub(crate) texel: f32,
    center: Vec3,
    radius: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Basis {
    forward: Vec3,
    right: Vec3,
    up: Vec3,
}

pub(crate) struct CameraShape {
    pub(crate) eye: Vec3,
    pub(crate) forward: Vec3,
    pub(crate) right: Vec3,
    pub(crate) up: Vec3,
    pub(crate) tan_half_fov: f32,
    pub(crate) aspect: f32,
    pub(crate) near: f32,
}

/// The light's orthonormal frame (forward points away from the sun).
pub(crate) fn light_basis(sun: Vec3) -> Basis {
    let forward = normalize_or_zero(scale(sun, -1.0));
    let reference = if forward[1].abs() > 0.99 { [0.0, 0.0, 1.0] } else { [0.0, 1.0, 0.0] };
    let right = normalize_or_zero(cross(forward, reference));
    let up = cross(right, forward);
    Basis { forward, right, up }
}

pub(crate) fn cascades(camera: &CameraShape, sun: Vec3, distance: f32, count: usize, tile: u32) -> Vec<Cascade> {
    let basis = light_basis(sun);
    slices(camera, distance, count).map(|(start, end)| cascade(&slice_corners(camera, start, end), &basis, end, tile, 0.0)).collect()
}

/// The view distances each of `count` cascades' slices runs between.
fn slices(camera: &CameraShape, distance: f32, count: usize) -> impl Iterator<Item = (f32, f32)> {
    let near = camera.near.max(0.01);
    let far = distance.max(near * 2.0);
    let from = SPLIT_NEAR.clamp(near, far * 0.5);
    let mut start = near;
    (1..=count).map(move |i| {
        let t = i as f32 / count as f32;
        let log = from * (far / from).powf(t);
        let even = from + (far - from) * t;
        let end = LOG_SPLIT * log + (1.0 - LOG_SPLIT) * even;
        let slice = (start, end);
        start = end;
        slice
    })
}

/// The corners of the camera's view between view distances `start` and `end`.
fn slice_corners(camera: &CameraShape, start: f32, end: f32) -> [Vec3; 8] {
    let mut corners = [[0.0; 3]; 8];
    for (i, d) in [start, end].into_iter().enumerate() {
        let h = d * camera.tan_half_fov;
        let w = h * camera.aspect;
        let middle = add(camera.eye, scale(camera.forward, d));
        for (j, (sx, sy)) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].into_iter().enumerate() {
            corners[i * 4 + j] = add(middle, add(scale(camera.right, w * sx), scale(camera.up, h * sy)));
        }
    }
    corners
}

/// The cascades as [`cascades`] makes them, but each held where it was ([`Held`]) while the
/// slice it covers stays inside it: the module documentation's *Holding*. `held` is what the
/// previous frame drew with, kept up to date here.
pub(crate) fn held_cascades(
    camera: &CameraShape,
    sun: Vec3,
    distance: f32,
    count: usize,
    tile: u32,
    held: &mut Held,
) -> Vec<Cascade> {
    let basis = light_basis(sun);
    if held.basis != Some(basis) || held.tile != tile || held.cascades.len() != count {
        held.cascades.clear();
    }
    held.basis = Some(basis);
    held.tile = tile;
    let mut out = Vec::with_capacity(count);
    // Per cascade: its fresh projection, and how much room the slice leaves in the held one
    // (None: it does not fit, or nothing is held).
    let mut early = None;
    let mut moved = false;
    let room = |i: usize| if i >= (count / 2).max(1) { STAGGER_ROOM } else { 0.0 };
    for (i, (start, end)) in slices(camera, distance, count).enumerate() {
        let corners = slice_corners(camera, start, end);
        let fresh = cascade(&corners, &basis, end, tile, room(i));
        let room = held.cascades.get(i).filter(|old| old.radius == fresh.radius).and_then(|old| old.room(&corners, &basis));
        match room {
            Some(room) => {
                if room < STAGGER_SLACK && early.is_none_or(|(_, least)| room < least) {
                    early = Some((i, room));
                }
                out.push(Cascade { split: end, ..held.cascades[i] });
            }
            None => {
                moved |= held.cascades.get(i) != Some(&fresh);
                out.push(fresh);
            }
        }
    }
    // One cascade nearly out of room re-centred early, on a frame nothing else moves.
    if let (false, Some((i, _))) = (moved, early) {
        let (start, end) = slices(camera, distance, count).nth(i).unwrap();
        out[i] = cascade(&slice_corners(camera, start, end), &basis, end, tile, room(i));
    }
    held.cascades.clone_from(&out);
    out
}

/// The cascades a renderer last drew with, and the sun and tile size they were made for
/// ([`held_cascades`]).
#[derive(Default)]
pub(crate) struct Held {
    basis: Option<Basis>,
    tile: u32,
    cascades: Vec<Cascade>,
}

impl Held {
    /// Forget what was held: the next frame's cascades are made fresh.
    pub(crate) fn clear(&mut self) {
        self.cascades.clear();
    }
}

/// The cascade round `corners` (its slice, ending `end` from the camera), `room` (a share of its
/// radius) larger than they need.
fn cascade(corners: &[Vec3; 8], basis: &Basis, end: f32, tile: u32, room: f32) -> Cascade {
    // The slice's corners, their centroid, and the radius that holds them all.
    let center = scale(corners.iter().fold([0.0; 3], |a, &c| add(a, c)), 1.0 / 8.0);
    let radius =
        corners.iter().map(|&c| dot(sub(c, center), sub(c, center)).sqrt()).fold(0.0, f32::max) * (1.0 + room);
    // Quantised, so float noise in the corners cannot change it frame to frame.
    let radius = (radius * 16.0).ceil() / 16.0;
    let texel = 2.0 * radius / tile as f32;
    let snap = |v: f32| (v / texel).floor() * texel;
    let x = snap(dot(center, basis.right));
    let y = snap(dot(center, basis.up));
    let z = dot(center, basis.forward);
    let center = add(add(scale(basis.right, x), scale(basis.up, y)), scale(basis.forward, z));
    let eye = sub(center, scale(basis.forward, radius + CASTER_REACH));
    let view = Mat4::look_at(eye, center, basis.up);
    let projection = Mat4::orthographic(-radius, radius, -radius, radius, 0.0, 2.0 * radius + CASTER_REACH);
    Cascade { view_proj: projection.mul(&view), split: end, texel, center, radius }
}

impl Cascade {
    /// How much room `corners` (a slice of the camera's view) leave inside this cascade, less
    /// [`HOLD_MARGIN`] texels: their least distance to its edge (sideways, and along the light
    /// on either side) as a share of its radius; None where one is outside.
    fn room(&self, corners: &[Vec3; 8], basis: &Basis) -> Option<f32> {
        let inner = self.radius - HOLD_MARGIN * self.texel;
        let mut least = f32::MAX;
        for &corner in corners {
            let d = sub(corner, self.center);
            for axis in [basis.right, basis.up, basis.forward] {
                least = least.min(inner - dot(d, axis).abs());
            }
        }
        (least >= 0.0).then_some(least / self.radius)
    }

    /// Where a sphere (world centre, radius) falls in this cascade's tile, texels from its
    /// corner (x right, y down): its bounding square, `margin` texels wider every way, clamped
    /// to the tile; None outside it.
    pub(crate) fn texels(&self, center: Vec3, radius: f32, tile: u32, margin: f32) -> Option<[u32; 4]> {
        let m = self.view_proj.0;
        let x = m[0][0] * center[0] + m[1][0] * center[1] + m[2][0] * center[2] + m[3][0];
        let y = m[0][1] * center[0] + m[1][1] * center[1] + m[2][1] * center[2] + m[3][1];
        let side = tile as f32;
        let (px, py) = ((x * 0.5 + 0.5) * side, (0.5 - y * 0.5) * side);
        let r = radius / self.texel + margin;
        let lo = |v: f32| (v - r).floor().clamp(0.0, side) as u32;
        let hi = |v: f32| (v + r).ceil().clamp(0.0, side) as u32;
        let rect = [lo(px), lo(py), hi(px), hi(py)];
        (rect[2] > rect[0] && rect[3] > rect[1]).then_some(rect)
    }

    /// The same caster prism as `touches`, including reach behind the cascade.
    pub(crate) fn planes(&self, basis: &Basis) -> [[f32; 4]; 6] {
        let plane = |axis: Vec3, sign: f32, extent: f32| {
            [axis[0] * sign, axis[1] * sign, axis[2] * sign, extent - sign * dot(self.center, axis)]
        };
        [
            plane(basis.right, 1.0, self.radius),
            plane(basis.right, -1.0, self.radius),
            plane(basis.up, 1.0, self.radius),
            plane(basis.up, -1.0, self.radius),
            plane(basis.forward, -1.0, self.radius),
            plane(basis.forward, 1.0, self.radius + CASTER_REACH),
        ]
    }

    /// Whether a sphere can cast a shadow into this cascade.
    pub(crate) fn touches(&self, basis: &Basis, center: Vec3, radius: f32) -> bool {
        let d = sub(center, self.center);
        let reach = self.radius + radius;
        dot(d, basis.right).abs() <= reach
            && dot(d, basis.up).abs() <= reach
            && dot(d, basis.forward) <= reach
            && dot(d, basis.forward) >= -(reach + CASTER_REACH)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn camera(eye: Vec3, forward: Vec3) -> CameraShape {
        let forward = normalize_or_zero(forward);
        let right = normalize_or_zero(cross(forward, [0.0, 1.0, 0.0]));
        let up = cross(right, forward);
        CameraShape { eye, forward, right, up, tan_half_fov: 0.5, aspect: 1.5, near: 0.1 }
    }

    /// Where `p` falls in a cascade's tile, texels.
    fn texel_of(c: &Cascade, p: Vec3, tile: u32) -> [f32; 2] {
        let m = c.view_proj.0;
        let x = m[0][0] * p[0] + m[1][0] * p[1] + m[2][0] * p[2] + m[3][0];
        let y = m[0][1] * p[0] + m[1][1] * p[1] + m[2][1] * p[2] + m[3][1];
        [(x * 0.5 + 0.5) * tile as f32, (0.5 - y * 0.5) * tile as f32]
    }

    #[test]
    fn a_held_cascade_stays_put_on_the_same_texels_until_the_view_leaves_it() {
        let sun = normalize_or_zero([0.3, 0.8, 0.2]);
        let tile = 1024;
        let mut held = Held::default();
        let fresh = |camera: &CameraShape, sun| held_cascades(camera, sun, 150.0, 4, tile, &mut Held::default());
        let first = held_cascades(&camera([0.0, 2.0, 0.0], [0.0, -0.2, -1.0]), sun, 150.0, 4, tile, &mut held);
        let plain = cascades(&camera([0.0, 2.0, 0.0], [0.0, -0.2, -1.0]), sun, 150.0, 4, tile);
        assert_eq!(first[..2], plain[..2], "the near cascades as without holding");
        assert!(first[2..].iter().zip(&plain[2..]).all(|(f, p)| f.texel > p.texel), "the far ones with room to hold");
        // A step and a little turn: the far cascades have room for it.
        let near = camera([0.05, 2.0, -0.05], [0.01, -0.2, -1.0]);
        let kept = held_cascades(&near, sun, 150.0, 4, tile, &mut held);
        let fresh_now = fresh(&near, sun);
        assert_eq!(kept[..2], fresh_now[..2], "the near cascades follow");
        for (c, (k, f)) in kept.iter().zip(&fresh_now).enumerate().skip(2) {
            assert_ne!(f.view_proj, first[c].view_proj, "a fresh cascade {c} would have moved");
            assert_eq!(k.view_proj, first[c].view_proj, "cascade {c} held");
            assert_eq!((k.split, k.texel), (f.split, f.texel));
            // The same world grid of texels: a point lands a whole number of texels apart.
            let p = [3.0, 0.4, -7.0];
            let (a, b) = (texel_of(k, p, tile), texel_of(f, p, tile));
            for axis in 0..2 {
                let d = a[axis] - b[axis];
                assert!((d - d.round()).abs() < 1e-2, "cascade {c}: {d} texels apart");
            }
        }
        // Walking off: the far cascades follow too.
        let far = camera([60.0, 2.0, -60.0], [0.0, -0.2, -1.0]);
        let moved = held_cascades(&far, sun, 150.0, 4, tile, &mut held);
        assert_eq!(moved, fresh(&far, sun));
        // A new sun: everything made fresh.
        let sun = normalize_or_zero([-0.3, 0.8, 0.2]);
        assert_eq!(held_cascades(&far, sun, 150.0, 4, tile, &mut held), fresh(&far, sun));
    }

    #[test]
    fn small_casters_keep_fine_texels_where_a_following_camera_looks() {
        // The game's High preset (three cascades of 1024 texels to 150 m) through its lens (55°,
        // 16:9), held as a moving camera holds them: what stands 40 m from the camera (20 m or so
        // past the figure it follows) still falls in a cascade fine enough for a fence or a low
        // wall to cast, and no cascade's texels jump far past the one before.
        let mut lens = camera([0.0, 6.0, 8.0], [0.0, -0.4, -1.0]);
        (lens.tan_half_fov, lens.aspect) = ((55f32.to_radians() * 0.5).tan(), 16.0 / 9.0);
        let held = held_cascades(&lens, normalize_or_zero([0.3, 0.8, 0.2]), 150.0, 3, 1024, &mut Held::default());
        let at = |d: f32| held.iter().find(|c| d < c.split).expect("within the shadow distance");
        assert!(at(40.0).texel <= 0.15, "40 m off, texels of {} m", at(40.0).texel);
        for pair in held.windows(2) {
            assert!(pair[1].texel <= 3.5 * pair[0].texel, "texels {} m, then {} m", pair[0].texel, pair[1].texel);
        }
    }

    #[test]
    fn cascades_nearly_out_of_room_are_recentred_one_a_frame() {
        let sun = normalize_or_zero([0.3, 0.8, 0.2]);
        let tile = 1024;
        let mut held = Held::default();
        let mut eye = [0.0, 2.0, 0.0];
        held_cascades(&camera(eye, [0.0, -0.2, -1.0]), sun, 150.0, 4, tile, &mut held);
        let mut previous = held.cascades.clone();
        let mut previous_fresh = previous.clone();
        let (mut moves, mut fresh_moves) = ([0; 4], [0; 4]);
        for _ in 0..400 {
            eye[0] += 0.05;
            let now = held_cascades(&camera(eye, [0.0, -0.2, -1.0]), sun, 150.0, 4, tile, &mut held);
            let changed = now.iter().zip(&previous).filter(|(a, b)| a.view_proj != b.view_proj).count();
            let fresh = held_cascades(&camera(eye, [0.0, -0.2, -1.0]), sun, 150.0, 4, tile, &mut Held::default());
            // Moved only when it had to (to where a fresh one is), or one early.
            for (c, (n, p)) in now.iter().zip(&previous).enumerate() {
                if n.view_proj != p.view_proj && changed > 1 {
                    assert_eq!(n.view_proj, fresh[c].view_proj, "forced moves go where a fresh cascade is");
                }
            }
            for c in 0..4 {
                moves[c] += (now[c].view_proj != previous[c].view_proj) as u32;
                fresh_moves[c] += (fresh[c].view_proj != previous_fresh[c].view_proj) as u32;
            }
            previous = now;
            previous_fresh = fresh;
        }
        assert_eq!(moves[..2], fresh_moves[..2], "the near cascades follow the camera");
        for c in 2..4 {
            assert!(moves[c] * 4 <= fresh_moves[c], "cascade {c} moved {} times, a fresh one {}", moves[c], fresh_moves[c]);
        }
    }
}
