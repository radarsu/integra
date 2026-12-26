//! GPU-driven culling, at [`Tier::High`](crate::Tier::High): the instances of retained placement
//! sets ([`MeshBatch::Retained`](crate::MeshBatch)) are tested on the GPU against every view of
//! the frame, and each set is drawn per view with one indirect draw of what survived.
//!
//! - **Views.** Slot 0 is the camera's own view; then each shadow cascade and the shelter map, in
//!   the order the frame culls them on the CPU; when drawn, a copy of the camera's frustum for the
//!   initial prepass (its depth is what the camera's view is tested against). A local
//!   light's view (a hero shadow) draws only what its light reaches and what is large enough
//!   seen from it ([`MeshView`](crate::visibility::MeshView)). A set is drawn in a view only
//!   where one of its clusters of instances can be, so a view far from most of a town-wide set
//!   issues no empty draws.
//! - **Up to two dispatches per set** (cull.wgsl): before the shadow maps, `cs_frustum` fills every slot
//!   but the camera's; after the prepass, its depth is reduced into a pyramid of farthest depths
//!   (hiz.wgsl, [`HiZ`]) and `cs_main` fills slot 0 with what is inside the camera's frustum and
//!   not behind what the prepass drew. [`Settings::occlusion_culling`](crate::Settings::occlusion_culling)
//!   requests the prepass only when at least one set was accepted. With it off, slot 0 is the frustum alone.
//! - **Two-phase prepass.** When earlier counts show enough hidden triangles, compatible
//!   previous-frame depth predicts which instances to draw in the initial prepass. `cs_main`
//!   tests every instance against current depth and writes a separate retry slot for visible
//!   instances the prediction rejected. Drawing that slot completes the prepass before AO,
//!   and a second pyramid build saves its complete depth for the next submitted frame. Camera
//!   cuts, target replacements and still images use a full initial prepass. Prediction never
//!   decides final visibility: newly exposed geometry is recovered in the same frame.
//! - **Coarse tests.** Large sets first test the CPU's retained Morton-cluster spheres. A
//!   rejected cluster loads no instance transforms; wholly contained clusters skip their
//!   members' plane tests. Intersecting clusters keep individual tests, including each local
//!   light's angular cutoff. Smaller sets use individual tests directly.
//! - **Chunks of pages** (static_mesh/chunks.rs) are culled to each view's frustum on the CPU, and
//!   drawn by multi-draws of one command a chunk. Where this frame's pyramid is built, the
//!   camera's commands are tested against it too (`cs_chunks`, by each chunk's box), and those of
//!   hidden chunks draw nothing. They never ask for the prepass themselves.
//! - **What it writes.** Per set and slot, a run of the output buffer as long as the set (so no
//!   view can overflow its run) and one `DrawIndexedIndirect`, whose instance count the survivors
//!   add to; the draw reads its run as its instance buffer. The arguments are reset from a
//!   template written before the frame's commands.
//! - **Levels of detail** (static_mesh/lods.rs): an LOD set's instances are each given their
//!   level as they are kept (`pick`, the CPU's step for step), and written into that level's run
//!   with its dissolve and give-way as the pick has them; each of the level's meshes is one draw
//!   (its own arguments), all reading the level's run. The camera's views pick from the eye,
//!   remembering each instance's pick (one word each: hysteresis), the depth views from the eye
//!   snapped to a grid without it. A level's runs are as long as the CPU's bound on what it may
//!   hold this frame; an instance past it is counted out again, so no run is overrun.
//! - **What stays on the CPU.** `Fallback`; sets smaller than [`MIN_INSTANCES`] (a dispatch costs
//!   more than culling them); merged rigid sets (pretransformed, drawn by index ranges); water;
//!   whatever does not fit the output buffer's binding ([`MAX_OUT_BYTES`]) that frame; and a set
//!   of more instances than a storage binding holds.
//! - **What it counted.** The arguments are copied back (a frame or two late, without waiting),
//!   for the frame stats ([`CullStats`], and the instances and triangles of every indirect draw).

use std::cell::Cell;
use std::collections::HashMap;

use bytemuck::{Pod, Zeroable};

use crate::MeshInstance;
use crate::readback;
use crate::static_mesh::MAX_LEVELS;
use crate::uploads;
use crate::visibility::{CLUSTER_SIZE, InstanceSet};

/// Persistent bounds of the CPU's Morton clusters. Uploaded only as placements change.
pub(crate) struct Clusters(crate::InstanceBuffer<[f32; 4]>);

impl Clusters {
    pub(crate) fn walk(&self, walk: &mut crate::memory::Walk) {
        walk.buffer(crate::GpuUse::Meshes, &self.0.buffer);
    }

    pub(crate) fn new(device: &wgpu::Device, queue: &wgpu::Queue, set: &InstanceSet) -> Self {
        assert_eq!(CLUSTER_SIZE, 32, "cull.wgsl addresses clusters of 32");
        let mut bounds = Self(crate::InstanceBuffer::storage(device, "retained cluster bounds"));
        bounds.replace(device, queue, set);
        bounds
    }

    pub(crate) fn replace(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, set: &InstanceSet) {
        self.0.upload(device, queue, &set.clusters);
    }

    /// Free its buffer now (gpu.rs, *What is let go is destroyed*).
    pub(crate) fn destroy(&self) {
        self.0.buffer.destroy();
    }

    pub(crate) fn write(&self, queue: &wgpu::Queue, set: &InstanceSet, dirty: &[std::ops::Range<u32>]) {
        let mut ranges: Vec<_> =
            dirty.iter().map(|r| r.start / CLUSTER_SIZE as u32..r.end.div_ceil(CLUSTER_SIZE as u32)).collect();
        uploads::coalesce(&mut ranges, 16, 1);
        for range in ranges {
            let data = &set.clusters[range.start as usize..range.end as usize];
            uploads::write_buffer(queue, &self.0.buffer, range.start as u64 * 16, bytemuck::cast_slice(data));
        }
    }
}

/// Retained sets with fewer instances are culled on the CPU.
pub(crate) const MIN_INSTANCES: usize = 16;
/// A conservative cutoff to avoid coarse tests' fixed cost for small sets (cull/bench.rs).
pub(crate) const MIN_CLUSTERED_INSTANCES: usize = 8192;
/// View slots at most: the camera, four cascades, the shelter map, the hero lights' shadows, the
/// prepass's frustum.
pub(crate) const MAX_SLOTS: usize = 12;
/// The output buffer at most: WebGPU's default largest storage binding.
pub(crate) const MAX_OUT_BYTES: u64 = 128 << 20;
/// Bytes between sets' parameters (WebGPU's uniform offset alignment).
const SET_STRIDE: u64 = 256;
const WORKGROUP: u32 = 64;
/// Native paired passes break even around 400k hidden triangles at 960×540 on the faster GPU.
/// Keep a margin above that, and scale the work budget with larger depth-pyramid areas.
const MIN_HIDDEN_TRIANGLES: u64 = 524_288;
/// Bytes of one `DrawIndexedIndirect`.
const ARGS_BYTES: u64 = 20;
/// Readbacks of the arguments in flight at most.
const RING: usize = 2;

