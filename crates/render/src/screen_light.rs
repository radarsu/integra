//! The light of what is on screen ([`Settings::bounce`](crate::Settings::bounce),
//! [`Settings::surface_reflections`](crate::Settings::surface_reflections), `High`): surfaces lit and
//! mirrored by one another, from the last frame's picture.
//!
//! The picture each frame ends its scene with (resolved, under temporal anti-aliasing) is kept at
//! half the scene's resolution with its levels. The next frame reads it where each point was then
//! (`SceneUniform::previous`):
//!
//! - **Bounced light** ([`ScreenDetail`]): between the prepass and the scene, screen_gather.wgsl
//!   walks a few slices of each half-resolution pixel's hemisphere through the prepass's depth and
//!   gathers what the surfaces there show the picture to throw this way, with the ambient occlusion
//!   the same arcs make (in occlusion.wgsl's place, which is not built then) and the contact shadows. The
//!   light takes the hidden sky's place: `shade_surface` adds it to the ambient light it darkens. As
//!   the picture holds last frame's bounced light, the light goes on bouncing from frame to frame.
//! - **Reflections**: every surface glossy enough marches the ray it mirrors through the same depth
//!   where it is shaded (screen_light.wgsl `screen_reflection`), and takes the picture where the
//!   ray meets it, blurred by its roughness and the distance. Rays that find nothing (off the
//!   screen, behind something) reflect the sky's environment (`environment.rs`) as far as the probes
//!   see it.
//!
//! All of it is one texture array, which takes the place of the occlusion target in the scene's
//! group 0 ([`layer`]): the scene's fragment stage has no sampled texture to spare.
//!
//! A frame with nothing to go on from (the first, a cut: [`Seen::cut`]) draws without, and a still
//! draws one frame more than its samples, for the picture its samples read.

use std::cell::OnceCell;

use bytemuck::{Pod, Zeroable};

use crate::gpu::{Tex, UniformBuffer};
use crate::math::Mat4;
use crate::pipelines::{sampler_entry, texture_entry, uniform_entry};
use crate::settings::ScreenDetail;
use crate::temporal::Seen;
use crate::tier::{self, Tier, Variant};

/// The shader module (`tier.rs`).
pub(crate) const MODULE: &str = "screen light";
/// What every layer is stored as, and what they are gathered into.
pub(crate) const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// The most levels the picture keeps (fewer where it is small).
const LEVELS: u32 = 6;
/// Frames of one unchanged scene before what bounces in it has settled (`Renderer::keeps`).
pub(crate) const SETTLES: u32 = 8;
/// How far light is gathered from, and how thick a surface is taken to be, metres.
const REACH: f32 = 7.0;
const THICKNESS: f32 = 0.45;
/// What the visibility is raised to, for the occlusion's strength at its fullest.
const OCCLUSION_POWER: f32 = 1.35;

/// The array's layers.
pub(crate) mod layer {
    /// The occlusion, the prepass's depth and the contact shadows, as without the light on screen.
    pub(crate) const OCCLUSION: u32 = 0;
    pub(crate) const BOUNCE: u32 = 1;
    pub(crate) const PICTURE: u32 = 2;
    pub(crate) const COUNT: u32 = 3;
}

impl ScreenDetail {
    /// The slices through a point's hemisphere, and the steps each way along one.
    fn slices(self) -> [f32; 2] {
        match self {
            ScreenDetail::Off => [0.0, 0.0],
            ScreenDetail::Low => [1.0, 6.0],
            ScreenDetail::High => [2.0, 8.0],
        }
    }

    /// A reflected ray's steps, and the roughest surface that sends one.
    pub(crate) fn reflection(self) -> [f32; 2] {
        match self {
            ScreenDetail::Off => [0.0, 0.0],
            ScreenDetail::Low => [14.0, 0.45],
            ScreenDetail::High => [28.0, 0.7],
        }
    }
}

/// screen_gather.wgsl's `Gather`.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GatherUniform {
    lens: [f32; 4],
    previous: [[f32; 4]; 4],
    contact: [f32; 4],
    contact_fade: [f32; 4],
    reach: [f32; 4],
    turn: [f32; 4],
}

