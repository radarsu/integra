//! **VFX**: effects drawn from textures, the way a game's skills, projectiles and bosses are drawn
//! in shipped games: flipbooks baked from fluid simulations, ribbons trailing what moves, and
//! shapes (shells, rings, cones, domes, spirals, crescents) with scrolling, eroding noise on them.
//! What the elements look like on the ground (`effects.rs`) and the procedural sprites
//! (`particles.rs`) stay as they are; these are drawn with them, in one order (`soft_order.rs`).
//!
//! - **A library** ([`VfxLibrary`], [`Renderer::upload_vfx`](crate::Renderer::upload_vfx)): square
//!   RGBA8 layers of one size in a texture array (linear data, mipmapped at upload, cut down to
//!   [`Settings::texture_size`](crate::Settings::texture_size)), all of them or only those written
//!   in so far ([`VfxLayers::Resident`]: each in a slot of an array that grows as they come and
//!   shrinks as they are let go, `vfx_slots.rs`; the books and materials are drawn through the
//!   slots their layers are in, a layer not in drawing clear), the flipbooks laid out in them
//!   ([`VfxBook`]), and colour ramps ([`RAMP_WIDTH`] HDR colours each) that turn a texture's
//!   greyscale into light. A flipbook is two layers: A holds the frames lit from the right, from
//!   above and from the left, and their opacity; B holds them lit from below, the light the hot gas
//!   gives off (a scalar, turned into colour by a ramp) and motion vectors. So one bake is fire,
//!   chakra or poison by its ramp, and smoke is lit from any side by the scene's sun, sky and
//!   lamps ("six-way" lighting: front and back are worked out from the opacity).
//! - **Sprites** ([`VfxSprite`]): one flipbook frame each, facing the eye or lying in a plane, its
//!   frames blended along their motion vectors (no stepping, no ghosting), eroded as it dies,
//!   soft where it meets the scene. Held to the frame's fill budget with the other soft sprites
//!   (`fill.rs`).
//! - **Ribbons** ([`VfxRibbon`]): strips through a list of points (a projectile's wake, a blade's
//!   cut, a dragon's body), each point its width and colour, facing the eye or lying in a plane.
//! - **Meshes** ([`VfxMesh`]): parametric shapes ([`VfxShape`]) built in the vertex shader from
//!   a grid, placed by a transform: a fireball's shell, a shockwave's ring, a beam's cone, a
//!   barrier's dome, a twister's spiral, a slash's crescent.
//! - **Materials** ([`VfxMaterial`]): what a ribbon or a mesh shows, a frame's list of at most
//!   [`MAX_MATERIALS`]: a texture channel scrolling over it, a second one distorting and eroding
//!   it, a ramp, how much it hides, its edges, its rim, and how much of it is a body lit by the
//!   scene (a rock shell, an ice spike, a sheet of water) rather than a glow
//!   ([`VfxMaterial::lit`]: the sprites' light, by its normal and its channel's relief).
//! - **Distortions** (`High`, [`Settings::distortion`](crate::Settings::distortion):
//!   `distortion.rs`): a sprite ([`VfxSprite::distorting`]), ribbon or mesh (of a
//!   [`VfxMaterial::distorting`] material) whose height bends the light of what is behind it by
//!   its slopes: heat over fire, a shockwave's front, a warp of chakra, a portal's ripples. They
//!   are left out of the soft sprites' order and drawn after all of it, over a copy of the scene;
//!   without the setting (and at `Fallback`) they are not drawn at all.
//!
//! - **Emitters** ([`VfxEmitter`]: `vfx_emit.rs`): streams of flipbook sprites handed over as
//!   one record each, which the renderer works out into sprites itself: in a compute pass at
//!   `High` ([`Settings::vfx_compute`](crate::Settings::vfx_compute)), on the CPU otherwise.
//!
//! - **Fog** ([`FogBlob`], `High` with volumetric light: `air.rs`): bodies of smoke, dust or
//!   glowing mist an effect fills the air with (a boss's smoke screen, a dust storm, a fire wall's
//!   heat), put into the volumetric light's froxels, so they are lit by the sun through its
//!   shadows, by the sky and the lamps, glow, and hide what is behind them as the mist does.
//!
//! - **Volumes** ([`VfxVolume`], `High` with [`Settings::vfx_volumes`](crate::Settings::vfx_volumes):
//!   `volume.rs`): bodies of gas marched through for every pixel they cover (a burst's heart, a
//!   breath of fire, an orb, lit smoke), seen rightly from every side and from inside.
//!
//! The light any of them gives off through a ramp is held against a dark scene's grade (its lifted
//! exposure, its white balance, its greying: `vfx_shown` in vfx.wgsl), so fire by night keeps its
//! heart, its orange and its red.
//!
//! Every tier draws them the same way (render passes, a texture array, uniform buffers), but for
//! the distortions, the fog and the volumes. A frame hands them over in [`Frame::vfx`](crate::Frame::vfx); the
//! renderer keeps nothing of them.

