//! The map's ground shaded once and read many times ([`Settings::ground_cache`], `High`).
//!
//! The ground is the dearest surface of a frame: up to three layers of rock, soil and turf, each
//! seen along up to three axes, each some ten octaves of noise, at every pixel of every frame,
//! though none of it changes. Its caller hands over the ground's samples ([`Renderer::upload_land`]:
//! the grid its chunks are meshed from), and a compute pass (land_bake.wgsl `cs_land`) works out
//! what the ground's shader would (the same `ground_material`) at the texels of a stack of square
//! windows round the camera's eye, each of twice the last's texel ([`LEVELS`]). A pixel of the map's
//! ground ([`MeshInstance::of_land`](crate::MeshInstance::of_land)) then reads the two levels about
//! its own size (land.wgsl `fs_land`), so nothing is tiled and nothing repeats. What depends on the
//! moment (decals, wetness, snow, light) is worked out over it as ever.
//!
//! **Near the eye it is worked out as before**: where a pixel is finer than the finest texel, on
//! faces too steep to be seen from above, and wherever the windows are not baked yet. So the ground
//! at your feet keeps its grain, and a cut never shows an empty cache.
//!
//! **A window moves by its edge.** Its texels wrap round (a texel's place in its layer is its place
//! in the world, modulo the layer's side), so as the eye moves only the strips it uncovers are
//! baked, a few thousand texels a frame at a run. After a cut everything is, coarsest first, at most
//! [`BUDGET`] texels a frame.
//!
//! Stills ([`Renderer::render_image`]) read none of it: they must not depend on earlier frames.
//! Insets read it and never move it.

use bytemuck::{Pod, Zeroable};

use crate::gpu::UniformBuffer;
use crate::{Renderer, Settings, Tier, packed, tier};

/// The finest level's texel, metres (`LAND_TEXEL` in land.wgsl).
const TEXEL: f32 = 0.01;
/// Levels in finer, larger layers, then in coarser, smaller ones (`LAND_NEAR`, `LAND_FAR`): seen from
/// standing height a pixel of ground is as large as the near levels' texels out to some thirty
/// metres, where windows of the far levels' side would not reach.
const NEAR: usize = 3;
const FAR: usize = 6;
const LEVELS: usize = NEAR + FAR;
/// A layer's side in texels.
const NEAR_SIDE: i32 = 2048;
const FAR_SIDE: i32 = 1024;
/// A window moves this many texels at a time.
const STEP: i32 = 32;
/// The most texels a frame bakes: about as many as half a 1080p frame has pixels.
const BUDGET: i64 = 1 << 20;
/// The most rectangles a frame bakes: a level's window is grown at most four ways.
const RECTS: usize = 4 * LEVELS;
/// Uniform offsets are aligned to this.
const STRIDE: u64 = 256;
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// The module `cs_land` is in (`tier.rs`).
pub(crate) const MODULE: &str = "land bake";

/// The map's ground as a grid of samples, `cell` metres apart from `origin` (world x, z), rows along
/// x: what its chunks are meshed from ([`Renderer::upload_land`]), each cell split from its first corner
/// to its opposite one.
#[derive(Clone, Debug)]
pub struct Land {
    pub origin: [f32; 2],
    pub cell: f32,
    pub across: u32,
    pub deep: u32,
    pub samples: Vec<LandSample>,
}

/// A map's ground on the renderer ([`Renderer::upload_land`]), valid until [`Renderer::remove_land`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LandId(usize);

/// One sample of the ground, packed as its vertices are.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct LandSample {
    height: f32,
    normal: [i16; 2],
    color: [u8; 4],
    /// Three of 10 bits, -2 to 2.
    params: u32,
}

