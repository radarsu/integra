//! Temporal anti-aliasing and upscaling ([`Settings::temporal`](crate::Settings::temporal), `High`).
//!
//! The scene is drawn at the render scale without multisampling, one sample a pixel, that sample
//! moved within its pixel every frame ([`jitter`]: a Halton (2, 3) sequence, [`phases`] of it, more
//! the more the picture is upscaled). One pass at the output's size ([`TemporalTargets`],
//! temporal.wgsl) then puts each frame into what the frames before it left there: each output
//! pixel takes this frame's samples round it under a small kernel (a Gaussian about a pixel wide,
//! centred on the samples' unjittered places, so the picture holds still while the samples move),
//! and the history
//! where that point was a frame before, fetched sharply (Catmull-Rom, five taps), clipped to the
//! colours this frame shows round it (their variance in YCoCg, in the scene's stored light, which is
//! compressed already: `encode_hdr`) and blended in by how many samples near the pixel this frame
//! brought, and more of it where the picture moves: there the history is read between its pixels
//! every frame, and what is read over and over that way loses its finest detail. A line thinner than a scene pixel, which the samples catch in some frames only, would
//! be clipped away in the others: where one was seen lately the history is held against the
//! clipping (a lock, after AMD's FSR 2) while it stays between the line's light and what is round
//! it. The result is the history the next frame reads, and the picture the eye meters, bloom
//! spreads and the composite grades: the pass sits after everything drawn into the scene (water,
//! the half-resolution sprites, distortions, guides) and before them.
//!
//! **Where a point was.** What stands still is reprojected from the scene's depth and the camera's
//! matrices a frame apart: no scene shader writes motion. What moves by itself and whose last pose
//! the renderer knows writes its own, in a pass of its own over the scene's depth (velocity.wgsl):
//! models, skinned in the compute pass ([`crate::skinning`]), whose skinned vertices of the frame
//! before are kept (two buffers in turn) and read with this frame's. A model is the same model a
//! frame later when it is the same uploaded model and the same in order among the frame's
//! instances of it ([`Moved`]), and near where it was. Where nothing moved by itself nothing is
//! drawn. Each pixel takes the motion of the nearest surface round it (in a 3×3 of the scene's
//! pixels), so edges move with what is in front. Swaying grass and leaves, water, cloth the
//! simulation poses, strand hair, boxes and static meshes moved by their callers take the camera's
//! move alone: the clipping holds their history to what they show now.
//!
//! **What is thrown away.** History is not taken where the point was off the picture, where
//! something nearer stood there a frame before (the depth kept in the history's alpha), and
//! anywhere on a cut: the first frame, a resize or change of settings (but the render scale: the
//! history is at the output's size, and carried into the targets made anew,
//! [`TemporalTargets::carry`]), a jump of the camera ([`Seen::cut`]) or one its caller announces
//! ([`Renderer::cut`]), and on a new device (`keep.rs` takes over no history). Light that writes
//! no depth (soft sprites, fire, smoke, the VFX, rain and snow, guides and telegraphs) is not
//! reprojected by anything it is drawn over: the scene is copied after its opaque surfaces, water
//! and glass, and where the finished frame differs from that copy the pixel is reactive, taking
//! this frame's light alone, so a telegraph's ring never lags; and the history written there is
//! marked, so the next frame takes none of that light where the ring has moved on.
//!
//! **Lightning** lights the whole picture for a frame or two ([`crate::Weather::flash`]). On a frame it
//! changed the history is taken lit as the picture is now (by how the light round each pixel changed, and
//! at most as much as the lightning can have, `Seen::relit`), and so is what a lock holds: a flash is
//! gone with its light, not left on every edge and thin line, and a faint one does not shimmer.
//!
//! **Textures and footprints** are taken at the output's resolution, not the scene's: models'
//! textures are sampled with a negative level-of-detail bias, and the procedural surfaces' filters
//! narrowed, by the render scale (the main view's `wind.w`), and the history resolves what that
//! leaves aliased in one frame.
//!
//! **Stills** ([`Renderer::render_image`]) average their own jittered samples, as without this;
//! they read and change no history. Insets draw without it.

use bytemuck::{Pod, Zeroable};
use integra_math::vec::{dot, sub};

use crate::gpu::{Tex, UniformBuffer};
use crate::math::{Mat4, Vec3};
use crate::pipelines::{sampler_entry, texture_entry, uniform_entry};
use crate::skinning::Place;
use crate::tier::{self, Tier, Variant};