use bytemuck::{Pod, Zeroable};
use integra_math::vec::{add, dot, scale, sub};

use crate::fill::{Fill, FillStats, Screen, Soft};
use crate::vfx_emit::{CHUNK, Chunk, GpuEmitters, MAX_EMITTED, VfxEmitter, VfxRow};
use crate::vfx_slots::{Moved, Slots};
use crate::{InstanceBuffer, gpu, uploads};

mod draw;
mod meshes;
mod ribbons;
mod sprites;
mod textures;
mod upload;
mod volumes;

use ribbons::ribbon_vertices;
use textures::{bind, half, halve, layer_texture, ramp_texture, write_ramps};
use upload::in_slots;

pub use meshes::{VfxMaterial, VfxMesh, VfxShape};
pub use ribbons::{RibbonPoint, VfxRibbon};
pub(crate) use ribbons::RibbonVertex;
pub use sprites::VfxSprite;
#[cfg(test)]
pub(crate) use textures::halve_for_tests;
pub use textures::ramp;
pub use volumes::{FogBlob, VfxVolume, VfxVolumeShape};

/// Colours in a ramp.
pub const RAMP_WIDTH: usize = 64;
/// The most flipbooks a library holds.
pub const MAX_BOOKS: usize = 32;
/// The most materials a frame's ribbons and meshes name.
pub const MAX_MATERIALS: usize = 64;
/// The mip levels a library's layers are given (the full size and four halvings): enough for an
/// effect seen far off, few enough that a flipbook's frames never bleed into each other (the last
/// level of an 8 x 8 book holds 16 texels a frame at 2048 a side, 8 at 1024, 4 at 512).
pub const VFX_MIPS: u32 = 5;
/// The most distorting sprites a frame draws (the nearest kept).
pub const MAX_DISTORTIONS: usize = 512;
/// The grid a [`VfxMesh`] is built from, columns (round it, along it) by rows (across it, up it).
pub const MESH_COLUMNS: u32 = 48;
pub const MESH_ROWS: u32 = 12;

/// The textures every VFX draws from, uploaded once ([`Renderer::upload_vfx`](crate::Renderer)).
#[derive(Clone, Copy, Debug)]
pub struct VfxLibrary<'a> {
    /// The side of every layer, texels (a power of two).
    pub size: u32,
    /// Its layers, linear data: RGBA8, or BC7 with their mip chains.
    pub layers: VfxLayers<'a>,
    /// The flipbooks laid out in them, at most [`MAX_BOOKS`]: a [`VfxSprite::book`] is an index here.
    pub books: &'a [VfxBook],
    /// Colour ramps, light (linear RGB, HDR) at even steps from 0 to 1 (alpha unused): a ramp
    /// index ([`VfxSprite::ramp`], [`VfxMaterial`]) is one of these.
    pub ramps: &'a [[[f32; 4]; RAMP_WIDTH]],
}

