//! Motion blur ([`Settings::motion_blur`](crate::Settings::motion_blur), under
//! [`Settings::temporal`](crate::Settings::temporal)): the resolved picture smeared along each
//! pixel's motion (motion_blur.wgsl), between the temporal resolve and bloom, so a bright thing
//! blooms along its streak.
//!
//! The motion is what temporal anti-aliasing already knows: the camera's move from the picture's
//! depth, the models' own from the velocity target ([`crate::temporal`]). A character the camera
//! follows stands still in the picture and stays sharp while the world streams past it.
//!
//! The blur is a share of a film frame's (24 a second), not of the frame drawn: as long at 30 frames a second as at
//! 144. A frame in which nothing moves (the camera still, no model's motion drawn) draws none of it
//! and is composited from the history as without it; nor does the frame after a cut.
//!
//! The history itself is never blurred: only what bloom and the composite read
//! ([`BlurTargets::blurred`]).

use std::cell::OnceCell;

use bytemuck::{Pod, Zeroable};

use crate::gpu::{Tex, UniformBuffer};
use crate::pipelines::{sampler_entry, texture_entry, uniform_entry};
use crate::temporal::{HISTORY_FORMAT, TemporalTargets, VELOCITY_FORMAT};
use crate::tier::{self, Tier, Variant};

/// The shader module (`tier.rs`).
pub(crate) const MODULE: &str = "motion blur";
/// The furthest anything smears, as a share of the picture's height, and never more than this many
/// pixels (a tile's side: the gather looks one tile each way).
const MOST: f32 = 0.03;
const MOST_PIXELS: f32 = 40.0;
/// Film's frames a second, and the frame times (seconds) the shutter is worked out for: a hitch is
/// no longer an exposure.
const FILM: f32 = 24.0;
const FRAME: (f32, f32) = (1.0 / 240.0, 1.0 / 24.0);

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct BlurUniform {
    shutter: [f32; 4],
}

/// The pipelines and their layout: compiled at first use.
pub(crate) struct MotionBlur {
    device: wgpu::Device,
    pipeline_cache: Option<wgpu::PipelineCache>,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    pipelines: OnceCell<[wgpu::RenderPipeline; 3]>,
}

impl MotionBlur {
    pub(crate) fn new(device: &wgpu::Device, pipeline_cache: Option<wgpu::PipelineCache>) -> MotionBlur {
        let unfiltered = wgpu::TextureSampleType::Float { filterable: false };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("motion blur"),
            entries: &[
                texture_entry(0, unfiltered),
                texture_entry(1, unfiltered),
                texture_entry(2, unfiltered),
                sampler_entry(3, wgpu::SamplerBindingType::NonFiltering),
                uniform_entry(4, false),
                uniform_entry(5, false),
            ],
        });
        let sampler = device
            .create_sampler(&wgpu::SamplerDescriptor { label: Some("motion blur"), ..Default::default() });
        MotionBlur { device: device.clone(), pipeline_cache, layout, sampler, pipelines: OnceCell::new() }
    }

    /// The tiles', the neighbours' and the blur's.
    pub(crate) fn pipelines(&self) -> &[wgpu::RenderPipeline; 3] {
        self.pipelines.get_or_init(|| {
            let layout = self.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("motion blur"),
                bind_group_layouts: &[Some(&self.layout)],
                immediate_size: 0,
            });
            let module = tier::shader_module(&self.device, Tier::High, MODULE, Variant::FULL);
            [("fs_tiles", VELOCITY_FORMAT), ("fs_neighbours", VELOCITY_FORMAT), ("fs_blur", HISTORY_FORMAT)].map(
                |(entry, format)| {
                    self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                        label: Some(entry),
                        layout: Some(&layout),
                        vertex: wgpu::VertexState {
                            module: &module,
                            entry_point: Some("vs_full"),
                            compilation_options: Default::default(),
                            buffers: &[],
                        },
                        primitive: wgpu::PrimitiveState::default(),
                        depth_stencil: None,
                        multisample: wgpu::MultisampleState::default(),
                        fragment: Some(wgpu::FragmentState {
                            module: &module,
                            entry_point: Some(entry),
                            compilation_options: Default::default(),
                            targets: &[Some(wgpu::ColorTargetState {
                                format,
                                blend: None,
                                write_mask: wgpu::ColorWrites::ALL,
                            })],
                        }),
                        multiview_mask: None,
                        cache: self.pipeline_cache.as_ref(),
                    })
                },
            )
        })
    }
}

/// The tiles' motion and the blurred picture, with the groups reading each history.
pub(crate) struct BlurTargets {
    tiles: Tex,
    neighbours: Tex,
    pub(crate) blurred: Tex,
    /// Per history: what the tiles read; then what the neighbours read; then per history what the
    /// blur reads.
    tile_groups: Vec<wgpu::BindGroup>,
    neighbour_group: wgpu::BindGroup,
    blur_groups: Vec<wgpu::BindGroup>,
    uniform: UniformBuffer,
    side: u32,
    height: f32,
    /// When the last frame was drawn, seconds, and how many have been.
    last: Option<f32>,
    frame: u32,
}