/// What the gather is told of a frame besides its camera.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Gathering {
    /// The projection's x and y scales.
    pub(crate) lens: [f32; 2],
    /// World to view space.
    pub(crate) view: Mat4,
    /// How far occlusion darkens, metres; `None`: none is drawn.
    pub(crate) occlusion: Option<f32>,
    /// Contact shadows, as occlusion.wgsl takes them (`PostUniform::contact`, `contact_fade`).
    pub(crate) contact: [f32; 4],
    pub(crate) contact_fade: [f32; 4],
    pub(crate) bounce: ScreenDetail,
    /// The frame's place in the slices' turning: 0..1, 0 without temporal anti-aliasing.
    pub(crate) turn: f32,
}

/// The pipelines and what they bind, the renderer's while the light on screen is drawn: compiled at
/// first use.
pub(crate) struct ScreenLight {
    device: wgpu::Device,
    pipeline_cache: Option<wgpu::PipelineCache>,
    layout: wgpu::BindGroupLayout,
    /// Trilinear: the picture is read between its levels.
    sampler: wgpu::Sampler,
    module: OnceCell<wgpu::ShaderModule>,
    gather: OnceCell<wgpu::RenderPipeline>,
    smooth: OnceCell<wgpu::RenderPipeline>,
    picture: OnceCell<wgpu::RenderPipeline>,
}

impl ScreenLight {
    pub(crate) fn new(device: &wgpu::Device, pipeline_cache: Option<wgpu::PipelineCache>) -> ScreenLight {
        let float = wgpu::TextureSampleType::Float { filterable: true };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("screen light"),
            entries: &[
                texture_entry(0, float),
                texture_entry(1, float),
                sampler_entry(2, wgpu::SamplerBindingType::Filtering),
                uniform_entry(3, false),
            ],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("screen light"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        ScreenLight {
            device: device.clone(),
            pipeline_cache,
            layout,
            sampler,
            module: OnceCell::new(),
            gather: OnceCell::new(),
            smooth: OnceCell::new(),
            picture: OnceCell::new(),
        }
    }

    /// Compile what `bounce` draws with, and the picture's pass.
    pub(crate) fn prewarm(&self, bounce: bool) {
        self.picture();
        if bounce {
            self.gather();
            self.smooth();
        }
    }

    fn pipeline(&self, fragment: &'static str, targets: usize) -> wgpu::RenderPipeline {
        let layout = self.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(fragment),
            bind_group_layouts: &[Some(&self.layout)],
            immediate_size: 0,
        });
        let module =
            self.module.get_or_init(|| tier::shader_module(&self.device, Tier::High, MODULE, Variant::FULL));
        let target = Some(wgpu::ColorTargetState { format: FORMAT, blend: None, write_mask: wgpu::ColorWrites::ALL });
        self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(fragment),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module,
                entry_point: Some("vs_full"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module,
                entry_point: Some(fragment),
                compilation_options: Default::default(),
                targets: &vec![target; targets],
            }),
            multiview_mask: None,
            cache: self.pipeline_cache.as_ref(),
        })
    }

    fn gather(&self) -> &wgpu::RenderPipeline {
        self.gather.get_or_init(|| self.pipeline("fs_gather", 2))
    }

    fn smooth(&self) -> &wgpu::RenderPipeline {
        self.smooth.get_or_init(|| self.pipeline("fs_smooth", 2))
    }

    fn picture(&self) -> &wgpu::RenderPipeline {
        self.picture.get_or_init(|| self.pipeline("fs_picture", 1))
    }

    fn group(&self, a: &wgpu::TextureView, b: &wgpu::TextureView, uniform: &wgpu::Buffer) -> wgpu::BindGroup {
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("screen light"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(a) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(b) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                wgpu::BindGroupEntry { binding: 3, resource: uniform.as_entire_binding() },
            ],
        })
    }
}

/// What a frame does with the light on screen.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ScreenWork {
    /// The view-projection the picture was seen with, where there is one to read.
    pub(crate) previous: Option<Mat4>,
    pub(crate) gathering: Gathering,
    seen: Seen,
}