/// A library's layers, all `size` texels square: all of them in one of two forms, or none yet, each
/// written in while something may draw from it and let go when nothing may.
#[derive(Clone, Copy, Debug)]
pub enum VfxLayers<'a> {
    /// `size × size × 4` bytes each; mipmapped at upload.
    Rgba8(&'a [&'a [u8]]),
    /// Each layer's mip chain as BC7 blocks (16 bytes a 4×4 block, row by row), level 0 first, the
    /// levels as the renderer would make them from RGBA8 (each texel the rounded mean of the four
    /// under it): a quarter of the memory. Only for a renderer whose device decodes BC7
    /// ([`Renderer::compressed_formats`](crate::Renderer::compressed_formats)).
    Bc7(&'a [Vec<&'a [u8]>]),
    /// None of the library's `count` layers yet: each written in when it comes
    /// ([`Renderer::upload_vfx_layer`](crate::Renderer::upload_vfx_layer)), RGBA8 ones or BC7 ones
    /// whose chains have `bc7` levels, and let go when nothing may draw from it any more
    /// ([`Renderer::release_vfx_layer`](crate::Renderer::release_vfx_layer)). The renderer holds
    /// only the layers written in, in the slots of an array that grows as they come and shrinks as
    /// they go (`vfx_slots.rs`), so what it takes follows what the world may play, not the size of
    /// the library. A layer not in draws clear: play nothing that draws from it until it is in.
    Resident { count: u32, bc7: Option<u32> },
}

/// One layer of a library as it is written in
/// ([`Renderer::upload_vfx_layer`](crate::Renderer::upload_vfx_layer)), in the form the library
/// was uploaded in.
#[derive(Clone, Copy, Debug)]
pub enum VfxLayer<'a> {
    Rgba8(&'a [u8]),
    Bc7(&'a [&'a [u8]]),
}

impl VfxLayers<'_> {
    pub fn len(&self) -> usize {
        match self {
            VfxLayers::Rgba8(l) => l.len(),
            VfxLayers::Bc7(l) => l.len(),
            VfxLayers::Resident { count, .. } => *count as usize,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// A flipbook in a library's layers: frames of `cols × rows` cells, row by row from the top left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VfxBook {
    /// Its A layer; its B layer is the next.
    pub layer: u32,
    pub cols: u32,
    pub rows: u32,
    pub frames: u32,
    /// The motion vectors' scale: a stored 0 or 1 is this much of a cell's width.
    pub motion_scale: f32,
    /// Where in a frame its source lies (0..1 across, 0..1 down): what [`VfxSprite::position`] places.
    pub pivot: [f32; 2],
    /// Whether frame 0 follows the last.
    pub looped: bool,
    /// Whether it is water (a liquid book: A holds its normal's x and y, its thickness and opacity; B its
    /// foam and motion), shaded by its normal (the sky and the sun reflected, a fresnel, a body tinted by
    /// its thickness, foam lit over it) rather than by six-way lightmaps.
    pub liquid: bool,
    /// Whether its frames read one way alone (a wave breaking to the right): its sprites are drawn as
    /// they are, where any other book's are mirrored and leaned at random so that no two are alike.
    pub one_way: bool,
}

/// A frame's VFX ([`Vfx::NONE`] for none).
#[derive(Clone, Copy, Debug)]
pub struct Vfx<'a> {
    pub sprites: &'a [VfxSprite],
    pub ribbons: &'a [VfxRibbon<'a>],
    pub meshes: &'a [VfxMesh],
    /// What the ribbons and meshes name, at most [`MAX_MATERIALS`] (more are left out).
    pub materials: &'a [VfxMaterial],
    /// Fog in the air, at most [`MAX_FOG`](crate::MAX_FOG) of it in the volume a frame (the
    /// nearest kept).
    pub fog: &'a [FogBlob],
    /// Streams of flipbook sprites the renderer expands itself (`vfx_emit.rs`: on the GPU at
    /// `High`), and the rows of curves and paths they name.
    pub emitters: &'a [VfxEmitter],
    pub rows: &'a [VfxRow],
    /// Bodies of gas marched through per pixel ([`VfxVolume`]: `High`, with the volumes'
    /// setting; else left out).
    pub volumes: &'a [VfxVolume],
    /// Particles simulated on the GPU (`vfx_sim.rs`: `High`, with the compute tier's VFX; else
    /// left out, and whoever plays simulates on the CPU).
    pub sim: crate::vfx_sim::VfxSimFrame<'a>,
    /// Marks projected on the ground and what stands round it this frame (a scorch, cracks,
    /// frost, a wet patch, a splatter: [`Decal`](crate::Decal)), drawn with the decals placed
    /// ([`Renderer::add_decals`](crate::Renderer::add_decals)), these first where more are near
    /// than are drawn ([`MAX_DECALS_DRAWN`](crate::MAX_DECALS_DRAWN)). `High` only: elsewhere
    /// left out, and whoever plays draws what stands in for them.
    pub decals: &'a [crate::Decal],
    /// Objects broken into pieces of themselves, each piece flying, landing and fading as its
    /// launch says ([`Shattered`](crate::Shattered), shatter.rs): every tier, every pass.
    pub shattered: &'a [crate::Shattered],
    /// What blades leave in the air they cut (`trails.rs`), as [`Trails::build`](crate::Trails::build)
    /// gives it: every tier.
    pub trails: crate::TrailFrame<'a>,
}