impl BlurTargets {
    /// For pictures of `output` pixels resolved into `temporal`'s histories.
    pub(crate) fn new(gpu: &MotionBlur, temporal: &TemporalTargets, output: (u32, u32)) -> BlurTargets {
        let device = &gpu.device;
        let height = output.1 as f32;
        let side = (height * MOST).min(MOST_PIXELS).ceil().max(8.0) as u32;
        let size = (output.0.div_ceil(side), output.1.div_ceil(side));
        let tiles = Tex::new(device, "motion tiles", size, VELOCITY_FORMAT, 1);
        let neighbours = Tex::new(device, "motion neighbours", size, VELOCITY_FORMAT, 1);
        let blurred = Tex::new(device, "blurred picture", output, HISTORY_FORMAT, 1);
        let uniform = UniformBuffer::new(device, "motion blur", size_of::<BlurUniform>() as u64);
        // (A pass writing the tiles names another of them where it reads none.)
        let group = |picture: &Tex, tiles: &Tex| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("motion blur"),
                layout: &gpu.layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&picture.view) },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&temporal.velocity.view),
                    },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&tiles.view) },
                    wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&gpu.sampler) },
                    wgpu::BindGroupEntry { binding: 4, resource: temporal.uniform.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 5, resource: uniform.as_entire_binding() },
                ],
            })
        };
        BlurTargets {
            tile_groups: temporal.history.iter().map(|h| group(h, &neighbours)).collect(),
            neighbour_group: group(&temporal.history[0], &tiles),
            blur_groups: temporal.history.iter().map(|h| group(h, &neighbours)).collect(),
            tiles,
            neighbours,
            blurred,
            uniform,
            side,
            height,
            last: None,
            frame: 0,
        }
    }

    pub(crate) fn textures(&self) -> impl Iterator<Item = &wgpu::Texture> {
        [&self.tiles, &self.neighbours, &self.blurred].into_iter().map(|t| &t.texture)
    }

    pub(crate) fn walk(&self, walk: &mut crate::memory::Walk) {
        walk.buffer(crate::memory::GpuUse::Frame, &self.uniform);
    }

    /// Whether this frame, drawn at `time`, is blurred (`moving`: something in it moved since the
    /// last), its uniform written: the shutter `amount` of a film frame.
    pub(crate) fn plan(&mut self, queue: &wgpu::Queue, amount: f32, time: f32, moving: bool) -> bool {
        let shutter = shutter(amount, self.last.map(|last| time - last));
        self.last = Some(time);
        self.frame = self.frame.wrapping_add(1);
        if !moving || shutter <= 0.0 {
            return false;
        }
        let most = (self.height * MOST).min(MOST_PIXELS);
        let uniform = BlurUniform { shutter: [shutter, most, self.side as f32, (self.frame % 8) as f32] };
        self.uniform.write(queue, 0, bytemuck::bytes_of(&uniform));
        true
    }

    /// Blur the picture resolved into history `from`.
    pub(crate) fn encode(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        profiler: &crate::timing::Profiler,
        gpu: &MotionBlur,
        from: usize,
    ) {
        let [tiles, neighbours, blur] = gpu.pipelines();
        for (into, pipeline, group) in [
            (&self.tiles, tiles, &self.tile_groups[from]),
            (&self.neighbours, neighbours, &self.neighbour_group),
            (&self.blurred, blur, &self.blur_groups[from]),
        ] {
            let stamp = profiler.pass("motion blur");
            crate::gpu::fullscreen(encoder, "motion blur", &into.view, pipeline, group, None, stamp.as_ref());
            profiler.draw(1, 1);
        }
    }
}

/// How long the shutter is open, in frames `elapsed` seconds apart, for `amount` of a film frame (0:
/// no blur: no frame before, or time that stood still or ran back).
fn shutter(amount: f32, elapsed: Option<f32>) -> f32 {
    let Some(elapsed) = elapsed.filter(|&e| e > 0.0) else { return 0.0 };
    amount / FILM / elapsed.clamp(FRAME.0, FRAME.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The blur is as long whatever the frame rate, and none where there is no time between frames.
    #[test]
    fn the_shutter_is_a_share_of_a_film_frame_at_any_frame_rate() {
        for rate in [30.0, 60.0, 144.0] {
            let exposed = shutter(0.5, Some(1.0 / rate)) / rate;
            assert!((exposed - 0.5 / FILM).abs() < 1e-6, "{rate}: {exposed}");
        }
        assert_eq!(shutter(0.5, None), 0.0);
        assert_eq!(shutter(0.5, Some(0.0)), 0.0);
        assert_eq!(shutter(0.5, Some(-1.0)), 0.0);
        assert!(shutter(0.5, Some(2.0)) <= 0.5, "a hitch is not a long exposure");
    }
}