/// What GPU culling kept, over every set it culled (from the newest frame read back).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CullStats {
    /// The frame it was counted in.
    pub frame: u64,
    /// Sets culled on the GPU, and their instances (each tested against every view).
    pub sets: u32,
    pub instances: u64,
    /// Instances inside the camera's frustum, before any occlusion prediction.
    pub in_frustum: u64,
    /// Instances drawn by the initial prepass, and those recovered in its second phase.
    pub prepassed: u64,
    pub retried: u64,
    /// Instances the camera's view draws: inside its frustum and not hidden behind the prepass.
    pub drawn: u64,
    /// Instances drawn into the shadow cascades and the shelter map, over all of them.
    pub casters: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ViewsUniform {
    planes: [[f32; 4]; MAX_SLOTS * 6],
    /// Per slot, a local light's position and reach (w 0: not a local light's view).
    lights: [[f32; 4]; MAX_SLOTS],
    view: [[f32; 4]; 4],
    params: [f32; 4],
    /// x: the least a caster may look across from a local light ([`crate::lights::HERO_LEAST`]).
    local: [f32; 4],
    previous_view: [[f32; 4]; 4],
    /// Previous projection scales; z is 1 when the first phase may query that pyramid.
    previous: [f32; 4],
    /// The eye the camera's views pick levels of detail from, and the depth views' (xyz).
    eye: [f32; 4],
    depth_eye: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct SetUniform {
    sphere: [f32; 4],
    count: u32,
    args: u32,
    out: u32,
    slots: u32,
    flags: u32,
    counter: u32,
    /// Arguments between one draw's slots and the next draw's (the slots drawn, retry included).
    stride: u32,
    /// Its levels of detail (0: not an LOD set: one level, drawn whole).
    levels: u32,
    /// Per level: `until`, `within`, `fade` ([`crate::Lods::uniform`]).
    until: [[f32; 4]; MAX_LEVELS],
    /// Per level: its runs' offset from `out`, the length of one (its bound), its first draw and
    /// its draws.
    runs: [[u32; 4]; MAX_LEVELS],
    /// The size law (xyz) and the reach (w).
    size: [f32; 4],
    /// x: the distance instances give way within.
    near: [f32; 4],
}

/// How a set culled on the GPU is drawn: one level, whole, or an LOD set's levels
/// (static_mesh/lods.rs), and its draws.
pub(crate) struct CullLevels {
    /// Its levels of detail (0: not an LOD set).
    pub(crate) levels: u32,
    pub(crate) until: [[f32; 4]; MAX_LEVELS],
    pub(crate) size: [f32; 4],
    pub(crate) near: [f32; 4],
    /// Per level, at most how many instances it draws this frame (not an LOD set: all of them).
    pub(crate) bounds: [u32; MAX_LEVELS],
    /// Its draws, nearest level first: each one's level and its mesh's indices.
    pub(crate) draws: Vec<(usize, u32)>,
}

impl CullLevels {
    /// A set drawn whole, of a mesh of `index_count` indices.
    pub(crate) fn whole(count: usize, index_count: u32) -> CullLevels {
        let mut bounds = [0; MAX_LEVELS];
        bounds[0] = count as u32;
        CullLevels { levels: 0, until: [[0.0; 4]; MAX_LEVELS], size: [0.0; 4], near: [0.0; 4], bounds, draws: vec![(0, index_count)] }
    }
}

/// The camera's side of a frame's culling.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CullCamera {
    /// World → view, column-major.
    pub(crate) view: [[f32; 4]; 4],
    /// The projection's x and y scales.
    pub(crate) scale: [f32; 2],
    /// Whether the prepass is drawn this frame (and so the pyramid holds it).
    pub(crate) occlusion: bool,
    /// Real-time frames may predict initial visibility; still-image samples remain independent.
    pub(crate) temporal: bool,
    /// The eye levels of detail are picked from, and the depth views' (static_mesh/lods.rs).
    pub(crate) eye: [f32; 3],
    pub(crate) depth_eye: [f32; 3],
}

/// A cut only affects prediction's cost: the current-frame retry guarantees visibility even
/// with arbitrarily stale depth. Avoid making nearly everything a retry after a large jump.
fn history_matches(a: CullCamera, b: CullCamera) -> bool {
    let axis_dot = |row: usize| (0..3).map(|i| a.view[i][row] * b.view[i][row]).sum::<f32>();
    let eye =
        |v: [[f32; 4]; 4]| -> [f32; 3] { std::array::from_fn(|i| -(0..3).map(|j| v[i][j] * v[3][j]).sum::<f32>()) };
    let (x, y) = (eye(a.view), eye(b.view));
    axis_dot(2) > 0.85
        && axis_dot(1) > 0.85
        && (0..3).map(|i| (x[i] - y[i]).powi(2)).sum::<f32>() < 64.0
        && a.scale.iter().zip(b.scale).all(|(&x, y)| y > x * 0.67 && y < x * 1.5)
}

/// One set culled this frame.
struct Set {
    retained: usize,
    count: u32,
    sphere: [f32; 4],
    args: u32,
    out: u32,
    flags: u32,
    levels: u32,
    until: [[f32; 4]; MAX_LEVELS],
    runs: [[u32; 4]; MAX_LEVELS],
    size: [f32; 4],
    near: [f32; 4],
    /// Its draws: each one's level and its mesh's indices.
    draws: Vec<(usize, u32)>,
}

/// A culled set as its arguments are read back: its retained id, its first arguments, its
/// instances, and per draw its mesh's indices and whether it is its level's first (whose count
/// is the level's instances).
struct Laid {
    retained: usize,
    args: u32,
    count: u32,
    draws: Vec<(u32, bool)>,
}

struct Readback {
    buffer: wgpu::Buffer,
    bytes: u64,
    layout: Vec<Laid>,
    slots: u32,
    has_prepass: bool,
    temporal: bool,
    frame: u64,
    state: readback::Readback,
}