impl Vfx<'_> {
    pub const NONE: Vfx<'static> =
        Vfx {
            sprites: &[],
            ribbons: &[],
            meshes: &[],
            materials: &[],
            fog: &[],
            emitters: &[],
            rows: &[],
            volumes: &[],
            sim: crate::vfx_sim::VfxSimFrame::NONE,
            decals: &[],
            shattered: &[],
            trails: crate::TrailFrame::NONE,
        };

    /// Nothing to draw.
    pub fn is_empty(&self) -> bool {
        self.sprites.is_empty()
            && self.ribbons.is_empty()
            && self.meshes.is_empty()
            && self.fog.is_empty()
            && self.emitters.is_empty()
            && self.volumes.is_empty()
            && self.sim.layers.is_empty()
            && self.decals.is_empty()
            && self.shattered.is_empty()
            && self.trails.is_empty()
    }
}

impl Default for Vfx<'_> {
    fn default() -> Self {
        Vfx::NONE
    }
}

/// Rows a book takes in [`Tables::books`].
const BOOK_ROWS: usize = 3;
/// What a layer not in the array is in the tables: the shaders draw it clear.
const NO_SLOT: f32 = -1.0;

/// The uniform block the VFX shader reads: the library's books and the frame's materials, naming
/// the slots of the array their layers are in rather than the layers ([`NO_SLOT`] for one not in).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Tables {
    /// Per book: (cols, rows, frames, motion scale), (pivot x, pivot y, A's slot, flags: 1 looped,
    /// 2 liquid, 4 one way), (B's slot, unused).
    books: [[f32; 4]; MAX_BOOKS * BOOK_ROWS],
    /// The frame's materials, `main.x` and `tiling.z` slots.
    materials: [VfxMaterial; MAX_MATERIALS],
}

/// The sprite instance layout the shader reads.
pub(crate) const SPRITE_ATTRIBUTES: [wgpu::VertexAttribute; 6] = wgpu::vertex_attr_array![
    0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Uint32, 4 => Float32x4, 5 => Float32x3
];
/// The ribbon vertex layout the shader reads.
pub(crate) const RIBBON_ATTRIBUTES: [wgpu::VertexAttribute; 5] = wgpu::vertex_attr_array![
    0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4, 4 => Uint32
];
/// The mesh instance layout the shader reads.
pub(crate) const MESH_ATTRIBUTES: [wgpu::VertexAttribute; 8] = wgpu::vertex_attr_array![
    0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4,
    7 => Uint32x2
];

