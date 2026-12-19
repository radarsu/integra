//! Water at [`Tier::High`](crate::Tier::High) with screen-space reflections on
//! ([`Settings::reflections`](crate::Settings::reflections)): drawn over what the opaque scene
//! left, not blended into it.
//!
//! ```text
//! scene (opaque, sky, patches)            depth and light stored
//!   ─► copy of the scene's light          what the water refracts and reflects
//!   ─► depth pyramid (compute)            1 / view depth (multisampled: a pixel's nearest
//!                                         sample, and its farthest apart), the nearest per texel
//!                                         down the levels
//!   ─► reflections (half or full size)    the water drawn once more: each pixel's reflected ray
//!                                         marched through the pyramid (hierarchically: whole
//!                                         cells in front of everything are skipped), what it
//!                                         meets taken from the copy, and how far to trust it;
//!                                         texels no water shows through are left untraced
//!   ─► wet band, then the water           over the scene, in its own pass with what is drawn
//!                                         after it (particles, weather, guides)
//! ```
//!
//! The water itself (shaders/water_high.wgsl) refracts the copy by its slope, absorbs and scatters
//! along the way through it with depth (Beer–Lambert, per channel, from the frame's
//! [`WaterOptics`]), lights its bed with caustics where the sun reaches it, reflects what the
//! trace found and the sky (the atmosphere's) where it found nothing (the screen's edges, what is
//! off it), and adds the key light's glints (where the trace found nothing: what it found hides
//! the sun's mirror image too), the local lights' streaks and foam where anything
//! meets it (the depth of water under each pixel is the scene's own depth, so piles, hulls and
//! shores alike). The surface rises and falls with a swell sized by the optics. The wet band
//! darkens what stands just over the waterline near the water, with a film where the swell laps.
//!
//! **Thin things and half rate.** Each pixel of water takes its reflection from the trace's texels
//! around it, weighted by a tent, leaving out those no water showed through (hidden behind a post,
//! a reed or a wall, or off the mesh: [`NOTHING_TRACED`]); a texel is traced wherever the water
//! shows through any of the scene's pixels under it. So nothing in front of the water rims itself
//! with the sky's light, a reflection traced at half resolution shows no blocks, and rays that hit
//! and miss by turns under the ripples blend into a broken reflection rather than a speckle. Over a
//! multisampled scene the water reads what lies under it from each pixel's farthest sample, so
//! water showing past a blade of grass over part of a pixel is shaded by its bed, not taken for
//! the shore (foam) or hidden; the trace meets a pixel's nearest, so foliage and thin posts stay
//! whole in the water.
//! The glints widen by how much the surface's normal turns across a pixel (geometric specular
//! anti-aliasing), so ripples finer than a few pixels soften the sun's and the lamps' streaks
//! rather than breaking them into flickering pixels.
//!
//! Without reflections, and at `Fallback`, water is the static mesh module's own: blended over the
//! scene, reflecting an analytic sky over an imagined shore. Depth is read only through the view's
//! inverse, so the depth buffer's convention is never assumed.

use bytemuck::{Pod, Zeroable};
use crate::uploads;

/// Screen-space reflections on water (`High` only; needs float targets).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize), serde(rename_all = "camelCase"))]
pub enum Reflections {
    /// Water blended over the scene, reflecting the sky (as at `Fallback`).
    #[default]
    Off,
    /// Traced at half the scene's resolution per side.
    Half,
    /// Traced at the scene's resolution.
    Full,
}

/// How a body of water looks: its colour in depth and how it moves. Drawing only. Read with
/// [`Reflections`] on; without them water keeps its vertex colours.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WaterOptics {
    /// Light absorbed per metre of water, linear RGB (Beer–Lambert): what tints the bed with depth.
    pub absorption: [f32; 3],
    /// Light scattered per metre, linear RGB: the water's own glow and how soon it hides the bed.
    pub scattering: [f32; 3],
    /// How far the bed seen through the surface shifts per unit of its slope, metres.
    pub refraction: f32,
    /// How bright the caustics on a lit bed are (0: none).
    pub caustics: f32,
    /// The swell's height, metres (0: still), and its wavelength, metres.
    pub swell: f32,
    pub swell_length: f32,
    /// The wind's ripples, as a share of what the wind would raise.
    pub ripples: f32,
    /// How much foam laps where the water meets the shore and what stands in it, 0..1.
    pub foam: f32,
    /// How deep the foam reaches into the water, metres.
    pub foam_reach: f32,
    /// How high over the waterline what stands at it is wet, metres (0: no wet band), and how
    /// much darker it is there, 0..1.
    pub wet_height: f32,
    pub wet_darkening: f32,
}

