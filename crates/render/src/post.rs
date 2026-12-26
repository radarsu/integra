//! The lens: what the camera does to the light before the grade (see `post.wgsl`).
//!
//! - **The eye's adaptation** ([`Exposure`]), at `High`: the HDR image is metered on the GPU
//!   every frame (a centre-weighted luminance histogram, `exposure.wgsl`) and the exposure
//!   corrected towards a key, part of the way, within limits, over time: stepping out of a dark
//!   interior into sunlight the picture is too bright for a moment and settles; walking into
//!   shade it opens up more slowly. The correction is over the grade's own exposure
//!   ([`crate::Grade::exposure`]), which stays the anchor a biome is tuned at; within limits it
//!   only evens out what the grade could not foresee, so a night stays dark and a lantern-lit
//!   street does not turn to day. At `Fallback` (no compute) the grade's exposure is drawn as it
//!   is.
//! - **Bright coloured light keeps its hue**: past the top of the exposed range AgX's curve,
//!   taken per channel, runs every channel to white, so a lantern at dusk would read as a white
//!   blot. Above a point (`HIGHLIGHT_FROM_EV` in `tone.wgsl`) the brightest channel is taken
//!   through the curve with the others kept in proportion to it, blended in towards the top of
//!   the range by `HIGHLIGHT_HUE`: lanterns, lit windows and braziers pale towards white and stay
//!   amber, while everything a surface lit by day reflects is AgX's own. Vivid light (its
//!   weakest channel a small share of its strongest: a flame, a chakra glow) keeps all of its hue
//!   at the top (`VIVID_HUE`), so a bright fire stays orange longer rather than going salmon.
//! - **The night's grade is the dark-adapted eye's** ([`Grade::night`](crate::Grade::night)):
//!   dim light is greyed and cooled, light bright enough for the cones (fire, lamps, windows,
//!   lightning) keeps its colour (`night_dim` in `tone.wgsl`).
//! - **The look**: what follows AgX's tone curve (`look.wgsl`), baked at `High` into a 3D table
//!   from the grade's few numbers whenever they change (per biome and per time of day, as the
//!   game hands them over), so the data stays those numbers and a richer look costs no more per
//!   pixel. `Fallback` evaluates the same function per pixel.
//! - **Depth of field** ([`Focus`]): for still images only (scenery and photo shots), never in
//!   play; image renderers draw it, a surface renderer ignores it.
//! - **Bloom**: the light above a soft knee (in exposed luminance, so it tracks the eye), spread
//!   and put back in place of what it took ([`BLOOM_THRESHOLD`], [`BLOOM_KNEE`]): lanterns at dusk
//!   glow, a sunlit wall does not.
//! - **Sun shafts** ([`Shafts`]), while the volumetric light is drawn: what blooms round the sun
//!   dragged out away from it across the picture, so whatever stands before it throws a shaft,
//!   however far off (the volume holds only the air near by: `air.rs`).

use crate::math::{Mat4, Vec3};
use crate::{Tex, UniformBuffer};
use bytemuck::{Pod, Zeroable};
use crate::uploads;
use integra_math::vec::normalize_or_zero;

/// How the eye adapts ([`Lens::exposure`]): the game hands it a biome's (its air's `lens`), or
/// the default.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Exposure {
    /// Meter the scene and correct the exposure (where the tier can: `High`).
    pub auto: bool,
    /// Stops added to the metered correction (+1 doubles the light).
    pub bias: f32,
    /// How much of the way to the key the correction goes (0: none, 1: all of it).
    pub strength: f32,
    /// The most the eye brightens, and darkens, the picture (stops).
    pub brighten: f32,
    pub darken: f32,
    /// How fast it adapts to a brighter scene, and to a darker one (per second: the share of the
    /// way left that is gone after a second grows with it).
    pub adapt_brighter: f32,
    pub adapt_darker: f32,
}

impl Exposure {
    /// The eye as the renderer adapts it unless told otherwise.
    pub const DEFAULT: Exposure = Exposure {
        auto: true,
        bias: 0.0,
        strength: 0.35,
        brighten: 1.5,
        darken: 1.5,
        adapt_brighter: 1.2,
        adapt_darker: 3.0,
    };

    /// No adaptation: the grade's exposure as it is.
    pub const OFF: Exposure = Exposure { auto: false, ..Exposure::DEFAULT };
}

