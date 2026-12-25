//! Shared by the native and WebAssembly sphere/frustum benches: the planes, the fixtures, the
//! ports of the reference engines, the research layouts and every engine's batch loop.
//!
//! Each engine prepares its own representation of the planes inside the timer, once per batch
//! (integra's `Frustum::new`, Bevy's `Vec4`s), and writes one byte per sphere.

use super::before;
use super::frustum::Frustum;
use bevy_math::Vec4;
use std::hint::black_box;

pub type Planes = [[f32; 4]; 6];
pub type Sphere = [f32; 4];

/// A camera at the origin looking down -z: four side planes at ±53°, near 0.1, far 1000.
pub const PLANES: Planes = [
    [0.8, 0.0, -0.6, 0.0],
    [-0.8, 0.0, -0.6, 0.0],
    [0.0, 0.8, -0.6, 0.0],
    [0.0, -0.8, -0.6, 0.0],
    [0.0, 0.0, -1.0, -0.1],
    [0.0, 0.0, 1.0, 1000.0],
];

pub const DISTRIBUTIONS: [&str; 4] = ["mixed", "visible", "off_right", "behind"];
pub const COUNTS: [usize; 12] = [1, 2, 3, 4, 5, 7, 16, 32, 64, 128, 4096, 32768];
pub const MAX: usize = 32768;
/// Each timed call covers at least this many spheres, as lists of the row's count.
pub const SPAN: usize = 4096;

pub const ENGINES: [&str; 12] = [
    "previous",
    "bevy",
    "three_port",
    "playcanvas_port",
    "packet_all",
    "objects4",
    "objects4_two",
    "objects4_one",
    "before_batch",
    "integra_single",
    "integra_batch",
    "integra_scalar",
];

/// The scalar test before `Frustum` (no early exit).
#[inline]
pub fn previous(planes: &Planes, s: Sphere) -> bool {
    let mut inside = true;
    for p in planes {
        inside &= p[0] * s[0] + p[1] * s[1] + p[2] * s[2] + p[3] >= -s[3];
    }
    inside
}

/// Research: integra's exact test plane by plane with an exit at the first that rejects (the
/// engines' scalar loop at integra's contract: tangency visible, NaN rejected).
#[inline]
fn scalar_exit(planes: &Planes, s: Sphere) -> bool {
    for p in planes {
        if !(p[0] * s[0] + p[1] * s[1] + p[2] * s[2] + p[3] >= -s[3]) {
            return false;
        }
    }
    true
}

#[inline]
fn bevy(planes: &[Vec4; 6], s: Sphere) -> bool {
    // refs/bevy/crates/bevy_camera/src/primitives.rs, intersects_sphere(..., true).
    let center = Vec4::new(s[0], s[1], s[2], 1.0);
    for &p in planes {
        if p.dot(center) + s[3] <= 0.0 {
            return false;
        }
    }
    true
}

#[inline]
fn three(planes: &Planes, s: Sphere) -> bool {
    // refs/three.js/src/math/Frustum.js, intersectsSphere.
    for p in planes {
        if p[0] * s[0] + p[1] * s[1] + p[2] * s[2] + p[3] < -s[3] {
            return false;
        }
    }
    true
}

#[inline]
fn playcanvas(planes: &Planes, s: Sphere) -> u8 {
    // refs/engine/src/core/shape/frustum.js, containsSphere.
    let mut contained = 0;
    for p in planes {
        let d = p[0] * s[0] + p[1] * s[1] + p[2] * s[2] + p[3];
        if d <= -s[3] {
            return 0;
        }
        contained += u8::from(d > s[3]);
    }
    if contained == 6 { 2 } else { 1 }
}

// Research: both four-plane packets, no early exit.
struct PacketAll([[Vec4; 4]; 2]);
impl PacketAll {
    fn new(planes: &Planes) -> Self {
        Self(std::array::from_fn(|packet| {
            std::array::from_fn(|axis| {
                Vec4::from_array(std::array::from_fn(|lane| planes[[[0, 1, 2, 3], [4, 5, 4, 5]][packet][lane]][axis]))
            })
        }))
    }
    #[inline]
    fn intersects(&self, s: Sphere) -> bool {
        let test = |p: &[Vec4; 4]| {
            let d = ((p[0] * s[0] + p[1] * s[1]) + p[2] * s[2]) + p[3];
            d.cmpge(Vec4::splat(-s[3])).bitmask()
        };
        test(&self.0[0]) & test(&self.0[1]) == 15
    }
}