/// The resolve's shader module (`tier.rs`).
pub(crate) const MODULE: &str = "temporal";
/// The models' motion's shader module (`tier.rs`).
pub(crate) const VELOCITY_MODULE: &str = "velocity";
/// The history, at the output's size: the scene's stored light, and the view depth it was at.
pub(crate) const HISTORY_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// Where a thin line was seen ([`TemporalTargets::lock`]): the frames the lock has left, the line's
/// light and its depth, packed (temporal.wgsl `pack_lock`).
pub(crate) const LOCK_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Uint;
/// The motion of what moves by itself, in the picture's uv a frame back.
pub(crate) const VELOCITY_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg16Float;
/// What the motion target is cleared to: no motion drawn there (temporal.wgsl `NO_VELOCITY`).
pub(crate) const NO_VELOCITY: f64 = 4096.0;
/// The most the camera may turn in a frame, radians, and still take the frame before's history.
pub(crate) const CUT_TURN: f32 = 1.0;
/// The most the camera may move in a frame, metres, and still take the frame before's history.
pub(crate) const CUT_STEP: f32 = 3.0;
/// What a flash of lightning at its brightest adds to the light the sky gives (common.wgsl `flash_light`).
const FLASH_LIGHT: f32 = 2.6;
/// The share of the open sky's own light taken to be left where a flash still falls in full, and the
/// least light there is anywhere.
const SHUT_SKY: f32 = 0.5;
const DARKEST: f32 = 1.0e-3;
/// The most the history is lit up by at once: past it, its own steps would show.
const RELIT_MOST: f32 = 16.0;
/// The most a model may move in a frame, metres, and still be taken for the one drawn there before.
pub(crate) const MOST_MOVE: f32 = 3.0;
/// The jitter's phases: at least, and at most.
const LEAST_PHASES: u32 = 8;
const MOST_PHASES: u32 = 32;

/// The jitter's phases for a scene of `render` pixels drawn into `output` pixels: eight for each
/// output pixel a scene's pixel covers, so every output pixel is sampled near its centre within a
/// cycle (after AMD's FSR 2).
pub(crate) fn phases(render: (u32, u32), output: (u32, u32)) -> u32 {
    let ratio = output.1 as f32 / render.1.max(1) as f32;
    ((LEAST_PHASES as f32 * ratio * ratio).ceil() as u32).clamp(LEAST_PHASES, MOST_PHASES)
}

/// The scene's sample's offset in its pixel on frame `frame` of a cycle of `phases`, in pixels
/// (-0.5..0.5 each way), as `prepare` moves the projection by it.
pub(crate) fn jitter(frame: u32, phases: u32) -> [f32; 2] {
    let i = frame % phases.max(1) + 1;
    [crate::prepare::halton(i, 2) - 0.5, crate::prepare::halton(i, 3) - 0.5]
}

/// The resolve's uniform, as temporal.wgsl and velocity.wgsl read it (`Temporal`).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct TemporalUniform {
    /// This frame's unjittered NDC and depth to the frame before's clip space.
    reproject: [[f32; 4]; 4],
    /// This frame's view-projection, jittered (as the scene was drawn), and unjittered.
    jittered: [[f32; 4]; 4],
    view_proj: [[f32; 4]; 4],
    /// The frame before's, unjittered.
    previous: [[f32; 4]; 4],
    /// The scene's size and its inverse.
    render: [f32; 4],
    /// The output's size and its inverse.
    output: [f32; 4],
    /// x, y: the jitter (pixels); z: 1 where the history is taken; w: 1 where motion was drawn.
    jitter: [f32; 4],
    /// x, y: a depth `d`'s view depth is x / (d + y); z: the samples' expected weight a pixel
    /// (their density over the kernel's area); w: the most lightning lights anything by against the frame
    /// before ([`Seen::relit`]).
    depth: [f32; 4],
}

/// The least light the open sky of harmonics `sky` (`SceneUniform::sh`) gives a surface facing along any
/// axis, in any channel.
pub(crate) fn least_sky(sky: &[[f32; 4]; 9]) -> f32 {
    let axes = (0..6).map(|a| std::array::from_fn(|k| if k == a / 2 { 1.0 - 2.0 * (a % 2) as f32 } else { 0.0 }));
    axes.flat_map(|n| crate::indirect::open_sky(sky, n)).fold(f32::INFINITY, f32::min)
}

/// What a frame was drawn from: what decides whether the next may take its history.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Seen {
    /// The camera's view-projection, unjittered.
    pub(crate) view_proj: Mat4,
    pub(crate) eye: Vec3,
    pub(crate) forward: Vec3,
    /// How much lightning lights the picture ([`crate::Weather::flash`]).
    pub(crate) flash: f32,
    /// The least light the open sky without it gives a surface, whichever way it faces ([`least_sky`]).
    pub(crate) sky: f32,
    /// The renderer's settings: any change but of the render scale throws the history away.
    pub(crate) settings: crate::Settings,
}

impl Seen {
    /// Whether `next` may not take this frame's history: a cut.
    pub(crate) fn cut(&self, next: &Seen) -> bool {
        let moved = sub(next.eye, self.eye);
        dot(self.forward, next.forward) < CUT_TURN.cos()
            || dot(moved, moved) > CUT_STEP * CUT_STEP
            || crate::Settings { render_scale: next.settings.render_scale, ..self.settings } != next.settings
    }