impl Default for Exposure {
    fn default() -> Exposure {
        Exposure::DEFAULT
    }
}

/// Depth of field for a still ([`Lens::focus`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Focus {
    /// What is sharp, metres from the eye.
    pub distance: f32,
    /// How strongly what is not is blurred: the blur, in pixels at 1080 lines, of what is
    /// infinitely far.
    pub aperture: f32,
}

/// The lens of a frame ([`crate::Frame::lens`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lens {
    pub exposure: Exposure,
    /// Depth of field, drawn by image renderers only (stills); `None` in play.
    pub focus: Option<Focus>,
}

impl Lens {
    /// Play: the eye adapting as by default, everything in focus.
    pub const PLAY: Lens = Lens { exposure: Exposure::DEFAULT, focus: None };
}

impl Default for Lens {
    fn default() -> Lens {
        Lens::PLAY
    }
}

/// Bloom's threshold, in exposed luminance (what tone mapping maps to mid-grey is far below it).
pub(crate) const BLOOM_THRESHOLD: f32 = 0.95;
/// Bloom's soft knee below the threshold, as a share of it.
pub(crate) const BLOOM_KNEE: f32 = 0.7;

/// How strong the sun's shafts are in the clearest air, and how much stronger in a mist that glows
/// with it ([`crate::Fog::sun_glow`]).
const SHAFTS: f32 = 0.017;
const SHAFTS_MIST: f32 = 0.072;
/// How far off the picture (screen heights) the sun may stand and still throw shafts into it.
const SHAFTS_OFF: f32 = 0.45;

/// The sun shafts over a picture seen by `view_proj` from `eye` (post.wgsl `fs_shafts`): where the sun
/// is on it (uv), how strong they are and the picture's shape. Strength 0: none, the sun behind the
/// camera, too far off the picture, or the moon.
pub(crate) fn shafts(view_proj: &Mat4, eye: Vec3, lighting: &crate::Lighting, aspect: f32) -> [f32; 4] {
    let toward = normalize_or_zero(lighting.sun.direction);
    let p = [eye[0] + toward[0], eye[1] + toward[1], eye[2] + toward[2], 1.0];
    let at: [f32; 4] = std::array::from_fn(|row| (0..4).map(|column| view_proj.0[column][row] * p[column]).sum());
    if at[3] <= 1e-3 || lighting.sun.intensity <= 0.0 {
        return [0.0; 4];
    }
    let uv = [at[0] / at[3] * 0.5 + 0.5, 0.5 - at[1] / at[3] * 0.5];
    let off = |x: f32| (x - x.clamp(0.0, 1.0)).abs();
    let fade = (1.0 - off(uv[0]).max(off(uv[1]) / aspect.max(1e-3)) * aspect / SHAFTS_OFF).clamp(0.0, 1.0);
    let strength = (SHAFTS + SHAFTS_MIST * lighting.fog.sun_glow) * (1.0 - lighting.grade.night) * fade * fade;
    [uv[0], uv[1], strength, aspect]
}

/// The metered luminance's range (log2 of exposed luminance): the histogram's lowest bin and its
/// span.
const METER_FLOOR: f32 = -12.0;
const METER_SPAN: f32 = 16.0;
/// The exposed luminance the eye corrects towards: middle grey.
const KEY: f32 = 0.18;
/// The shares of the histogram's weight left out of the mean: its darkest, and its brightest.
const TRIM_DARK: f32 = 0.1;
const TRIM_BRIGHT: f32 = 0.05;
/// Pixels between the meter's samples, each way.
const METER_STRIDE: u32 = 4;
/// Workgroup size of `cs_histogram`, each way.
const HISTOGRAM_GROUP: u32 = 16;
/// The look table's lattice, per channel.
const LOOK_SIZE: u32 = 32;

/// The bilateral grid of the scene's luminance ([`Settings::local_exposure`](crate::Settings::local_exposure),
/// exposure.wgsl `cs_local`): its tiles across and down, and its levels of brightness over the
/// meter's span (two stops apart: the contrast within that is a surface's own, and kept).
const LOCAL_GRID: [u32; 3] = [40, 24, 8];
/// How far the shade is lifted towards the picture's mean, and what is bright held back, as shares of
/// the stops between them.
const LOCAL_SHADE: f32 = 0.42;
const LOCAL_BRIGHT: f32 = 0.22;

