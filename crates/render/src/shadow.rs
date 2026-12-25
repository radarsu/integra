//! Cascaded shadow maps for the sun: the camera's view out to the shadow distance is cut into
//! slices, each covered by its own orthographic view from the sun, drawn into one tile of a
//! 2×2 depth atlas. Each cascade is the smallest sphere round its slice (so its size does not
//! change as the camera turns, and its texels are as fine as that allows: Valient, "Stable
//! Rendering of Cascaded Shadow Maps", ShaderX6, 2008) and its centre snaps to whole shadow texels
//! (so edges do not crawl as the camera moves).
//!
//! **Holding** ([`Settings::shadow_stagger`](crate::Settings::shadow_stagger)): a far cascade (the
//! farther half of them, where a texel is far off) is made a share larger than its slice needs
//! ([`STAGGER_ROOM`]) and keeps the projection it was last drawn with for as long as the camera's
//! slice (and the shadow lookups' margin round it, [`HOLD_MARGIN`]) stays inside it, the sun and
//! the cascade's size unchanged. The near ones are the tightest spheres round their slices and
//! follow the camera as without holding. A cascade's centre is snapped to its own texels, so a
//! held projection puts every texel where a fresh one would: what is sampled is the same, only a
//! cascade that stays put can keep what it drew (shadow_cache.rs). One that is nearly out of room
//! ([`STAGGER_SLACK`]) is re-centred early, at most one a frame and only on a frame no other
//! cascade had to move, so the cascades' redraws are spread over frames rather than falling on the
//! same one.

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
/// The share of its cascade's far end from which a receiver may be looked up in the next cascade too
/// (`map_shadow` in shadows.wgsl blends into it over the last 15% of the slice).
const HANDOVER: f32 = 0.85;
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
    slices(camera, distance, count).map(|(start, end)| cascade(slice_ball(camera, start, end), &basis, end, tile, 0.0)).collect()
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

