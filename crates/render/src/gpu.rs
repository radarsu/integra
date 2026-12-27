//! The GPU underneath ([`Gpu`]) and the helpers every pass shares: uniforms laid out as the WGSL
//! reads them, uniform and instance buffers, textures, uploads and full-screen passes.
//!
//! **What is let go is destroyed.** A buffer or texture the renderer lets go of (a released model,
//! a removed mesh or placement set, a blade field, targets made anew, an instance buffer grown, a
//! bake's or an upload's scratch) is destroyed there and then, not merely dropped: in a browser,
//! wgpu destroys nothing on drop (its WebGPU backend's drop is a no-op), so the memory would stay
//! in the browser's GPU process until the page's garbage collector happened to collect the handle,
//! which a page with a small JavaScript heap may not do for minutes. Destroying is safe where
//! nothing still draws from it: releases come between frames, and every bind group and bundle that
//! names one goes with it or is made anew in [`Renderer::prepare`], before a frame records
//! anything.

use super::*;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct ViewUniform {
    pub(crate) view_proj: [[f32; 4]; 4],
    pub(crate) inv_view_proj: [[f32; 4]; 4],
    pub(crate) view: [[f32; 4]; 4],
    pub(crate) eye: [f32; 4],
    pub(crate) viewport: [f32; 4],
    /// xyz: what the camera looks at, w: 1 when foliage between them dissolves ([`Camera`]).
    pub(crate) subject: [f32; 4],
    /// x: how much of the wind's sway this view draws, 1 all of it, 0 none (what sways drawn as
    /// it stands: a far cascade, so its static layer stays the same and is kept, shadow_cache.rs);
    /// y, z (the camera's views): a depth `d` read back is at view depth y / (d + z), the
    /// projection's own (`soft_half`, `distortion`); w unused.
    pub(crate) wind: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct SceneUniform {
    pub(crate) sun_dir: [f32; 4],
    pub(crate) sun_color: [f32; 4],
    pub(crate) light_dir: [[f32; 4]; 3],
    pub(crate) light_color: [[f32; 4]; 3],
    pub(crate) zenith: [f32; 4],
    pub(crate) horizon: [f32; 4],
    pub(crate) ground: [f32; 4],
    pub(crate) sh: [[f32; 4]; 9],
    pub(crate) cascades: [[[f32; 4]; 4]; 4],
    pub(crate) splits: [f32; 4],
    pub(crate) shadow: [f32; 4],
    pub(crate) texel: [f32; 4],
    pub(crate) params: [f32; 4],
    pub(crate) fog: [f32; 4],
    /// The mist's deck ([`crate::Deck`]): its height, relief, 1 / its size, 1 when drawn; and its
    /// clearing (x, z, radius).
    pub(crate) deck: [f32; 4],
    pub(crate) deck_clear: [f32; 4],
    pub(crate) clouds: [f32; 4],
    pub(crate) wind: [f32; 4],
    pub(crate) point_info: [f32; 4],
    pub(crate) points: [GpuLight; FALLBACK_LIGHTS],
    pub(crate) veil: [f32; 4],
    pub(crate) burns: [f32; 4],
    /// x: eye light (peak catchlight brightness in coats); y: 1 when contact shadows are drawn;
    /// zw: the [`Handover`]'s band.
    pub(crate) look: [f32; 4],
    /// [`Weather`]: rain, snow, wetness, cover.
    pub(crate) weather: [f32; 4],
    /// x: the flash; y: 1 when the shelter map is drawn; z: one of its texels, in uv; w: how far
    /// it reaches either side of its centre, metres.
    pub(crate) weather2: [f32; 4],
    /// The shelter map's view (top-down, orthographic).
    pub(crate) shelter: [[f32; 4]; 4],
    /// The atmosphere (`air::uniform`).
    pub(crate) air: air::AirUniform,
    /// The Flat path's grade: exposure, contrast, saturation; and the white balance.
    pub(crate) display: [f32; 4],
    pub(crate) balance: [f32; 4],
    /// [`Clearing`]: the far end of the way kept clear, then its radius (0: none).
    pub(crate) clearing: [f32; 4],
    /// The night's grade of dim light (`lighting::night_dim`), for the Flat path.
    pub(crate) dim: [f32; 4],
    /// The volumes' shadows on the scene (`volume::casters`): how many (x).
    pub(crate) caster_info: [f32; 4],
    pub(crate) casters: [[[f32; 4]; 4]; crate::volume::MAX_CASTERS],
    /// The light on screen (screen_light.rs): the view-projection the last picture was seen with;
    /// then x the steps of a surface's reflection (0: none), y the roughest surface that reflects,
    /// z how strongly the picture's light bounces (0: none), w 1 while there is a picture.
    pub(crate) previous: [[f32; 4]; 4],
    pub(crate) screen: [f32; 4],
    /// x: how fast a shadow softens with its caster's distance (the tangent of the sun's drawn
    /// radius); y: the environment map's levels (0: none); z: 1 with [`Settings::surface_detail`];
    /// w: unused.
    pub(crate) detail: [f32; 4],
    /// x: how much of the ground's hollows stands under water ([`Lighting::puddles`]).
    pub(crate) ground_water: [f32; 4],
    /// How far the wind has carried the air (`carried::Carried`): xy along x and z, z how long its
    /// way was, metres; w the heading of what runs in rows, radians from +x towards +z.
    pub(crate) carried: [f32; 4],
}

impl SceneUniform {
    pub(crate) fn clear_surface(&self) -> bool {
        self.sun_dir[3] < 0.5
            && self.params[0] < 0.5
            && (self.clouds[3] <= 0.0 || self.clouds[0] <= 0.0)
            && self.horizon[3] <= 0.0
            && self.fog[0] <= 0.0
            && self.deck[3] <= 0.0
            && self.veil[3] <= 0.0
            && self.weather[2] <= 0.0
            && self.weather[3] <= 0.0
            && self.air[0][0] <= 0.0
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct DrawUniform {
    pub(crate) model: [[f32; 4]; 4],
    /// Per bone `[rotation, translation]` (`skin_centre` in common.wgsl).
    pub(crate) bones: [[[f32; 4]; 2]; MAX_BONES],
    pub(crate) materials: [[f32; 4]; MAX_MATERIALS * MATERIAL_VEC4S],
    pub(crate) decals: [[f32; 4]; MAX_DECALS],
    pub(crate) params: [f32; 4],
    /// Strand hair: material, share of the strands drawn in view, share drawn into shadows.
    pub(crate) strands: [f32; 4],
    /// Per material, what its textures and strands are multiplied by: a tint over the colour they
    /// were baked to (1 untinted).
    pub(crate) recolor: [[f32; 4]; MAX_MATERIALS],
    /// [`ModelInstance::flash`]: the colour, then the amount.
    pub(crate) flash: [f32; 4],
    /// Its tag ([`Tags::models`]), then nothing: read by the tags pass only (`tags.rs`).
    pub(crate) tag: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct PostUniform {
    pub(crate) a: [f32; 4],
    pub(crate) grade: [f32; 4],
    pub(crate) balance: [f32; 4],
    pub(crate) ao: [f32; 4],
    /// [`Speed`]: amount, focus, lines; then flash, time; then the tint.
    pub(crate) speed: [f32; 4],
    pub(crate) rush: [f32; 4],
    pub(crate) tint: [f32; 4],
    /// [`Engulf`]: the tint and the amount; then release and ripple.
    pub(crate) engulf: [f32; 4],
    pub(crate) engulf2: [f32; 4],
    /// [`Slow`]: amount and ripple; then the tint.
    pub(crate) slow: [f32; 4],
    pub(crate) slow_tint: [f32; 4],
    /// Bloom's threshold and knee; depth of field's focus and aperture.
    pub(crate) lens: [f32; 4],
    /// The still copy encodes sRGB; the sharpened picture is decoded for an sRGB target; the
    /// sharpening.
    pub(crate) output: [f32; 4],
    /// [`ImpactPulse`]s: per pulse, where, its radius and amount; then the tint and the ring.
    pub(crate) impacts: [[f32; 4]; 4],
    /// Each pulse's colour split.
    pub(crate) impact_chroma: [f32; 4],
    /// [`EdgePulse`]: its direction and amount; then the tint.
    pub(crate) edge: [f32; 4],
    pub(crate) edge_tint: [f32; 4],
    /// Contact shadows: the way to the sun in view space, and how far they march (metres; 0:
    /// none).
    pub(crate) contact: [f32; 4],
    /// Contact shadows' fade with view depth (from, to; metres), the thickness a depth sample
    /// is taken to have (metres); 1 when ambient occlusion is drawn too.
    pub(crate) contact_fade: [f32; 4],
    /// The night's grade of dim light (`lighting::night_dim`).
    pub(crate) dim: [f32; 4],
    /// The sun shafts (`post::shafts`): where the sun is (uv), how strong they are (0: none), the
    /// picture's shape.
    pub(crate) shafts: [f32; 4],
    pub(crate) local: [f32; 4],
}

impl PostUniform {
    /// Use the smaller composite only when every omitted operation is the identity. Keep the
    /// shader's thresholds: even a subthreshold speed amount still changes the vignette.
    pub(crate) fn has_effects(&self) -> bool {
        self.speed[0] != 0.0
            || self.rush[0] != 0.0
            || self.speed[3] > 0.001
            || self.engulf[3] + self.engulf2[1] > 0.001
            || self.slow[0] != 0.0
            || self.slow[1] > 0.001
            || self.impacts[0][3] > 0.0
            || self.impacts[2][3] > 0.0
            || self.edge[2] > 0.0
    }
}

const _: () = assert!(size_of::<ViewUniform>() as u64 <= VIEW_STRIDE);

const _: () = assert!(size_of::<PostUniform>().is_multiple_of(16));

const _: () = assert!(size_of::<DrawUniform>() as u64 <= DRAW_STRIDE && DRAW_STRIDE.is_multiple_of(256));

/// [`ModelInstance::flash`] as the draw uniform carries it: a colour that is not negative and an
/// amount 0..1 (0 where anything is not finite).
pub(crate) fn flash_uniform(flash: [f32; 4]) -> [f32; 4] {
    if !flash.iter().all(|v| v.is_finite()) {
        return [0.0; 4];
    }
    [flash[0].max(0.0), flash[1].max(0.0), flash[2].max(0.0), flash[3].clamp(0.0, 1.0)]
}

/// [`ModelInstance::dissolve`] as the draw uniform carries it: 0..1 (0 where it is not finite).
pub(crate) fn dissolve_uniform(dissolve: f32) -> f32 {
    if dissolve.is_finite() { dissolve.clamp(0.0, 1.0) } else { 0.0 }
}

pub(crate) const IDENTITY: [[f32; 4]; 4] =
    [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

/// A zero-initialized uniform buffer and its last queued contents. Comparing these small
/// blocks avoids staging allocations and GPU synchronization on unchanged frames. Partial
/// writes (jittered image views) update the same snapshot as full-frame writes.
pub(crate) struct UniformBuffer {
    pub(crate) buffer: wgpu::Buffer,
    pub(crate) bytes: Vec<u8>,
    pub(crate) revision: u64,
}

impl UniformBuffer {
    pub(crate) fn new(device: &wgpu::Device, label: &str, size: u64) -> Self {
        Self {
            buffer: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            bytes: vec![0; size as usize],
            revision: 0,
        }
    }

    pub(crate) fn write(&mut self, queue: &wgpu::Queue, offset: u64, bytes: &[u8]) {
        let cached = &mut self.bytes[offset as usize..offset as usize + bytes.len()];
        if cached == bytes {
            return;
        }
        // Queue writes must start and end on a whole word. Uniform blocks and
        // their subranges are already padded, so scan directly in those units.
        assert_eq!(bytes.len() % 4, 0);
        let mut words = cached.as_chunks::<4>().0.iter().zip(bytes.as_chunks::<4>().0);
        let start = words.clone().position(|(a, b)| a != b).unwrap() * 4;
        let end = (words.rposition(|(a, b)| a != b).unwrap() + 1) * 4;
        let changed = &bytes[start..end];
        let offset = offset + start as u64;
        uploads::write_buffer(queue, &self.buffer, offset, changed);
        cached[start..end].copy_from_slice(changed);
        self.revision = self.revision.wrapping_add(1);
    }
}

impl std::ops::Deref for UniformBuffer {
    type Target = wgpu::Buffer;

    fn deref(&self) -> &Self::Target {
        &self.buffer
    }
}

pub(crate) struct Mesh {
    pub(crate) vertices: wgpu::Buffer,
    pub(crate) indices: wgpu::Buffer,
    pub(crate) index_format: wgpu::IndexFormat,
    pub(crate) index_count: u32,
    /// Chunks share buffers. Their indices are relative to the page's first vertex.
    pub(crate) first_index: u32,
    /// The box round a chunk's vertices, mesh space.
    pub(crate) extent: [[f32; 3]; 2],
    pub(crate) page: Option<std::sync::Arc<crate::static_mesh::Page>>,
}

impl Mesh {
    pub(crate) fn new<V: Pod>(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        label: &str,
        vertices: &[V],
        indices: &[u32],
    ) -> Mesh {
        Self::with(device, queue, label, Self::vertices(device, queue, label, vertices), indices)
    }

    /// A mesh of `indices` whose vertices, `bytes` of them in all, are still to be written.
    pub(crate) fn reserved(device: &wgpu::Device, queue: &wgpu::Queue, label: &str, bytes: u64, indices: &[u32]) -> Mesh {
        let vertices = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: bytes,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self::with(device, queue, label, vertices, indices)
    }

    fn with(device: &wgpu::Device, queue: &wgpu::Queue, label: &str, vertices: wgpu::Buffer, indices: &[u32]) -> Mesh {
        // WebGL reserves the all-ones index for primitive restart. Check the
        // page-relative values, since multi-draw can span several chunks.
        if indices.iter().all(|&i| i < u16::MAX as u32) {
            let small: Vec<_> = indices.iter().map(|&i| i as u16).collect();
            Self::of(device, queue, label, vertices, &small)
        } else {
            Self::of(device, queue, label, vertices, indices)
        }
    }

    fn vertices<V: Pod>(device: &wgpu::Device, queue: &wgpu::Queue, label: &str, vertices: &[V]) -> wgpu::Buffer {
        uploads::buffer_init(
            device,
            queue,
            &wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents: bytemuck::cast_slice(vertices),
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            },
        )
    }

    fn of<I: Pod>(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        label: &str,
        vertices: wgpu::Buffer,
        indices: &[I],
    ) -> Mesh {
        Mesh {
            vertices,
            indices: uploads::buffer_init(
                device,
                queue,
                &wgpu::util::BufferInitDescriptor {
                    label: Some(label),
                    contents: bytemuck::cast_slice(indices),
                    usage: wgpu::BufferUsages::INDEX,
                },
            ),
            index_format: match size_of::<I>() {
                2 => wgpu::IndexFormat::Uint16,
                4 => wgpu::IndexFormat::Uint32,
                _ => unreachable!(),
            },
            index_count: indices.len() as u32,
            first_index: 0,
            extent: [[0.0; 3]; 2],
            page: None,
        }
    }

    pub(crate) fn upload(device: &wgpu::Device, queue: &wgpu::Queue, label: &str, data: &MeshData) -> Mesh {
        let vertices = Self::vertices(device, queue, label, &data.vertices);
        Mesh::of(device, queue, label, vertices, &data.indices)
    }

    /// Free its buffers now (*What is let go is destroyed*).
    pub(crate) fn destroy(&self) {
        if let Some(page) = &self.page {
            if std::sync::Arc::strong_count(page) != 1 {
                return;
            }
            if let Some(positions) = &page.positions {
                positions.destroy();
            }
        }
        self.vertices.destroy();
        self.indices.destroy();
    }
}

/// A vertex buffer of rows `stride` bytes long as `attributes` read them: from end to end, each where
/// the one before it ends and no byte over, so that what is uploaded a row at a time is read a row at
/// a time. Checked where this is compiled: call it in a constant.
pub(crate) const fn rows(
    stride: usize,
    step_mode: wgpu::VertexStepMode,
    attributes: &'static [wgpu::VertexAttribute],
) -> wgpu::VertexBufferLayout<'static> {
    let (mut end, mut i) = (0, 0);
    while i < attributes.len() {
        assert!(attributes[i].offset == end, "a vertex attribute starts where the one before it ends");
        end += attributes[i].format.size();
        i += 1;
    }
    assert!(end == stride as u64, "a row is as long as the vertex attributes that read it");
    wgpu::VertexBufferLayout { array_stride: end, step_mode, attributes }
}

/// A vertex buffer of instances that grows (to the next power of two) when a frame needs more.
pub(crate) struct InstanceBuffer<T> {
    pub(crate) label: &'static str,
    pub(crate) buffer: wgpu::Buffer,
    pub(crate) capacity: usize,
    pub(crate) len: u32,
    pub(crate) usage: wgpu::BufferUsages,
    pub(crate) instance: PhantomData<T>,
}

impl<T: Pod> InstanceBuffer<T> {
    pub(crate) fn new(device: &wgpu::Device, label: &'static str) -> Self {
        Self::with_usage(device, label, wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST)
    }

    /// One compute shaders read too (GPU culling's input, `High`).
    pub(crate) fn storage(device: &wgpu::Device, label: &'static str) -> Self {
        Self::with_usage(
            device,
            label,
            wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::STORAGE,
        )
    }

    pub(crate) fn with_usage(device: &wgpu::Device, label: &'static str, usage: wgpu::BufferUsages) -> Self {
        let capacity = 64;
        InstanceBuffer {
            label,
            buffer: Self::allocate(device, label, capacity, usage),
            capacity,
            len: 0,
            usage,
            instance: PhantomData,
        }
    }

    pub(crate) fn allocate(
        device: &wgpu::Device,
        label: &str,
        capacity: usize,
        usage: wgpu::BufferUsages,
    ) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: (capacity * size_of::<T>()) as u64,
            usage,
            mapped_at_creation: false,
        })
    }

    pub(crate) fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, instances: &[T]) {
        if instances.len() > self.capacity {
            self.capacity = instances.len().next_power_of_two();
            std::mem::replace(&mut self.buffer, Self::allocate(device, self.label, self.capacity, self.usage)).destroy();
        }
        if !instances.is_empty() {
            uploads::write_buffer(queue, &self.buffer, 0, bytemuck::cast_slice(instances));
        }
        self.len = instances.len() as u32;
    }
}