    /// The most the lightning of `next` lights anything by against this frame's (below 1, the least; 1
    /// where it is the same): what the sky lights least, and that half shut from it. Any other light a
    /// surface has brings it nearer 1.
    fn relit(&self, next: &Seen) -> f32 {
        if self.flash == next.flash {
            return 1.0;
        }
        let sky = SHUT_SKY * self.sky.min(next.sky) + DARKEST;
        ((sky + FLASH_LIGHT * next.flash) / (sky + FLASH_LIGHT * self.flash)).min(RELIT_MOST)
    }
}

/// What a frame does with the history.
#[derive(Clone, Copy, Debug)]
pub(crate) struct TemporalWork {
    /// The history written (and read on by the eye, bloom and the composite); the other is the
    /// frame before's.
    pub(crate) into: usize,
    /// Models' motion is drawn ([`Moved`]).
    pub(crate) velocities: bool,
    /// Something in the picture moved since the frame before (and there was one to move from).
    pub(crate) moving: bool,
    seen: Seen,
}

/// The pipelines and layouts, the renderer's while [`Settings::temporal`](crate::Settings::temporal)
/// is on: compiled at first use.
pub(crate) struct TemporalGpu {
    device: wgpu::Device,
    pipeline_cache: Option<wgpu::PipelineCache>,
    pub(crate) layout: wgpu::BindGroupLayout,
    velocity_layout: wgpu::BindGroupLayout,
    resolve: std::cell::OnceCell<wgpu::RenderPipeline>,
    velocity: std::cell::OnceCell<wgpu::RenderPipeline>,
}

impl TemporalGpu {
    pub(crate) fn new(device: &wgpu::Device, pipeline_cache: Option<wgpu::PipelineCache>) -> TemporalGpu {
        let float = wgpu::TextureSampleType::Float { filterable: true };
        let unfiltered = wgpu::TextureSampleType::Float { filterable: false };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("temporal"),
            entries: &[
                texture_entry(0, unfiltered),
                texture_entry(1, wgpu::TextureSampleType::Depth),
                texture_entry(2, unfiltered),
                texture_entry(3, unfiltered),
                texture_entry(4, float),
                sampler_entry(5, wgpu::SamplerBindingType::Filtering),
                uniform_entry(6, false),
                texture_entry(7, wgpu::TextureSampleType::Uint),
            ],
        });
        let storage = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::VERTEX,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let velocity_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("velocity"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                storage(1),
                storage(2),
                storage(3),
            ],
        });
        TemporalGpu {
            device: device.clone(),
            pipeline_cache,
            layout,
            velocity_layout,
            resolve: std::cell::OnceCell::new(),
            velocity: std::cell::OnceCell::new(),
        }
    }

    /// The resolve, into the history and the lock (temporal.wgsl `fs_resolve`).
    pub(crate) fn resolve(&self) -> &wgpu::RenderPipeline {
        self.resolve.get_or_init(|| {
            let layout = self.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("temporal"),
                bind_group_layouts: &[Some(&self.layout)],
                immediate_size: 0,
            });
            let module = tier::shader_module(&self.device, Tier::High, MODULE, Variant::FULL);
            self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("temporal resolve"),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_resolve"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs_resolve"),
                    compilation_options: Default::default(),
                    targets: &[HISTORY_FORMAT, LOCK_FORMAT].map(|format| {
                        Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })
                    }),
                }),
                multiview_mask: None,
                cache: self.pipeline_cache.as_ref(),
            })
        })
    }

    /// The models' motion over the scene's depth (velocity.wgsl).
    pub(crate) fn velocity(&self) -> &wgpu::RenderPipeline {
        self.velocity.get_or_init(|| {
            let layout = self.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("velocity"),
                bind_group_layouts: &[Some(&self.velocity_layout)],
                immediate_size: 0,
            });
            let module = tier::shader_module(&self.device, Tier::High, VELOCITY_MODULE, Variant::FULL);
            self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("velocity"),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_velocity"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                // Both faces: a closed model's far ones fail the depth test, cloth's are seen.
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: crate::DEPTH_FORMAT,
                    depth_write_enabled: Some(false),
                    // Reversed depth: as near as the scene's surface, or nearer (velocity.wgsl
                    // moves each fragment a hair nearer, so the surface drawn passes).
                    depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs_velocity"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: VELOCITY_FORMAT,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: self.pipeline_cache.as_ref(),
            })
        })
    }

    /// The motion pass's group: the uniform, the moved models' runs and the skinned vertices of this
    /// frame and the one before.
    pub(crate) fn velocity_group(
        &self,
        uniform: &wgpu::Buffer,
        runs: &wgpu::Buffer,
        [now, before]: [&wgpu::Buffer; 2],
    ) -> wgpu::BindGroup {
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("velocity"),
            layout: &self.velocity_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: runs.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: now.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: before.as_entire_binding() },
            ],
        })
    }
}

