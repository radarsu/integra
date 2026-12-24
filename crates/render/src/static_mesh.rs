//! Static meshes: triangle meshes the caller builds (terrain chunks, water surfaces, plants, rocks)
//! with a linear RGB colour per vertex. Each is uploaded once with a [`Shading`] and drawn
//! instanced, every instance with its own transform, tint and gloss. They go through the same
//! passes as boxes and spheres (sun shadows, the ambient occlusion prepass, the HDR scene with its
//! fog) and share their lighting (static_mesh.wgsl): gloss 0..1 becomes roughness 1..0.25, never
//! metal. Every vertex carries a baked occlusion and how far it sways in the wind
//! ([`Frame::wind`](crate::Frame::wind)); what its `params` mean depends on the shading.
//!
//! A mesh with one retained placement and no LOD shares its transform buffer with other such
//! meshes across views. Each view tests their world spheres four at a time. Only changed slots
//! need uploading. Larger sets keep their own transforms and bounds in Morton order, cut into
//! clusters (visibility.rs `InstanceSet`). The caller still addresses them in its own order.
//! View plans are cached by their exact convex volume. Clusters reject or
//! accept groups, with fine culling only at the boundary. Fragmented visibility compacts once per
//! view change, bounding submission to sixteen ranges per set/view. Rigid meshes of up to 1,024 vertices with equal
//! gloss may instead be pretransformed and merged (at most `MAX_MERGED_BYTES`, made and uploaded
//! a chunk of instances at a time, so the CPU never holds a whole merged set), with bounded
//! coarse culling and sparse vertex updates. Swaying meshes and
//! anchor-dependent bark keep their original transforms. Transient batches are culled and packed
//! for one frame: with more than one view (the sun's cascades, the shelter map, hero shadows),
//! against all of them at once, each instance stored once and each view drawing a few runs of it
//! (visibility.rs `ViewCull`). All paths share shadows, AO and lighting; water and falls blend last and never cast.
//!
//! [Mesh chunks](crate::Renderer::upload_mesh_chunks) and [textured chunks](crate::Renderer::upload_textured_chunks)
//! keep separate visibility tests. Where the device supports native multi-draw with first-instance offsets,
//! consecutive visible pieces of one page can share a command. Contiguous index ranges with one
//! identical placement collapse into one draw. Rigid pages also keep a 12-byte position stream per
//! vertex (but packed scans, which are as small) for the depth-first draws and the shadow maps.
//! Lighting and the normals prepass still use the full layout. Other devices upload separate meshes.
//!
//! # Solid draws
//!
//! A mesh may leave out some of its fragments: what dissolves ([`MeshInstance::dissolved`]), gives
//! way to the subject ([`MeshInstance::giving_way`]) or hands over to its stand-ins
//! ([`BuiltVertex::near`]) does so by `discard`. A shader that may discard and writes depth is
//! depth-tested only once it has run, so every wall behind the front one is lit in full and
//! thrown away, though nothing of it ever dissolves. So each camera draw is told apart on the CPU
//! (`Draw::solid`): where none of its instances is dissolved, none that gives way reaches the
//! frame's [`Clearing`](crate::Clearing) and none of it is in the frame's
//! [`Handover`](crate::Handover)'s band (`Leaving`), it is drawn with a pipeline compiled without
//! the discards (common.wgsl `SOLID`, `SolidPipelines`), and is depth-tested first. The picture is
//! the same. Merged sets never fade, and boxes are told apart the same way (box_sets.rs). An LOD
//! set the GPU picks the levels of is not: its instances fade as it picks them.
//!
//! # Levels of detail
//!
//! A retained set may know its levels of detail ([`Lods`], [`Renderer::upload_lod_instances`](crate::Renderer::upload_lod_instances)):
//! each level's meshes and the distance it hands over at, grown with an instance's scale. Each
//! instance's level is picked by the renderer from the camera's eye, with hysteresis, on the GPU
//! as it culls (`High`) or on the CPU every couple of metres (lods.rs, its module docs), so a
//! caller never sorts its instances again as the camera moves.
//!
//! # Vertex formats
//!
//! The caller builds [`MeshVertex`]es and [`BuiltVertex`]es, every field 32-bit; what reaches the
//! GPU depends on [`Settings::packed_vertices`](crate::Settings::packed_vertices), read when the
//! renderer is built and kept for its life (every mesh and merged set is uploaded in one format,
//! and the pipelines are built for it: the static mesh module's `Variant::packed`). Off, the
//! structs are uploaded as they are. On, they are packed as they are uploaded (packed.rs), and
//! the vertex shaders (static_mesh/packed.wgsl) decode them into what the unpacked ones hold:
//!
//! | layout | unpacked | packed |
//! |---|---|---|
//! | mesh ([`MeshVertex`]) | 56 B, all f32 | 36 B: position f32x3, normal snorm16x2, colour unorm8x4, (occlusion, sway) float16x2, params f32x3 |
//! | textured mesh | 56 B | 24 B: local position unorm16x4, normal snorm16x2, colour unorm8x4, (occlusion, sway) float16x2, UV unorm16x2; 48 B decode uniform per mesh or shared page |
//! | layered mesh | 56 B: the overlay's UV in (occlusion, sway), occlusion in `params[2]` | 24 B: a textured mesh's, occlusion in the position's fourth component, the overlay's UV float16x2 in (occlusion, sway) |
//! | merged ground, stone | 56 B, all f32 | 32 B: position f32x3, normal snorm16x2, (colour, occlusion) float16x4, (params, gloss) float16x4 |
//! | merged plain, 4 streams | 12 + 12 + 12 + 8 B | 12 + 4 + 8 + 4 B: position f32x3; normal snorm16x2; colour float16x4 (the fourth unused); (occlusion, gloss) float16x2 |
//! | built ([`BuiltVertex`]) | 80 B | 60 B: position f32x3, normal snorm16x2, colour unorm8x4, (u, rise, height) f32x3, ends float16x2, (unit, emissive, ground) f32x3, codes u32x3 |
//!
//! Instances (`MeshInstance`) are not packed: GPU culling reads them as they are.
//!
//! - Normals are octahedral (`packed::octahedral`), two snorm16: turned by less than packed.rs's
//!   `OCTAHEDRAL_ERROR`, far under what a pixel's shading shows. Their length is not kept, which no shading reads (every normal is
//!   normalised after its transform); an impostor's card keeps its corner and radius in `params`.
//! - A mesh's or a building's colour is linear albedo, 0..1 (beyond it, clamped), stored as 8-bit
//!   sRGB codes (`packed::srgb8`, the code nearest in linear terms), as a texture's albedo would
//!   be. A merged set's colours carry its instances' tints, which may take them past 1: half
//!   floats.
//! - Occlusion, sway (which may exceed 1), gloss, a merged set's params (ground's layer weights,
//!   stone's moss, each 0..1) and a building's ends (metres, [`BuiltVertex::SMOOTH`] exact) are
//!   half floats (`packed::half`), finest where they matter (near 0).
//! - Textured meshes quantize their local position box and UV rectangle to 16 bits per axis.
//!   Each coordinate moves at most half a quantization step (plus float32 roundoff); the culling
//!   sphere includes that displacement. Flat axes and UVs outside 0..1 are supported.
//! - What needs every bit stays f32: other positions (world positions too, merged), `params` of an
//!   unmerged mesh (bark's metres, foliage's card offsets and blade codes,
//!   [`with_blade_partners`]), a building's frame on its face (metres along a whole wall) and the
//!   face's height (every vertex of a face holds the same bits), module and ground height; its codes stay u32.
//!
//! Every format is one WebGPU and integra-webgl both read (WebGL2's normalized `BYTE`/`SHORT`
//! attributes and `HALF_FLOAT`). Packing costs a little CPU at upload and in [`write_merged`]
//! (per vertex an octahedral encoding and a few half-float conversions).
//!
//! [`with_blade_partners`]: upload::with_blade_partners