/// Only models on the GPU are drawn (released ones are left out of a frame's draws).
pub(crate) const UPLOADED: &str = "a drawn model is on the GPU";

pub(crate) const IMAGE_PIPELINES: &str = "image renderers build the image pipelines";

/// A baked model on the GPU.
pub(crate) struct GpuModel {
    pub(crate) vertices: wgpu::Buffer,
    pub(crate) indices: wgpu::Buffer,
    /// Its surface and its hair cards (its levels' indices follow).
    pub(crate) index_count: u32,
    /// Indices from here on are hair cards (drawn by the hair pipelines).
    pub(crate) hair_start: u32,
    /// Its levels of detail, finest first, drawn for its surface where they stray little enough
    /// ([`GpuModel::within`]).
    pub(crate) levels: Vec<GpuLevel>,
    /// The least share of its strands drawn, if it says (`integra_model::Baked::least_strands`).
    pub(crate) least_strands: Option<f32>,
    /// Simulated cloth: its triangles (indices from its first vertex) and where its vertices
    /// start in `vertices`.
    pub(crate) cloth: Option<GpuCloth>,
    /// Strand hair, grown from the model's groom.
    pub(crate) strands: Option<strands::GpuStrands>,
    pub(crate) textures: wgpu::BindGroup,
    /// What `textures` binds of the model's own: its decal atlas (none: the shared stand-in) and
    /// its surface maps (none: it is untextured), with the levels its draws sample.
    pub(crate) atlas: Option<wgpu::TextureView>,
    pub(crate) surface: Option<models::Surface>,
    pub(crate) materials: [[f32; 4]; MAX_MATERIALS * MATERIAL_VEC4S],
    pub(crate) decals: [[f32; 4]; MAX_DECALS],
    /// Bounding sphere in model space, generous enough for any pose.
    pub(crate) center: Vec3,
    pub(crate) radius: f32,
}