/// The pyramid of farthest depths over the prepass's view depth, one storage level each.
struct HiZ {
    size: (u32, u32),
    source: wgpu::TextureView,
    all: wgpu::TextureView,
    groups: Vec<(wgpu::BindGroup, (u32, u32))>,
    bytes: u64,
}

pub(crate) struct Culling {
    device: wgpu::Device,
    pipeline_cache: Option<wgpu::PipelineCache>,
    /// The readback this frame's arguments are copied into, if one was free.
    pending: Option<usize>,
    cull_module: std::cell::OnceCell<wgpu::ShaderModule>,
    hiz_module: std::cell::OnceCell<wgpu::ShaderModule>,
    frustum: [std::cell::OnceCell<wgpu::ComputePipeline>; 2],
    main: [std::cell::OnceCell<wgpu::ComputePipeline>; 2],
    chunks: std::cell::OnceCell<wgpu::ComputePipeline>,
    hiz_first: std::cell::OnceCell<wgpu::ComputePipeline>,
    hiz_down: std::cell::OnceCell<wgpu::ComputePipeline>,
    shared_layout: wgpu::BindGroupLayout,
    input_layout: wgpu::BindGroupLayout,
    hiz_layout: wgpu::BindGroupLayout,
    chunk_layout: wgpu::BindGroupLayout,
    /// Chunks are tested against this frame's pyramid ([`Culling::chunk_group`]).
    tests_chunks: bool,
    views: wgpu::Buffer,
    params: wgpu::Buffer,
    params_capacity: usize,
    last_params: Vec<u8>,
    args: wgpu::Buffer,
    args_capacity: usize,
    out: wgpu::Buffer,
    out_capacity: u64,
    /// The largest storage binding the device takes, bytes.
    most_bound: u64,
    /// Set counters followed by one initial-visibility flag per input instance.
    visibility: wgpu::Buffer,
    visibility_capacity: u64,
    flags_used: u32,
    camera: Option<CullCamera>,
    history: Cell<Option<CullCamera>>,
    encoded: Cell<Option<CullCamera>>,
    has_prepass: bool,
    two_phase: bool,
    hidden_triangles: u64,
    /// The arguments as each frame starts (instance counts zero), copied over them before each
    /// encoding of it (a still averaged over several encodes the frame again).
    template: wgpu::Buffer,
    last_template: Vec<u32>,
    /// Reused CPU staging buffers for `params` and `template` comparisons.
    params_scratch: Vec<u8>,
    template_scratch: Vec<u32>,
    /// A pyramid of one texel standing in until the prepass's exists.
    empty: wgpu::TextureView,
    shared: Option<wgpu::BindGroup>,
    /// Per retained set, what its dispatches bind as their input: its instances, its clusters'
    /// spheres, its picks' memory (an LOD set's; `no_state` for the others).
    inputs: HashMap<usize, (wgpu::Buffer, wgpu::Buffer, wgpu::Buffer, wgpu::BindGroup)>,
    /// Bound as the picks' memory of a set that keeps none (never written).
    no_state: wgpu::Buffer,
    sets: Vec<Set>,
    slots: u32,
    out_used: u64,
    /// Arguments this frame's sets take (each set its draws times the slots drawn).
    args_used: u32,
    hiz: Option<HiZ>,
    readbacks: Vec<Readback>,
    /// Per (retained id, draw, slot), the instances it drew in the newest frame read back.
    counts: HashMap<(usize, usize, u32), u32>,
    stats: CullStats,
    frame: u64,
}

fn storage(binding: u32, read_only: bool) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn uniform(binding: u32, dynamic: bool) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: dynamic,
            min_binding_size: None,
        },
        count: None,
    }
}

fn depth_texture(binding: u32, filterable: bool) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

fn buffer(device: &wgpu::Device, label: &str, size: u64, usage: wgpu::BufferUsages) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size: size.max(16), usage, mapped_at_creation: false })
}

const ARGS_USAGE: wgpu::BufferUsages = wgpu::BufferUsages::STORAGE
    .union(wgpu::BufferUsages::INDIRECT)
    .union(wgpu::BufferUsages::COPY_DST)
    .union(wgpu::BufferUsages::COPY_SRC);
// Tests read the culled instances back.
const OUT_USAGE: wgpu::BufferUsages = wgpu::BufferUsages::STORAGE.union(wgpu::BufferUsages::VERTEX).union(if cfg!(test) {
    wgpu::BufferUsages::COPY_SRC
} else {
    wgpu::BufferUsages::empty()
});
const READBACK_USAGE: wgpu::BufferUsages = wgpu::BufferUsages::MAP_READ.union(wgpu::BufferUsages::COPY_DST);
const TEMPLATE_USAGE: wgpu::BufferUsages = wgpu::BufferUsages::COPY_SRC.union(wgpu::BufferUsages::COPY_DST);
const PARAMS_USAGE: wgpu::BufferUsages = wgpu::BufferUsages::UNIFORM.union(wgpu::BufferUsages::COPY_DST);

impl Culling {
    /// The output buffer at most, bytes.
    fn most_out(&self) -> u64 {
        MAX_OUT_BYTES.min(self.most_bound)
    }

    fn draw_slots(&self) -> u32 {
        self.slots + u32::from(self.two_phase)
    }

    pub(crate) fn two_phase(&self) -> bool {
        self.two_phase && !self.sets.is_empty()
    }

    pub(crate) fn needs_depth(&self) -> bool {
        !self.sets.is_empty() && self.camera.is_some_and(|c| c.occlusion)
    }

    pub(crate) fn invalidate_history(&self) {
        self.history.set(None);
        self.encoded.set(None);
    }