use std::ops::Range;
use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use integra_math::hash::Fnv64;

use crate::bound::Bound;
use crate::cull::{self, CullCamera, Culling};
use crate::{gpu, packed, uploads};
use crate::visibility::{
    Buckets, Fades, InstanceSet, Leaving, MeshView, Sphere, ViewCull, ViewPlan, enclosing, instance_sphere, view_ranges,
};
use crate::{InstanceBuffer, Mesh};

mod chunks;
mod culling;
mod draw;
mod layouts;
pub(crate) mod lods;
mod retained;
mod upload;
mod weld;

pub(crate) use chunks::{Page, multi_draw_features};
pub use lods::{LOD_BAND, Level, Lods, MAX_LEVELS};

use layouts::{merged_bytes, merged_vertex_bytes, plain_offsets, plain_strides};
use retained::{mergeable, write_merged};

pub(crate) use layouts::{VertexLayouts, vertex_layouts};

/// One vertex of a static mesh.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct MeshVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    /// Linear RGB albedo (for [`Shading::Water`], the colour of the light scattered inside it).
    pub color: [f32; 3],
    /// Ambient occlusion baked into the mesh: 1 open, 0 fully hidden (inside a crown, a crevice).
    pub occlusion: f32,
    /// How far this vertex sways in the wind, relative: 0 rigid (ground, rocks, the foot of a
    /// trunk), 1 the tip of a long branch or a grass blade (about a quarter metre in a fresh
    /// breeze). Scaled with the instance.
    pub sway: f32,
    /// Read by the mesh's [`Shading`]; see there.
    pub params: [f32; 3],
}

impl MeshVertex {
    /// A plain vertex: open, rigid, no shading parameters.
    pub fn new(position: [f32; 3], normal: [f32; 3], color: [f32; 3]) -> MeshVertex {
        MeshVertex { position, normal, color, occlusion: 1.0, sway: 0.0, params: [0.0; 3] }
    }
}