/// The composite's uniform for it (`post.local`).
pub(crate) const LOCAL_EXPOSURE: [f32; 4] = [LOCAL_SHADE, LOCAL_BRIGHT, METER_FLOOR, METER_SPAN];
/// The longest step between metered frames the eye adapts over (seconds): a frame after a pause
/// adapts as if after this.
const LONGEST_STEP: f32 = 0.25;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Meter {
    range: [f32; 4],
    aim: [f32; 4],
    limits: [f32; 4],
    trim: [f32; 4],
}

/// The lens at `High`: the meter, the adapted exposure and the look table, with the bind group
/// the post module's group 1 (`lens_high.wgsl`) reads. Its compute pipelines compile lazily on
/// first actual use (`OnceCell`).
pub(crate) struct LensGpu {
    pub(crate) group: wgpu::BindGroup,
    device: wgpu::Device,
    pipeline_cache: Option<wgpu::PipelineCache>,
    adapted: Tex,
    look: wgpu::TextureView,
    look_texture: wgpu::Texture,
    histogram: wgpu::Buffer,
    meter: UniformBuffer,
    compute_layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    shader: std::cell::OnceCell<wgpu::ShaderModule>,
    histogram_pipeline: std::cell::OnceCell<wgpu::ComputePipeline>,
    adapt_pipeline: std::cell::OnceCell<wgpu::ComputePipeline>,
    look_pipeline: std::cell::OnceCell<wgpu::ComputePipeline>,
    /// Each part of the picture exposed by its own light ([`LOCAL_GRID`]; a single texel without).
    pub(crate) local: bool,
    grid_texture: wgpu::Texture,
    grid: wgpu::TextureView,
    local_pipeline: std::cell::OnceCell<wgpu::ComputePipeline>,
    /// Over each image metered: the scene's HDR image, or each history (made anew with the targets).
    compute_groups: Vec<wgpu::BindGroup>,
    /// The saturation the look table was baked for.
    baked: Option<f32>,
    /// The frame time last metered, to adapt over the time since.
    last_time: Option<f32>,
    /// The correction was set to none (adaptation off) and is still none.
    neutral: bool,
}

/// How much `grade.saturation` must drift before the 32³ 3D look table is re-baked: prevents
/// weather's smooth desaturation from dispatching a 3D LUT compute bake on every single frame.
const LOOK_EPSILON: f32 = 0.005;

/// How the lens meters a frame ([`LensGpu::prepare`]).
pub(crate) struct Metering {
    pub(crate) auto: bool,
    pub(crate) exposure: Exposure,
    /// The grade's exposure, as a factor.
    pub(crate) grade: f32,
    pub(crate) saturation: f32,
    /// Transient sky flash (0..1, e.g. lightning): dampens downward adaptation so a brief flash
    /// never pumps the exposure dark on the frames right after it.
    pub(crate) flash: f32,
    /// The frame's time, seconds; `None` adapts at once (a still).
    pub(crate) time: Option<f32>,
}

/// The resources [`lens_layout`] binds: the adapted exposure, the look table and the luminance grid.
pub(crate) const LENS_BINDINGS: usize = 3;

/// The post module's group 1 at `High` (`lens_high.wgsl`).
pub(crate) fn lens_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    let fragment = |binding, dimension| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: dimension,
            multisampled: false,
        },
        count: None,
    };
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("lens"),
        entries: &[
            fragment(0, wgpu::TextureViewDimension::D2),
            fragment(1, wgpu::TextureViewDimension::D3),
            fragment(2, wgpu::TextureViewDimension::D3),
        ],
    })
}

impl LensGpu {
    /// Its textures, for [`Renderer::footprint`](crate::Renderer::footprint).
    pub(crate) fn textures(&self) -> [&wgpu::Texture; 3] {
        [&self.adapted.texture, &self.look_texture, &self.grid_texture]
    }