impl LandSample {
    /// As a [`MeshVertex`](crate::MeshVertex) of [`Shading::Ground`](crate::Shading::Ground) has it: its
    /// height, normal, linear colour and `params` (rock or paving, soil or packed earth, grass).
    pub fn new(height: f32, normal: [f32; 3], color: [f32; 3], params: [f32; 3]) -> LandSample {
        let code = |v: f32| ((v.clamp(-2.0, 2.0) + 2.0) * 255.75).round() as u32;
        LandSample {
            height,
            normal: packed::octahedral(normal),
            color: packed::srgb8(color),
            params: code(params[0]) | code(params[1]) << 10 | code(params[2]) << 20,
        }
    }
}

/// Texels `x0..x1`, `z0..z1` of a level, counted from the world's origin.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Rect {
    x0: i32,
    z0: i32,
    x1: i32,
    z1: i32,
}

impl Rect {
    fn width(&self) -> i32 {
        self.x1 - self.x0
    }

    fn depth(&self) -> i32 {
        self.z1 - self.z0
    }

    fn empty(&self) -> bool {
        self.width() <= 0 || self.depth() <= 0
    }

    fn meet(&self, o: &Rect) -> Rect {
        Rect { x0: self.x0.max(o.x0), z0: self.z0.max(o.z0), x1: self.x1.min(o.x1), z1: self.z1.min(o.z1) }
    }
}

/// The window of `side` texels about texel `at`, moved a [`STEP`] at a time.
fn window(at: [f32; 2], side: i32) -> Rect {
    let [x, z] = at.map(|v| (v / STEP as f32).round() as i32 * STEP - side / 2);
    Rect { x0: x, z0: z, x1: x + side, z1: z + side }
}

/// Bring `baked`, what a level holds, towards `window`: the rectangles to bake now, at most `budget`
/// texels of them (less what they take). It stays one rectangle, grown a strip at a time.
fn advance(baked: &mut Rect, window: Rect, budget: &mut i64, out: &mut Vec<Rect>) {
    *baked = baked.meet(&window);
    if baked.empty() {
        let middle = (window.x0 + window.x1) / 2;
        *baked = Rect { x0: middle, x1: middle, ..window };
    }
    let mut strip = |missing: i32, across: i32, grown: &mut dyn FnMut(i32) -> Rect| {
        if missing <= 0 || across <= 0 {
            return;
        }
        let lines = i64::from(missing).min(*budget / i64::from(across)) as i32;
        if lines > 0 {
            *budget -= i64::from(lines) * i64::from(across);
            out.push(grown(lines));
        }
    };
    let b = baked;
    strip(b.z0 - window.z0, b.width(), &mut |n| {
        b.z0 -= n;
        Rect { z1: b.z0 + n, ..*b }
    });
    strip(window.z1 - b.z1, b.width(), &mut |n| {
        b.z1 += n;
        Rect { z0: b.z1 - n, ..*b }
    });
    strip(b.x0 - window.x0, b.depth(), &mut |n| {
        b.x0 -= n;
        Rect { x1: b.x0 + n, ..*b }
    });
    strip(window.x1 - b.x1, b.depth(), &mut |n| {
        b.x1 += n;
        Rect { x0: b.x1 - n, ..*b }
    });
}

fn side(level: usize) -> i32 {
    if level < NEAR { NEAR_SIDE } else { FAR_SIDE }
}

fn texel(level: usize) -> f32 {
    TEXEL * (1u32 << level) as f32
}

/// What `cs_land` bakes one rectangle by (`LandBake` in land_bake.wgsl).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Bake {
    origin: [f32; 2],
    per_cell: f32,
    texel: f32,
    samples: [u32; 2],
    first: [i32; 2],
    size: [u32; 2],
    layer: u32,
    mask: i32,
}

/// The layers of one side: what the ground is (base colour and sheen), and its form (normal,
/// roughness, cavities).
struct Layers {
    base: wgpu::Texture,
    form: wgpu::Texture,
}

impl Layers {
    fn new(device: &wgpu::Device, side: u32, layers: u32) -> Layers {
        let texture = |label| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: side, height: side, depth_or_array_layers: layers },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: FORMAT,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING,
                view_formats: &[],
            })
        };
        Layers { base: texture("land base"), form: texture("land form") }
    }

    fn views(&self) -> [wgpu::TextureView; 2] {
        [&self.base, &self.form].map(|t| {
            t.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2Array),
                ..Default::default()
            })
        })
    }
}