/// How a static mesh's surface is drawn; chosen when it is uploaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Shading {
    /// Its vertex colour, lit. `params` unused.
    #[default]
    Plain,
    /// Natural ground, drawn procedurally in world space so it never tiles: `params` are the
    /// weights of three layers, `[rock, soil, grass]` (what is left of 1 stays plain): rock with
    /// strata and cracks (projected three ways, so cliffs and boulders work), soil with pebbles,
    /// grass turf. A negative first weight is paving instead of rock: dressed flagstones. A
    /// negative second weight is packed earth instead of soil: fine gravel trodden into earth,
    /// worn smoother the further the weight is beyond -1 (-2 worn most; its share is at most 1).
    /// Where layers meet, the one standing higher shows. The vertex colour tints them all.
    Ground,
    /// Tree bark: `params[0..2]` are coordinates around and along the branch, metres; furrows
    /// run along it, with lichen here and there.
    Bark,
    /// Weathered stone (boulders, rocks): grain, pits and lumps at centimetre to decimetre
    /// scale, granular speckle and pale lichen, drawn procedurally in world space (projected
    /// three ways). `params[0]` is how much moss covers it (0..1; the vertex colour carries the
    /// moss's colour): moss is fuzzier, rougher and flatter than the stone.
    Stone,
    /// Leaf cards, cut out procedurally and drawn from both sides: `params[0..2]` are the card's
    /// coordinates, 0..1 across and along (with a whole-number offset per card, which picks one of
    /// its pattern's 16 leaf arrangements, baked for the shadows: leaf_cards.rs), `params[2]` the
    /// pattern: 0 broad leaves on a twig, 1 needles, 2 one tapering
    /// blade (reeds, grass). Normals should point out of the crown (not along the card), so a
    /// crown shades as one volume; light through the leaves is added where the sun is behind
    /// them. A blade card is two vertices across per row (the same `params[1]`, `params[0]` one
    /// apart): it is drawn at least about a pixel wide from any side, fainter by as much, as
    /// ground cover is, and stays out of the ambient-occlusion prepass.
    Foliage,
    /// A scanned surface (photogrammetry: rocks, logs, stumps) with maps of its own: base colour,
    /// tangent-space normal and occlusion-roughness-metalness, uploaded once with
    /// [`Renderer::upload_surface_maps`](crate::Renderer::upload_surface_maps) and shared by the
    /// meshes made with [`Renderer::upload_textured_mesh`](crate::Renderer::upload_textured_mesh)
    /// (its levels of detail, say). `params[0..2]` are the vertex's texture coordinates (glTF's:
    /// `v` down the image); the normal map is in OpenGL's convention (green up the image), its
    /// frame taken from the screen-space derivatives of the position and the coordinates, so the
    /// vertex needs no tangent. The vertex colour and the instance's tint multiply the base
    /// colour; the instance's gloss ([`MeshInstance::color`]'s alpha) smooths the map's roughness,
    /// as wetness would. Lit, shadowed, weathered and baked into impostors as every other surface;
    /// never merged (its maps are bound per mesh).
    Textured,
    /// A rigid [`Shading::Textured`] scan with a second set of maps laid over its own at texture
    /// coordinates of their own, by the overlay's base-colour alpha (colour, normal and ORM; the
    /// surface stays opaque): made by
    /// [`Renderer::upload_layered_mesh`](crate::Renderer::upload_layered_mesh), never uploaded
    /// otherwise. Drawn with pipelines of its own, built once the first such mesh is uploaded
    /// (`scenery.rs`), so the single-layer scans pay nothing for it.
    Layered,
    /// Water, drawn after everything opaque: blended over it (waves drifting with the wind,
    /// reflections of the sky and clouds, sun glints, foam at the shore), or with
    /// [`Reflections`](crate::Reflections) on over its copy (`water.rs`). `params[0]` is the depth
    /// of water under the vertex in metres (negative above the waterline, so shores fade out
    /// exactly where they meet the ground), `params[1]` 1 where the vertex is over the shore
    /// rather than the water's own (where the wet band fades out). Casts no shadow.
    Water,
    /// A waterfall's falling water, drawn after the water (`fs_fall`): a sheet leaving its lip
    /// glassy and breaking into strands and white water as it falls, its flow and foam scrolling
    /// down it as fast as the water falls, holed and frayed by noise, misting out at its foot;
    /// lit by the scene's key light and sky (silver under the moon), blended over what is behind
    /// it. `params` are where the vertex is on the sheet: `[across, flight, fallen]`: metres from
    /// its middle across it, seconds the water has fallen to reach it (what its pattern scrolls
    /// by), and the share of its drop fallen, 0 at its lip to 1 at its foot, on its sheet; -1 less
    /// that share on its veil (a sparser, whiter sheet of spray standing off its front) and -3
    /// less it on its film (the wet rock behind it: darkened and glossy, a trickle scrolling down
    /// it): never over 1.5, which the vertex shader takes for a blade card. The baked occlusion is
    /// how far in from its edges the vertex lies (0 at an edge, 1 in its middle); an instance's
    /// gloss (`MeshInstance::color[3]`) is how full the fall runs (0..1: a veil to a torrent), its
    /// tint the water's colour, and where it stands its own phase. Casts no shadow.
    Fall,
    /// A building's surfaces, each face dressed with its material's construction (`dress.wgsl`:
    /// planks, masonry, plaster, roof tiles, thatch…) in its own frame, weathered by its
    /// [`Weathering`](integra_surface::Weathering) (worn arrises, dirt at its foot, moss or
    /// bleaching, streaks under its top edge), glowing where its dressing glows. Its vertices
    /// are [`BuiltVertex`]es, uploaded with [`Renderer::upload_built`](crate::Renderer::upload_built);
    /// an instance's gloss channel (`MeshInstance::color[3]`) wears it further, 0..1 (damage).
    Built,
    /// A prop drawn far off as a card looking up its baked frames (`impostor.rs`): made by
    /// [`Renderer::bake_impostor`](crate::Renderer::bake_impostor), never uploaded otherwise.
    Impostor,
}