impl GpuModel {
    /// The indices its surface is drawn by where it may stray `metres` (its own, unscaled) from its
    /// full mesh: its coarsest level that strays no farther.
    pub(crate) fn within(&self, metres: f32) -> std::ops::Range<u32> {
        let level = self.levels.iter().rev().find(|level| level.error <= metres);
        level.map_or(0..self.hair_start, |level| level.indices.clone())
    }

    /// Free what is its own now (*What is let go is destroyed*): its buffers and textures, not the
    /// stand-ins it shares with other models.
    pub(crate) fn destroy(&self) {
        self.vertices.destroy();
        self.indices.destroy();
        if let Some(cloth) = &self.cloth {
            cloth.indices.destroy();
        }
        if let Some(strands) = &self.strands {
            strands.buffer.destroy();
        }
        for map in self.atlas.iter().chain(self.surface.iter().flat_map(|s| &s.views)) {
            map.texture().destroy();
        }
    }

    pub(crate) fn walk(&self, walk: &mut memory::Walk) {
        walk.buffer(GpuUse::Models, &self.vertices);
        walk.buffer(GpuUse::Models, &self.indices);
        if let Some(cloth) = &self.cloth {
            walk.buffer(GpuUse::Models, &cloth.indices);
        }
        if let Some(strands) = &self.strands {
            walk.buffer(GpuUse::Models, &strands.buffer);
        }
        for map in self.atlas.iter().chain(self.surface.iter().flat_map(|s| &s.views)) {
            walk.view(GpuUse::Models, map);
        }
    }
}