    pub(crate) fn new(device: &wgpu::Device, pipeline_cache: Option<wgpu::PipelineCache>) -> Culling {
        let layout = |label, entries: &[wgpu::BindGroupLayoutEntry]| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some(label), entries })
        };
        let shared_layout = layout(
            "cull",
            &[
                uniform(0, false),
                storage(1, false),
                storage(2, false),
                depth_texture(3, false),
                uniform(4, true),
                storage(5, false),
            ],
        );
        let input_layout = layout("cull input", &[storage(0, true), storage(1, true), storage(2, false)]);
        let hiz_layout = layout(
            "depth pyramid",
            &[
                depth_texture(0, false),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: wgpu::TextureFormat::R32Float,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                    count: None,
                },
            ],
        );
        let chunk_layout =
            layout("chunk cull", &[uniform(0, false), depth_texture(3, false), storage(6, true), storage(7, false)]);
        let empty = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("empty depth pyramid"),
                size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::R32Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&wgpu::TextureViewDescriptor::default());
        Culling {
            device: device.clone(),
            pipeline_cache,
            pending: None,
            cull_module: std::cell::OnceCell::new(),
            hiz_module: std::cell::OnceCell::new(),
            chunks: std::cell::OnceCell::new(),
            frustum: [std::cell::OnceCell::new(), std::cell::OnceCell::new()],
            main: [std::cell::OnceCell::new(), std::cell::OnceCell::new()],
            hiz_first: std::cell::OnceCell::new(),
            hiz_down: std::cell::OnceCell::new(),
            views: buffer(device, "cull views", size_of::<ViewsUniform>() as u64, PARAMS_USAGE),
            params: buffer(device, "cull sets", SET_STRIDE, PARAMS_USAGE),
            params_capacity: 1,
            last_params: Vec::new(),
            args: buffer(device, "cull draws", ARGS_BYTES, ARGS_USAGE),
            args_capacity: 1,
            out: buffer(device, "culled instances", size_of::<MeshInstance>() as u64, OUT_USAGE),
            out_capacity: 1,
            most_bound: device.limits().max_storage_buffer_binding_size,
            visibility: buffer(
                device,
                "cull initial visibility",
                16,
                wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
            ),
            visibility_capacity: 4,
            flags_used: 0,
            camera: None,
            history: Cell::new(None),
            encoded: Cell::new(None),
            has_prepass: false,
            two_phase: false,
            hidden_triangles: 0,
            template: buffer(device, "cull draws as they start", ARGS_BYTES, TEMPLATE_USAGE),
            last_template: Vec::new(),
            params_scratch: Vec::new(),
            template_scratch: Vec::new(),
            empty,
            shared: None,
            inputs: HashMap::new(),
            no_state: buffer(device, "no levels of detail picked", 16, wgpu::BufferUsages::STORAGE),
            sets: Vec::new(),
            slots: 0,
            out_used: 0,
            args_used: 0,
            hiz: None,
            readbacks: Vec::new(),
            counts: HashMap::new(),
            stats: CullStats::default(),
            frame: 0,
            shared_layout,
            input_layout,
            hiz_layout,
            chunk_layout,
            tests_chunks: false,
        }
    }

    /// Whether chunks are tested against the pyramid this frame: `drawn`, where the frame has
    /// chunks and draws a prepass. Said before [`Culling::finish`].
    pub(crate) fn test_chunks(&mut self, drawn: bool) -> bool {
        self.tests_chunks = drawn && self.hiz.is_some() && self.camera.is_some_and(|c| c.occlusion);
        self.tests_chunks
    }

    /// What tests the chunks `chunks` (cull.wgsl `Chunks`) binds, writing into their `commands`; with the
    /// pyramid it was made over, as long as which it holds.
    pub(crate) fn chunk_group(
        &self,
        chunks: &wgpu::Buffer,
        commands: &wgpu::Buffer,
    ) -> Option<(wgpu::TextureView, wgpu::BindGroup)> {
        let hiz = &self.hiz.as_ref()?.all;
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("chunk cull"),
            layout: &self.chunk_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: self.views.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(hiz) },
                wgpu::BindGroupEntry { binding: 6, resource: chunks.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 7, resource: commands.as_entire_binding() },
            ],
        });
        Some((hiz.clone(), group))
    }

    /// Whether the pyramid is still the one `view` sees.
    pub(crate) fn pyramid_is(&self, view: &wgpu::TextureView) -> bool {
        self.hiz.as_ref().is_some_and(|h| h.all == *view)
    }

    fn chunk_pipeline(&self) -> &wgpu::ComputePipeline {
        self.chunks
            .get_or_init(|| self.compute_pipeline(self.cull_shader(), &[Some(&self.chunk_layout)], "cs_chunks", &[]))
    }

    fn compute_pipeline(
        &self,
        module: &wgpu::ShaderModule,
        layouts: &[Option<&wgpu::BindGroupLayout>],
        entry: &str,
        constants: &[(&str, f64)],
    ) -> wgpu::ComputePipeline {
        let layout = self.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(entry),
            bind_group_layouts: layouts,
            immediate_size: 0,
        });
        self.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(entry),
            layout: Some(&layout),
            module,
            entry_point: Some(entry),
            compilation_options: wgpu::PipelineCompilationOptions { constants, ..Default::default() },
            cache: self.pipeline_cache.as_ref(),
        })
    }

    pub(crate) fn prewarm(&self) {
        for clustered in 0..2 {
            self.frustum_pipeline(clustered);
            self.main_pipeline(clustered);
        }
        self.hiz_first_pipeline();
        self.hiz_down_pipeline();
        self.chunk_pipeline();
    }

    fn cull_shader(&self) -> &wgpu::ShaderModule {
        self.cull_module
            .get_or_init(|| crate::tier::shader_module(&self.device, crate::Tier::High, "cull", crate::Variant::FULL))
    }

    fn hiz_shader(&self) -> &wgpu::ShaderModule {
        self.hiz_module
            .get_or_init(|| crate::tier::shader_module(&self.device, crate::Tier::High, "hiz", crate::Variant::FULL))
    }

    fn frustum_pipeline(&self, clustered: usize) -> &wgpu::ComputePipeline {
        self.frustum[clustered].get_or_init(|| {
            let cull_layouts = [Some(&self.shared_layout), Some(&self.input_layout)];
            self.compute_pipeline(self.cull_shader(), &cull_layouts, "cs_frustum", &[("clustered", clustered as f64)])
        })
    }

    fn main_pipeline(&self, clustered: usize) -> &wgpu::ComputePipeline {
        self.main[clustered].get_or_init(|| {
            let cull_layouts = [Some(&self.shared_layout), Some(&self.input_layout)];
            self.compute_pipeline(self.cull_shader(), &cull_layouts, "cs_main", &[("clustered", clustered as f64)])
        })
    }

    fn hiz_first_pipeline(&self) -> &wgpu::ComputePipeline {
        self.hiz_first
            .get_or_init(|| self.compute_pipeline(self.hiz_shader(), &[Some(&self.hiz_layout)], "cs_hiz_first", &[]))
    }

    fn hiz_down_pipeline(&self) -> &wgpu::ComputePipeline {
        self.hiz_down
            .get_or_init(|| self.compute_pipeline(self.hiz_shader(), &[Some(&self.hiz_layout)], "cs_hiz_down", &[]))
    }

    /// A frame's culling starts, over `slots` view slots (see the module docs); `has_prepass` says
    /// whether the last slot is the prepass's copy of the camera frustum.
    pub(crate) fn begin(&mut self, slots: usize, has_prepass: bool, camera: CullCamera) {
        assert!(slots <= MAX_SLOTS, "more views than GPU culling has slots for");
        self.sets.clear();
        self.slots = slots as u32;
        self.has_prepass = has_prepass;
        self.out_used = 0;
        self.args_used = 0;
        self.flags_used = 0;
        self.camera = Some(camera);
        self.encoded.set(None);
        let threshold = self
            .hiz
            .as_ref()
            .map_or(MIN_HIDDEN_TRIANGLES, |h| MIN_HIDDEN_TRIANGLES.max(2 * h.size.0 as u64 * h.size.1 as u64));
        self.two_phase = has_prepass
            && camera.temporal
            && camera.occlusion
            && self.hidden_triangles >= threshold
            && self.history.get().is_some_and(|previous| history_matches(previous, camera));
        self.pending = None;
        self.frame += 1;
    }

    /// Cull the instances of `set` (its own buffer `instances`) this frame, drawn as `levels`
    /// say (an LOD set's levels, remembering its picks in `state`; or whole); its mesh's sphere
    /// is the set's (centre, radius, mesh space). Its index among this frame's culled sets, or None
    /// when the output buffer is full or the set's instances are more than a binding holds.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn add(
        &mut self,
        device: &wgpu::Device,
        retained: usize,
        instances: &wgpu::Buffer,
        clusters: Option<&Clusters>,
        state: Option<&wgpu::Buffer>,
        set: &InstanceSet,
        levels: CullLevels,
    ) -> Option<usize> {
        let count = set.len();
        // The shader never reads cluster bounds below the threshold. Bind an existing storage
        // buffer there so small sets need no cluster allocation or upload.
        let clusters = if count >= MIN_CLUSTERED_INSTANCES {
            &clusters.expect("large retained sets have GPU cluster bounds").0.buffer
        } else {
            instances
        };
        let state = state.unwrap_or(&self.no_state);
        // Per level, its runs (one per slot, each as long as its bound) after the last level's.
        let stride = self.draw_slots();
        let mut runs = [[0u32; 4]; MAX_LEVELS];
        let mut need = 0u64;
        for (l, run) in runs.iter_mut().enumerate().take((levels.levels as usize).max(1)) {
            let first = levels.draws.iter().position(|&(level, _)| level == l).unwrap_or(0);
            let draws = levels.draws.iter().filter(|&&(level, _)| level == l).count();
            // A level that draws nothing (an impostor's, in a set of the other parts) has no run.
            let bound = if draws == 0 { 0 } else { levels.bounds[l] };
            *run = [need as u32, bound, first as u32, draws as u32];
            need += bound as u64 * stride as u64;
        }
        let size = size_of::<MeshInstance>() as u64;
        if (self.out_used + need) * size > self.most_out() || count as u64 * size > self.most_bound {
            return None;
        }
        if self.inputs.get(&retained).is_none_or(|(b, c, s, _)| b != instances || c != clusters || s != state) {
            // (A buffer grown past what its set holds may be larger than a binding: the set is not.)
            let bound = |buffer| {
                let size = wgpu::BufferSize::new(wgpu::Buffer::size(buffer).min(self.most_bound / 16 * 16));
                wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer, offset: 0, size })
            };
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("cull input"),
                layout: &self.input_layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: bound(instances) },
                    wgpu::BindGroupEntry { binding: 1, resource: bound(clusters) },
                    wgpu::BindGroupEntry { binding: 2, resource: bound(state) },
                ],
            });
            self.inputs.insert(retained, (instances.clone(), clusters.clone(), state.clone(), group));
        }
        let (c, r) = set.local_bounds;
        self.sets.push(Set {
            retained,
            count: count as u32,
            sphere: [c[0], c[1], c[2], r],
            args: self.args_used,
            out: self.out_used as u32,
            flags: self.flags_used,
            levels: levels.levels,
            until: levels.until,
            runs,
            size: levels.size,
            near: levels.near,
            draws: levels.draws,
        });
        self.args_used += self.sets.last().unwrap().draws.len() as u32 * stride;
        self.out_used += need;
        self.flags_used += count as u32;
        Some(self.sets.len() - 1)
    }

    /// Forget a released set's input.
    pub(crate) fn forget(&mut self, retained: usize) {
        self.inputs.remove(&retained);
    }

    /// The frame's sets are in: write their parameters, reset their draws, the views (`planes`
    /// per slot) and the camera's side.
    pub(crate) fn finish(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        views: &[crate::visibility::MeshView],
        margin: f32,
    ) {
        if self.sets.is_empty() && !self.tests_chunks {
            return;
        }
        let mut grown = false;
        if self.sets.len() > self.params_capacity {
            self.params_capacity = self.sets.len().next_power_of_two();
            self.params = buffer(device, "cull sets", self.params_capacity as u64 * SET_STRIDE, PARAMS_USAGE);
            self.last_params.clear();
            grown = true;
        }
        let slots = self.args_used as usize;
        if slots > self.args_capacity {
            self.args_capacity = slots.next_power_of_two();
            self.args = buffer(device, "cull draws", self.args_capacity as u64 * ARGS_BYTES, ARGS_USAGE);
            self.template = buffer(device, "cull draws as they start", self.args_capacity as u64 * ARGS_BYTES, TEMPLATE_USAGE);
            self.last_template.clear();
            grown = true;
        }
        if self.out_used > self.out_capacity {
            let most = self.most_out() / size_of::<MeshInstance>() as u64;
            self.out_capacity = self.out_used.next_power_of_two().min(most);
            self.out = buffer(device, "culled instances", self.out_capacity * size_of::<MeshInstance>() as u64, OUT_USAGE);
            grown = true;
        }
        let visibility_words = self.params_capacity as u64 + self.flags_used as u64;
        if self.two_phase && visibility_words > self.visibility_capacity {
            self.visibility_capacity = visibility_words.next_power_of_two();
            self.visibility = buffer(
                device,
                "cull initial visibility",
                self.visibility_capacity * 4,
                wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
            );
            grown = true;
        }
        if grown || self.shared.is_none() {
            self.rebind(device);
        }
        self.params_scratch.clear();
        self.params_scratch.resize(self.sets.len() * SET_STRIDE as usize, 0);
        self.template_scratch.clear();
        self.template_scratch.reserve(slots * 5);
        for (i, set) in self.sets.iter().enumerate() {
            let uniform = SetUniform {
                sphere: set.sphere,
                count: set.count,
                args: set.args,
                out: set.out,
                slots: self.slots,
                flags: self.params_capacity as u32 + set.flags,
                counter: i as u32,
                stride: self.draw_slots(),
                levels: set.levels,
                until: set.until,
                runs: set.runs,
                size: set.size,
                near: set.near,
            };
            let at = i * SET_STRIDE as usize;
            self.params_scratch[at..at + size_of::<SetUniform>()].copy_from_slice(bytemuck::bytes_of(&uniform));
            for &(_, index_count) in &set.draws {
                for _ in 0..self.draw_slots() {
                    self.template_scratch.extend_from_slice(&[index_count, 0, 0, 0, 0]);
                }
            }
        }
        if self.last_params != self.params_scratch {
            uploads::write_buffer(queue, &self.params, 0, &self.params_scratch);
            self.last_params.clear();
            self.last_params.extend_from_slice(&self.params_scratch);
        }
        if self.last_template != self.template_scratch {
            uploads::write_buffer(queue, &self.template, 0, bytemuck::cast_slice(&self.template_scratch));
            self.last_template.clear();
            self.last_template.extend_from_slice(&self.template_scratch);
        }
        let mut uniform = ViewsUniform::zeroed();
        for (slot, view) in views.iter().take(MAX_SLOTS).enumerate() {
            uniform.planes[slot * 6..slot * 6 + 6].copy_from_slice(&view.planes());
            uniform.lights[slot] = view.light;
        }
        uniform.local = [crate::lights::HERO_LEAST, 0.0, 0.0, 0.0];
        let camera = self.camera.unwrap();
        uniform.view = camera.view;
        uniform.params = [camera.scale[0], camera.scale[1], margin, if camera.occlusion { 1.0 } else { 0.0 }];
        uniform.eye = [camera.eye[0], camera.eye[1], camera.eye[2], 0.0];
        uniform.depth_eye = [camera.depth_eye[0], camera.depth_eye[1], camera.depth_eye[2], 0.0];
        uniform.previous[3] = if self.has_prepass { 1.0 } else { 0.0 };
        if self.two_phase {
            let previous = self.history.get().unwrap();
            uniform.previous_view = previous.view;
            uniform.previous = [previous.scale[0], previous.scale[1], 1.0, 1.0];
        }
        uploads::write_buffer(queue, &self.views, 0, bytemuck::bytes_of(&uniform));
        if !self.sets.is_empty() {
            self.reserve();
        }
    }

    fn rebind(&mut self, device: &wgpu::Device) {
        let hiz = self.hiz.as_ref().map_or(&self.empty, |h| &h.all);
        self.shared = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("cull"),
            layout: &self.shared_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: self.views.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: self.args.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: self.out.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(hiz) },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &self.params,
                        offset: 0,
                        size: wgpu::BufferSize::new(size_of::<SetUniform>() as u64),
                    }),
                },
                wgpu::BindGroupEntry { binding: 5, resource: self.visibility.as_entire_binding() },
            ],
        }));
    }

    /// Build the pyramid over `source` (the prepass's colour target: view depth in alpha) of
    /// `size`, unless it is built over it already.
    pub(crate) fn ensure_hiz(&mut self, device: &wgpu::Device, source: &wgpu::TextureView, size: (u32, u32)) {
        if self.hiz.as_ref().is_some_and(|h| h.size == size && h.source == *source) {
            return;
        }
        self.invalidate_history();
        let levels = 32 - size.0.max(size.1).max(1).leading_zeros();
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("depth pyramid"),
            size: wgpu::Extent3d { width: size.0.max(1), height: size.1.max(1), depth_or_array_layers: 1 },
            mip_level_count: levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING,
            view_formats: &[],
        });
        let level = |l: u32| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                base_mip_level: l,
                mip_level_count: Some(1),
                ..Default::default()
            })
        };
        let mut groups = Vec::new();
        let mut bytes = 0;
        let (mut w, mut h) = (size.0.max(1), size.1.max(1));
        for l in 0..levels {
            let below = if l == 0 { source.clone() } else { level(l - 1) };
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("depth pyramid level"),
                layout: &self.hiz_layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&below) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&level(l)) },
                ],
            });
            groups.push((group, (w, h)));
            bytes += w as u64 * h as u64 * 4;
            (w, h) = (w.div_ceil(2), h.div_ceil(2));
        }
        let all = texture.create_view(&wgpu::TextureViewDescriptor::default());
        // The old pyramid goes (gpu.rs, *What is let go is destroyed*): `rebind` binds the new.
        if let Some(old) = self.hiz.replace(HiZ { size, source: source.clone(), all, groups, bytes }) {
            old.all.texture().destroy();
        }
        self.rebind(device);
    }

    /// Bytes the pyramid takes on the GPU.
    pub(crate) fn walk(&self, walk: &mut crate::memory::Walk) {
        use crate::GpuUse::{Meshes, Targets};
        for buffer in [&self.views, &self.params, &self.args, &self.out, &self.template, &self.visibility, &self.no_state] {
            walk.buffer(Meshes, buffer);
        }
        for (buffer, clusters, _, _) in self.inputs.values() {
            walk.buffer(Meshes, buffer);
            walk.buffer(Meshes, clusters);
        }
        for readback in &self.readbacks {
            walk.buffer(Meshes, &readback.buffer);
        }
        walk.view(Targets, &self.empty);
        if let Some(hiz) = &self.hiz {
            walk.view(Targets, &hiz.all);
        }
    }

    pub(crate) fn hiz_bytes(&self) -> u64 {
        self.hiz.as_ref().map_or(0, |h| h.bytes)
    }

    fn dispatch(&self, pass: &mut wgpu::ComputePass, main: bool) {
        let Some(shared) = &self.shared else { return };
        let mut previous = None;
        for (i, set) in self.sets.iter().enumerate() {
            let Some((_, _, _, input)) = self.inputs.get(&set.retained) else { continue };
            let clustered = usize::from(set.count as usize >= MIN_CLUSTERED_INSTANCES);
            if previous != Some(clustered) {
                let pipeline = if main { self.main_pipeline(clustered) } else { self.frustum_pipeline(clustered) };
                pass.set_pipeline(pipeline);
                previous = Some(clustered);
            }
            pass.set_bind_group(0, shared, &[(i as u64 * SET_STRIDE) as u32]);
            pass.set_bind_group(1, input, &[]);
            pass.dispatch_workgroups(set.count.div_ceil(WORKGROUP), 1, 1);
        }
    }

    /// Every slot but the camera's, before the shadow maps. When only the camera slot exists
    /// (`slots <= 1`, no shadows and no prepass), skips the compute pass completely.
    pub(crate) fn encode_frustum(&self, encoder: &mut wgpu::CommandEncoder, profiler: &crate::timing::Profiler) {
        if self.sets.is_empty() {
            return;
        }
        let bytes = self.args_used as u64 * ARGS_BYTES;
        encoder.copy_buffer_to_buffer(&self.template, 0, &self.args, 0, bytes);
        if self.two_phase {
            encoder.clear_buffer(&self.visibility, 0, Some((self.params_capacity as u64 + self.flags_used as u64) * 4));
        }
        if self.slots <= 1 {
            return;
        }
        let stamp = profiler.pass("cull");
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("cull"),
            timestamp_writes: stamp.as_ref().map(crate::timing::Stamp::compute),
        });
        self.dispatch(&mut pass, false);
    }

    /// The camera's slot, after the prepass (whose depth `occlusion` says the pyramid is to be
    /// built from first), and the camera's chunks (their group, and how many); then the arguments
    /// are copied for reading back.
    pub(crate) fn encode_main(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        profiler: &crate::timing::Profiler,
        occlusion: bool,
        chunks: Option<(&wgpu::BindGroup, u32)>,
    ) {
        if self.sets.is_empty() && chunks.is_none() {
            return;
        }
        let stamp = profiler.pass("cull");
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("occlusion cull"),
                timestamp_writes: stamp.as_ref().map(crate::timing::Stamp::compute),
            });
            if occlusion && self.camera.is_some_and(|c| c.occlusion) {
                self.build_hiz(&mut pass);
                if !self.two_phase && self.hiz.is_some() {
                    self.encoded.set(self.camera);
                }
            }
            self.dispatch(&mut pass, true);
            if let Some((group, count)) = chunks {
                pass.set_pipeline(self.chunk_pipeline());
                pass.set_bind_group(0, group, &[]);
                pass.dispatch_workgroups(count.div_ceil(WORKGROUP), 1, 1);
            }
        }
        if let Some(readback) = self.pending.map(|i| &self.readbacks[i]).filter(|r| r.state.is_reserved()) {
            let bytes = self.args_used as u64 * ARGS_BYTES;
            encoder.copy_buffer_to_buffer(&self.args, 0, &readback.buffer, 0, bytes);
            if self.two_phase {
                encoder.copy_buffer_to_buffer(&self.visibility, 0, &readback.buffer, bytes, self.sets.len() as u64 * 4);
            }
            readback.state.recorded();
        }
    }

    fn build_hiz(&self, pass: &mut wgpu::ComputePass) {
        if let Some(hiz) = &self.hiz {
            for (l, (group, (w, h))) in hiz.groups.iter().enumerate() {
                pass.set_pipeline(if l == 0 { self.hiz_first_pipeline() } else { self.hiz_down_pipeline() });
                pass.set_bind_group(0, group, &[]);
                pass.dispatch_workgroups(w.div_ceil(8), h.div_ceil(8), 1);
            }
        }
    }

    /// After the retry's depth has been drawn, keep the complete pyramid for prediction of the
    /// next frame. Recording it is not enough: its camera becomes history only on submission.
    pub(crate) fn encode_complete(&self, encoder: &mut wgpu::CommandEncoder, profiler: &crate::timing::Profiler) {
        if !self.two_phase() {
            return;
        }
        let stamp = profiler.pass("cull");
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("complete depth pyramid"),
            timestamp_writes: stamp.as_ref().map(crate::timing::Stamp::compute),
        });
        self.build_hiz(&mut pass);
        self.encoded.set(self.camera);
    }

    /// Reserve a free readback for this frame's arguments (none free: this frame is not read).
    fn reserve(&mut self) {
        for readback in &self.readbacks {
            readback.state.release();
        }
        self.pending = None;
        let bytes = self.args_used as u64 * ARGS_BYTES + if self.two_phase { self.sets.len() as u64 * 4 } else { 0 };
        let index = match self.readbacks.iter().position(|r| r.state.is_free()) {
            Some(i) => i,
            None if self.readbacks.len() < RING => {
                self.readbacks.push(Readback {
                    buffer: buffer(&self.device, "cull draws read back", 16, READBACK_USAGE),
                    bytes: 0,
                    layout: Vec::new(),
                    slots: 0,
                    has_prepass: false,
                    temporal: false,
                    frame: 0,
                    state: readback::Readback::new(),
                });
                self.readbacks.len() - 1
            }
            None => return,
        };
        let readback = &mut self.readbacks[index];
        if readback.buffer.size() < bytes {
            readback.buffer = buffer(&self.device, "cull draws read back", bytes.next_power_of_two(), READBACK_USAGE);
        }
        readback.bytes = bytes;
        readback.layout = self
            .sets
            .iter()
            .map(|s| Laid {
                retained: s.retained,
                args: s.args,
                count: s.count,
                draws: s
                    .draws
                    .iter()
                    .enumerate()
                    .map(|(d, &(level, indices))| (indices, d == s.runs[level][2] as usize))
                    .collect(),
            })
            .collect();
        readback.slots = self.slots;
        readback.has_prepass = self.has_prepass;
        readback.temporal = self.two_phase;
        readback.frame = self.frame;
        readback.state.reserve();
        self.pending = Some(index);
    }

    /// The frame was submitted: ask for its counts back.
    pub(crate) fn submitted(&self) {
        // Never predict from an older pyramid across a gap in occlusion work.
        self.history.set(self.encoded.take());
        for readback in &self.readbacks {
            readback.state.map(&readback.buffer, ..readback.bytes);
        }
    }

    /// Take in whatever counts have come back, without waiting.
    pub(crate) fn collect(&mut self, device: &wgpu::Device) {
        readback::poll(device, self.readbacks.iter().map(|r| &r.state));
        for readback in &self.readbacks {
            let Some(words) = readback
                .state
                .take(&readback.buffer, ..readback.bytes, |b| bytemuck::cast_slice::<u8, u32>(b).to_vec())
            else {
                continue;
            };
            if readback.frame > self.stats.frame && !words.is_empty() {
                let (counts, stats, hidden) = tally(
                    &words,
                    &readback.layout,
                    readback.slots,
                    readback.has_prepass,
                    readback.frame,
                    readback.temporal,
                );
                self.counts = counts;
                self.stats = stats;
                self.hidden_triangles = hidden;
            }
        }
    }

    /// What a set's draw `draw` in `slot` drew, as last read back (None: not yet known).
    pub(crate) fn drawn(&self, retained: usize, draw: usize, slot: u32) -> Option<u32> {
        self.counts.get(&(retained, draw, slot)).copied()
    }

    pub(crate) fn stats(&self) -> CullStats {
        self.stats
    }

    /// Draw `draw` of this frame's culled set `set` in `slot`: its instances (the output
    /// buffer, the start and length in bytes of its level's run) and the offset of its arguments
    /// in [`Culling::args`].
    pub(crate) fn draw_parts(&self, set: usize, slot: u32, draw: usize) -> (&wgpu::Buffer, u64, u64, u64) {
        let s = &self.sets[set];
        let run = s.runs[s.draws[draw].0];
        let size = size_of::<MeshInstance>() as u64;
        let start = (s.out as u64 + run[0] as u64 + slot as u64 * run[1] as u64) * size;
        (&self.out, start, run[1] as u64 * size, (s.args + draw as u32 * self.draw_slots() + slot) as u64 * ARGS_BYTES)
    }

    pub(crate) fn args(&self) -> &wgpu::Buffer {
        &self.args
    }

    /// At most how many instances draw `draw` of this frame's culled set `set` draws (its
    /// level's bound; all of a set drawn whole).
    pub(crate) fn bound(&self, set: usize, draw: usize) -> u32 {
        let s = &self.sets[set];
        s.runs[s.draws[draw].0][1]
    }
}