/// What baking takes: the ground's samples, the pipeline, and a group per side of layer.
struct Baker {
    samples: wgpu::Buffer,
    rects: UniformBuffer,
    lattice_layout: wgpu::BindGroupLayout,
    groups: [wgpu::BindGroup; 2],
    pipeline: wgpu::ComputePipeline,
}

pub(crate) struct GroundCache {
    lands: Vec<Option<Land>>,
    /// The one drawn, which is baked.
    drawn: Option<LandId>,
    layers: [Layers; 2],
    baker: Option<Baker>,
    sampler: wgpu::Sampler,
    layout: wgpu::BindGroupLayout,
    windows: UniformBuffer,
    /// What the ground's pipeline binds as group 1.
    pub(crate) group: wgpu::BindGroup,
    baked: [Rect; LEVELS],
    /// This frame's rectangles, each with its level.
    work: Vec<(usize, Rect)>,
}

/// The ground's group 1 (land.wgsl).
pub(crate) fn layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    let layers = |binding| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2Array,
            multisampled: false,
        },
        count: None,
    };
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("land"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                visibility: wgpu::ShaderStages::FRAGMENT,
                ..crate::pipelines::uniform_entry(0, false)
            },
            layers(1),
            layers(2),
            layers(3),
            layers(4),
            crate::pipelines::sampler_entry(5, wgpu::SamplerBindingType::Filtering),
        ],
    })
}

