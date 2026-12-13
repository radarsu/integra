//! **Fracture**: an object broken into pieces of itself, on whatever thread asks (a page's
//! worker in the browser: no threads of its own, nothing but `Vec`s).
//!
//! **Breaking something** takes three steps:
//!
//! 1. **Where it is** ([`Region`]): a convex solid the sites are scattered in (and, for a hull,
//!    what is broken). A box ([`Region::of_box`]), a structure's hull ([`Region::of_hull`]: a box
//!    cut by planes), or the convex solid round a mesh ([`Region::hull_of`],
//!    [`Region::hull_of_mesh`]: [`HULL_WAYS`] planes, each touching the mesh's farthest vertex
//!    that way; once a mesh, kept beside it).
//! 2. **Where it breaks** ([`Sites`]): one site a piece. [`Sites::scatter`] draws them from a
//!    seed (the same seed, the same sites, everywhere), never so close a piece is a sliver, and,
//!    given where a blow landed, gathered round it: small pieces where it struck, big ones away
//!    from it, as real breaks and Chaos's radial patterns look. [`Sites::of`] takes them as they
//!    are.
//! 3. **Break it** ([`Fracturer`], kept and reused: its buffers stay grown):
//!    - [`Fracturer::hull`]: the region itself in convex pieces, every face's vertices made by
//!      the caller from a [`Point`] (where, which way it faces, and whether it is the object's
//!      own outside or a fresh break).
//!    - [`Fracturer::mesh`]: a closed triangle mesh in pieces (any shape: dents, hollows, rings,
//!      overlapping parts). Each piece's skin is the mesh's triangles in its cell (whole when all
//!      three corners are, clipped otherwise, every attribute interpolated with
//!      [`Attributes::lerp`]); its inside is the cell's faces where they lie inside the mesh, cut
//!      exactly to it (the outlines its skin leaves on them, joined round their edges and cut into
//!      triangles: `mesh.rs`), made by the caller from a [`Point`] (the break's look: paler,
//!      rougher, no moss). Every piece is closed, and together they enclose what the mesh does.
//!      An open mesh's pieces have their skin but their inside only where its outlines close.
//!
//! **What comes out** ([`Fractured`]), for every consumer alike: one mesh ordered by fragment
//! (each fragment's vertices and indices one run), and per fragment its centroid, volume and
//! radius ([`Fragment`]): what `integra_render`'s shattered meshes draw, each vertex knowing its
//! fragment. A caller that cuts its own pieces (voxels split by nearest site, say) adds each with
//! [`Fractured::push`], which measures it.
//!
//! **Speed** (all of it on the caller's thread; `cargo bench -p integra-fracture --bench fracture`,
//! one core of the owner's machines, release; sites scattered each time; a browser's WebAssembly
//! runs the same code somewhat slower):
//!
//! | what | 8 / 16 / 32 / 64 pieces |
//! |---|---|
//! | a box ([`Fracturer::hull`]) | 29 / 90 / 255 / 603 µs |
//! | a crate of 12 triangles ([`Fracturer::mesh`]) | 77 / 188 / 445 / 982 µs |
//! | a round mesh of 320 triangles | 178 / 343 / 730 / 1,342 µs |
//! | a round mesh of 1,280 triangles | 297 / 514 / 911 / 1,800 µs |
//! | a round mesh of 5,120 triangles | 726 / 1,015 / 1,745 / 2,396 µs |
//!
//! The game's boulder (6,800 triangles, `integra shatter`, dev profile, on a busy core) breaks
//! into 14, 32 and 64 pieces in 2.2, 3.2 and 5.5 ms.
//!
//! [`Region::hull_of`] costs 200 to 360 µs a mesh (320 to 5,120 triangles), once. A break's cost
//! is about half making its cells, half its skin and inside; a Voro++-style cell (corners linked
//! to their edges, a plane met by walking to it) would make the cells a few times faster, should a
//! preset ever ask for many more pieces.
//!
//! How it gets there: a cell is built from its nearest sites only (binned in a grid, visited
//! ring by ring, stopping once no farther site can reach it: Voro++'s rule), then (a hull's) by
//! the region's faces whose boxes meet it; a cell is cut in place (faces behind a plane
//! untouched); a triangle whose three corners lie in one cell (convex, so all of it does) goes
//! to it whole, uncut, a vertex's cell found by walking from the last vertex's across the
//! bisector it lies beyond; only the triangles across cells are clipped, and only against the cells whose boxes
//! they overlap; corners shared within a cell stay shared; every buffer is kept in the
//! [`Fracturer`] from one break to the next, and no hash map is used.
//!
//! **Determinism.** Basic IEEE operations and `sqrt` only (`integra_kernel::math`'s
//! `sin_cos` for the hull's ways), no hash maps: the same input breaks the same way bit for bit
//! on every target. An edge two triangles share is cut at the very same point from either side,
//! and two cells meet on exactly one plane, so pieces at rest show no cracks.