impl Shading {
    /// Where its draws come in the camera's view (and its prepass's): solid, cheaply shaded
    /// occluders first (buildings, scans, plain meshes, bark, stone), then foliage, whose leaves
    /// cost dearly and are often hidden behind those, then the far cards, and the ground last of
    /// all, behind everything else and the dearest to shade, so the depth test discards whatever
    /// of it the rest hides before it is shaded (most of a gorge's floor and walls stand behind
    /// its maples). The picture is the same in any order: the nearest surface wins each sample.
    fn draw_rank(self) -> u8 {
        match self {
            Shading::Built => 0,
            Shading::Textured => 1,
            Shading::Layered => 2,
            Shading::Plain => 3,
            Shading::Bark => 4,
            Shading::Stone => 5,
            Shading::Foliage => 6,
            Shading::Impostor => 7,
            Shading::Ground => 8,
            Shading::Water => 9,
            Shading::Fall => 10,
        }
    }

    /// Whether it is blended over the scene rather than drawn into it (water and falls): drawn
    /// last, in the camera's view only, never merged nor culled on the GPU.
    pub(crate) fn blended(self) -> bool {
        matches!(self, Shading::Water | Shading::Fall)
    }
}

/// One vertex of a [`Shading::Built`] mesh: where it is on its face, and the face's dressing
/// (the same for every vertex of a face; build it with [`Built::vertex`]).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct BuiltVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    /// Linear RGB albedo.
    pub color: [f32; 3],
    /// Metres along the face's level direction (along a roof's eaves; round a round wall,
    /// unrolled) and metres up the face from its lowest edge, where tile courses and thatch start.
    pub u: f32,
    pub rise: f32,
    /// Metres up the face from its lowest edge to its highest, the same for every vertex of the face
    /// (drawn flat: how many boards or courses fit the face is worked out from it, and a value
    /// rebuilt from interpolated ones is a rounding error off from pixel to pixel, so a face where
    /// 37 and 38 boards fit alike would be drawn with both); [`BuiltVertex::SMOOTH`] where the
    /// surface runs on smoothly past them (round a tube). What courses are fitted to, its level
    /// arrises are worn by and its streaks hang from.
    pub height: f32,
    /// Metres along `u` to the face's ends: back to its first, on to its last;
    /// [`BuiltVertex::SMOOTH`] for one that does not wear (where the surface runs on smoothly into
    /// the next face: round a tube, a round wall).
    pub ends: [f32; 2],
    /// The pattern's module, metres.
    pub unit: f32,
    /// Glow, as a multiple of the colour (where the dressing glows: a lattice's paper).
    pub emissive: f32,
    /// The height of the ground it stands on (where dirt, damp and sand rise from), metres.
    pub ground: f32,
    /// The pattern (bits 0..8), roughness in 255ths (8..16), the weathering's index (16..24),
    /// whether grain runs along the face's level direction (24), its part in the frame's
    /// [`Handover`](crate::Handover) (25: near, 26: a stand-in), and whether it glows at every
    /// hour (27, [`BuiltVertex::always_lit`]).
    pub dressing: u32,
    /// Its variation: the building's (high 16 bits) and the piece's (low 16).
    pub seed: u32,
    /// Its baked light ([`BuiltVertex::with_light`]): its occlusion in the low 16 bits and how
    /// much sky it sees in the high 16 (65535ths).
    pub light: u32,
}

impl BuiltVertex {
    /// An edge that does not wear: far enough that no arris is drawn.
    pub const SMOOTH: f32 = 1.0e4;
    /// No occlusion, all the sky.
    pub const OPEN: u32 = u32::MAX;

    /// [`BuiltVertex::dressing`]'s bits for its part in the handover.
    pub(crate) const NEAR: u32 = 1 << 25;
    pub(crate) const STAND_IN: u32 = 1 << 26;

    /// Its light (each 0..1): the occlusion darkens its ambient light everywhere, the sky only
    /// where no irradiance probes speak for it ([`Renderer::add_probes`](crate::Renderer::add_probes)).
    pub fn with_light(self, occlusion: f32, sky: f32) -> BuiltVertex {
        let q = |v: f32| (v.clamp(0.0, 1.0) * 65535.0).round() as u32;
        BuiltVertex { light: q(occlusion) | q(sky) << 16, ..self }
    }

    /// Drawn near only: it dissolves into its stand-ins over the frame's
    /// [`Handover`](crate::Handover).
    pub fn near(self) -> BuiltVertex {
        BuiltVertex { dressing: self.dressing | BuiltVertex::NEAR, ..self }
    }

    /// A stand-in for what is drawn near: it takes over from that over the frame's
    /// [`Handover`](crate::Handover), and is drawn alone beyond it.
    pub fn stand_in(self) -> BuiltVertex {
        BuiltVertex { dressing: self.dressing | BuiltVertex::STAND_IN, ..self }
    }

    /// Of a lamp lit at every hour (a room's), as [`Instance::always_lit`](crate::Instance::always_lit).
    pub fn always_lit(self) -> BuiltVertex {
        BuiltVertex { dressing: self.dressing | 1 << 27, ..self }
    }
}

/// How a face of a [`Shading::Built`] mesh is dressed: what makes its [`BuiltVertex`]es.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Built {
    pub pattern: crate::Pattern,
    /// The pattern's module, metres.
    pub unit: f32,
    /// Perceptual roughness 0..1.
    pub roughness: f32,
    /// Glow, a multiple of the colour.
    pub emissive: f32,
    pub weathering: crate::WeatheringId,
    /// Boards (planks), culms and grain run along the face's level direction; else down the face.
    pub along_level: bool,
    /// Its variation ([`BuiltVertex::seed`]).
    pub seed: u32,
    /// The ground under it ([`BuiltVertex::ground`]), metres.
    pub ground: f32,
}