pub(crate) const SPRITE_BUFFERS: [Option<wgpu::VertexBufferLayout<'static>>; 1] =
    [Some(gpu::rows(size_of::<VfxSprite>(), wgpu::VertexStepMode::Instance, &SPRITE_ATTRIBUTES))];
pub(crate) const RIBBON_BUFFERS: [Option<wgpu::VertexBufferLayout<'static>>; 1] =
    [Some(gpu::rows(size_of::<RibbonVertex>(), wgpu::VertexStepMode::Vertex, &RIBBON_ATTRIBUTES))];
pub(crate) const MESH_BUFFERS: [Option<wgpu::VertexBufferLayout<'static>>; 1] =
    [Some(gpu::rows(size_of::<VfxMesh>(), wgpu::VertexStepMode::Instance, &MESH_ATTRIBUTES))];

/// The VFX shader's group 1: the library's layers, their sampler, the ramps, the tables.
pub(crate) fn layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    let float = wgpu::TextureSampleType::Float { filterable: true };
    let texture = |binding, view_dimension| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture { sample_type: float, view_dimension, multisampled: false },
        count: None,
    };
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("vfx"),
        entries: &[
            texture(0, wgpu::TextureViewDimension::D2Array),
            crate::pipelines::sampler_entry(1, wgpu::SamplerBindingType::Filtering),
            texture(2, wgpu::TextureViewDimension::D2),
            crate::pipelines::uniform_entry(3, false),
        ],
    })
}

/// How a library's layers are held on the GPU: the side they are given at, the levels dropped
/// above those kept (a weak device keeps the smaller ones), the levels kept, and whether as BC7.
#[derive(Clone, Copy, Debug, Default)]
struct Held {
    size: u32,
    skip: u32,
    mips: u32,
    bc7: bool,
}

impl Held {
    /// RGBA8 layers given `size` texels a side: cut down to `most` texels a side and mipmapped
    /// here as each is written ([`VfxBuffers::write_rgba8`]).
    fn rgba8(size: u32, most: u32) -> Held {
        // Levels above `most` are dropped: a weak device keeps the smaller ones.
        let mut skip = 0;
        while (size >> skip) > most.max(1) && (size >> skip) > 64 {
            skip += 1;
        }
        let top = size >> skip;
        Held { size, skip, mips: VFX_MIPS.min(top.trailing_zeros() + 1), bc7: false }
    }

    /// BC7 layers given `size` texels a side, each a chain of `levels`: the levels above `most`
    /// texels a side dropped (at least one kept), the rest written as they are
    /// ([`VfxBuffers::write_bc7`]).
    fn bc7(size: u32, levels: u32, most: u32) -> Held {
        let levels = levels.clamp(1, VFX_MIPS);
        let mut skip = 0;
        while skip + 1 < levels && (size >> skip) > most.max(1) && (size >> skip) > 64 {
            skip += 1;
        }
        Held { size, skip, mips: levels - skip, bc7: true }
    }

    /// An array of `slots` such layers.
    fn texture(&self, device: &wgpu::Device, slots: u32) -> wgpu::Texture {
        let format = if self.bc7 { wgpu::TextureFormat::Bc7RgbaUnorm } else { wgpu::TextureFormat::Rgba8Unorm };
        layer_texture(device, self.size >> self.skip, slots, self.mips, format)
    }
}

/// What a library is uploaded again from on a new device (`keep.rs`): all but its layers.
pub(crate) struct KeptLibrary {
    size: u32,
    count: u32,
    /// Its layers' levels where they are held as BC7.
    bc7: Option<u32>,
    books: Vec<VfxBook>,
    ramps: Vec<[[f32; 4]; RAMP_WIDTH]>,
}