use std::ops::Range;

use integra_kernel::math::Vec3;

mod cap;
mod cell;
mod mesh;
mod region;
mod sites;
pub mod shapes;
#[cfg(test)]
mod tests;

pub use integra_spatial::{Hull, Plane};
pub use region::{HULL_WAYS, Region};
pub use sites::{FAR_SPACING, IMPACT_SHARE, NEAR_SPACING, NEAREST_FINENESS, Nearest, SPACING, Sites};

use cell::{Cells, OUTSIDE};

/// A vertex the fracture can carry: where it is, and what it is between two others (every
/// attribute interpolated: normal, colour, occlusion, shading parameters; codes kept).
pub trait Attributes: Copy {
    fn position(&self) -> [f32; 3];
    /// The vertex `t` (0..1) of the way from `self` to `to`.
    fn lerp(&self, to: &Self, t: f32) -> Self;
}

/// A point of a face the fracture makes, for the caller to make its vertex: where it is, which
/// way the face looks (out of its piece, unit length), and whether it is a fresh break through
/// the object (`broken`) or the object's own outside (only [`Fracturer::hull`] makes those).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub broken: bool,
}

/// One piece of a [`Fractured`] mesh.
#[derive(Clone, Debug, PartialEq)]
pub struct Fragment {
    /// Its centre of mass (as if solid and even), where it turns about.
    pub centroid: [f32; 3],
    /// Its volume, cubic metres (of its closed surface; the cell's, where its skin is open).
    pub volume: f32,
    /// The farthest any of its vertices lies from its centroid.
    pub radius: f32,
    /// Its vertices and its indices (three a triangle, naming vertices of the whole mesh).
    pub vertices: Range<u32>,
    pub indices: Range<u32>,
}

/// A mesh broken into pieces: every piece's vertices and indices one run after another, in
/// fragment order, and each piece's measures.
#[derive(Clone, Debug, PartialEq)]
pub struct Fractured<V> {
    pub vertices: Vec<V>,
    pub indices: Vec<u32>,
    pub fragments: Vec<Fragment>,
}

impl<V> Default for Fractured<V> {
    fn default() -> Self {
        Fractured { vertices: Vec::new(), indices: Vec::new(), fragments: Vec::new() }
    }
}

impl<V> Fractured<V> {
    pub fn triangles(&self) -> usize {
        self.indices.len() / 3
    }
}

impl<V: Attributes> Fractured<V> {
    /// Add a piece made elsewhere: its `vertices`, and its `indices` naming them (from 0),
    /// counter-clockwise from outside. Measured here; nothing added if it has no triangles.
    pub fn push(&mut self, vertices: &[V], indices: &[u32]) {
        if indices.len() < 3 {
            return;
        }
        let (v0, i0) = (self.vertices.len() as u32, self.indices.len() as u32);
        self.vertices.extend_from_slice(vertices);
        self.indices.extend(indices.iter().map(|i| i + v0));
        self.close(v0, i0, None);
    }