impl ScreenWork {
    /// What the scene is told of it (`SceneUniform::previous`, `SceneUniform::screen`).
    pub(crate) fn uniform(&self, settings: &crate::Settings) -> ([[f32; 4]; 4], [f32; 4]) {
        let [steps, roughest] = settings.surface_reflections.reflection();
        let [bounce, there] = [self.bounces(), true].map(|on| if on && self.previous.is_some() { 1.0 } else { 0.0 });
        (self.previous.map_or(crate::gpu::IDENTITY, |previous| previous.0), [steps, roughest, bounce, there])
    }

    /// The occlusion and the bounced light are gathered (else occlusion.wgsl draws the occlusion).
    pub(crate) fn bounces(&self) -> bool {
        self.gathering.bounce != ScreenDetail::Off
    }
}

/// The array the scene reads ([`layer`]), what is gathered before it is smoothed, and what the
/// picture kept saw.
pub(crate) struct ScreenTargets {
    pub(crate) light: wgpu::Texture,
    /// The whole array, as the scene binds it, and its first two layers as they are written.
    pub(crate) view: wgpu::TextureView,
    pub(crate) occlusion: wgpu::TextureView,
    bounce: wgpu::TextureView,
    /// The occlusion and the bounced light as gathered, while light bounces.
    raw: Option<[Tex; 2]>,
    /// The picture's levels, as they are written, and the groups writing each from the one before.
    levels: Vec<wgpu::TextureView>,
    reduce: Vec<wgpu::BindGroup>,
    /// The groups writing the picture's first level, for each target the frame's light may end in.
    sources: Vec<wgpu::BindGroup>,
    gather_group: Option<wgpu::BindGroup>,
    smooth_group: Option<wgpu::BindGroup>,
    uniform: UniformBuffer,
    last: Option<Seen>,
}