/// A model's level of detail on the GPU (`integra_model::far`): its indices, after the model's
/// own, and how far it strays from the model's surface (metres).
pub(crate) struct GpuLevel {
    pub(crate) indices: std::ops::Range<u32>,
    pub(crate) error: f32,
}

pub(crate) struct GpuCloth {
    pub(crate) indices: wgpu::Buffer,
    pub(crate) index_count: u32,
    pub(crate) first_vertex: u32,
    pub(crate) vertex_count: u32,
}

/// Per-draw cloth vertices (simulated, posed), one growing buffer per draw slot.
#[derive(Default)]
pub(crate) struct ClothBuffers {
    /// Per draw slot: its buffer, its capacity (bytes) and the stamp of the cloth written into it
    /// (`Shared::stamp`; 0: none yet).
    pub(crate) buffers: Vec<(wgpu::Buffer, u64, u64)>,
    /// Per draw slot this frame: draw its cloth from `buffers[slot]`.
    pub(crate) live: Vec<bool>,
}

/// Per-draw uniforms for every model this frame, one [`DRAW_STRIDE`] slot each.
pub(crate) struct DrawBuffer {
    pub(crate) buffer: UniformBuffer,
    pub(crate) bind_group: wgpu::BindGroup,
    pub(crate) capacity: u64,
}