impl GroundCache {
    /// One that holds nothing: one-texel layers and empty windows, until there is land to bake.
    pub(crate) fn new(device: &wgpu::Device, layout: &wgpu::BindGroupLayout) -> GroundCache {
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("land"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let layers = [Layers::new(device, 1, 2), Layers::new(device, 1, 2)];
        let windows = UniformBuffer::new(device, "land", (LEVELS * 16) as u64);
        let group = group(device, layout, &windows, &layers, &sampler);
        GroundCache {
            lands: Vec::new(),
            drawn: None,
            layers,
            baker: None,
            sampler,
            layout: layout.clone(),
            windows,
            group,
            baked: [Rect::default(); LEVELS],
            work: Vec::new(),
        }
    }

    fn land(&self) -> Option<&Land> {
        self.drawn.and_then(|LandId(id)| self.lands.get(id)?.as_ref())
    }

    /// Free what it baked, and what bakes it.
    fn let_go(&mut self, device: &wgpu::Device) {
        self.baked = [Rect::default(); LEVELS];
        if let Some(baker) = self.baker.take() {
            baker.samples.destroy();
            baker.rects.buffer.destroy();
            for layers in &self.layers {
                layers.base.destroy();
                layers.form.destroy();
            }
            self.layers = [Layers::new(device, 1, 2), Layers::new(device, 1, 2)];
            self.group = group(device, &self.layout, &self.windows, &self.layers, &self.sampler);
        }
    }

    fn start(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, cache: Option<&wgpu::PipelineCache>) {
        let Some(land) = self.land() else { return };
        let bytes: &[u8] = bytemuck::cast_slice(&land.samples);
        let samples = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("land samples"),
            size: bytes.len() as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        crate::uploads::write_buffer(queue, &samples, 0, bytes);
        self.layers =
            [Layers::new(device, NEAR_SIDE as u32, NEAR as u32), Layers::new(device, FAR_SIDE as u32, FAR as u32)];
        self.group = group(device, &self.layout, &self.windows, &self.layers, &self.sampler);
        let rects = UniformBuffer::new(device, "land bakes", STRIDE * RECTS as u64);
        let compute = |entry: wgpu::BindGroupLayoutEntry| wgpu::BindGroupLayoutEntry {
            visibility: wgpu::ShaderStages::COMPUTE,
            ..entry
        };
        let storage = |binding| {
            compute(wgpu::BindGroupLayoutEntry {
                binding,
                visibility: wgpu::ShaderStages::NONE,
                ty: wgpu::BindingType::StorageTexture {
                    access: wgpu::StorageTextureAccess::WriteOnly,
                    format: FORMAT,
                    view_dimension: wgpu::TextureViewDimension::D2Array,
                },
                count: None,
            })
        };
        let layout_of = |entries: &[wgpu::BindGroupLayoutEntry]| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("land bake"), entries })
        };
        let lattice_layout = layout_of(&[compute(crate::baked::layout_entries()[0])]);
        let bake_layout = layout_of(&[
            compute(wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::NONE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: wgpu::BufferSize::new(size_of::<Bake>() as u64),
                },
                count: None,
            }),
            compute(wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::NONE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }),
            storage(2),
            storage(3),
        ]);
        let groups = [0, 1].map(|k| {
            let [base, form] = self.layers[k].views();
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("land bake"),
                layout: &bake_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: &rects,
                            offset: 0,
                            size: wgpu::BufferSize::new(size_of::<Bake>() as u64),
                        }),
                    },
                    wgpu::BindGroupEntry { binding: 1, resource: samples.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&base) },
                    wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&form) },
                ],
            })
        });
        let module = tier::shader_module(device, Tier::High, MODULE, crate::Variant::FULL);
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("land bake"),
            bind_group_layouts: &[Some(&lattice_layout), Some(&bake_layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("land bake"),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some("cs_land"),
            compilation_options: Default::default(),
            cache,
        });
        self.baker = Some(Baker { samples, rects, lattice_layout, groups, pipeline });
    }

    /// Move the windows to `eye` (world x, z): what to bake this frame, and what may be read once it
    /// is. `None` for a picture that reads none of it (a still).
    fn plan(&mut self, queue: &wgpu::Queue, eye: Option<[f32; 2]>) {
        self.work.clear();
        let mut readable = [[1.0f32, 1.0, 0.0, 0.0]; LEVELS];
        let land = self.drawn.and_then(|LandId(id)| self.lands[id].as_ref());
        if let (Some(eye), Some(land), Some(baker)) = (eye, land, &mut self.baker) {
            let mut budget = BUDGET;
            let mut rects = Vec::new();
            for level in (0..LEVELS).rev() {
                let window = window(eye.map(|v| v / texel(level)), side(level));
                advance(&mut self.baked[level], window, &mut budget, &mut rects);
                self.work.extend(rects.drain(..).map(|r| (level, r)));
            }
            let mut bytes = vec![0u8; STRIDE as usize * RECTS];
            for (slot, &(level, r)) in bytes.chunks_mut(STRIDE as usize).zip(&self.work) {
                let bake = Bake {
                    origin: land.origin,
                    per_cell: 1.0 / land.cell,
                    texel: texel(level),
                    samples: [land.across, land.deep],
                    first: [r.x0, r.z0],
                    size: [r.width() as u32, r.depth() as u32],
                    layer: if level < NEAR { level } else { level - NEAR } as u32,
                    mask: side(level) - 1,
                };
                slot[..size_of::<Bake>()].copy_from_slice(bytemuck::bytes_of(&bake));
            }
            if !self.work.is_empty() {
                baker.rects.write(queue, 0, &bytes[..STRIDE as usize * self.work.len()]);
            }
            // Within the map, and a texel in from what is baked: filtering reads its neighbours.
            let extent = [land.across, land.deep].map(|n| (n - 1) as f32 * land.cell);
            for (level, readable) in readable.iter_mut().enumerate() {
                let b = self.baked[level];
                if b.empty() {
                    continue;
                }
                let t = texel(level);
                *readable = [
                    ((b.x0 + 1) as f32 * t).max(land.origin[0] + t),
                    ((b.z0 + 1) as f32 * t).max(land.origin[1] + t),
                    ((b.x1 - 1) as f32 * t).min(land.origin[0] + extent[0] - t),
                    ((b.z1 - 1) as f32 * t).min(land.origin[1] + extent[1] - t),
                ];
            }
        }
        self.windows.write(queue, 0, bytemuck::cast_slice(&readable));
    }

    /// This frame bakes nothing: all that is in reach is baked, and was before it.
    pub(crate) fn settled(&self) -> bool {
        self.work.is_empty()
    }

    pub(crate) fn textures(&self) -> impl Iterator<Item = &wgpu::Texture> {
        self.layers.iter().flat_map(|l| [&l.base, &l.form])
    }

    pub(crate) fn buffers(&self) -> impl Iterator<Item = &wgpu::Buffer> {
        self.baker.iter().flat_map(|b| [&b.samples, &b.rects.buffer]).chain([&self.windows.buffer])
    }
}