/// What the resolve reads besides the history: the scene's light, its depth and the copy of it
/// before the light that writes no depth.
pub(crate) struct SceneReads<'a> {
    pub(crate) colour: &'a wgpu::TextureView,
    pub(crate) depth: &'a wgpu::TextureView,
    pub(crate) sampler: &'a wgpu::Sampler,
}

/// The history (twice, this frame's and the frame before's in turn), the models' motion and the
/// copy of the opaque scene, with what the frames drawn into the history saw.
pub(crate) struct TemporalTargets {
    pub(crate) history: [Tex; 2],
    /// Where a thin line was seen, beside each history ([`LOCK_FORMAT`]).
    pub(crate) lock: [Tex; 2],
    /// The models' motion, at the scene's size ([`VELOCITY_FORMAT`]).
    pub(crate) velocity: Tex,
    /// The scene after its opaque surfaces, water and glass, at its size.
    pub(crate) opaque: Tex,
    /// Group `i` writes history and lock `i`, reading the others.
    groups: [wgpu::BindGroup; 2],
    pub(crate) uniform: UniformBuffer,
    /// What reads the picture after the resolve, for each history: bloom's first level and the
    /// composite (made with the other targets, `targets.rs`).
    pub(crate) bloom_first: Vec<wgpu::BindGroup>,
    pub(crate) composite: Vec<wgpu::BindGroup>,
    /// The history the last frame wrote, and what it saw (none: no history).
    written: usize,
    last: Option<Seen>,
    /// The caller asked for a cut ([`Renderer::cut`](crate::Renderer::cut)).
    cut: bool,
    /// Frames drawn, for the jitter.
    frame: u32,
}

impl TemporalTargets {
    /// The targets for a scene of `render` pixels and an output of `output`.
    pub(crate) fn new(
        device: &wgpu::Device,
        gpu: &TemporalGpu,
        scene: SceneReads,
        scene_format: wgpu::TextureFormat,
        render: (u32, u32),
        output: (u32, u32),
    ) -> TemporalTargets {
        let copied = |label, format| {
            Tex::with_usage(
                device,
                label,
                output,
                format,
                wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
            )
        };
        let history = [0, 1].map(|_| copied("temporal history", HISTORY_FORMAT));
        let lock = [0, 1].map(|_| copied("temporal lock", LOCK_FORMAT));
        let velocity = Tex::new(device, "velocity", render, VELOCITY_FORMAT, 1);
        let opaque = Tex::with_usage(device, "opaque scene", render, scene_format, wgpu::TextureUsages::COPY_DST);
        let uniform = UniformBuffer::new(device, "temporal", size_of::<TemporalUniform>() as u64);
        let groups = [0, 1].map(|i| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("temporal"),
                layout: &gpu.layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(scene.colour) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(scene.depth) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&velocity.view) },
                    wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&opaque.view) },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::TextureView(&history[1 - i].view),
                    },
                    wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::Sampler(scene.sampler) },
                    wgpu::BindGroupEntry { binding: 6, resource: uniform.as_entire_binding() },
                    wgpu::BindGroupEntry {
                        binding: 7,
                        resource: wgpu::BindingResource::TextureView(&lock[1 - i].view),
                    },
                ],
            })
        });
        TemporalTargets {
            history,
            lock,
            velocity,
            opaque,
            groups,
            uniform,
            bloom_first: Vec::new(),
            composite: Vec::new(),
            written: 1,
            last: None,
            cut: false,
            frame: 0,
        }
    }

    pub(crate) fn textures(&self) -> impl Iterator<Item = &wgpu::Texture> {
        self.history.iter().chain(&self.lock).chain([&self.velocity, &self.opaque]).map(|t| &t.texture)
    }

    /// Its uniform (the targets are counted with the others, `Targets::textures`).
    pub(crate) fn walk(&self, walk: &mut crate::memory::Walk) {
        walk.buffer(crate::memory::GpuUse::Frame, &self.uniform);
    }

    /// This frame's sample offset in its pixel (render pixels), for a scene of `render` pixels
    /// drawn into `output`.
    pub(crate) fn jitter(&self, render: (u32, u32), output: (u32, u32)) -> [f32; 2] {
        jitter(self.frame, phases(render, output))
    }

    /// The frame's place in a cycle of eight, from 1: what turns the dithers it averages.
    pub(crate) fn turn(&self) -> u32 {
        self.frame % 8 + 1
    }

    /// The next frame starts afresh.
    pub(crate) fn cut(&mut self) {
        self.cut = true;
    }

    /// Take over `old`'s history (targets made anew for another render scale, at the same output
    /// size): its last frame's picture and locks copied in, and what it saw.
    pub(crate) fn carry(&mut self, encoder: &mut wgpu::CommandEncoder, old: &TemporalTargets) {
        let size = self.history[0].texture.size();
        if old.history[0].texture.size() != size {
            return;
        }
        for (from, into) in [(&old.history, &self.history), (&old.lock, &self.lock)] {
            encoder.copy_texture_to_texture(
                from[old.written].texture.as_image_copy(),
                into[self.written].texture.as_image_copy(),
                size,
            );
        }
        (self.last, self.cut, self.frame) = (old.last, old.cut, old.frame);
    }

    /// This frame's work for a camera as `seen` and a scene drawn as `view` says, its uniform
    /// written. `velocities`: models' motion is drawn.
    pub(crate) fn plan(&mut self, queue: &wgpu::Queue, seen: Seen, frame: FrameView, velocities: bool) -> TemporalWork {
        let history = !self.cut && self.last.is_some_and(|last| !last.cut(&seen));
        self.cut = false;
        let relit = self.last.map_or(1.0, |last| last.relit(&seen));
        let previous = self.last.filter(|_| history).map_or(seen.view_proj, |last| last.view_proj);
        // A camera that has not moved reprojects every pixel onto itself exactly.
        let reproject = if previous == seen.view_proj { IDENTITY } else { reprojection(&previous, &seen.view_proj) };
        let flag = |on: bool| if on { 1.0 } else { 0.0 };
        let (rw, rh) = (frame.render.0 as f32, frame.render.1 as f32);
        let (ow, oh) = (frame.output.0 as f32, frame.output.1 as f32);
        // Samples a pixel's kernel takes on average: their density per output pixel over the
        // kernel's area (π / KERNEL output pixels², temporal.wgsl).
        let density = (rw * rh) / (ow * oh) * std::f32::consts::PI / KERNEL;
        let uniform = TemporalUniform {
            reproject,
            jittered: frame.jittered.0,
            view_proj: seen.view_proj.0,
            previous: previous.0,
            render: [rw, rh, 1.0 / rw, 1.0 / rh],
            output: [ow, oh, 1.0 / ow, 1.0 / oh],
            jitter: [frame.jitter[0], frame.jitter[1], flag(history), flag(velocities)],
            depth: [frame.depth[0], frame.depth[1], density, relit],
        };
        self.uniform.write(queue, 0, bytemuck::bytes_of(&uniform));
        let moving = history && (velocities || previous != seen.view_proj);
        TemporalWork { into: 1 - self.written, velocities, moving, seen }
    }

    /// `work` was drawn: its history is the next frame's.
    pub(crate) fn drawn(&mut self, work: &TemporalWork) {
        self.written = work.into;
        self.last = Some(work.seen);
        self.frame = self.frame.wrapping_add(1);
    }

    /// The resolve's group for `work`.
    pub(crate) fn group(&self, work: &TemporalWork) -> &wgpu::BindGroup {
        &self.groups[work.into]
    }
}