impl WaterOptics {
    /// Clear fresh water under a light breeze.
    pub const CLEAR: WaterOptics = WaterOptics {
        absorption: [0.35, 0.09, 0.05],
        scattering: [0.02, 0.03, 0.035],
        refraction: 0.25,
        caustics: 0.6,
        swell: 0.02,
        swell_length: 14.0,
        ripples: 1.0,
        foam: 0.4,
        foam_reach: 0.12,
        wet_height: 0.25,
        wet_darkening: 0.35,
    };
}

impl Default for WaterOptics {
    fn default() -> Self {
        WaterOptics::CLEAR
    }
}

/// The pyramid's format: one float, 1 / view depth.
const HIZ_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Float;
/// Levels of the pyramid at most (its finest included).
const HIZ_LEVELS: u32 = 7;
/// What the trace writes: linear light weighted by its trust, and the trust.
pub(crate) const REFLECTIONS_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// The reflections where no water was drawn into them (water_high.wgsl's `NOTHING_TRACED`): left
/// out of what the water reconstructs, as hidden texels are.
pub(crate) const NOTHING_TRACED: wgpu::Color = wgpu::Color { r: 0.0, g: 0.0, b: 0.0, a: -1.0 };
/// Steps a reflected ray takes at most, per [`Reflections`] rate.
const TRACE_STEPS_HALF: u32 = 48;
const TRACE_STEPS_FULL: u32 = 72;
/// How far a reflected ray is marched, metres.
const TRACE_DISTANCE: f32 = 300.0;
/// How thick what a ray meets is taken to be (near the eye; more further away), metres.
const TRACE_THICKNESS: f32 = 0.6;
/// How far from the water's own point a surface may be and still be wet by it, metres.
const BAND_REACH: f32 = 6.0;
/// Compute workgroup side (water_hiz.wgsl).
const GROUP: u32 = 8;

/// The water's uniform (water_high.wgsl's `WaterParams`).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct WaterUniform {
    absorption: [f32; 4],
    scattering: [f32; 4],
    waves: [f32; 4],
    shore: [f32; 4],
    trace: [f32; 4],
    size: [f32; 4],
}

/// The water pipelines' group 1 (water_high.wgsl).
pub(crate) fn mesh_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    let stages = wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT;
    let texture = |binding, filterable| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: stages,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    };
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("water"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: stages,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            texture(1, false),
            texture(2, true),
            texture(3, true),
            wgpu::BindGroupLayoutEntry {
                binding: 4,
                visibility: stages,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
            texture(5, false),
        ],
    })
}

/// The depth pyramid's passes (compiled lazily on first water reflection) and what every frame's water shares.
pub(crate) struct WaterPasses {
    device: wgpu::Device,
    pipeline_cache: Option<wgpu::PipelineCache>,
    depth_layouts: [wgpu::BindGroupLayout; 2],
    hiz_layout: wgpu::BindGroupLayout,
    /// The scene's depth into the pyramid's finest level, single-sampled and multisampled.
    depth_passes: [std::cell::OnceCell<wgpu::ComputePipeline>; 2],
    hiz_pass: std::cell::OnceCell<wgpu::ComputePipeline>,
    uniform: wgpu::Buffer,
    sampler: wgpu::Sampler,
    /// What the trace reads in place of its own result while it writes it.
    stand_in: wgpu::TextureView,
}

/// The water's targets and bind groups, sized to the scene.
pub(crate) struct FrameWater {
    size: (u32, u32),
    reflections_size: (u32, u32),
    levels: u32,
    /// The copy of the scene's light the water reads.
    pub(crate) copy: wgpu::Texture,
    /// The depth pyramid the trace marches (its levels are bound in the groups).
    hiz: wgpu::Texture,
    /// Over a multisampled scene, 1 / view depth of each pixel's farthest sample: where the water
    /// shows in a pixel, what lies under it (single-sampled, the pyramid's finest level is bound).
    farthest: Option<wgpu::Texture>,
    pub(crate) reflections: wgpu::TextureView,
    pub(crate) reflections_depth: wgpu::TextureView,
    depth_group: wgpu::BindGroup,
    multisampled: bool,
    hiz_groups: Vec<(wgpu::BindGroup, (u32, u32))>,
    /// Group 1 of the trace (its own result stood in), and of the band and the water.
    pub(crate) trace_group: wgpu::BindGroup,
    pub(crate) shade_group: wgpu::BindGroup,
}