fn group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    windows: &wgpu::Buffer,
    layers: &[Layers; 2],
    sampler: &wgpu::Sampler,
) -> wgpu::BindGroup {
    let [near, far] = [layers[0].views(), layers[1].views()];
    let view = |binding, view| wgpu::BindGroupEntry { binding, resource: wgpu::BindingResource::TextureView(view) };
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("land"),
        layout,
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: windows.as_entire_binding() },
            view(1, &near[0]),
            view(2, &near[1]),
            view(3, &far[0]),
            view(4, &far[1]),
            wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::Sampler(sampler) },
        ],
    })
}

impl Renderer {
    /// Keep a map's ground (`ground_cache.rs`): the grid of samples its chunks are meshed from. It is
    /// read from its bake while it is the one drawn ([`Renderer::draw_land`]) and its chunks' instances
    /// say they are of it ([`MeshInstance::of_land`](crate::MeshInstance::of_land)). `None` at
    /// `Fallback`, which bakes none.
    pub fn upload_land(&mut self, land: Land) -> Option<LandId> {
        assert_eq!(land.samples.len(), land.across as usize * land.deep as usize, "a sample per grid point");
        assert!(land.across > 1 && land.deep > 1 && land.cell > 0.0, "a grid of cells");
        let lands = &mut self.ground_cache.as_mut()?.lands;
        lands.push(Some(land));
        Some(LandId(lands.len() - 1))
    }

    /// The map's ground drawn from the next frame on; another than the last is baked afresh.
    pub fn draw_land(&mut self, land: Option<LandId>) {
        if let Some(cache) = self.ground_cache.as_mut().filter(|c| c.drawn != land) {
            cache.let_go(&self.device);
            cache.drawn = land;
        }
    }

    /// Let go of a map's ground.
    pub fn remove_land(&mut self, land: LandId) {
        let Some(cache) = &mut self.ground_cache else { return };
        cache.lands[land.0] = None;
        if cache.drawn == Some(land) {
            cache.let_go(&self.device);
            cache.drawn = None;
        }
    }

    /// Make what the settings call for, and this frame's bakes: the windows about `eye`.
    pub(crate) fn plan_ground(&mut self, eye: [f32; 3], still: bool) {
        let Some(cache) = &mut self.ground_cache else { return };
        self.meshes.land_group = Some(cache.group.clone());
        if self.transparent {
            return;
        }
        let Settings { ground_cache, .. } = self.settings;
        match (ground_cache && cache.land().is_some(), cache.baker.is_some()) {
            (true, false) if !still => cache.start(&self.device, &self.queue, self.pipeline_cache.as_ref()),
            (false, true) => cache.let_go(&self.device),
            _ => {}
        }
        self.meshes.land_group = Some(cache.group.clone());
        cache.plan(&self.queue, (!still).then_some([eye[0], eye[2]]));
    }