impl ScreenTargets {
    /// For an occlusion target of `size`, the prepass's `normals` (with its depth), and the frame's
    /// light in one of `pictures` (the last of them the scene as it was drawn); `bounce`: light is
    /// gathered.
    pub(crate) fn new(
        gpu: &ScreenLight,
        size: (u32, u32),
        normals: &wgpu::TextureView,
        pictures: &[&wgpu::TextureView],
        bounce: bool,
    ) -> ScreenTargets {
        let device = &gpu.device;
        let levels = LEVELS.min(size.0.min(size.1).max(1).ilog2() + 1);
        let light = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("screen light"),
            size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: layer::COUNT },
            mip_level_count: levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let one = |layer: u32, level: u32, count: u32| {
            light.create_view(&wgpu::TextureViewDescriptor {
                label: Some("screen light"),
                dimension: Some(wgpu::TextureViewDimension::D2),
                base_array_layer: layer,
                array_layer_count: Some(1),
                base_mip_level: level,
                mip_level_count: Some(count),
                ..Default::default()
            })
        };
        let view = light.create_view(&wgpu::TextureViewDescriptor {
            label: Some("screen light"),
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let uniform = UniformBuffer::new(device, "screen light", size_of::<GatherUniform>() as u64);
        let raw = bounce.then(|| {
            ["gathered occlusion", "gathered light"].map(|label| Tex::new(device, label, size, FORMAT, 1))
        });
        let written: Vec<_> = (0..levels).map(|level| one(layer::PICTURE, level, 1)).collect();
        ScreenTargets {
            view,
            occlusion: one(layer::OCCLUSION, 0, 1),
            bounce: one(layer::BOUNCE, 0, 1),
            reduce: written[..written.len() - 1].iter().map(|from| gpu.group(from, from, &uniform)).collect(),
            sources: pictures.iter().map(|from| gpu.group(from, from, &uniform)).collect(),
            gather_group: bounce.then(|| gpu.group(normals, &one(layer::PICTURE, 0, levels), &uniform)),
            smooth_group: raw.as_ref().map(|[occlusion, light]| gpu.group(&occlusion.view, &light.view, &uniform)),
            levels: written,
            light,
            raw,
            uniform,
            last: None,
        }
    }

    pub(crate) fn textures(&self) -> impl Iterator<Item = &wgpu::Texture> {
        [&self.light].into_iter().chain(self.raw.iter().flatten().map(|t| &t.texture))
    }

    pub(crate) fn walk(&self, walk: &mut crate::memory::Walk) {
        walk.buffer(crate::memory::GpuUse::Frame, &self.uniform);
    }

    /// Whether light bounces: the occlusion is gathered with it.
    pub(crate) fn gathers(&self) -> bool {
        self.raw.is_some()
    }

    /// The next frame has no picture to go on from.
    pub(crate) fn forget(&mut self) {
        self.last = None;
    }

    /// This frame's work, for a camera as `seen`, its uniform written: from the picture of the
    /// frame before, unless `fresh` (a still) or the camera has cut.
    pub(crate) fn plan(&mut self, queue: &wgpu::Queue, seen: Seen, gathering: Gathering, fresh: bool) -> ScreenWork {
        let previous = self.last.filter(|last| !fresh && !last.cut(&seen)).map(|last| last.view_proj);
        self.write(queue, &gathering, previous);
        ScreenWork { previous, gathering, seen }
    }

    /// The gather's uniform, reading the picture seen with `previous`.
    pub(crate) fn write(&mut self, queue: &wgpu::Queue, g: &Gathering, previous: Option<Mat4>) {
        let [slices, steps] = g.bounce.slices();
        let uniform = GatherUniform {
            lens: [
                g.lens[0],
                g.lens[1],
                g.occlusion.unwrap_or(1.0),
                if g.occlusion.is_some() { OCCLUSION_POWER } else { 0.0 },
            ],
            previous: previous.map_or(crate::gpu::IDENTITY, |previous| previous.mul(&g.view.inverse()).0),
            contact: g.contact,
            contact_fade: g.contact_fade,
            reach: [REACH, slices, steps, if previous.is_some() { 1.0 } else { 0.0 }],
            turn: [g.turn, THICKNESS, 0.0, 0.0],
        };
        self.uniform.write(queue, 0, bytemuck::bytes_of(&uniform));
    }

    /// `work` drawn, it goes on from its own picture: a still's next sample.
    pub(crate) fn go_on(&mut self, queue: &wgpu::Queue, work: &mut ScreenWork) {
        work.previous = Some(work.seen.view_proj);
        self.write(queue, &work.gathering, work.previous);
    }

    /// The frame of `work` was drawn: its picture is the next one's.
    pub(crate) fn drawn(&mut self, work: &ScreenWork) {
        self.last = Some(work.seen);
    }

    /// Gather the occlusion and the bounced light from the prepass and the last picture.
    pub(crate) fn encode_gather(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        profiler: &crate::timing::Profiler,
        gpu: &ScreenLight,
    ) {
        let (Some([occlusion, light]), Some(gather), Some(smooth)) = (&self.raw, &self.gather_group, &self.smooth_group)
        else {
            unreachable!("made while light bounces")
        };
        let views = [[&occlusion.view, &light.view], [&self.occlusion, &self.bounce]];
        for ((label, pipeline, group), into) in
            [("bounce", gpu.gather(), gather), ("bounce blur", gpu.smooth(), smooth)].into_iter().zip(views)
        {
            draw(encoder, profiler, label, &into, pipeline, group);
        }
    }

    /// Keep the frame's light for the next frame: in the history `resolved` wrote, or as it was drawn.
    pub(crate) fn encode_picture(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        profiler: &crate::timing::Profiler,
        gpu: &ScreenLight,
        resolved: Option<usize>,
    ) {
        let source = resolved.unwrap_or(self.sources.len() - 1);
        let groups = std::iter::once(&self.sources[source]).chain(&self.reduce);
        for (level, group) in self.levels.iter().zip(groups) {
            draw(encoder, profiler, "picture", &[level], gpu.picture(), group);
        }
    }
}

/// A full-screen pass into `targets`.
fn draw(
    encoder: &mut wgpu::CommandEncoder,
    profiler: &crate::timing::Profiler,
    label: &'static str,
    targets: &[&wgpu::TextureView],
    pipeline: &wgpu::RenderPipeline,
    group: &wgpu::BindGroup,
) {
    let stamp = profiler.pass(label);
    let attachments: Vec<_> = targets
        .iter()
        .map(|view| {
            Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
            })
        })
        .collect();
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &attachments,
        timestamp_writes: stamp.as_ref().map(crate::timing::Stamp::render),
        ..Default::default()
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, group, &[]);
    pass.draw(0..3, 0..1);
    profiler.draw(1, 1);
}