impl Built {
    /// A vertex of a face dressed so: at `position`, shaded with `normal`, `u` and `rise` along
    /// and up its face, the face `height` tall ([`BuiltVertex::height`]: the same for every vertex
    /// of it), `ends` its distances to the face's ends ([`BuiltVertex::ends`]).
    #[allow(clippy::too_many_arguments)]
    pub fn vertex(
        &self,
        position: [f32; 3],
        normal: [f32; 3],
        color: [f32; 3],
        u: f32,
        rise: f32,
        height: f32,
        ends: [f32; 2],
    ) -> BuiltVertex {
        let roughness = (self.roughness.clamp(0.0, 1.0) * 255.0).round() as u32;
        let dressing =
            self.pattern as u32 | roughness << 8 | self.weathering.index() << 16 | (self.along_level as u32) << 24;
        BuiltVertex {
            position,
            normal,
            color,
            u,
            rise,
            height,
            ends,
            unit: self.unit.max(0.02),
            emissive: self.emissive,
            ground: self.ground,
            dressing,
            seed: self.seed,
            light: BuiltVertex::OPEN,
        }
    }
}

/// A mesh uploaded with [`Renderer::upload_mesh`](crate::Renderer::upload_mesh).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MeshId(usize);

#[cfg(test)]
impl MeshId {
    /// Mesh `k` (tests of what holds mesh ids).
    pub(crate) fn of(k: usize) -> MeshId {
        MeshId(k)
    }
}

/// One placement of a mesh.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct MeshInstance {
    /// Mesh space → world, column-major. Rotation, translation and uniform scale.
    pub transform: [[f32; 4]; 4],
    /// rgb multiplies the vertex colour; a is gloss 0..1 (0 matte, roughness 1; 1 polished,
    /// roughness 0.25).
    pub color: [f32; 4],
}

impl MeshInstance {
    /// It with `share` (0..1) of it dissolved through an ordered dither: a mesh's instances leave
    /// those pixels out, an impostor's ([`Shading::Impostor`]) the complement of them, so a prop
    /// drawn both ways at once, its meshes at `share` and its impostor at `1 - share`, shows every
    /// pixel once. Kept in the transform's w row, which drawing never reads.
    pub fn dissolved(self, share: f32) -> MeshInstance {
        let mut out = self;
        out.transform[0][3] = share.clamp(0.0, 1.0);
        out
    }

    /// It the map's ground ([`Shading::Ground`]), standing where the samples handed to
    /// [`Renderer::upload_land`](crate::Renderer::upload_land) have it: it may be read from what was baked of
    /// them. Kept in the transform's w row, where debris keeps how hot it glows.
    pub fn of_land(self) -> MeshInstance {
        let mut out = self;
        out.transform[2][3] = -1.0;
        out
    }

    /// It giving way to the picture's subject: where it stands in the frame's
    /// [`Clearing`](crate::Clearing) (between the camera and what the picture is of) it dissolves,
    /// most of the way, so the subject is seen through it. For what is thin and stands in the way
    /// (a trunk, a pole, a prop); foliage clears the way to a near subject by itself
    /// ([`Camera`](crate::Camera)). Kept in the transform's w row, as [`MeshInstance::dissolved`].
    pub fn giving_way(self) -> MeshInstance {
        let mut out = self;
        out.transform[1][3] = 1.0;
        out
    }
}

/// A retained placement set. Released explicitly or when its mesh is removed (an LOD set's: the
/// last of its meshes); never reused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MeshInstancesId(usize);

/// Static placements are retained on the GPU; transient placements are supplied for one frame.
#[derive(Clone, Copy, Debug)]
pub enum MeshBatch<'a> {
    Retained(MeshInstancesId),
    Transient { mesh: MeshId, instances: &'a [MeshInstance] },
}

/// Which of a view's static meshes a draw takes (shadow_cache.rs): every one, the static layer
/// (retained sets that do not sway in this frame's wind), or the rest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Layer {
    All,
    Static,
    Moving,
}

/// The pipelines of one pass, by shading; `None` where a shading takes no part in that pass.
pub(crate) struct PassPipelines<'a> {
    /// Textured and layered meshes need group 1 for lighting or packed vertex decode.
    pub(crate) scan_group: bool,
    /// The ground binds what was baked of the map's as group 1 (ground_cache.rs), at `High`.
    pub(crate) land_group: bool,
    pub(crate) rigid: Option<&'a crate::RenderPipeline>,
    pub(crate) merged_plain: Option<&'a crate::RenderPipeline>,
    /// Whether `merged_plain` reads the positions stream alone ([`VertexLayouts::merged_plain_positions`]).
    pub(crate) merged_positions: bool,
    pub(crate) merged_ground: Option<&'a crate::RenderPipeline>,
    pub(crate) merged_stone: Option<&'a crate::RenderPipeline>,
    pub(crate) plain: Option<&'a crate::RenderPipeline>,
    pub(crate) ground: Option<&'a crate::RenderPipeline>,
    pub(crate) bark: Option<&'a crate::RenderPipeline>,
    pub(crate) stone: Option<&'a crate::RenderPipeline>,
    pub(crate) foliage: Option<&'a crate::RenderPipeline>,
    pub(crate) textured: Option<&'a crate::RenderPipeline>,
    pub(crate) layered: Option<&'a crate::RenderPipeline>,
    pub(crate) water: Option<&'a crate::RenderPipeline>,
    pub(crate) fall: Option<&'a crate::RenderPipeline>,
    pub(crate) built: Option<&'a crate::RenderPipeline>,
    pub(crate) impostor: Option<&'a crate::RenderPipeline>,
    /// What it draws solid draws with instead (*Solid draws*), where it has any.
    pub(crate) solid: Option<&'a crate::pipelines::SolidPipelines>,
}