/// The library on the GPU and this frame's VFX, sorted back to front.
pub(crate) struct VfxBuffers {
    layout: wgpu::BindGroupLayout,
    layers: wgpu::Texture,
    ramps: wgpu::Texture,
    sampler: wgpu::Sampler,
    tables_buffer: wgpu::Buffer,
    tables: Box<Tables>,
    pub(crate) group: wgpu::BindGroup,
    /// Books uploaded (so sprites naming another are left out).
    books: u32,
    /// The library as last uploaded, but for its layers: uploaded again on a new device, its
    /// layers none of them in (`keep.rs`).
    kept: Option<KeptLibrary>,
    /// How the layers are held: what writing one in later needs.
    held: Held,
    /// Which slot of `layers` each of the library's layers is in (`vfx_slots.rs`).
    slots: Slots,
    /// Per book uploaded, its A layer (B is the next): what its slots in the tables are found from.
    book_layers: Vec<u32>,
    /// The frame's materials as handed over, naming layers (`tables` names their slots).
    materials: Box<[VfxMaterial; MAX_MATERIALS]>,
    /// Each kind's instances in drawn order: those drawn with the soft sprites (their depths
    /// along the view for the shared order), then the distortions.
    sprites: InstanceBuffer<VfxSprite>,
    sorted: Vec<VfxSprite>,
    sprite_depths: Vec<f32>,
    keys: Vec<(f32, u32)>,
    distort_keys: Vec<(f32, u32)>,
    scratch: Vec<(f32, u32)>,
    fill: Fill,
    ribbons: InstanceBuffer<RibbonVertex>,
    vertices: Vec<RibbonVertex>,
    /// Per ribbon drawn, in drawn order: its first vertex (and, last, the end of the last).
    ribbon_starts: Vec<u32>,
    ribbon_depths: Vec<f32>,
    meshes: InstanceBuffer<VfxMesh>,
    sorted_meshes: Vec<VfxMesh>,
    mesh_depths: Vec<f32>,
    /// The distortions of each kind (sprites, ribbons, meshes): how many, after the soft ones.
    distortions: [u32; 3],
    /// The frame's sprites with its emitters expanded on the CPU (`vfx_emit.rs`), when it has any.
    joined: Vec<VfxSprite>,
    /// The emitters expanded on the GPU (`High`, made with the first frame the GPU works them out),
    /// this frame's records (their `keep` the fill budget's), its chunks, and per slot written its
    /// emitter's depth along the view for the shared order.
    gpu: Option<GpuEmitters>,
    /// The simulated particles stepped and drawn on the GPU (`vfx_sim.rs`, made with the same
    /// frame), and the view the depth they meet was drawn from (the last frame's).
    sim: Option<crate::vfx_sim::GpuSim>,
    sim_view: Option<(wgpu::TextureView, [[f32; 4]; 4])>,
    emitted: Vec<VfxEmitter>,
    chunks: Vec<Chunk>,
    emitted_depths: Vec<f32>,
}

impl crate::Renderer {
    /// Replace the VFX library every [`VfxSprite`], ribbon and mesh draws from: its layers cut
    /// down to [`Settings::texture_size`](crate::Settings::texture_size) as it is now and
    /// mipmapped (all of them, or none yet: [`VfxLayers::Resident`]), its books and its ramps.
    /// Every layer written in or let go before is forgotten with the old library. A renderer
    /// taking over after the GPU is lost uploads it again itself, none of its layers in: each one
    /// wanted is written in again ([`Renderer::take_over`](crate::Renderer::take_over)).
    pub fn upload_vfx(&mut self, library: &VfxLibrary) {
        let most = self.settings.texture_size.min(self.settings.vfx_texture_size);
        self.vfx.upload(&self.device, &self.queue, library, most, self.caps.tier);
    }

    /// Write layer `layer` of the VFX library in, in the form the library was uploaded in (RGBA8,
    /// or BC7 chains), over what it held if it is in already: what draws from it shows from the
    /// next frame. A library uploaded [`VfxLayers::Resident`] holds only the layers written in, each
    /// in a slot of its own; when no slot is free its array grows (by half again, at most to the
    /// library's layers) and the slots it held are copied over on the GPU, so nothing written in is
    /// lost and nothing is kept on the CPU. A layer of a library uploaded whole, let go, is written
    /// in again the same way. Panics on a layer past the library's or in the other form.
    pub fn upload_vfx_layer(&mut self, layer: u32, data: VfxLayer) {
        self.vfx.write_layer(&self.device, &self.queue, layer, data);
    }