impl WaterPasses {
    pub(crate) fn new(device: &wgpu::Device, pipeline_cache: Option<wgpu::PipelineCache>) -> WaterPasses {
        let compute = wgpu::ShaderStages::COMPUTE;
        let storage = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: compute,
            ty: wgpu::BindingType::StorageTexture {
                access: wgpu::StorageTextureAccess::WriteOnly,
                format: HIZ_FORMAT,
                view_dimension: wgpu::TextureViewDimension::D2,
            },
            count: None,
        };
        let depth_layout = |multisampled: bool| {
            let mut entries = vec![
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: compute,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: compute,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled,
                    },
                    count: None,
                },
                storage(2),
            ];
            // Over a multisampled scene, each pixel's farthest sample too.
            if multisampled {
                entries.push(storage(5));
            }
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("water depth"), entries: &entries })
        };
        let depth_layouts = [depth_layout(false), depth_layout(true)];
        let hiz_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("water depth pyramid"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: compute,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                storage(4),
            ],
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("water"),
            size: size_of::<WaterUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("water"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let stand_in = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("water reflections stand-in"),
                size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: REFLECTIONS_FORMAT,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&Default::default());
        WaterPasses {
            device: device.clone(),
            pipeline_cache,
            depth_layouts,
            hiz_layout,
            depth_passes: [std::cell::OnceCell::new(), std::cell::OnceCell::new()],
            hiz_pass: std::cell::OnceCell::new(),
            uniform,
            sampler,
            stand_in,
        }
    }

    pub(crate) fn depth_pipelines(&self, multisampled: bool) -> (&wgpu::ComputePipeline, &wgpu::ComputePipeline) {
        let ms = usize::from(multisampled);
        let depth = self.depth_passes[ms].get_or_init(|| {
            let label = if multisampled { "water depth msaa" } else { "water depth" };
            self.compute_pipeline(label, "water_depth", &self.depth_layouts[ms])
        });
        let hiz = self.hiz_pass.get_or_init(|| self.compute_pipeline("water depth", "water_hiz", &self.hiz_layout));
        (depth, hiz)
    }

    fn compute_pipeline(
        &self,
        module_label: &str,
        entry: &str,
        layout: &wgpu::BindGroupLayout,
    ) -> wgpu::ComputePipeline {
        let module =
            crate::tier::shader_module(&self.device, crate::Tier::High, module_label, crate::tier::Variant::FULL);
        let pipeline_layout = self.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(entry),
            bind_group_layouts: &[Some(layout)],
            immediate_size: 0,
        });
        self.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(entry),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some(entry),
            compilation_options: Default::default(),
            cache: self.pipeline_cache.as_ref(),
        })
    }

    /// The targets and groups for a scene of `size` whose light is in `format` and whose depth is
    /// `depth` (multisampled or not), traced at `reflections` (not [`Reflections::Off`]).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn frame(
        &self,
        device: &wgpu::Device,
        mesh_layout: &wgpu::BindGroupLayout,
        view: wgpu::BindGroupEntry<'_>,
        depth: &wgpu::TextureView,
        multisampled: bool,
        size: (u32, u32),
        format: wgpu::TextureFormat,
        reflections: Reflections,
    ) -> FrameWater {
        let size = (size.0.max(1), size.1.max(1));
        let levels = HIZ_LEVELS.min(32 - size.0.max(size.1).leading_zeros());
        let hiz = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("water depth pyramid"),
            size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
            mip_level_count: levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: HIZ_FORMAT,
            usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let level = |i: u32| {
            hiz.create_view(&wgpu::TextureViewDescriptor {
                base_mip_level: i,
                mip_level_count: Some(1),
                ..Default::default()
            })
        };
        let level_views: Vec<wgpu::TextureView> = (0..levels).map(level).collect();
        let all_levels = hiz.create_view(&Default::default());
        let farthest = multisampled.then(|| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some("water depth farthest"),
                size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: HIZ_FORMAT,
                usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
        });
        let farthest_view = match &farthest {
            Some(texture) => texture.create_view(&Default::default()),
            None => level(0),
        };
        let mut depth_entries = vec![view, texture_entry(1, depth), texture_entry(2, &level_views[0])];
        if farthest.is_some() {
            depth_entries.push(texture_entry(5, &farthest_view));
        }
        let depth_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("water depth"),
            layout: &self.depth_layouts[multisampled as usize],
            entries: &depth_entries,
        });
        let hiz_groups = (1..levels as usize)
            .map(|i| {
                let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("water depth pyramid"),
                    layout: &self.hiz_layout,
                    entries: &[texture_entry(3, &level_views[i - 1]), texture_entry(4, &level_views[i])],
                });
                (group, ((size.0 >> i).max(1), (size.1 >> i).max(1)))
            })
            .collect();
        let copy = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("water scene copy"),
            size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let copy_view = copy.create_view(&Default::default());
        let reflections_size = match reflections {
            Reflections::Full => size,
            _ => (size.0.div_ceil(2), size.1.div_ceil(2)),
        };
        let target = |label, format, usage| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width: reflections_size.0,
                        height: reflections_size.1,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        };
        let attachment = wgpu::TextureUsages::RENDER_ATTACHMENT;
        let reflections_view =
            target("water reflections", REFLECTIONS_FORMAT, attachment | wgpu::TextureUsages::TEXTURE_BINDING);
        let reflections_depth = target("water reflections depth", super::DEPTH_FORMAT, attachment);
        let mesh_group = |reflected: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("water"),
                layout: mesh_layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: self.uniform.as_entire_binding() },
                    texture_entry(1, &all_levels),
                    texture_entry(2, &copy_view),
                    texture_entry(3, reflected),
                    wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                    texture_entry(5, &farthest_view),
                ],
            })
        };
        let trace_group = mesh_group(&self.stand_in);
        let shade_group = mesh_group(&reflections_view);
        FrameWater {
            size,
            reflections_size,
            levels,
            copy,
            hiz,
            farthest,
            reflections: reflections_view,
            reflections_depth,
            depth_group,
            multisampled,
            hiz_groups,
            trace_group,
            shade_group,
        }
    }

    /// This frame's water uniform: `optics` traced at `reflections` over `frame`.
    pub(crate) fn write(
        &self,
        queue: &wgpu::Queue,
        frame: &FrameWater,
        optics: &WaterOptics,
        reflections: Reflections,
    ) {
        let o = optics;
        let steps = if reflections == Reflections::Full { TRACE_STEPS_FULL } else { TRACE_STEPS_HALF };
        let [a, s] = [o.absorption, o.scattering].map(|c| c.map(|v| v.max(0.0)));
        let uniform = WaterUniform {
            absorption: [a[0], a[1], a[2], o.refraction.max(0.0)],
            scattering: [s[0], s[1], s[2], o.caustics.max(0.0)],
            waves: [o.swell.max(0.0), o.swell_length.max(0.5), o.ripples.max(0.0), o.foam.clamp(0.0, 1.0)],
            shore: [o.wet_height.max(0.0), o.wet_darkening.clamp(0.0, 1.0), BAND_REACH, o.foam_reach.max(0.0)],
            trace: [(frame.levels - 1) as f32, steps as f32, TRACE_DISTANCE, TRACE_THICKNESS],
            size: [
                frame.size.0 as f32,
                frame.size.1 as f32,
                frame.reflections_size.0 as f32,
                frame.reflections_size.1 as f32,
            ],
        };
        uploads::write_buffer(queue, &self.uniform, 0, bytemuck::bytes_of(&uniform));
    }

    /// The scene's depth into the pyramid and down its levels.
    pub(crate) fn encode_depth(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        frame: &FrameWater,
        stamp: Option<&crate::timing::Stamp>,
    ) {
        let (depth_pipe, hiz_pipe) = self.depth_pipelines(frame.multisampled);
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("water depth"),
            timestamp_writes: stamp.map(crate::timing::Stamp::compute),
        });
        pass.set_pipeline(depth_pipe);
        pass.set_bind_group(0, &frame.depth_group, &[]);
        pass.dispatch_workgroups(frame.size.0.div_ceil(GROUP), frame.size.1.div_ceil(GROUP), 1);
        pass.set_pipeline(hiz_pipe);
        for (group, size) in &frame.hiz_groups {
            pass.set_bind_group(0, group, &[]);
            pass.dispatch_workgroups(size.0.div_ceil(GROUP), size.1.div_ceil(GROUP), 1);
        }
    }
}

fn texture_entry(binding: u32, view: &wgpu::TextureView) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry { binding, resource: wgpu::BindingResource::TextureView(view) }
}

impl WaterPasses {
    pub(crate) fn walk(&self, walk: &mut crate::memory::Walk) {
        walk.buffer(crate::GpuUse::Frame, &self.uniform);
        walk.view(crate::GpuUse::Tables, &self.stand_in);
    }
}

impl FrameWater {
    /// Free its textures now (gpu.rs, *What is let go is destroyed*).
    pub(crate) fn destroy(&self) {
        self.copy.destroy();
        self.hiz.destroy();
        if let Some(farthest) = &self.farthest {
            farthest.destroy();
        }
        self.reflections.texture().destroy();
        self.reflections_depth.texture().destroy();
    }

    pub(crate) fn walk(&self, walk: &mut crate::memory::Walk) {
        use crate::GpuUse::Targets;
        walk.texture(Targets, &self.copy);
        walk.texture(Targets, &self.hiz);
        if let Some(farthest) = &self.farthest {
            walk.texture(Targets, farthest);
        }
        walk.view(Targets, &self.reflections);
        walk.view(Targets, &self.reflections_depth);
    }
}