/// The smallest sphere (its centre, its radius) round the camera's view between view distances
/// `start` (from where the slice before it hands over) and `end`: on the view's axis, where the
/// corners of both its ends are as far, or in the middle of the far one where the view opens so
/// wide that this lies past it.
fn slice_ball(camera: &CameraShape, start: f32, end: f32) -> (Vec3, f32) {
    let start = start * HANDOVER;
    let open = camera.tan_half_fov * camera.tan_half_fov * (1.0 + camera.aspect * camera.aspect);
    let along = (0.5 * (1.0 + open) * (start + end)).min(end);
    let radius = ((end - along) * (end - along) + open * end * end).sqrt();
    (add(camera.eye, scale(camera.forward, along)), radius)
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
    let far = |i: usize| i >= (count / 2).max(1);
    let room = |i: usize| if far(i) { STAGGER_ROOM } else { 0.0 };
    for (i, (start, end)) in slices(camera, distance, count).enumerate() {
        let corners = slice_corners(camera, start, end);
        let fresh = cascade(slice_ball(camera, start, end), &basis, end, tile, room(i));
        let old = held.cascades.get(i).filter(|old| far(i) && old.radius == fresh.radius);
        let room = old.and_then(|old| old.room(&corners, &basis));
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
        out[i] = cascade(slice_ball(camera, start, end), &basis, end, tile, room(i));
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

/// Metres past a receiver its shadow may be looked up at, whatever the texels' size: what strands
/// are offset by (strands.wgsl, 16 mm).
const LOOKUP_REACH: f32 = 0.02;

/// What of each cascade this frame looks up ([`Receivers::new`]: the camera's slice of it, and what is
/// lit at a point just off the picture), along the light's axes from the cascade's centre. A
/// cascade is a square round the sphere round its slice, so a good part of it is never looked up. What can
/// only shadow that part need not be drawn, nor any texel of it: a caster shadows what is straight behind
/// it along the light, so one beside every receiver, or behind them all, darkens nothing.
///
/// Only a cascade drawn whole for this frame alone may be cut down so (`prepare.rs`): one that is
/// kept (shadow_cache.rs) holds what later frames look up too.
pub(crate) struct Receivers {
    basis: Basis,
    eye: Vec3,
    forward: Vec3,
    tile: u32,
    /// Per cascade: where its slice begins (its blend with the one before included), the cascade,
    /// and the least and the most of what is looked up in it along the light's right, up and
    /// forward (none: everywhere).
    slices: Vec<(f32, Cascade, Option<[Vec3; 2]>)>,
}

impl Receivers {
    pub(crate) fn new(camera: &CameraShape, basis: &Basis, cascades: &[Cascade], tile: u32) -> Receivers {
        let mut start = 0.0;
        let slices = cascades.iter().map(|&c| {
            let from = start * HANDOVER;
            start = c.split;
            let mut bounds = [[f32::MAX; 3], [f32::MIN; 3]];
            for corner in slice_corners(camera, from, c.split) {
                extend(&mut bounds, basis, &c, corner, 0.0);
            }
            (from, c, Some(bounds))
        });
        Receivers { basis: *basis, eye: camera.eye, forward: camera.forward, tile, slices: slices.collect() }
    }

    /// Something is lit at a point within `radius` of `center` that may be off the picture.
    pub(crate) fn light(&mut self, center: Vec3, radius: f32) {
        let depth = dot(sub(center, self.eye), self.forward);
        for (from, c, bounds) in &mut self.slices {
            // (What is behind the eye is looked up in the first.)
            if let (true, Some(bounds)) = (depth - radius < c.split && (depth + radius > *from || *from <= 0.0), bounds)
            {
                extend(bounds, &self.basis, c, center, radius);
            }
        }
    }

    /// Anything of cascade `c` may be looked up.
    pub(crate) fn everywhere(&mut self, c: usize) {
        self.slices[c].2 = None;
    }

    /// Anything that lies `from` metres or more before the eye may be lit off the picture.
    pub(crate) fn everywhere_from(&mut self, from: f32) {
        for (_, c, bounds) in &mut self.slices {
            if c.split > from {
                *bounds = None;
            }
        }
    }

    /// The texels of cascade `c` that may be looked up: from its tile's corner, half-open.
    pub(crate) fn rect(&self, c: usize) -> [u32; 4] {
        let side = self.tile as f32;
        let (_, c, Some([lo, hi])) = &self.slices[c] else { return [0, 0, self.tile, self.tile] };
        let margin = HOLD_MARGIN + LOOKUP_REACH / c.texel;
        // (x right, y down.)
        let at = |metres: f32| (metres / c.radius * 0.5 + 0.5) * side;
        let low = |v: f32| (v - margin).floor().clamp(0.0, side - 1.0) as u32;
        let high = |v: f32| (v + margin).ceil().clamp(1.0, side) as u32;
        [low(at(lo[0])), low(at(-hi[1])), high(at(hi[0])), high(at(-lo[1]))]
    }

    /// The planes round what can cast into what is looked up of cascade `c`, as [`Cascade::planes`]
    /// has them round what can cast into all of it.
    pub(crate) fn planes(&self, c: usize) -> [[f32; 4]; 6] {
        let (_, c, bounds) = &self.slices[c];
        let mut planes = c.planes(&self.basis);
        if let Some([lo, hi]) = bounds {
            let margin = HOLD_MARGIN * c.texel + LOOKUP_REACH;
            // The offsets of planes at the cascade's own radius, brought in to the receivers.
            for (plane, extent) in planes.iter_mut().zip([-lo[0], hi[0], -lo[1], hi[1], hi[2]]) {
                plane[3] -= (c.radius - (extent + margin)).max(0.0);
            }
        }
        planes
    }
}

/// Grow `bounds` to a sphere's, along the light's axes from `cascade`'s centre.
fn extend([lo, hi]: &mut [Vec3; 2], basis: &Basis, cascade: &Cascade, center: Vec3, radius: f32) {
    let d = sub(center, cascade.center);
    for (k, axis) in [basis.right, basis.up, basis.forward].into_iter().enumerate() {
        let at = dot(d, axis);
        lo[k] = lo[k].min(at - radius);
        hi[k] = hi[k].max(at + radius);
    }
}

/// The cascade round a sphere (its slice's: [`slice_ball`], ending `end` from the camera), `room` (a
/// share of its radius) larger than that.
fn cascade((center, radius): (Vec3, f32), basis: &Basis, end: f32, tile: u32, room: f32) -> Cascade {
    // Quantised, so a lens that breathes a little does not change it every frame.
    let radius = (radius * (1.0 + room) * 16.0).ceil() / 16.0;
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

    /// The planes round what can cast a shadow into it, as far behind it (towards the sun) as
    /// [`CASTER_REACH`].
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
    fn a_cascade_is_the_smallest_sphere_round_its_slice() {
        for (degrees, aspect) in [(20.0f32, 1.0), (30.0, 16.0 / 9.0), (55.0, 16.0 / 9.0), (90.0, 2.4)] {
            let mut camera = camera([3.0, 2.0, -7.0], [0.6, -0.2, -1.0]);
            (camera.tan_half_fov, camera.aspect) = ((degrees.to_radians() * 0.5).tan(), aspect);
            for (start, end) in slices(&camera, 150.0, 3) {
                let corners = slice_corners(&camera, start * HANDOVER, end);
                let round = |c: Vec3| corners.iter().map(|&p| dot(sub(p, c), sub(p, c)).sqrt()).fold(0.0, f32::max);
                let (center, radius) = slice_ball(&camera, start, end);
                assert!((round(center) - radius).abs() < 1e-3 * radius, "{degrees}°: {radius} m, its corners {}", round(center));
                // (By symmetry the smallest one's centre is on the view's axis.)
                let least = (0..=400).map(|k| round(add(camera.eye, scale(camera.forward, end * k as f32 / 200.0)))).fold(f32::MAX, f32::min);
                assert!(radius <= least * 1.0001, "{degrees}°: a sphere of {least} m holds the slice, not one of {radius} m only");
            }
        }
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

    fn casts(receivers: &Receivers, c: usize, center: Vec3, radius: f32) -> bool {
        crate::Frustum::new(receivers.planes(c)).intersects_sphere(center, radius)
    }

    #[test]
    fn receivers_hold_every_lookup_and_every_caster_onto_it() {
        let sun = normalize_or_zero([0.4, 0.6, -0.3]);
        let (basis, tile) = (light_basis(sun), 1024);
        let mut seen = 0;
        for (k, yaw) in (0..24).map(|k| (k, k as f32 * 0.27)) {
            let camera = camera([k as f32 * 3.1, 2.0, -7.0], [yaw.cos(), 0.2 * yaw.sin() - 0.1, yaw.sin()]);
            let cascades = cascades(&camera, sun, 120.0, 4, tile);
            let mut receivers = Receivers::new(&camera, &basis, &cascades, tile);
            // A puff lit at a point off the picture, to its left.
            let puff = add(camera.eye, add(scale(camera.forward, 9.0), scale(camera.right, -9.0)));
            receivers.light(puff, 1.5);
            let mut lit = vec![(9.0, puff)];
            for i in 0..512u32 {
                let unit = |n: u32| (i.wrapping_mul(n) >> 7) as f32 % 97.0 / 96.0;
                let (depth, x, y) = (
                    0.1 + 119.8 * unit(2654435761).powi(2),
                    unit(1597334677) * 2.0 - 1.0,
                    unit(3812015801) * 2.0 - 1.0,
                );
                let h = depth * camera.tan_half_fov;
                let across = add(scale(camera.right, x * h * camera.aspect), scale(camera.up, y * h));
                lit.push((depth, add(camera.eye, add(scale(camera.forward, depth), across))));
            }
            for (depth, p) in lit {
                let c = cascades.iter().position(|c| depth < c.split).unwrap();
                // Its own cascade, and the next where the two blend.
                for c in [Some(c), (depth > cascades[c].split * 0.9 && c < 3).then_some(c + 1)].into_iter().flatten() {
                    let at = texel_of(&cascades[c], p, tile);
                    let [x0, y0, x1, y1] = receivers.rect(c).map(|v| v as f32);
                    let within =
                        |v: f32, lo: f32, hi: f32| (lo == 0.0 || v >= lo + 5.0) && (hi == tile as f32 || v <= hi - 5.0);
                    assert!(within(at[0], x0, x1) && within(at[1], y0, y1), "{at:?} outside {:?}", receivers.rect(c));
                    // What stands towards the sun from it casts onto it.
                    for up in [0.0, 5.0, 40.0] {
                        assert!(casts(&receivers, c, add(p, scale(sun, up)), 0.1), "a caster {up} m up the light");
                    }
                    seen += 1;
                }
            }
            for (c, cascade) in cascades.iter().enumerate() {
                let [x0, y0, x1, y1] = receivers.rect(c);
                assert!(x0 < x1 && y0 < y1 && x1 <= tile && y1 <= tile);
                // And no more than the whole cascade's.
                let outside = add(cascade.center, scale(basis.right, cascade.radius * 1.1));
                assert!(!casts(&receivers, c, outside, 0.0));
            }
        }
        assert!(seen > 10000, "{seen}");
    }
}