/// How a frame's scene was drawn, for the resolve.
pub(crate) struct FrameView {
    pub(crate) render: (u32, u32),
    pub(crate) output: (u32, u32),
    pub(crate) jitter: [f32; 2],
    pub(crate) jittered: Mat4,
    /// A depth `d`'s view depth is `depth[0] / (d + depth[1])`.
    pub(crate) depth: [f32; 2],
}

/// The kernel's falloff: a sample `d` output pixels off weighs `exp(-KERNEL d²)` (temporal.wgsl).
const KERNEL: f32 = 4.5;

const IDENTITY: [[f32; 4]; 4] =
    [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

/// `previous` × `current`⁻¹, in double precision: a point's clip position (NDC and depth, w 1) now
/// to where the camera saw it a frame before.
fn reprojection(previous: &Mat4, current: &Mat4) -> [[f32; 4]; 4] {
    let wide = |m: &Mat4| m.0.map(|c| c.map(f64::from));
    let inverse = invert(wide(current));
    let p = wide(previous);
    let mut out = [[0.0f32; 4]; 4];
    for (c, column) in out.iter_mut().enumerate() {
        for (r, value) in column.iter_mut().enumerate() {
            *value = (0..4).map(|k| p[k][r] * inverse[c][k]).sum::<f64>() as f32;
        }
    }
    out
}

/// A column-major 4×4's inverse, by Gauss-Jordan elimination with partial pivoting.
fn invert(m: [[f64; 4]; 4]) -> [[f64; 4]; 4] {
    // Rows of [m | I], m read by rows.
    let mut a = [[0.0f64; 8]; 4];
    for (r, row) in a.iter_mut().enumerate() {
        for c in 0..4 {
            row[c] = m[c][r];
        }
        row[4 + r] = 1.0;
    }
    for col in 0..4 {
        let pivot = (col..4).max_by(|&x, &y| a[x][col].abs().total_cmp(&a[y][col].abs())).unwrap_or(col);
        a.swap(col, pivot);
        let p = a[col][col];
        if p.abs() < f64::MIN_POSITIVE {
            continue;
        }
        for v in &mut a[col] {
            *v /= p;
        }
        for r in 0..4 {
            if r != col {
                let f = a[r][col];
                if f != 0.0 {
                    let pivot_row = a[col];
                    for (v, q) in a[r].iter_mut().zip(pivot_row) {
                        *v -= f * q;
                    }
                }
            }
        }
    }
    let mut out = [[0.0f64; 4]; 4];
    for (r, row) in a.iter().enumerate() {
        for c in 0..4 {
            out[c][r] = row[4 + c];
        }
    }
    out
}

/// Models of the frame before, to give this frame's their motion: each drawn model's place in the
/// skinned vertices, by which model it is and its order among the frame's instances of that model.
#[derive(Default)]
pub(crate) struct Moved {
    /// The frame before's: (model, its order among that model's instances) → its skinned vertices'
    /// place, how many they are and where it stood.
    before: std::collections::HashMap<(usize, u32), (Place, u32, Vec3)>,
    now: std::collections::HashMap<(usize, u32), (Place, u32, Vec3)>,
    /// This frame's runs, one per model drawn with motion: its draw slot, its skinned vertices now
    /// and a frame before.
    pub(crate) runs: Vec<Run>,
    /// The runs as the motion pass reads them, and the buffer's size.
    buffer: Option<(wgpu::Buffer, u64)>,
}

/// A model drawn with its motion.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Run {
    pub(crate) slot: u32,
    pub(crate) now: Place,
    pub(crate) before: Place,
}