impl<'a> PassPipelines<'a> {
    /// No shading drawn.
    pub(crate) const NONE: PassPipelines<'static> = PassPipelines {
        scan_group: false,
        land_group: false,
        rigid: None,
        merged_plain: None,
        merged_positions: false,
        merged_ground: None,
        merged_stone: None,
        plain: None,
        ground: None,
        bark: None,
        stone: None,
        foliage: None,
        textured: None,
        layered: None,
        water: None,
        fall: None,
        built: None,
        impostor: None,
        solid: None,
    };

    /// What it draws a draw of `shading` with: `merged` into one mesh, or (`solid`) leaving out no
    /// fragment.
    pub(crate) fn of(&self, shading: Shading, merged: bool, solid: bool) -> Option<&'a crate::RenderPipeline> {
        if merged {
            return match shading {
                Shading::Plain => self.merged_plain,
                Shading::Ground => self.merged_ground,
                Shading::Stone => self.merged_stone,
                _ => None,
            };
        }
        if let (true, Some(pipelines)) = (solid, self.solid) {
            let own = match shading {
                Shading::Plain => &pipelines.plain,
                Shading::Bark => &pipelines.bark,
                Shading::Stone => &pipelines.stone,
                Shading::Textured => &pipelines.textured,
                Shading::Layered => &pipelines.layered,
                Shading::Built => &pipelines.built,
                _ => &None,
            };
            if own.is_some() {
                return own.as_ref();
            }
        }
        match shading {
            Shading::Plain => self.plain,
            Shading::Ground => self.ground,
            Shading::Bark => self.bark,
            Shading::Stone => self.stone,
            Shading::Foliage => self.foliage,
            Shading::Textured => self.textured,
            Shading::Layered => self.layered,
            Shading::Water => self.water,
            Shading::Fall => self.fall,
            Shading::Built => self.built,
            Shading::Impostor => self.impostor,
        }
    }
}

/// The uploaded meshes and retained placement resources. Transient inputs share one staging buffer.
pub(crate) struct StaticMeshes {
    pub(crate) revision: u64,
    /// Whether vertices are uploaded packed (*Vertex formats*), as the renderer was built.
    packed_vertices: bool,
    meshes: Vec<Option<(Mesh, Shading)>>,
    /// Per mesh, whether any of its vertices sway in the wind.
    sways: Vec<bool>,
    /// At `High`, what the ground is drawn with as group 1 this frame (ground_cache.rs).
    pub(crate) land_group: Option<wgpu::BindGroup>,
    /// Whether this frame's wind sways what can sway (`wind_offset`'s threshold).
    pub(crate) windy: bool,
    /// The views (one bit each, by index) drawing what sways as it stands this frame: there it is
    /// in the static layer (the far cascades, `prepare.rs`).
    pub(crate) rigid: u32,
    /// Where this frame leaves something out of what fades (`prepare.rs`).
    pub(crate) leaving: Leaving,
    /// Per built mesh with a part in the handover, whether any of it is drawn near only and
    /// whether any is a stand-in.
    handed: std::collections::HashMap<usize, [bool; 2]>,
    bounds: Vec<Sphere>,
    merge_sources: Vec<Option<Arc<MergeSource>>>,
    /// Per mesh, what it is made again from on a new device (`keep.rs`); none for a textured mesh
    /// (its maps are not kept) and once removed.
    sources: Vec<Option<MeshSource>>,
    retained: Vec<Option<Retained>>,
    instances: InstanceBuffer<MeshInstance>,
    /// Transient batches culled for every view at once and grouped by visibility.
    view_cull: ViewCull,
    buckets: Buckets,
    /// Per-batch dispatch for all views, including the camera's depth prepass.
    plans: Vec<culling::Plan>,
    singles: culling::Singles,
    /// The batches' draw descriptors before sorting, and scratch for the next frame.
    batch_draws: Vec<BatchDraw>,
    order_scratch: Vec<BatchDraw>,
    /// The batches in the caller's order within a shading, and for the depth-only views by mesh.
    order: Vec<BatchDraw>,
    by_mesh: Vec<BatchDraw>,
    /// The eye LOD sets pick from on the CPU and for the depth views on the GPU (lods.rs): where
    /// the camera's eye was when it last moved `LOD_STEP` away from it, and how many times it has
    /// moved. Part of a cached shadow tile's key.
    depth_eye: [f32; 3],
    lod_anchor: Option<[f32; 3]>,
    lod_moves: u64,
    runs: Vec<Range<u32>>,
    packed: Vec<MeshInstance>,
    /// Per view, then the prepass's (the camera's, without occlusion culling).
    draws: Vec<Vec<Draw>>,
    multi: Option<chunks::MultiDraw>,
    main_bundle: Option<MeshBundle>,
    /// The camera's depth-first draws (`Pass::DepthFirst`), recorded as `main_bundle` is.
    first_bundle: Option<MeshBundle>,
    /// GPU-driven culling, at `High` (cull.rs).
    pub(crate) culling: Option<Culling>,
    /// Per impostor, textured or layered mesh, what its pipelines bind as group 1: an impostor's
    /// atlas, a scan's surface maps (with their views, for [`StaticMeshes::walk`]).
    groups: std::collections::HashMap<usize, Arc<MeshGroup>>,
    /// Surface maps textured meshes are made with ([`SurfaceMapsId`]).
    maps: Vec<Option<SurfaceMaps>>,
}