// Research: one sphere per lane, six planes, an early exit after `EARLY` planes (0: none),
// including the cost of transposing four AoS sphere loads.
#[inline]
fn objects4<const EARLY: usize>(planes: &Planes, input: &[Sphere], out: &mut [u8]) {
    let mut chunks = input.chunks_exact(4);
    let mut output = out.chunks_exact_mut(4);
    for s in &mut chunks {
        let x = Vec4::new(s[0][0], s[1][0], s[2][0], s[3][0]);
        let y = Vec4::new(s[0][1], s[1][1], s[2][1], s[3][1]);
        let z = Vec4::new(s[0][2], s[1][2], s[2][2], s[3][2]);
        let neg_r = -Vec4::new(s[0][3], s[1][3], s[2][3], s[3][3]);
        let mut mask = Vec4::ZERO.cmpeq(Vec4::ZERO);
        for (i, p) in planes.iter().enumerate() {
            let d = ((x * p[0] + y * p[1]) + z * p[2]) + Vec4::splat(p[3]);
            mask &= d.cmpge(neg_r);
            if EARLY != 0 && i + 1 == EARLY && !mask.any() {
                break;
            }
        }
        let mask = mask.bitmask();
        for (lane, o) in output.next().unwrap().iter_mut().enumerate() {
            *o = ((mask >> lane) & 1) as u8;
        }
    }
    for (&s, o) in chunks.remainder().iter().zip(output.into_remainder()) {
        *o = previous(planes, s) as u8;
    }
}

/// The previous production `ViewCull` dispatch (sub-park-qu5g): single-sphere tests below four
/// spheres, four-sphere packets from four, the tail sphere by sphere.
macro_rules! before_view_cull {
    ($frustum:expr, $input:expr, $out:expr) => {{
        let (frustum, input, out) = ($frustum, $input, $out);
        if input.len() < 4 {
            for (s, o) in input.iter().zip(&mut *out) {
                *o = frustum.intersects_sphere([s[0], s[1], s[2]], s[3]) as u8;
            }
        } else {
            let (spheres, tail) = input.as_chunks::<4>();
            let (masks, masks_tail) = out.as_chunks_mut::<4>();
            for (s, m) in spheres.iter().zip(masks) {
                let visible = frustum.intersects_spheres4(s);
                for (i, o) in m.iter_mut().enumerate() {
                    *o = (visible >> i) & 1;
                }
            }
            for (s, o) in tail.iter().zip(masks_tail) {
                *o = frustum.intersects_sphere([s[0], s[1], s[2]], s[3]) as u8;
            }
        }
    }};
}

/// Every engine's representation of the planes: built inside the timer once per batch by
/// [`batch`] (the bench's original method: planes in, decisions out), or once outside it by the
/// caller of [`prepared`] (production: `MeshView::new` builds a view's `Frustum` once a frame and
/// every list culled in that view reuses it).
pub struct Prepared {
    planes: Planes,
    vectors: [Vec4; 6],
    all: PacketAll,
    before: before::Frustum,
    frustum: Frustum,
}

impl Prepared {
    #[inline(always)]
    pub fn new(planes: &Planes) -> Self {
        Prepared {
            planes: *planes,
            vectors: planes.map(Vec4::from_array),
            all: PacketAll::new(planes),
            before: before::Frustum::new(*planes),
            frustum: Frustum::new(*planes),
        }
    }
}