    /// Measure the piece made of vertices `v0..` and indices `i0..`, and keep it (its cell's
    /// volume and centroid where its own surface encloses none: open, or inside out).
    fn close(&mut self, v0: u32, i0: u32, cell: Option<(f32, Vec3)>) {
        let positions = |i: u32| Vec3::from_array(self.vertices[i as usize].position());
        let tris = &self.indices[i0 as usize..];
        let origin = positions(tris[0]);
        let (mut volume, mut moment) = (0.0f32, Vec3::ZERO);
        for t in tris.as_chunks::<3>().0.iter() {
            let (a, b, c) = (positions(t[0]) - origin, positions(t[1]) - origin, positions(t[2]) - origin);
            let v = a.dot(b.cross(c)) / 6.0;
            volume += v;
            moment += (a + b + c) * (v * 0.25);
        }
        let (volume, centroid) = match cell {
            Some(cell) if volume <= 0.0 => cell,
            _ if volume <= 0.0 => {
                // Open, or inside out: the middle of its vertices, a ball's volume round them.
                let n = (self.vertices.len() as u32 - v0) as f32;
                let mut middle = Vec3::ZERO;
                for v in &self.vertices[v0 as usize..] {
                    middle += Vec3::from_array(v.position());
                }
                (0.0, middle * (1.0 / n))
            }
            _ => (volume, origin + moment * (1.0 / volume)),
        };
        let radius = self.vertices[v0 as usize..]
            .iter()
            .fold(0.0f32, |r, v| r.max((Vec3::from_array(v.position()) - centroid).length()));
        let volume = if volume > 0.0 { volume } else { radius * radius * radius * 4.18879 };
        self.fragments.push(Fragment {
            centroid: centroid.into_array(),
            volume,
            radius,
            vertices: v0..self.vertices.len() as u32,
            indices: i0..self.indices.len() as u32,
        });
    }
}

/// Breaks regions and meshes into pieces ([`Fracturer::hull`], [`Fracturer::mesh`]); keep one
/// and reuse it, its buffers grown to the largest break it has made.
#[derive(Default)]
pub struct Fracturer {
    pub(crate) cells: Cells,
    pub(crate) mesh: mesh::Scratch,
}

impl Fracturer {
    pub fn new() -> Fracturer {
        Fracturer::default()
    }

    /// `region` broken round `sites`: one convex piece a site whose cell meets it, every face
    /// flat, each corner's vertex `point` makes ([`Point`]: `broken` for the faces between
    /// pieces). Pieces in the order of their sites.
    pub fn hull<V: Attributes>(&mut self, region: &Region, sites: &Sites, mut point: impl FnMut(Point) -> V) -> Fractured<V> {
        self.cells.build(region, &sites.points);
        let mut out = Fractured::default();
        for i in 0..self.cells.cells.len() {
            let cell_faces = self.cells.faces_of(i);
            if cell_faces.faces.is_empty() {
                continue;
            }
            let (v0, i0) = (out.vertices.len() as u32, out.indices.len() as u32);
            for f in cell_faces.faces {
                let normal = f.plane.normal.into_array();
                let broken = f.tag != OUTSIDE;
                let base = out.vertices.len() as u32;
                for p in cell_faces.points(f) {
                    out.vertices.push(point(Point { position: p.into_array(), normal, broken }));
                }
                for k in 1..f.len - 1 {
                    out.indices.extend_from_slice(&[base, base + k, base + k + 1]);
                }
            }
            let cell = &self.cells.cells[i];
            out.close(v0, i0, Some((cell.volume, cell.centroid)));
        }
        out
    }

}

/// A bare position: for breaking what carries nothing else (a region's pieces, measures).
impl Attributes for [f32; 3] {
    fn position(&self) -> [f32; 3] {
        *self
    }
    fn lerp(&self, to: &Self, t: f32) -> Self {
        std::array::from_fn(|i| self[i] + (to[i] - self[i]) * t)
    }
}

