//! What is broken: a convex region (a box cut by planes) the cells are clipped to.

use std::sync::OnceLock;

use integra_kernel::math::{Vec3, sin_cos};
use integra_spatial::{Hull, Plane};

use crate::Attributes;
use crate::cell::{Clipped, OUTSIDE, Poly, Solid};

/// How many ways [`Region::hull_of`] bounds a mesh: the planes of a convex solid round it, each
/// as close as the mesh's farthest vertex that way. 162 ways leave it no more than about 1.5% of
/// its radius outside a round mesh's true hull.
pub const HULL_WAYS: usize = 162;

/// The convex solid broken into cells: a box (its bounds) and planes cutting it. Built from a
/// hull ([`Region::of_hull`]), a box ([`Region::of_box`]) or round a mesh ([`Region::hull_of`],
/// once a mesh: keep it beside the mesh). Building one works out its solid once (its faces and
/// volume), so every break of it starts from them.
#[derive(Clone, Debug, PartialEq)]
pub struct Region {
    pub(crate) lo: Vec3,
    pub(crate) hi: Vec3,
    /// The cuts that are faces of it (each keeps what lies behind it), with each face's box.
    pub(crate) faces: Vec<RegionFace>,
    /// Its solid, every face [`OUTSIDE`]: where each cell starts.
    pub(crate) solid: Solid,
    volume: f32,
}

/// A cut of a region that is one of its faces, and that face's box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct RegionFace {
    pub(crate) plane: Plane,
    pub(crate) lo: Vec3,
    pub(crate) hi: Vec3,
}

impl Region {
    /// The box `lo..hi`.
    pub fn of_box(lo: [f32; 3], hi: [f32; 3]) -> Region {
        Region::cut(Vec3::from_array(lo), Vec3::from_array(hi), &[])
    }

    /// A hull: its box and its cuts (`integra_spatial::Hull`, what a structure's pieces and every
    /// solid of a world are).
    pub fn of_hull(hull: &Hull) -> Region {
        Region::cut(hull.bounds.min, hull.bounds.max, hull.cuts())
    }

    /// The box `lo..hi` cut by `planes` (each keeping what lies behind it).
    pub fn of_planes(lo: [f32; 3], hi: [f32; 3], planes: &[Plane]) -> Region {
        Region::cut(Vec3::from_array(lo), Vec3::from_array(hi), planes)
    }

    /// A convex solid round `positions` (a mesh's vertices): its box, cut [`HULL_WAYS`] ways, each
    /// plane touching the farthest position that way. Its cost is the positions times
    /// [`HULL_WAYS`] and the solid's making: work it out once a mesh and keep it.
    pub fn hull_of(positions: impl IntoIterator<Item = [f32; 3]>) -> Region {
        let ways = ways();
        let mut far = [f32::NEG_INFINITY; HULL_WAYS];
        let (mut lo, mut hi) = (Vec3::new(f32::MAX, f32::MAX, f32::MAX), Vec3::new(f32::MIN, f32::MIN, f32::MIN));
        let mut any = false;
        for p in positions {
            let p = Vec3::from_array(p);
            any = true;
            lo = lo.min(p);
            hi = hi.max(p);
            for (f, w) in far.iter_mut().zip(ways) {
                *f = f.max(w.dot(p));
            }
        }
        if !any {
            return Region::cut(Vec3::ZERO, Vec3::ZERO, &[]);
        }
        // A hair out, so every position is within.
        let eps = Region::eps_of(lo, hi);
        let planes: Vec<Plane> = ways.iter().zip(far).map(|(w, f)| Plane { normal: *w, offset: f + eps }).collect();
        Region::cut(lo, hi, &planes)
    }

    /// [`Region::hull_of`] a mesh's vertices.
    pub fn hull_of_mesh<V: Attributes>(vertices: &[V]) -> Region {
        Region::hull_of(vertices.iter().map(Attributes::position))
    }

    /// The box `lo..hi` cut by `planes`: its solid worked out, the planes that are none of its
    /// faces dropped.
    fn cut(lo: Vec3, hi: Vec3, planes: &[Plane]) -> Region {
        let eps = Region::eps_of(lo, hi);
        let mut poly = Poly::default();
        poly.load_box(lo, hi);
        let mut empty = (hi - lo).x <= 0.0 || (hi - lo).y <= 0.0 || (hi - lo).z <= 0.0;
        for (k, plane) in planes.iter().enumerate() {
            if empty {
                break;
            }
            empty = poly.clip(*plane, k as u32, eps) == Clipped::Empty;
        }
        if empty {
            return Region { lo, hi, faces: Vec::new(), solid: Solid::default(), volume: 0.0 };
        }
        let mut solid = poly.solid().clone();
        let faces = solid
            .faces
            .iter()
            .filter(|f| (f.tag as usize) < planes.len())
            .map(|f| {
                let (mut lo, mut hi) = (Vec3::new(f32::MAX, f32::MAX, f32::MAX), Vec3::new(f32::MIN, f32::MIN, f32::MIN));
                for p in solid.points(f) {
                    lo = lo.min(p);
                    hi = hi.max(p);
                }
                RegionFace { plane: f.plane, lo, hi }
            })
            .collect();
        for f in &mut solid.faces {
            f.tag = OUTSIDE;
        }
        let volume = solid.measure().0;
        Region { lo, hi, faces, solid, volume }
    }

    /// Its box.
    pub fn bounds(&self) -> ([f32; 3], [f32; 3]) {
        (self.lo.into_array(), self.hi.into_array())
    }

    /// The planes cutting its box that are faces of it.
    pub fn planes(&self) -> impl Iterator<Item = Plane> + '_ {
        self.faces.iter().map(|f| f.plane)
    }

    /// Whether `p` lies within it, at least `inset` inside every face.
    pub fn contains(&self, p: [f32; 3], inset: f32) -> bool {
        let p = Vec3::from_array(p);
        p.x >= self.lo.x + inset
            && p.y >= self.lo.y + inset
            && p.z >= self.lo.z + inset
            && p.x <= self.hi.x - inset
            && p.y <= self.hi.y - inset
            && p.z <= self.hi.z - inset
            && self.faces.iter().all(|f| f.plane.distance(p) <= -inset)
    }

    /// Its volume, cubic metres.
    pub fn volume(&self) -> f32 {
        self.volume
    }

    /// How near two points or a point and a plane count as one: a millionth of its size, and no
    /// less than a micrometre.
    pub(crate) fn eps(&self) -> f32 {
        Region::eps_of(self.lo, self.hi)
    }

    fn eps_of(lo: Vec3, hi: Vec3) -> f32 {
        ((hi - lo).length() * 1e-6).max(1e-6)
    }
}

/// [`HULL_WAYS`] ways evenly round the sphere (a golden spiral).
fn ways() -> &'static [Vec3; HULL_WAYS] {
    static WAYS: OnceLock<[Vec3; HULL_WAYS]> = OnceLock::new();
    WAYS.get_or_init(|| {
        // The golden angle, radians.
        const GOLDEN_ANGLE: f32 = 2.399_963_2;
        std::array::from_fn(|i| {
            let y = 1.0 - 2.0 * (i as f32 + 0.5) / HULL_WAYS as f32;
            let r = (1.0 - y * y).max(0.0).sqrt();
            let (s, c) = sin_cos(i as f32 * GOLDEN_ANGLE);
            Vec3::new(c * r, y, s * r)
        })
    })
}
