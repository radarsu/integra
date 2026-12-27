//! # integra-detail
//!
//! Procedural detail meshes: the secondary and tertiary forms a building's rules geometry (its
//! convex pieces, `integra_settlement`) leaves out, made by clients and tools only, at three
//! levels of detail, never seen by a rule. A turned post, a curved roof with its tiles as
//! geometry, a kumiko screen, a twisted rope, a coursed and battered stone wall, an earthen
//! buttress, a dome, an arch of voussoirs, a stair with nosings.
//!
//! ```text
//! generator (lathe · sweep · roof · caps · coping · lattice · rope · streamers · stones · drystone · paving · earthen · dome · vault ·
//!            arch · stairs · block · timber · leaf · plaster · sill · footstone · rubble · loose · cloth · tuft · foliage · litter)
//!     ─► Mesh at Lod::Near · Mid · Far (the far keeps the near's silhouette)
//! kit recipe (data/kits/<…>.json: parts of generators or baked SDF models, material slots, LOD distances, budgets)
//!     ─► Kit ─► Lods per slot binding ─► a client's instanced meshes
//! a style's hook ─► Dresser::kit(role, Placement, slots, piece, covers) / Dresser::detail(Lods, …) ─► Dressed
//! ```
//!
//! ## One vertex format
//!
//! Every generator emits [`integra_settlement::draw::MeshVertex`], the town's own: a material
//! (a kit's slot, bound to a town material by whoever draws it), a normal, and where the point is
//! on its face (`u` metres along the face's level direction, `rise` metres up it from its lowest
//! edge, `along_level` for grain), so the renderer's `Shading::Built` dresses a detail mesh
//! exactly as it dresses a piece: tile courses from a roof's eaves, masonry on a stone's face,
//! planks along a rail. Curved surfaces carry arc lengths, so patterns follow the curve. Colour
//! is white until bound ([`bind`]). Flat faces carry their height and the
//! distances to their ends (`height`, `ends`: what the renderer fits courses to and wears arrises
//! by); curved surfaces are smooth. Vertices are made in one place
//! ([`vertex`]): when the town's vertex grows a field, only that function changes.
//!
//! ## Levels of detail
//!
//! [`Lod::Near`] is geometry for arm's length (each tile, each bevel), [`Lod::Mid`] the same forms
//! coarser (tile columns without courses, stones without bevels), [`Lod::Far`] the silhouette
//! only, its surface left to the material's pattern ("normal only"): a roof's curved slab with its
//! eave and ridge, a lattice's frame and panel, a wall's leaning face. Each generator's own docs
//! say what its levels keep. [`Lods`] holds all three; [`Lods::level`] picks one by distance.
//! A baked model, made at one level only, gets its coarser ones from [`simplify`] (quadric edge
//! collapse, its form and outline kept). Every level a kit builds leaves in drawing order
//! ([`order`]: triangles for the GPU's vertex cache, vertices by first use).
//!
//! ## Generators
//!
//! Each is a plain struct (serde, as kit recipes write it) with `mesh(lod, material)`
//! ([`Generator`]), in its own frame (metres, y up):
//!
//! - [`lathe::Lathe`]: a profile `(radius, height)` turned round y (posts, lantern bodies,
//!   finials); round or faceted to match an octagonal piece.
//! - [`sweep::Sweep`]: a section swept along a [`sweep::Path`] (polyline with mitres, arc,
//!   smooth curve, hanging line): mouldings, bargeboards, curved rafters, railings.
//! - [`roof::Roof`]: one curved roof slope, eaves along x at z = 0, rising towards −z: a
//!   parametric sori curve or an explicit section (a rules roof's points, interpolated without
//!   overshoot), corner lift, a hip's inset ridge; round cap-and-pan tiles or slates as geometry
//!   near, a ridge of stacked tiles and round end tiles, ornamental ridge ends.
//!   [`roof::Roof::surface`] is the slope's top at any point, for rules geometry to match.
//! - [`lattice::Lattice`]: a framed screen in the x–y plane: shoji, kumiko, carved geometric
//!   (jali), bamboo slats.
//! - [`rope::Rope`] (a twisted rope, strands round a path) and [`rope::Streamers`] (zigzag paper
//!   hung from one).
//! - [`stones::Stones`]: a wall face of stones (ashlar, polygonal, rubble), bevelled, battered.
//! - [`drystone::Drystone`] (a battered dry-laid fieldstone wall's face or outside corner) and
//!   [`drystone::Paving`] (a road's fieldstone paving with its kerbs): every stone laid from a seed
//!   as the kit is built, a part per stone tone.
//! - [`caps::Caps`] (a roof slope's round cap tiles alone, some slipped) and [`coping::Coping`] (a
//!   wall's tiled coping).
//! - [`timber::Timber`]: a squared timber between two points, its ends sawn or snapped.
//! - [`leaf::Leaf`]: a board leaf (a door, a gate's, a shutter), its boards and battens broken here
//!   and there, its iron a part of its own.
//! - [`plaster::Plaster`]: a plastered wall's coat pierced by openings, fallen in patches.
//! - [`sill::Sill`] (a row of dressed stones along a wall's foot), [`footstone::Footstone`] (a
//!   post's foundation stone), [`rubble::Rubble`] (a fallen wall's heap) and [`loose::Loose`] (roof
//!   tiles fallen on the ground).
//! - [`earthen::Earthen`]: a rounded, hand-made earthen mass: walls, buttresses, benches.
//! - [`vault::Dome`], [`vault::Vault`], [`vault::Arch`]: domes on drums (round, pointed,
//!   onion), barrel vaults, arches of voussoirs.
//! - [`stairs::Stairs`]: a flight with nosings and strings.
//! - [`block::Block`]: a plain bevelled box, for what a kit needs square.
//! - [`soft::Cloth`] (hanging or stretched level), [`soft::Tuft`] (blades and leaves),
//!   [`soft::Foliage`] (small leafy masses: a tree or a shrub is a kit's plant) and [`soft::Litter`] (fallen leaves, pebbles, rubble):
//!   the soft things of set dressing, thin and double-sided where seen from both sides.
//!
//! ## Kits
//!
//! [`kit::Kit`] is a named part written as JSON (`data/kits/` in a game): material slots, parts
//! (each a generator with parameters, or a baked SDF model recipe, placed, repeated, in a slot,
//! at some levels only), plants of their own ([`plants::Planted`]), the distances its levels
//! change at and its triangle budgets.
//! [`kit::Library`] holds a game's kits by key. See [`kit`] for the format.
//!
//! ## Presentation only
//!
//! Any float math is fine: nothing here is a rule. What a style places with a kit or a detail
//! mesh must still lie within `integra_settlement::PROUD` of its building's pieces unless it is
//! soft (the game's tests check every vertex), so a body never walks through what it sees.