impl DrawBuffer {
    pub(crate) fn new(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, capacity: u64) -> DrawBuffer {
        let buffer = UniformBuffer::new(device, "model draws", capacity * DRAW_STRIDE);
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("model draws"),
            layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &buffer,
                    offset: 0,
                    size: NonZeroU64::new(size_of::<DrawUniform>() as u64),
                }),
            }],
        });
        DrawBuffer { buffer, bind_group, capacity }
    }
}

pub(crate) enum Output {
    Surface { surface: wgpu::Surface<'static>, config: wgpu::SurfaceConfiguration },
    Image { texture: wgpu::Texture },
}

/// What a headless renderer draws on: wgpu's own backends, or (natively, for tests) integra-webgl
/// over a GL context borrowed from wgpu's GL backend.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HeadlessBackend {
    Wgpu,
    #[cfg(not(target_arch = "wasm32"))]
    Webgl,
}

pub(crate) struct Tex {
    pub(crate) texture: wgpu::Texture,
    pub(crate) view: wgpu::TextureView,
}

impl Tex {
    /// A single-sampled target that can also be used as `extra` says.
    pub(crate) fn with_usage(
        device: &wgpu::Device,
        label: &str,
        size: (u32, u32),
        format: wgpu::TextureFormat,
        extra: wgpu::TextureUsages,
    ) -> Tex {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d { width: size.0.max(1), height: size.1.max(1), depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | extra,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        Tex { texture, view }
    }

    pub(crate) fn new(
        device: &wgpu::Device,
        label: &str,
        size: (u32, u32),
        format: wgpu::TextureFormat,
        samples: u32,
    ) -> Tex {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d { width: size.0.max(1), height: size.1.max(1), depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: samples,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: if samples > 1 {
                wgpu::TextureUsages::RENDER_ATTACHMENT
            } else {
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING
            },
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        Tex { texture, view }
    }
}

/// Uncaught GPU errors, each distinct message once (a broken pipeline fails every frame).
#[derive(Default)]
pub(crate) struct GpuErrors {
    pub(crate) messages: Vec<(String, u32)>,
}

impl GpuErrors {
    /// Messages kept until taken: past that, only the counts of those kept grow.
    pub(crate) const KEPT: usize = 32;

    pub(crate) fn push(&mut self, message: String) {
        if let Some((_, count)) = self.messages.iter_mut().find(|(m, _)| *m == message) {
            *count += 1;
        } else if self.messages.len() < Self::KEPT {
            self.messages.push((message, 1));
        }
    }
}

/// An opened GPU and what it draws to: what a [`Renderer`] is built on. Opened first, so a client
/// can choose its settings from the adapter ([`Gpu::tier`], [`Gpu::adapter_name`]) before any
/// shader is compiled for them.
pub struct Gpu {
    /// What the adapter came from: what an inset's own canvas is made a surface by
    /// ([`Renderer::inset`]).
    pub(crate) instance: wgpu::Instance,
    pub(crate) adapter: wgpu::Adapter,
    pub(crate) device: wgpu::Device,
    pub(crate) queue: wgpu::Queue,
    /// Native driver pipeline cache (Vulkan `VkPipelineCache`) when supported by the adapter:
    /// shares compiled shader stages across pipelines without stalling or writing to disk.
    pub(crate) pipeline_cache: Option<wgpu::PipelineCache>,
    pub(crate) max_dimension: u32,
    pub(crate) format: wgpu::TextureFormat,
    /// The sRGB view a surface whose own format is not sRGB is configured with, where the
    /// adapter has view formats (a WebGPU canvas): what the Flat path draws the output through.
    pub(crate) srgb_view: Option<wgpu::TextureFormat>,
    pub(crate) output: Output,
}

impl Gpu {
    /// Open the GPU to draw onto `target` (on the web, a `<canvas>`). In a browser this uses
    /// WebGPU when the browser offers an adapter, else WebGL2 (through integra-webgl).
    pub async fn surface(target: wgpu::SurfaceTarget<'static>, width: u32, height: u32) -> Result<Gpu, RenderError> {
        Gpu::surface_with_present_mode(target, width, height, wgpu::PresentMode::AutoVsync).await
    }

    /// [`Gpu::surface`] configured directly with `present_mode`, avoiding a second swapchain
    /// creation when callers want `AutoNoVsync`.
    pub async fn surface_with_present_mode(
        target: wgpu::SurfaceTarget<'static>,
        width: u32,
        height: u32,
        present_mode: wgpu::PresentMode,
    ) -> Result<Gpu, RenderError> {
        // In a browser, probe WebGPU with a single `requestAdapter(HighPerformance)` before
        // claiming the canvas (a canvas can only ever have one context kind), falling back to
        // integra-webgl when WebGPU offers no adapter.
        #[cfg(target_arch = "wasm32")]
        let (instance, surface, adapter) = {
            let webgpu = wgpu::Instance::new(wgpu::InstanceDescriptor {
                backends: wgpu::Backends::BROWSER_WEBGPU,
                ..wgpu::InstanceDescriptor::new_without_display_handle()
            });
            match webgpu
                .request_adapter(&wgpu::RequestAdapterOptions {
                    power_preference: wgpu::PowerPreference::HighPerformance,
                    compatible_surface: None,
                    ..Default::default()
                })
                .await
            {
                Ok(adapter) => {
                    let surface = webgpu.create_surface(target).map_err(|e| RenderError::Surface(e.to_string()))?;
                    (webgpu, surface, adapter)
                }
                Err(_) => {
                    let webgl = wgpu::Instance::from_custom(integra_webgl::Instance::default());
                    let surface = webgl.create_surface(target).map_err(|e| RenderError::Surface(e.to_string()))?;
                    let adapter = webgl
                        .request_adapter(&wgpu::RequestAdapterOptions {
                            power_preference: wgpu::PowerPreference::HighPerformance,
                            compatible_surface: Some(&surface),
                            ..Default::default()
                        })
                        .await
                        .map_err(|e| RenderError::Adapter(e.to_string()))?;
                    (webgl, surface, adapter)
                }
            }
        };
        #[cfg(not(target_arch = "wasm32"))]
        let (instance, surface, adapter) = {
            let open = async |target, backends| {
                let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
                    backends,
                    ..wgpu::InstanceDescriptor::new_without_display_handle()
                });
                let surface = instance.create_surface(target).map_err(|e| RenderError::Surface(e.to_string()))?;
                let adapter = instance
                    .request_adapter(&wgpu::RequestAdapterOptions {
                        power_preference: wgpu::PowerPreference::HighPerformance,
                        compatible_surface: Some(&surface),
                        ..Default::default()
                    })
                    .await
                    .map_err(|e| RenderError::Adapter(e.to_string()))?;
                Ok::<_, RenderError>((instance, surface, adapter))
            };
            let all = wgpu::Backends::PRIMARY | wgpu::Backends::GL;
            // Windows can spend hundreds of milliseconds opening the other drivers.
            // Keep the window alive for a full retry if Vulkan cannot present to it
            // or only finds a lower-power adapter on a hybrid system.
            #[cfg(target_os = "windows")]
            if let wgpu::SurfaceTarget::DisplayAndWindow(window) = target {
                let window = std::sync::Arc::new(window);
                match open(window.clone().into(), wgpu::Backends::VULKAN).await {
                    Ok(found) if found.2.get_info().device_type == wgpu::DeviceType::DiscreteGpu => found,
                    _ => open(window.into(), all).await?,
                }
            } else {
                open(target, all).await?
            }
            #[cfg(not(target_os = "windows"))]
            open(target, all).await?
        };
        let (device, queue, pipeline_cache, max_dimension) = open_device(&adapter).await?;
        let (width, height) = (width.clamp(1, max_dimension), height.clamp(1, max_dimension));
        let mut config = surface
            .get_default_config(&adapter, width, height)
            .ok_or_else(|| RenderError::Surface("the adapter cannot present to this surface".into()))?;
        let capabilities = surface.get_capabilities(&adapter);
        config.format = capabilities.formats.iter().copied().find(|f| f.is_srgb()).unwrap_or(config.format);
        // Copied from for a glance at each frame's picture (`glance`) and a small picture of one
        // (`snap`), where the surface allows. A WebGPU canvas does (its configuration takes any
        // texture usage), though wgpu says of every one that it is only drawn into.
        let browser = adapter.get_info().backend == wgpu::Backend::BrowserWebGpu;
        if browser || capabilities.usages.contains(wgpu::TextureUsages::COPY_SRC) {
            config.usage |= wgpu::TextureUsages::COPY_SRC;
        }
        config.present_mode = present_mode;
        // A surface with no sRGB format (a WebGPU canvas) is given its sRGB view as well, so the
        // Flat path's scene, encoded as it is drawn, writes it directly. (Unverified on a real
        // swap chain: none can be opened here.)
        let views = adapter.get_downlevel_capabilities().flags.contains(wgpu::DownlevelFlags::VIEW_FORMATS);
        let srgb_view = Some(config.format.add_srgb_suffix()).filter(|f| *f != config.format && views);
        config.view_formats = srgb_view.into_iter().collect();
        surface.configure(&device, &config);
        let format = config.format;
        Ok(Gpu {
            instance,
            adapter,
            device,
            queue,
            pipeline_cache,
            max_dimension,
            format,
            srgb_view,
            output: Output::Surface { surface, config },
        })
    }