    /// Let go of layer `layer` of the VFX library (nothing if it is not in): from the next frame
    /// whatever draws from it draws clear, and its slot is the next layer's. When two thirds of a
    /// resident array stand empty it shrinks (to room for half again as many as it holds), the
    /// layers left copied over on the GPU. Play nothing that draws from a layer let go until it is
    /// written in again.
    pub fn release_vfx_layer(&mut self, layer: u32) {
        self.vfx.release_layer(&self.device, &self.queue, layer);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_with_only_a_simulation_or_a_broken_object_has_something_to_draw() {
        assert!(Vfx::NONE.is_empty());
        let layers = [crate::VfxSimLayer::new([0.0; 3], 0.0, 1.0)];
        let sim = crate::VfxSimFrame { layers: &layers, ..crate::VfxSimFrame::NONE };
        assert!(!Vfx { sim, ..Vfx::NONE }.is_empty(), "particles simulated on the GPU");
        let launch = crate::Launch::new([0.0; 3], [0.0; 3], 1.0, 1.0, 0.0);
        let shattered = [crate::Shattered { mesh: crate::ShatteredId(0), launch, age: 0.5 }];
        assert!(!Vfx { shattered: &shattered, ..Vfx::NONE }.is_empty(), "an object in pieces");
    }

    #[test]
    fn half_floats_round_trip_what_a_ramp_holds() {
        for (v, bits) in [(0.0, 0x0000), (1.0, 0x3c00), (-2.0, 0xc000), (0.5, 0x3800), (65504.0, 0x7bff)] {
            assert_eq!(half(v), bits, "{v}");
        }
        // 6.0 and a small value keep their precision.
        assert_eq!(half(6.0), 0x4600);
        assert!(half(1e-5) > 0);
    }

    #[test]
    fn a_ramp_runs_through_its_stops_and_holds_past_them() {
        let r = ramp(&[(0.2, [0.0; 3]), (0.6, [1.0, 0.5, 0.0]), (1.0, [4.0, 4.0, 4.0])]);
        assert_eq!(r[0][0], 0.0, "held before the first stop");
        let mid = ((0.4 * (RAMP_WIDTH - 1) as f32).round()) as usize;
        assert!((r[mid][0] - 0.5).abs() < 0.05, "half way to the second stop: {:?}", r[mid]);
        assert_eq!(r[RAMP_WIDTH - 1][..3], [4.0, 4.0, 4.0]);
    }

    #[test]
    fn halving_keeps_the_mean_of_four() {
        let level: Vec<u8> = [[0, 0, 0, 0], [200, 100, 40, 255], [200, 100, 40, 255], [0, 0, 0, 0]].concat();
        assert_eq!(halve(&level, 2), vec![100, 50, 20, 128]);
    }

    #[test]
    fn a_ribbon_is_two_triangles_a_segment_each_vertex_knowing_its_side_and_the_line() {
        let points: Vec<RibbonPoint> = (0..4)
            .map(|i| RibbonPoint { position: [i as f32, 0.0, 0.0], width: 0.5, color: [1.0; 4], u: i as f32 })
            .collect();
        let mut out = Vec::new();
        ribbon_vertices(&VfxRibbon { points: &points, material: 2, normal: [0.0; 3] }, &mut out);
        assert_eq!(out.len(), 3 * 6);
        assert!(out.iter().all(|v| v.material == 2 && v.tangent[0] > 0.0 && v.side.abs() == 1.0));
    }

    #[test]
    fn sprites_kept_at_a_share_stand_in_for_those_dropped() {
        let s = VfxSprite::new(0, [0.0; 3], 1.0).with_alpha(0.3).with_glow(0, 2.0).with_seed(0.5);
        let kept = s.standing_in(0.5, 1.0);
        assert!(kept.alpha > 0.3 && kept.emissive > 2.0, "{kept:?}");
    }
}