/// Surface maps on the GPU ([`Renderer::upload_surface_maps`](crate::Renderer::upload_surface_maps)),
/// which textured and layered static meshes ([`Shading::Textured`], [`Shading::Layered`])
/// sample. Its id stays valid until
/// [`Renderer::remove_surface_maps`](crate::Renderer::remove_surface_maps); meshes made with it
/// keep its maps until they are removed themselves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SurfaceMapsId(usize);

/// Surface maps retained until meshes using them are removed. The group is per mesh (in the
/// textured or the layered layout): it also binds that mesh's position/UV decode uniform.
pub(crate) struct SurfaceMaps {
    pub(crate) sampler: wgpu::Sampler,
    pub(crate) views: Vec<wgpu::TextureView>,
}

struct MeshGroup {
    group: wgpu::BindGroup,
    /// The surface maps it samples, shared with their [`SurfaceMaps`] and the other meshes made
    /// with them.
    views: Vec<wgpu::TextureView>,
    decode: Option<wgpu::Buffer>,
    /// An impostor's atlas: its own, counted by the impostors (`impostor.rs`).
    atlas: Vec<wgpu::Texture>,
}

/// Retained GPU commands survive camera/uniform changes, but never changed buffers, draw
/// ranges, pipelines or attachments. Native WebGPU can replay them without draw validation.
struct MeshBundle {
    /// What it records, as a fingerprint (draw.rs `bundle_key`): every draw's pipeline, buffers,
    /// ranges and group, the scene's group, the attachments' format and samples, the sky.
    key: u64,
    sky: Option<crate::RenderPipeline>,
    /// Baked only once the exact same command list appears two frames in a row (2-frame
    /// hysteresis), so moving cameras whose merged CPU ranges change every frame never create and
    /// destroy throwaway `GPURenderBundle`s.
    bundle: Option<wgpu::RenderBundle>,
}

/// How far wind may move a vertex beyond its mesh's bounds, metres: what culling adds to every
/// instance's sphere.
pub const SWAY_MARGIN: f32 = 0.6;

#[derive(Clone, Copy, PartialEq, Eq)]
struct BatchDraw {
    shading: Shading,
    batch: usize,
    mesh: usize,
    merged: bool,
    retained: bool,
    lod_draw: usize,
}