    /// A GPU to draw into an image of `width × height`, read back with
    /// [`Renderer::render_image`]. For tools and tests; picks the strongest adapter it may open.
    ///
    /// Natively, call it before starting other threads: on WSL (where `/dev/dxg` exists) it opens
    /// only a CPU adapter and points Vulkan and Mesa at their software rasterisers, unless the
    /// environment already chose ([`AdapterPolicy`]; `INTEGRA_GPU=host`, set by
    /// `scripts/render.sh`, opens the GPU instead).
    /// With `INTEGRA_BACKEND=webgl` it draws on integra-webgl (the browser's WebGL2 backend) over
    /// a GL context borrowed from wgpu's GL backend, so tests can run on that backend natively.
    pub async fn headless(width: u32, height: u32) -> Result<Gpu, RenderError> {
        #[cfg(not(target_arch = "wasm32"))]
        let backend = match std::env::var("INTEGRA_BACKEND").as_deref() {
            Ok("webgl") => HeadlessBackend::Webgl,
            _ => HeadlessBackend::Wgpu,
        };
        #[cfg(target_arch = "wasm32")]
        let backend = HeadlessBackend::Wgpu;
        Gpu::headless_on(width, height, backend).await
    }

    pub(crate) async fn headless_on(width: u32, height: u32, backend: HeadlessBackend) -> Result<Gpu, RenderError> {
        let policy = AdapterPolicy::from_env();
        // (Only CPU adapters may be opened: the slot is waited for before any is enumerated.)
        #[cfg(test)]
        if policy == AdapterPolicy::CpuOnly {
            software::take();
        }
        prefer_software(policy);
        let wanted = std::env::var("INTEGRA_ADAPTER").ok().map(|s| s.to_lowercase());
        let choose = |infos: &[wgpu::AdapterInfo]| -> Result<usize, String> {
            let chosen = choose_adapter(infos, policy, wanted.as_deref())?;
            #[cfg(test)]
            if infos[chosen].device_type == wgpu::DeviceType::Cpu {
                software::take();
            }
            Ok(chosen)
        };
        let instance = match backend {
            HeadlessBackend::Wgpu => wgpu::Instance::new(wgpu::InstanceDescriptor {
                backends: wgpu::Backends::PRIMARY | wgpu::Backends::GL,
                flags: policy.instance_flags(),
                ..wgpu::InstanceDescriptor::new_without_display_handle()
            }),
            #[cfg(not(target_arch = "wasm32"))]
            HeadlessBackend::Webgl => integra_webgl::native_instance(&choose).await.map_err(RenderError::Adapter)?,
        };
        let mut adapters = instance.enumerate_adapters(wgpu::Backends::all()).await;
        let infos: Vec<_> = adapters.iter().map(|a| a.get_info()).collect();
        let adapter = adapters.swap_remove(choose(&infos).map_err(RenderError::Adapter)?);
        let (device, queue, pipeline_cache, max_dimension) = open_device(&adapter).await?;
        let texture = create_image(&device, width.clamp(1, max_dimension), height.clamp(1, max_dimension));
        Ok(Gpu {
            instance,
            adapter,
            device,
            queue,
            pipeline_cache,
            max_dimension,
            format: IMAGE_FORMAT,
            srgb_view: None,
            output: Output::Image { texture },
        })
    }