#![forbid(unsafe_code)]

pub mod block;
pub mod caps;
pub mod coping;
pub mod drystone;
pub mod earthen;
pub mod footstone;
pub mod kit;
pub mod lathe;
pub mod lattice;
pub mod leaf;
pub mod loose;
mod math;
pub mod plants;
pub mod plaster;
pub use integra_mesh::order;
pub mod roof;
pub mod rope;
pub mod rubble;
pub mod shape;
pub mod sill;
pub mod simplify;
pub mod soft;
pub mod stairs;
pub mod stones;
pub mod sweep;
pub mod timber;
pub mod vault;

use integra_math::vec;

pub use integra_settlement::draw::{MeshVertex, SMOOTH};
pub use integra_settlement::dress::{Lods, Mesh, Placement};
pub use kit::{Kit, Library, Parts};
pub use shape::Shaper;

/// A level of detail.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Lod {
    Near,
    Mid,
    Far,
}

impl Lod {
    pub const ALL: [Lod; 3] = [Lod::Near, Lod::Mid, Lod::Far];

    pub fn index(self) -> usize {
        self as usize
    }

    /// This level's of three values (near, mid, far).
    pub fn pick<T: Copy>(self, values: [T; 3]) -> T {
        values[self as usize]
    }
}

/// A generator of a detail mesh, in its own frame.
pub trait Generator {
    /// Its mesh at `lod`, every vertex in `material`.
    fn mesh(&self, lod: Lod, material: u16) -> Mesh;