#[derive(Clone, Copy)]
enum Source {
    Transient,
    /// Single retained placement, indexed in the shared buffer by the draw's range.
    Single(usize),
    Retained(usize, bool),
    /// Culled on the GPU: the retained set, its index among the frame's culled sets, the slot,
    /// and which of its draws (an LOD set's level and mesh, lods.rs; 0 for any other set).
    Culled { retained: usize, set: usize, slot: u32, draw: usize },
    /// A level of an LOD set as the CPU picked it (lods.rs `Sub`): the retained set, the level,
    /// and whether the ranges are of its compacted copy.
    Lod { retained: usize, level: usize, packed: bool },
}
struct Draw {
    mesh: usize,
    source: Source,
    range: Range<u32>,
    /// It leaves out no fragment in the camera's view (*Solid draws*).
    solid: bool,
}
#[derive(Clone)]
struct MergeSource {
    vertices: Vec<MeshVertex>,
    indices: Vec<u32>,
    plain: bool,
    /// Merged into the packed layouts (*Vertex formats*).
    packed: bool,
}
/// What a mesh is made again from on a new device (`keep.rs`).
pub(crate) enum MeshSource {
    /// Its vertices as they went to the GPU (packed or not, *Vertex formats*) and its indices.
    Bytes { label: &'static str, vertices: Vec<u8>, indices: Vec<u32> },
    /// Its vertices are its merge source's (a small rigid mesh keeps them to merge its sets):
    /// packed again as they were.
    Merged,
    /// An impostor of these parts, baked again (`impostor.rs`).
    Impostor(Vec<MeshId>),
}

impl MeshSource {
    /// The bytes it holds on the CPU (a merge source's are the merging's).
    pub(crate) fn bytes(&self) -> u64 {
        match self {
            MeshSource::Bytes { vertices, indices, .. } => (vertices.len() + indices.len() * 4) as u64,
            MeshSource::Merged => 0,
            MeshSource::Impostor(parts) => (parts.len() * size_of::<MeshId>()) as u64,
        }
    }
}

struct Merged {
    mesh: Mesh,
    indices_per_instance: u32,
    streams: Option<[u64; 4]>,
}
struct Retained {
    /// Its mesh (an LOD set's first, which its bounds are not limited to: its levels' are
    /// `lods`').
    mesh: MeshId,
    /// Drawn at levels of detail (lods.rs): their meshes and distances, and what picking them
    /// keeps.
    lods: Option<Box<lods::LodSet>>,
    source: Option<Arc<MergeSource>>,
    /// Its instances as culling keeps them, in Morton order (visibility.rs); the GPU's copy and a
    /// merged set are in that order too.
    set: InstanceSet,
    /// GPU culling is available, even if this set currently needs no storage buffer.
    storage: bool,
    buffer: Option<InstanceBuffer<MeshInstance>>,
    clusters: Option<cull::Clusters>,
    merged: Option<Merged>,
    /// Allocated on the first view that needs compaction.
    packed: Option<InstanceBuffer<MeshInstance>>,
    scratch: Vec<MeshInstance>,
    keys: Vec<MeshView>,
    views: Vec<ViewPlan>,
}
const MAX_MERGED_BYTES: usize = 64 * 1024 * 1024;
/// The most bytes of a merged set made on the CPU at once ([`write_merged`]).
const MERGE_CHUNK_BYTES: usize = 1024 * 1024;

/// Append to `out` the `instances` of one mesh (bounding sphere `bounds`: centre in mesh space,
/// radius) that a view can see: `visible` is given each one's world centre and radius (scaled by
/// the instance, plus [`SWAY_MARGIN`]). What the renderer does per view and batch when it packs
/// static meshes.
pub fn cull_instances(
    instances: &[MeshInstance],
    bounds: ([f32; 3], f32),
    visible: impl Fn([f32; 3], f32) -> bool,
    out: &mut Vec<MeshInstance>,
) {
    // Every instance is written to the next free slot and kept by moving past it only when it is
    // visible: no branch on visibility, which is unpredictable over a scattered scene.
    out.reserve(instances.len());
    let start = out.len();
    let spare = &mut out.spare_capacity_mut()[..instances.len()];
    let mut kept = 0;
    for instance in instances {
        let (world, radius) = instance_sphere(instance, bounds);
        let keep = visible(world, radius);
        spare[kept].write(*instance);
        kept += keep as usize;
    }
    // SAFETY: the first `kept` slots past `start` were written above (`kept` ≤ `instances.len()`,
    // the capacity reserved).
    unsafe { out.set_len(start + kept) };
}

/// Vectorized single-frustum [`cull_instances`]: tests 4 instances per SIMD packet via
/// [`crate::Frustum::intersects_spheres4`], bulk-copies all 4 (320 B) when every lane passes,
/// skips writes completely when all 4 fail, and avoids the local-centre matrix multiply when the
/// mesh is centred at the origin.
pub(crate) fn cull_instances_frustum(
    instances: &[MeshInstance],
    bounds: ([f32; 3], f32),
    frustum: &crate::Frustum,
    out: &mut Vec<MeshInstance>,
) {
    let (centre, radius) = bounds;
    let centered = centre == [0.0; 3];
    out.reserve(instances.len());
    let start = out.len();
    let spare = &mut out.spare_capacity_mut()[..instances.len()];
    let mut kept = 0usize;
    let (chunks, tail) = instances.as_chunks::<4>();
    for chunk in chunks {
        let spheres: [[f32; 4]; 4] = std::array::from_fn(|k| {
            if !centered {
                let ([x, y, z], r) = instance_sphere(&chunk[k], bounds);
                return [x, y, z, r];
            }
            let t = &chunk[k].transform;
            let scale = (t[0][0] * t[0][0] + t[0][1] * t[0][1] + t[0][2] * t[0][2]).sqrt();
            [t[3][0], t[3][1], t[3][2], radius * scale + SWAY_MARGIN]
        });
        let mask = frustum.intersects_spheres4(&spheres);
        if mask == 0xF {
            // SAFETY: `kept + 4 <= instances.len()` because at most 4 items are kept per 4-chunk.
            unsafe {
                std::ptr::copy_nonoverlapping(chunk.as_ptr(), spare.as_mut_ptr().add(kept) as *mut MeshInstance, 4);
            }
            kept += 4;
        } else if mask != 0 {
            for k in 0..4 {
                spare[kept].write(chunk[k]);
                kept += ((mask >> k) & 1) as usize;
            }
        }
    }
    for instance in tail {
        let (world, r) = instance_sphere(instance, bounds);
        let keep = frustum.intersects_sphere(world, r);
        spare[kept].write(*instance);
        kept += keep as usize;
    }
    // SAFETY: the first `kept` slots past `start` were written above (`kept` <= `instances.len()`).
    unsafe { out.set_len(start + kept) };
}

/// A sphere round every vertex: the bounds' centre, and the farthest vertex from it.
fn bounding_sphere(positions: impl Iterator<Item = [f32; 3]> + Clone) -> ([f32; 3], f32) {
    let mut lo = [f32::MAX; 3];
    let mut hi = [f32::MIN; 3];
    let mut any = false;
    for p in positions.clone() {
        any = true;
        for a in 0..3 {
            lo[a] = lo[a].min(p[a]);
            hi[a] = hi[a].max(p[a]);
        }
    }
    if !any {
        return ([0.0; 3], 0.0);
    }
    let centre = [0, 1, 2].map(|a| (lo[a] + hi[a]) * 0.5);
    let radius =
        positions.map(|p| (0..3).map(|a| (p[a] - centre[a]).powi(2)).sum::<f32>()).fold(0.0f32, f32::max).sqrt();
    (centre, radius)
}

#[cfg(test)]
pub(crate) mod tests;

#[cfg(test)]
mod bench;