/// Engine `E` over `input`, reading only its own fields of `p`.
#[inline(always)]
fn cull<const E: usize>(p: &Prepared, input: &[Sphere], out: &mut [u8]) {
    match E {
        5 => objects4::<0>(&p.planes, input, out),
        6 => objects4::<2>(&p.planes, input, out),
        7 => objects4::<1>(&p.planes, input, out),
        8 => before_view_cull!(&p.before, input, out),
        // Production: `ViewCull` tells a list four at a time, the last again where one to three are
        // left over.
        10 => {
            let (packets, rest) = input.as_chunks::<4>();
            let (told, left) = out.as_chunks_mut::<4>();
            let spread = |seen: u8| std::array::from_fn(|i| seen >> i & 1);
            for (s, o) in packets.iter().zip(told) {
                *o = spread(p.frustum.intersects_spheres4(s));
            }
            if let Some(&last) = rest.last() {
                let four = std::array::from_fn(|i| rest.get(i).copied().unwrap_or(last));
                let seen: [u8; 4] = spread(p.frustum.intersects_spheres4(&four));
                left.copy_from_slice(&seen[..left.len()]);
            }
        }
        _ => {
            for (&s, o) in input.iter().zip(out) {
                *o = match E {
                    0 => previous(&p.planes, s),
                    1 => bevy(&p.vectors, s),
                    2 => three(&p.planes, s),
                    3 => playcanvas(&p.planes, s) != 0,
                    4 => p.all.intersects(s),
                    9 => p.frustum.intersects_sphere([s[0], s[1], s[2]], s[3]),
                    11 => scalar_exit(&p.planes, s),
                    _ => unreachable!(),
                } as u8;
            }
        }
    }
}

/// One monomorphized loop per engine: no per-sphere dispatch. The opaque planes, input and
/// output arrive once per call, so no engine's plane preparation can be hoisted or folded. A call
/// culls its input as lists of `window` spheres (many small lists in a frame: a view's lights,
/// particle systems, kits), each list preparing its own planes in this mode.
#[inline(never)]
pub fn batch<const E: usize>(planes: &Planes, input: &[Sphere], out: &mut [u8], window: usize) {
    let planes = black_box(planes);
    let input = black_box(input);
    let out = black_box(out);
    for (w, o) in input.chunks(window).zip(out.chunks_mut(window)) {
        // Only engine E's own representation is built from the planes; the rest are constants
        // (the WebAssembly build does not drop unread fields of a struct built in a loop).
        let zero = [[0.0; 4]; 6];
        let source = |used: bool| if used { planes } else { &zero };
        let p = Prepared {
            planes: *planes,
            vectors: source(E == 1).map(Vec4::from_array),
            all: PacketAll::new(source(E == 4)),
            before: before::Frustum::new(*source(E == 8)),
            frustum: Frustum::new(*source(E == 9 || E == 10)),
        };
        cull::<E>(&p, w, o);
    }
    black_box(out);
}

/// The same lists over a representation prepared once outside the timer.
#[inline(never)]
pub fn prepared<const E: usize>(p: &Prepared, input: &[Sphere], out: &mut [u8], window: usize) {
    let p = black_box(p);
    let input = black_box(input);
    let out = black_box(out);
    for (w, o) in input.chunks(window).zip(out.chunks_mut(window)) {
        cull::<E>(p, w, o);
    }
    black_box(out);
}

macro_rules! kernels {
    ($f:ident) => {
        [$f::<0>, $f::<1>, $f::<2>, $f::<3>, $f::<4>, $f::<5>, $f::<6>, $f::<7>, $f::<8>, $f::<9>, $f::<10>, $f::<11>]
    };
}
pub const KERNELS: [fn(&Planes, &[Sphere], &mut [u8], usize); 12] = kernels!(batch);
pub const PREPARED: [fn(&Prepared, &[Sphere], &mut [u8], usize); 12] = kernels!(prepared);

struct Random(u32);
impl Random {
    fn signed(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1664525).wrapping_add(1013904223);
        (self.0 >> 8) as f32 * (2.0 / 16777216.0) - 1.0
    }
}

/// Mixed (about half visible, random), all visible, all off to the right (rejected by the
/// first plane), all behind the camera (rejected by the near plane, the fifth).
pub fn fixture(n: usize, kind: usize) -> Vec<Sphere> {
    let mut r = Random(0xa9bd174f);
    (0..n)
        .map(|_| match kind {
            0 => [r.signed() * 100.0, r.signed() * 100.0, r.signed() * 100.0, 1.0],
            1 => [r.signed() * 10.0, r.signed() * 10.0, -100.0, 1.0],
            2 => [200.0 + r.signed() * 10.0, r.signed() * 10.0, -100.0, 1.0],
            _ => [r.signed() * 10.0, r.signed() * 10.0, 100.0, 1.0],
        })
        .collect()
}