    /// All three levels.
    fn lods(&self, material: u16) -> Lods {
        Lods(Lod::ALL.map(|l| self.mesh(l, material)))
    }
}

/// A vertex of a detail mesh, its face `height` metres tall (the same for every vertex of the face)
/// and its ends `ends` metres away (`draw::SMOOTH`, all of them, where the surface runs on round:
/// [`round_vertex`]): the one place they are made. Its seed is none (an instanced mesh is one mesh)
/// and it stands on no ground (instances stand at any height), so no dirt rises on it.
#[allow(clippy::too_many_arguments)]
pub fn vertex(
    position: [f32; 3],
    normal: [f32; 3],
    material: u16,
    u: f32,
    rise: f32,
    along_level: bool,
    height: f32,
    ends: [f32; 2],
) -> MeshVertex {
    MeshVertex { position, normal, color: [1.0; 3], material, u, rise, height, ends, along_level, seed: 0, ground: NO_GROUND, indoors: false }
}

/// The ground height a detail vertex stands on: far below anything.
pub const NO_GROUND: f32 = -1.0e4;

/// A vertex of a surface that runs on round ([`vertex`]): no edge of its face is an arris.
pub fn round_vertex(position: [f32; 3], normal: [f32; 3], material: u16, u: f32, rise: f32, along_level: bool) -> MeshVertex {
    vertex(position, normal, material, u, rise, along_level, SMOOTH, [SMOOTH; 2])
}

/// `mesh` with each vertex's material (a slot index) turned into a town material and its colour,
/// by `slots[material] = (material, colour)`.
pub fn bind(mesh: &Mesh, slots: &[(u16, [f32; 3])]) -> Mesh {
    let vertices = mesh
        .vertices
        .iter()
        .map(|v| {
            let (material, color) = slots[v.material as usize];
            MeshVertex { material, color, ..*v }
        })
        .collect();
    Mesh { vertices, indices: mesh.indices.clone() }
}

/// A mesh mirrored across x = 0 (its winding turned back, so it still faces out).
pub fn mirrored_x(mesh: &Mesh) -> Mesh {
    let vertices = mesh
        .vertices
        .iter()
        .map(|v| {
            let mut v = *v;
            v.position[0] = -v.position[0];
            v.normal[0] = -v.normal[0];
            v.u = -v.u;
            v
        })
        .collect();
    let indices = mesh.indices.as_chunks::<3>().0.iter().flat_map(|t| [t[0], t[2], t[1]]).collect();
    Mesh { vertices, indices }
}

/// A triangle soup (a baked model's) as a detail mesh in `material`: its normals as given, each
/// vertex placed on its own face's frame (`u`, `rise` from the face it most belongs to, by its
/// normal), so a pattern lays out on it as on any face.
pub fn from_triangles(positions: &[[f32; 3]], normals: &[[f32; 3]], indices: &[u32], material: u16) -> Mesh {
    let vertices = positions
        .iter()
        .zip(normals)
        .map(|(&p, &n)| {
            let (t, b) = integra_settlement::draw::face_frame(vec::normalize_or(n, vec::UP));
            round_vertex(p, n, material, vec::dot(p, t), -vec::dot(p, b), true)
        })
        .collect();
    Mesh { vertices, indices: indices.to_vec() }
}

#[cfg(test)]
mod tests;