    pub(crate) fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layout: &wgpu::BindGroupLayout,
        pipeline_cache: Option<wgpu::PipelineCache>,
        local: bool,
    ) -> LensGpu {
        let float = wgpu::TextureSampleType::Float { filterable: true };
        let storage = |binding, dimension| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::StorageTexture {
                access: wgpu::StorageTextureAccess::WriteOnly,
                format: wgpu::TextureFormat::Rgba16Float,
                view_dimension: dimension,
            },
            count: None,
        };
        let compute_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("meter"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        sample_type: float,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: false },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                storage(2, wgpu::TextureViewDimension::D2),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                storage(4, wgpu::TextureViewDimension::D3),
                storage(5, wgpu::TextureViewDimension::D3),
            ],
        });
        let adapted = {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("adapted exposure"),
                size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba16Float,
                usage: wgpu::TextureUsages::STORAGE_BINDING
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            Tex { texture, view }
        };
        write_neutral(queue, &adapted.texture);
        let table = |label, [width, height, depth_or_array_layers]: [u32; 3]| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width, height, depth_or_array_layers },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D3,
                format: wgpu::TextureFormat::Rgba16Float,
                usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
        };
        let look_texture = table("look table", [LOOK_SIZE; 3]);
        let grid_texture = table("luminance grid", if local { LOCAL_GRID } else { [1; 3] });
        let grid = grid_texture.create_view(&wgpu::TextureViewDescriptor::default());
        let look = look_texture.create_view(&wgpu::TextureViewDescriptor::default());
        let histogram = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("exposure histogram"),
            // The bins, then the correction, whether it was metered and the mean it was at.
            size: (64 + 3) * 4,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        let meter = UniformBuffer::new(device, "meter", size_of::<Meter>() as u64);
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("lens"),
            layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&adapted.view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&look) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&grid) },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("meter"),
            bind_group_layouts: &[Some(&compute_layout)],
            immediate_size: 0,
        });
        LensGpu {
            group,
            device: device.clone(),
            pipeline_cache,
            adapted,
            look,
            look_texture,
            histogram,
            meter,
            compute_layout,
            pipeline_layout,
            shader: std::cell::OnceCell::new(),
            histogram_pipeline: std::cell::OnceCell::new(),
            adapt_pipeline: std::cell::OnceCell::new(),
            look_pipeline: std::cell::OnceCell::new(),
            local,
            grid_texture,
            grid,
            local_pipeline: std::cell::OnceCell::new(),
            compute_groups: Vec::new(),
            baked: None,
            last_time: None,
            neutral: true,
        }
    }

    pub(crate) fn prewarm(&self) {
        self.look_pipeline.get_or_init(|| self.compute_pipeline("cs_look"));
        self.histogram_pipeline.get_or_init(|| self.compute_pipeline("cs_histogram"));
        self.adapt_pipeline.get_or_init(|| self.compute_pipeline("cs_adapt"));
        if self.local {
            self.local_pipeline.get_or_init(|| self.compute_pipeline("cs_local"));
        }
    }

    fn compute_pipeline(&self, entry: &str) -> wgpu::ComputePipeline {
        let module = self.shader.get_or_init(|| {
            crate::tier::shader_module(&self.device, crate::Tier::High, "exposure", crate::Variant::FULL)
        });
        self.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(entry),
            layout: Some(&self.pipeline_layout),
            module,
            entry_point: Some(entry),
            compilation_options: Default::default(),
            cache: self.pipeline_cache.as_ref(),
        })
    }

    /// Meter the scene's HDR image from now on, one of `metered` a frame (they are made anew with
    /// the targets: the scene's, or each history temporal anti-aliasing resolves it into).
    pub(crate) fn bind(&mut self, device: &wgpu::Device, metered: &[&wgpu::TextureView]) {
        self.compute_groups = metered.iter().map(|hdr| self.meter_group(device, hdr)).collect();
    }

    fn meter_group(&self, device: &wgpu::Device, hdr: &wgpu::TextureView) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("meter"),
            layout: &self.compute_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(hdr) },
                wgpu::BindGroupEntry { binding: 1, resource: self.histogram.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&self.adapted.view) },
                wgpu::BindGroupEntry { binding: 3, resource: self.meter.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(&self.look) },
                wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(&self.grid) },
            ],
        })
    }

    /// Before the frame is encoded: what [`LensGpu::encode`] does for it (bake the look table if
    /// the grade changed it, meter the scene and adapt), with the meter's uniform written; or the
    /// correction set to none, where the eye does not adapt.
    pub(crate) fn prepare(&mut self, queue: &wgpu::Queue, metering: &Metering) -> LensWork {
        let e = &metering.exposure;
        let dt = match (metering.time, self.last_time) {
            (Some(now), Some(then)) => (now - then).clamp(0.0, LONGEST_STEP),
            _ => 0.0,
        };
        let instant = metering.time.is_none() || self.last_time.is_none();
        self.last_time = if metering.auto { metering.time } else { None };
        // Dampen downward exposure adaptation during brief sky flashes (lightning) so the eye
        // never pumps dark right after a 50 ms flash.
        let flash_hold = (1.0 - metering.flash.clamp(0.0, 1.0) * 3.0).clamp(0.05, 1.0);
        let meter = Meter {
            range: [METER_FLOOR, METER_SPAN, dt, if instant { 1.0 } else { 0.0 }],
            aim: [metering.grade, KEY, e.strength.clamp(0.0, 1.0), e.bias],
            limits: [e.brighten.max(0.0), e.darken.max(0.0), e.adapt_brighter.max(0.0), e.adapt_darker.max(0.0) * flash_hold],
            trim: [TRIM_DARK, TRIM_BRIGHT, METER_STRIDE as f32, metering.saturation],
        };
        self.meter.write(queue, 0, bytemuck::bytes_of(&meter));
        let bake = self.baked.is_none_or(|b| (b - metering.saturation).abs() >= LOOK_EPSILON);
        if bake {
            self.baked = Some(metering.saturation);
        }
        if !metering.auto && !self.neutral {
            write_neutral(queue, &self.adapted.texture);
        }
        self.neutral = !metering.auto;
        LensWork { bake, meter: metering.auto }
    }

    /// After the scene, before bloom and the composite: the work [`LensGpu::prepare`] decided on,
    /// metering the `metered`th image bound, of `size`.
    pub(crate) fn encode(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        profiler: &crate::timing::Profiler,
        size: (u32, u32),
        work: LensWork,
        metered: usize,
    ) {
        let Some(group) = self.compute_groups.get(metered) else { return };
        if work.bake {
            let look = self.look_pipeline.get_or_init(|| self.compute_pipeline("cs_look"));
            let stamp = profiler.pass("look table");
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("look table"),
                timestamp_writes: stamp.as_ref().map(crate::timing::Stamp::compute),
            });
            pass.set_pipeline(look);
            pass.set_bind_group(0, group, &[]);
            let groups = LOOK_SIZE.div_ceil(4);
            pass.dispatch_workgroups(groups, groups, groups);
        }
        if work.meter {
            let histogram = self.histogram_pipeline.get_or_init(|| self.compute_pipeline("cs_histogram"));
            let adapt = self.adapt_pipeline.get_or_init(|| self.compute_pipeline("cs_adapt"));
            let stamp = profiler.pass("exposure");
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("exposure"),
                timestamp_writes: stamp.as_ref().map(crate::timing::Stamp::compute),
            });
            pass.set_bind_group(0, group, &[]);
            pass.set_pipeline(histogram);
            let samples = (size.0.div_ceil(METER_STRIDE), size.1.div_ceil(METER_STRIDE));
            pass.dispatch_workgroups(samples.0.div_ceil(HISTOGRAM_GROUP), samples.1.div_ceil(HISTOGRAM_GROUP), 1);
            pass.set_pipeline(adapt);
            pass.dispatch_workgroups(1, 1, 1);
            if self.local {
                pass.set_pipeline(self.local_pipeline.get_or_init(|| self.compute_pipeline("cs_local")));
                pass.dispatch_workgroups(LOCAL_GRID[0], LOCAL_GRID[1], 1);
            }
        }
    }
}

/// What the lens does on the GPU for a frame ([`LensGpu::prepare`]).
#[derive(Clone, Copy)]
pub(crate) struct LensWork {
    /// Bake the look table.
    pub(crate) bake: bool,
    /// Meter the scene and adapt.
    pub(crate) meter: bool,
}

/// A correction of none: the factor 1, as a half float.
fn write_neutral(queue: &wgpu::Queue, texture: &wgpu::Texture) {
    const ONE: u16 = 0x3c00;
    uploads::write_texture(queue, 
        texture.as_image_copy(),
        bytemuck::cast_slice(&[ONE, 0, 0, ONE]),
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(8), rows_per_image: Some(1) },
        wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
    );
}

impl LensGpu {
    pub(crate) fn walk(&self, walk: &mut crate::memory::Walk) {
        for texture in self.textures() {
            walk.texture(crate::GpuUse::Tables, texture);
        }
        walk.buffer(crate::GpuUse::Frame, &self.histogram);
        walk.buffer(crate::GpuUse::Frame, &self.meter);
    }
}