impl Moved {
    /// A new frame: this frame's models become the frame before's.
    pub(crate) fn begin(&mut self) {
        std::mem::swap(&mut self.before, &mut self.now);
        self.now.clear();
        self.runs.clear();
    }

    /// The frame before is gone (its skinned vertices were not kept): nothing moves from it.
    pub(crate) fn forget(&mut self) {
        self.before.clear();
        self.now.clear();
        self.runs.clear();
    }

    /// Model `key.0`, the `key.1`th instance of it this frame, standing at `at`, its `vertices`
    /// skinned to `place` for draw slot `slot`; `moves`: it may be drawn with its
    /// motion (seen by the camera, solid, skinned rather than posed).
    pub(crate) fn skinned(&mut self, key: (usize, u32), slot: u32, place: Place, vertices: u32, at: Vec3, moves: bool) {
        self.now.insert(key, (place, vertices, at));
        let Some(&(before, count, was)) = self.before.get(&key) else { return };
        let step = sub(at, was);
        if moves && count == vertices && dot(step, step) <= MOST_MOVE * MOST_MOVE {
            self.runs.push(Run { slot, now: place, before });
        }
    }

    /// The runs written for the motion pass: the buffer they are in.
    pub(crate) fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) -> Option<&wgpu::Buffer> {
        if self.runs.is_empty() {
            return None;
        }
        let bytes: Vec<[u32; 4]> = self.runs.iter().map(|r| [r.now.first, r.before.first, 0, 0]).collect();
        let size = (bytes.len() * 16) as u64;
        if self.buffer.as_ref().is_none_or(|(_, capacity)| *capacity < size) {
            let capacity = size.next_power_of_two().max(256);
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("moved models"),
                size: capacity,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.buffer = Some((buffer, capacity));
        }
        let (buffer, _) = self.buffer.as_ref().expect("made above");
        crate::uploads::write_buffer(queue, buffer, 0, bytemuck::cast_slice(&bytes));
        Some(buffer)
    }

    /// The runs' buffer, while there are any.
    pub(crate) fn buffer(&self) -> Option<&wgpu::Buffer> {
        self.buffer.as_ref().map(|(buffer, _)| buffer).filter(|_| !self.runs.is_empty())
    }
}