/// The counts in the arguments read back (`words`, five per draw) laid out as `layout`, `slots`
/// per draw (and the retry's, `temporal`); after the arguments, with `temporal`, each set's
/// count of instances in the camera's frustum. Per draw, the instances it drew; the stats count
/// each level's instances once (by its first draw), and the triangles the prepass hid as if
/// they were of each set's first draw.
#[allow(clippy::type_complexity)]
fn tally(
    words: &[u32],
    layout: &[Laid],
    slots: u32,
    has_prepass: bool,
    frame: u64,
    temporal: bool,
) -> (HashMap<(usize, usize, u32), u32>, CullStats, u64) {
    let mut counts = HashMap::new();
    let mut stats = CullStats { frame, sets: layout.len() as u32, ..CullStats::default() };
    let mut hidden = 0;
    let draw_slots = slots + u32::from(temporal);
    let args_total: usize = layout.iter().map(|l| l.draws.len()).sum::<usize>() * draw_slots as usize;
    let word = |draw: u32, slot: u32| words.get(((draw + slot) * 5 + 1) as usize).copied();
    for (i, laid) in layout.iter().enumerate() {
        let count = laid.count;
        stats.instances += count as u64;
        let levels = laid.draws.iter().enumerate().filter(|(_, (_, first))| *first);
        let at = |d: usize| laid.args + d as u32 * draw_slots;
        let in_slot = |slot: u32| -> u32 {
            levels.clone().map(|(d, _)| word(at(d), slot).unwrap_or(0).min(count)).sum::<u32>().min(count)
        };
        let frustum = if temporal {
            words.get(args_total * 5 + i).copied().unwrap_or(0).min(count)
        } else if has_prepass {
            in_slot(slots - 1)
        } else {
            in_slot(0)
        };
        stats.in_frustum += frustum as u64;
        let indices = laid.draws.first().map_or(0, |d| d.0);
        hidden += frustum.saturating_sub(in_slot(0)) as u64 * (indices / 3) as u64;
        for (d, &(_, first)) in laid.draws.iter().enumerate() {
            for slot in 0..draw_slots {
                let Some(n) = word(at(d), slot) else { continue };
                let n = n.min(count);
                counts.insert((laid.retained, d, slot), n);
                if !first {
                    continue;
                }
                if slot == 0 {
                    stats.drawn += n as u64;
                } else if has_prepass && slot + 1 == slots {
                    stats.prepassed += n as u64;
                } else if slot == slots {
                    stats.retried += n as u64;
                } else {
                    stats.casters += n as u64;
                }
            }
        }
    }
    (counts, stats, hidden)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn laid(retained: usize, args: u32, count: u32, indices: u32) -> Laid {
        Laid { retained, args, count, draws: vec![(indices, true)] }
    }

    #[test]
    fn counts_are_read_per_slot() {
        // Two sets of three slots: the camera's, one cascade, the prepass's frustum.
        let words = [
            30, 4, 0, 0, 0, 30, 9, 0, 0, 0, 30, 6, 0, 0, 0, //
            12, 0, 0, 0, 0, 12, 2, 0, 0, 0, 12, 99, 0, 0, 0,
        ];
        let (counts, stats, hidden) = tally(&words, &[laid(7, 0, 10, 30), laid(9, 3, 5, 12)], 3, true, 4, false);
        assert_eq!(hidden, 40);
        assert_eq!(counts[&(7, 0, 0)], 4);
        assert_eq!(counts[&(9, 0, 2)], 5, "never more than the set holds");
        assert_eq!(
            stats,
            CullStats {
                frame: 4,
                sets: 2,
                instances: 15,
                in_frustum: 11,
                prepassed: 11,
                retried: 0,
                drawn: 4,
                casters: 11
            }
        );
    }

    #[test]
    fn temporal_counts_separate_frustum_initial_and_retry() {
        // Main, cascade, initial prepass, retry, followed by the full-frustum counter.
        let words = [30, 7, 0, 0, 0, 30, 9, 0, 0, 0, 30, 2, 0, 0, 0, 30, 5, 0, 0, 0, 10];
        let (counts, stats, hidden) = tally(&words, &[laid(7, 0, 10, 30)], 3, true, 8, true);
        assert_eq!((counts[&(7, 0, 2)], counts[&(7, 0, 3)]), (2, 5));
        assert_eq!((stats.in_frustum, stats.prepassed, stats.retried, stats.drawn, stats.casters), (10, 2, 5, 7, 9));
        assert_eq!(hidden, 30);
    }

    #[test]
    fn an_lod_sets_levels_are_counted_once_each_and_its_draws_apart() {
        // Three draws of two slots: level 0's one mesh, level 1's two (the second counts the
        // same instances again).
        let words = [
            12, 3, 0, 0, 0, 12, 1, 0, 0, 0, //
            30, 4, 0, 0, 0, 30, 2, 0, 0, 0, //
            6, 4, 0, 0, 0, 6, 2, 0, 0, 0,
        ];
        let set = Laid { retained: 5, args: 0, count: 10, draws: vec![(12, true), (30, true), (6, false)] };
        let (counts, stats, _) = tally(&words, &[set], 2, true, 1, false);
        assert_eq!((counts[&(5, 1, 0)], counts[&(5, 2, 0)], counts[&(5, 0, 1)]), (4, 4, 1));
        assert_eq!((stats.drawn, stats.prepassed, stats.in_frustum), (7, 3, 3));
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "cull/gpu_tests.rs"]
mod gpu_tests;

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "cull/bench.rs"]
mod bench;