    /// Present a surface's frames with `mode` from now on ([`Gpu::surface`] opens it
    /// `AutoVsync`): `AutoNoVsync` for frames as fast as they are drawn (a benchmark's uncapped
    /// run), falling back to vsync where the surface has no other mode. Kept by the renderer built
    /// on this GPU, through resizes. Nothing for an image.
    pub fn set_present_mode(&mut self, mode: wgpu::PresentMode) {
        if let Output::Surface { surface, config } = &mut self.output {
            config.present_mode = mode;
            surface.configure(&self.device, config);
        }
    }

    /// The feature level a renderer on this GPU draws at (see [`Tier`]).
    pub fn tier(&self) -> Tier {
        Tier::of(&self.adapter)
    }

    /// The GPU adapter and backend, e.g. "NVIDIA GeForce RTX 5080 (Vulkan)".
    pub fn adapter_name(&self) -> String {
        let info = self.adapter.get_info();
        format!("{} ({:?})", info.name, info.backend)
    }
}

/// Tests' share of a software rasteriser. On a CPU adapter (lavapipe, llvmpipe) every pipeline
/// keeps its shaders in host memory as the driver's IR, twice over (the pipeline's and the
/// compiled stage's): a renderer with the world's passes holds about 2 GB and takes some 40 s of
/// one core to build. So however many test threads run, at most [`software::SLOTS`] tests hold
/// such a GPU at once: a test takes a slot as it opens its first (before enumerating the adapters
/// where only CPU ones may be opened) and keeps it, for however many more it opens, until its
/// thread ends (every test runs on a thread of its own).
#[cfg(test)]
pub(crate) mod software {
    use std::cell::OnceCell;
    use std::sync::{Condvar, Mutex, MutexGuard};

    /// Two: a few GB at most for the tests' renderers, and two cores building them.
    pub(crate) const SLOTS: usize = 2;

    static TAKEN: Mutex<usize> = Mutex::new(0);
    static FREED: Condvar = Condvar::new();

    fn taken() -> MutexGuard<'static, usize> {
        TAKEN.lock().unwrap_or_else(|e| e.into_inner())
    }

    struct Slot;

    impl Drop for Slot {
        fn drop(&mut self) {
            // What the test's GPUs freed goes back to the system before the next test builds:
            // glibc keeps what is freed for its arena's next allocations, and the next test's
            // renderer may be built on another arena, so every arena would keep its most.
            #[cfg(all(target_os = "linux", target_env = "gnu"))]
            {
                unsafe extern "C" {
                    fn malloc_trim(pad: usize) -> i32;
                }
                // SAFETY: glibc's `malloc_trim` only gives free memory back; it takes its own locks.
                unsafe { malloc_trim(0) };
            }
            *taken() -= 1;
            FREED.notify_one();
        }
    }

    thread_local! {
        static HELD: OnceCell<Slot> = const { OnceCell::new() };
    }

    /// This test's slot: waits for one the first time, and holds it until the thread ends.
    pub(crate) fn take() {
        HELD.with(|held| {
            held.get_or_init(|| {
                *FREED.wait_while(taken(), |t| *t >= SLOTS).unwrap_or_else(|e| e.into_inner()) += 1;
                Slot
            });
        });
    }
}