impl crate::Renderer {
    /// The scene so far copied (what the resolve tells the light that writes no depth by), then
    /// that light drawn over it (`draw_over`), in a pass continuing the scene's.
    pub(crate) fn encode_over(&self, encoder: &mut wgpu::CommandEncoder, plan: &crate::prepare::Plan) {
        let t = &self.targets;
        let Some(temporal) = &t.temporal else { return };
        let (width, height) = self.render_size();
        encoder.copy_texture_to_texture(
            t.hdr.texture.as_image_copy(),
            temporal.opaque.texture.as_image_copy(),
            wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        );
        let stamp = self.profiler.pass("over");
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("over"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &t.hdr.view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &t.depth,
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store }),
                stencil_ops: None,
            }),
            timestamp_writes: stamp.as_ref().map(crate::timing::Stamp::render),
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_bind_group(0, &t.view_b, &[0]);
        self.draw_over(&mut pass, plan);
    }

    /// The models' motion (where any moved), then the frame resolved into the history `work` writes.
    pub(crate) fn encode_temporal(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        plan: &crate::prepare::Plan,
        work: &TemporalWork,
        targets: &TemporalTargets,
    ) {
        let Some(gpu) = &self.temporal else { return };
        if work.velocities {
            self.encode_velocity(encoder, plan, gpu, targets);
        }
        let stamp = self.profiler.pass("temporal");
        fn attachment(tex: &Tex) -> Option<wgpu::RenderPassColorAttachment<'_>> {
            Some(wgpu::RenderPassColorAttachment {
                view: &tex.view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
            })
        }
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("temporal"),
            color_attachments: &[attachment(&targets.history[work.into]), attachment(&targets.lock[work.into])],
            depth_stencil_attachment: None,
            timestamp_writes: stamp.as_ref().map(crate::timing::Stamp::render),
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(gpu.resolve());
        pass.set_bind_group(0, targets.group(work), &[]);
        pass.draw(0..3, 0..1);
        self.profiler.draw(1, 1);
    }

    /// Each model drawn with its motion ([`Moved::runs`]) over the scene's depth, as the scene drew
    /// it: its surface (or its far level where that stood in), its hair cards and the cloth skinned
    /// with it.
    fn encode_velocity(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        plan: &crate::prepare::Plan,
        gpu: &TemporalGpu,
        targets: &TemporalTargets,
    ) {
        let (Some(skin), Some(runs)) = (&self.skin, self.moved.buffer()) else { return };
        let stamp = self.profiler.pass("velocity");
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("velocity"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &targets.velocity.view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color { r: NO_VELOCITY, g: NO_VELOCITY, b: 0.0, a: 0.0 }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &self.targets.depth,
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store }),
                stencil_ops: None,
            }),
            timestamp_writes: stamp.as_ref().map(crate::timing::Stamp::render),
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(gpu.velocity());
        // The buffers bound: a crowd's vertices may be in several (`skinning`).
        let mut bound = None;
        for (j, run) in self.moved.runs.iter().enumerate() {
            let buffers = (run.now.buffer, run.before.buffer);
            if bound != Some(buffers) {
                let group = gpu.velocity_group(&targets.uniform.buffer, runs, skin.vertices(run.now, run.before));
                pass.set_bind_group(0, &group, &[]);
                bound = Some(buffers);
            }
            let slot = run.slot as usize;
            let model = self.models[plan.slot_models[slot]].as_ref().expect(crate::UPLOADED);
            let instance = j as u32..j as u32 + 1;
            pass.set_index_buffer(model.indices.slice(..), wgpu::IndexFormat::Uint32);
            let body = model.within(plan.slack[slot].within(None));
            let mut triangles = body.len() as u64 / 3;
            pass.draw_indexed(body, 0, instance.clone());
            if model.hair_start < model.index_count {
                triangles += (model.index_count - model.hair_start) as u64 / 3;
                pass.draw_indexed(model.hair_start..model.index_count, 0, instance.clone());
            }
            // Cloth skinned with the model (the simulation's own is not in the skinned vertices).
            if let (Some(cloth), Some(false)) = (&model.cloth, self.cloth.live.get(slot)) {
                triangles += cloth.index_count as u64 / 3;
                pass.set_index_buffer(cloth.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..cloth.index_count, cloth.first_vertex as i32, instance);
            }
            self.profiler.draw(triangles, 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen() -> Seen {
        Seen {
            view_proj: Mat4::perspective(1.0, 1.5, 0.1, 100.0),
            eye: [0.0, 2.0, 0.0],
            forward: [0.0, 0.0, -1.0],
            flash: 0.0,
            sky: 0.1,
            settings: crate::Settings::default(),
        }
    }

    #[test]
    fn the_jitter_covers_the_pixel_and_more_phases_go_to_a_larger_upscale() {
        let n = phases((1920, 1080), (1920, 1080));
        assert_eq!(n, LEAST_PHASES);
        assert!(phases((1286, 724), (1920, 1080)) > n);
        assert_eq!(phases((960, 540), (1920, 1080)), MOST_PHASES);
        let samples: Vec<[f32; 2]> = (0..n).map(|f| jitter(f, n)).collect();
        assert!(samples.iter().all(|s| s.iter().all(|v| (-0.5..0.5).contains(v))));
        // Every quadrant of the pixel is sampled within a cycle, and the mean is near its centre.
        for quadrant in 0..4 {
            let (right, up) = (quadrant & 1 == 1, quadrant & 2 == 2);
            assert!(samples.iter().any(|s| (s[0] > 0.0) == right && (s[1] > 0.0) == up), "quadrant {quadrant}");
        }
        let mean = samples.iter().fold([0.0; 2], |m, s| [m[0] + s[0] / n as f32, m[1] + s[1] / n as f32]);
        assert!(mean[0].abs() < 0.07 && mean[1].abs() < 0.07, "{mean:?}");
        assert_eq!(jitter(n, n), jitter(0, n), "a cycle repeats");
    }

    #[test]
    fn a_cut_drops_the_history_and_small_moves_keep_it() {
        let a = seen();
        let step = |eye: Vec3| Seen { eye, ..a };
        assert!(!a.cut(&a));
        assert!(!a.cut(&step([0.0, 2.0, -0.5])), "a walk's step");
        assert!(a.cut(&step([0.0, 2.0, -(CUT_STEP + 0.1)])), "a jump");
        let past = CUT_TURN * 1.01;
        let turned = Seen { forward: [past.sin(), 0.0, -past.cos()], ..a };
        assert!(a.cut(&turned), "a turn past the cut");
        let changed = Seen { settings: crate::Settings { bloom: false, ..a.settings }, ..a };
        assert!(a.cut(&changed), "a change of settings");
        let rescaled = Seen { settings: crate::Settings { render_scale: 0.6, ..a.settings }, ..a };
        assert!(!a.cut(&rescaled), "a change of render scale");
    }

    #[test]
    fn a_still_camera_reprojects_onto_itself_and_a_moved_one_where_it_saw_the_point() {
        let view = |eye: Vec3| Mat4::look_at(eye, [eye[0], eye[1], eye[2] - 1.0], [0.0, 1.0, 0.0]);
        let projection = Mat4::perspective(1.0, 1.5, 0.1, 100.0);
        let now = projection.mul(&view([0.3, 1.0, 0.0]));
        let before = projection.mul(&view([0.0, 1.0, 0.0]));
        let point = [0.5f32, 1.2, -6.0, 1.0];
        let clip = |m: &Mat4, p: [f32; 4]| -> [f32; 4] { [0, 1, 2, 3].map(|r| (0..4).map(|c| m.0[c][r] * p[c]).sum()) };
        let ndc = |c: [f32; 4]| [c[0] / c[3], c[1] / c[3], c[2] / c[3], 1.0];
        let seen_now = ndc(clip(&now, point));
        let seen_before = ndc(clip(&before, point));
        let carried = ndc(clip(&Mat4(reprojection(&before, &now)), seen_now));
        for i in 0..3 {
            assert!((carried[i] - seen_before[i]).abs() < 1e-5, "{carried:?} {seen_before:?}");
        }
        let same = ndc(clip(&Mat4(reprojection(&now, &now)), seen_now));
        for i in 0..3 {
            assert!((same[i] - seen_now[i]).abs() < 1e-6);
        }
    }

    #[test]
    fn a_model_moves_from_its_own_place_only() {
        let at = |first| Place { buffer: 0, first };
        let mut moved = Moved::default();
        moved.begin();
        moved.skinned((3, 0), 0, at(0), 100, [0.0; 3], true);
        moved.skinned((3, 1), 1, at(100), 100, [5.0, 0.0, 0.0], true);
        assert!(moved.runs.is_empty(), "nothing before the first frame");
        moved.begin();
        // The second instance of model 3 is drawn first now, the first is no longer drawn.
        moved.skinned((3, 1), 0, at(0), 100, [5.1, 0.0, 0.0], true);
        moved.skinned((4, 0), 1, at(100), 50, [0.0; 3], true);
        assert_eq!(moved.runs, vec![Run { slot: 0, now: at(0), before: at(100) }]);
        moved.begin();
        moved.skinned((3, 1), 0, at(0), 100, [5.1 + MOST_MOVE + 0.1, 0.0, 0.0], true);
        assert!(moved.runs.is_empty(), "too far to be the same one");
        moved.begin();
        moved.forget();
        moved.begin();
        moved.skinned((3, 1), 0, at(0), 100, [5.1, 0.0, 0.0], true);
        assert!(moved.runs.is_empty(), "nothing kept from before a forgetting");
    }

    #[test]
    fn the_history_is_relit_by_no_more_than_the_lightning_is() {
        let with = |flash: f32| Seen { flash, ..seen() };
        assert_eq!(with(0.4).relit(&with(0.4)), 1.0, "none while it holds");
        // There and back again, and the darker the sky the more.
        let up = with(0.0).relit(&with(0.2));
        assert!(up > 10.0 && (up * with(0.2).relit(&with(0.0)) - 1.0).abs() < 1e-4, "{up}");
        assert!(Seen { sky: 1.0, ..with(0.0) }.relit(&Seen { sky: 1.0, ..with(0.2) }) < 3.0);
        assert_eq!(with(0.0).relit(&with(1.0)), RELIT_MOST);
        let faint = with(0.2).relit(&with(0.202));
        assert!((1.0..1.02).contains(&faint), "a faint flicker hardly at all: {faint}");
        // As bright as the shaders' own.
        assert!(include_str!("shaders/common.wgsl").contains(&format!("scene.weather2.x * {FLASH_LIGHT}")));
    }
}