    /// Bake what [`Self::plan_ground`] found missing.
    pub(crate) fn encode_ground(&self, encoder: &mut wgpu::CommandEncoder) {
        let Some(cache) = &self.ground_cache else { return };
        let Some(baker) = cache.baker.as_ref().filter(|_| !cache.work.is_empty() && !self.transparent) else { return };
        let lattice = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("land bake"),
            layout: &baker.lattice_layout,
            entries: &self.baked.entries()[..1],
        });
        let stamp = self.profiler.pass("ground");
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("ground"),
            timestamp_writes: stamp.as_ref().map(crate::timing::Stamp::compute),
        });
        pass.set_pipeline(&baker.pipeline);
        pass.set_bind_group(0, &lattice, &[]);
        for (slot, &(level, rect)) in cache.work.iter().enumerate() {
            pass.set_bind_group(1, &baker.groups[usize::from(level >= NEAR)], &[(slot as u64 * STRIDE) as u32]);
            pass.dispatch_workgroups((rect.width() as u32).div_ceil(8), (rect.depth() as u32).div_ceil(8), 1);
        }
    }

    /// Take the maps' grounds over from a renderer whose device was lost (`keep.rs`).
    pub(crate) fn take_over_lands(&mut self, lost: Option<GroundCache>) {
        if let (Some(cache), Some(lost)) = (&mut self.ground_cache, lost) {
            (cache.lands, cache.drawn) = (lost.lands, lost.drawn);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shaders_have_its_shape() {
        let text =
            |file| std::fs::read_to_string(format!("{}/src/shaders/{file}", env!("CARGO_MANIFEST_DIR"))).unwrap();
        let land = text("land.wgsl");
        assert!(land.contains(&format!("const LAND_TEXEL: f32 = {TEXEL};")));
        assert!(land.contains(&format!("const LAND_NEAR: i32 = {NEAR};")));
        assert!(land.contains(&format!("const LAND_LEVELS: i32 = {LEVELS};")));
        assert!(land.contains(&format!("const LAND_NEAR_SIDE: f32 = {NEAR_SIDE}.0;")));
        assert!(land.contains(&format!("const LAND_FAR_SIDE: f32 = {FAR_SIDE}.0;")));
        assert_eq!(size_of::<Bake>(), 48);
        assert_eq!(size_of::<LandSample>(), 16);
    }

    /// Every texel of a window is baked once as it fills, and only what a move uncovers after.
    #[test]
    fn a_window_bakes_each_texel_once() {
        let mut baked = Rect::default();
        let mut texels = std::collections::HashSet::new();
        let mut run = |baked: &mut Rect, at: [f32; 2], mut budget: i64| {
            let window = window(at, 256);
            let mut frames = 0;
            let mut drawn = 0;
            while *baked != window {
                let (mut left, mut rects) = (budget, Vec::new());
                advance(baked, window, &mut left, &mut rects);
                assert!(!rects.is_empty(), "it goes on");
                let area: i64 = rects.iter().map(|r| i64::from(r.width()) * i64::from(r.depth())).sum();
                assert_eq!(area, budget - left);
                for r in &rects {
                    for z in r.z0..r.z1 {
                        for x in r.x0..r.x1 {
                            assert!(
                                baked.meet(&Rect { x0: x, z0: z, x1: x + 1, z1: z + 1 })
                                    == Rect { x0: x, z0: z, x1: x + 1, z1: z + 1 }
                            );
                            texels.insert((x, z));
                        }
                    }
                }
                drawn += area;
                frames += 1;
                budget = budget.max(1);
            }
            (frames, drawn)
        };
        assert_eq!(run(&mut baked, [0.0, 0.0], 10_000), (7, 256 * 256));
        assert_eq!(run(&mut baked, [0.0, 0.0], 10_000), (0, 0), "a still eye bakes nothing");
        assert_eq!(run(&mut baked, [40.0, 0.0], 10_000), (1, 32 * 256), "a step uncovers a strip");
        assert_eq!(run(&mut baked, [70.0, -33.0], 100_000).1, 32 * 256 + 32 * 224, "two, their corner once");
        assert_eq!(run(&mut baked, [9000.0, 0.0], 100_000), (1, 256 * 256), "a cut starts again");
    }
}