/// A test's device as an adapter with little to give would open it: at `High` no more than every
/// WebGPU device has, so that what asks for more fails here and not on the GPUs that have no more,
/// and what a storage binding may hold cut for the devices this thread opens while
/// [`tight::Storage`] is held.
#[cfg(test)]
pub(crate) mod tight {
    use std::cell::Cell;

    use crate::tier::Tier;

    thread_local! {
        static STORAGE: Cell<u64> = const { Cell::new(u64::MAX) };
    }

    pub(crate) struct Storage(());

    impl Storage {
        /// No more than `bytes` a storage binding.
        pub(crate) fn of(bytes: u64) -> Storage {
            STORAGE.set(bytes);
            Storage(())
        }
    }

    impl Drop for Storage {
        fn drop(&mut self) {
            STORAGE.set(u64::MAX);
        }
    }

    pub(crate) fn limits(limits: wgpu::Limits, tier: Tier) -> wgpu::Limits {
        let limits = if tier >= Tier::High { wgpu::Limits::default() } else { limits };
        let max_storage_buffer_binding_size = limits.max_storage_buffer_binding_size.min(STORAGE.get());
        wgpu::Limits { max_storage_buffer_binding_size, ..limits }
    }
}

pub(crate) async fn open_device(
    adapter: &wgpu::Adapter,
) -> Result<(wgpu::Device, wgpu::Queue, Option<wgpu::PipelineCache>, u32), RenderError> {
    // The adapter's real limits: bigger shadow maps and targets where the GPU allows them.
    let limits = adapter.limits();
    #[cfg(test)]
    let limits = tight::limits(limits, Tier::of(adapter));
    #[cfg(not(target_arch = "wasm32"))]
    let cache_feature = wgpu::Features::PIPELINE_CACHE;
    #[cfg(target_arch = "wasm32")]
    let cache_feature = wgpu::Features::empty();
    let (device, queue) = adapter
        .request_device(&wgpu::DeviceDescriptor {
            label: Some("integra"),
            // Block-compressed textures wherever the adapter decodes them (`Renderer::compressed_formats`), at
            // every tier. Timestamps for the passes' GPU time (`timing`), where the adapter has
            // them: never at `Fallback` (WebGL2 has no queries, whatever a borrowed native context
            // reports). Pipeline cache natively on Vulkan to share compiled stages across PSOs.
            required_features: adapter.features()
                & (crate::models::BLOCK_FEATURES
                    | cache_feature
                    | if Tier::of(adapter) >= Tier::High {
                        wgpu::Features::TIMESTAMP_QUERY | crate::static_mesh::multi_draw_features(adapter.features())
                    } else {
                        wgpu::Features::empty()
                    }),
            required_limits: limits.clone(),
            ..Default::default()
        })
        .await
        .map_err(|e| RenderError::Device(e.to_string()))?;
    #[cfg(not(target_arch = "wasm32"))]
    let pipeline_cache = device.features().contains(wgpu::Features::PIPELINE_CACHE).then(|| {
        // SAFETY: `data` is `None`, so the driver initializes a fresh empty Vulkan pipeline cache.
        unsafe {
            device.create_pipeline_cache(&wgpu::PipelineCacheDescriptor {
                label: Some("integra"),
                data: None,
                fallback: true,
            })
        }
    });
    #[cfg(target_arch = "wasm32")]
    let pipeline_cache = None;
    Ok((device, queue, pipeline_cache, limits.max_texture_dimension_2d))
}

pub(crate) fn create_image(device: &wgpu::Device, width: u32, height: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("image"),
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: IMAGE_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    })
}

pub(crate) fn upload_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    (width, height): (u32, u32),
    format: wgpu::TextureFormat,
    levels: &[impl AsRef<[u8]>],
) -> wgpu::TextureView {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: levels.len().max(1) as u32,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    for (level, data) in levels.iter().enumerate() {
        let (w, h) = ((width >> level).max(1), (height >> level).max(1));
        uploads::write_texture(
            queue,
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: level as u32,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            data.as_ref(),
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: Some(h) },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
    }
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

pub(crate) fn solid_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    rgba: [u8; 4],
    format: wgpu::TextureFormat,
) -> wgpu::TextureView {
    upload_texture(device, queue, "solid", (1, 1), format, &[rgba.to_vec()])
}

pub(crate) fn clear(encoder: &mut wgpu::CommandEncoder, view: &wgpu::TextureView) {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("clear"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
}

/// A full-screen pass of the post module: `group` in group 0, at `High` the lens in group 1.
pub(crate) fn fullscreen(
    encoder: &mut wgpu::CommandEncoder,
    label: &str,
    target: &wgpu::TextureView,
    pipeline: &wgpu::RenderPipeline,
    group: &wgpu::BindGroup,
    lens: Option<&wgpu::BindGroup>,
    stamp: Option<&timing::Stamp>,
) {
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: target,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: stamp.map(timing::Stamp::render),
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, group, &[]);
    if let Some(lens) = lens {
        pass.set_bind_group(1, lens, &[]);
    }
    pass.draw(0..3, 0..1);
}
