//! The sky's clouds carried over from frame to frame ([`Settings::cloud_reuse`](crate::Settings::cloud_reuse),
//! `High`).
//!
//! Marched clouds (clouds_marched.wgsl) are the dearest thing the sky draws: a ray march per
//! pixel through a volume of noise. Here they are marched into a target of their own at half the
//! scene's resolution per side ([`CloudTargets`]), and of that only one pixel of each 2×2 block
//! a frame, in the order of a 2×2 Bayer matrix ([`BAYER`]), so that every pixel is marched again
//! once every [`CYCLE`] frames: a sixteenth of the full-resolution march's rays per frame. Every
//! other pixel takes what the previous frame's target held in its direction: the clouds are
//! treated as being at infinity, so only the camera's turn (and a change of its field of view)
//! moves them on screen, and a pixel's direction projected by the previous frame's
//! view-projection finds where they were (clouds_reuse.wgsl, `fs_clouds`). They are hundreds
//! of metres up and more: what the camera walks in the frames between two marches of a pixel
//! moves them by much less than one of its texels, and every pixel is marched afresh within
//! [`CYCLE`] frames anyway. A direction the previous frame did not see (it was off its screen,
//! or behind it) is marched at once. The sky's own draw in the scene pass then composites the
//! target over the sky (`fs_sky_reused`) instead of marching, upsampled with a Catmull-Rom
//! filter (`cloud_sample`), as what is carried over is resampled: a bilinear filter would blur
//! it a little more on every frame it is carried and leave the clouds' edges softer.
//!
//! What is due is marched first, into a target with a texel for each 2×2 block (`fs_cloud_march`),
//! which the pass over the half-resolution target then reads (`fs_clouds`). A GPU shades pixels
//! in blocks of 2×2, so marched where they lie, one in each block, the due pixels would keep the
//! other three waiting: as dear as marching all four.
//!
//! **Why half resolution and a 2×2 schedule.** The clouds' edges are soft (their skin is widened
//! by how coarse the march's detail is, `cloud_near`), so half resolution keeps them; a
//! quarter would visibly blur the billows' edges against the blue. A 2×2 schedule refreshes
//! every pixel within [`CYCLE`] frames (a fifteenth of a second at 60 Hz), so clouds drifting in
//! the wind or lit anew lag by at most that; a 4×4 one would leave them sixteen frames behind.
//!
//! **Only the sky.** Nothing else keeps history: geometry is drawn as ever (the sky is drawn
//! only where nothing else was), the reflections in water and puddles march their own few
//! steps (`sky_with_clouds`), the ground's cloud shadows (`cloud_shadow`) are looked up as
//! before, and nothing in the half-resolution target depends on what stands in front of the
//! sky, so no edge of the scene can smear into it.
//!
//! **When history is dropped** and every pixel marched ([`Seen::cut`]): the first frame, after
//! a resize or a change of settings (the target is made anew with the others, `targets.rs`), on
//! a camera cut (a turn of more than [`CUT_TURN`] or a step of more than [`CUT_STEP`] in a frame),
//! when the clouds themselves change (their altitude or size at all, their coverage by more than
//! [`CUT_COVER`]) or the sun moves by more than [`CUT_SUN`]; after a frame drawn without the clouds
//! (a clear sky). A weather coming or going cuts nothing: the history is brightened or dimmed to the
//! frame's light (`ReuseUniform::gain`), and a lightning flash is put over the clouds as they are
//! looked up (`cloud_flash`), never in the history. A frame whose retained scene is
//! kept as it is (`prepare.rs`, `keeps`) marches nothing and moves no history on; a scene is kept
//! only once it was drawn for a whole cycle.
//!
//! **Stills** ([`Renderer::render_image`](crate::Renderer::render_image)) march every pixel at
//! full resolution with the sky's own pipeline, as without reuse: they never depend on the frames
//! before, and leave the history as it was.
//!
//! `Fallback` (WebGL2) keeps the full-resolution march: it is kept working, not extended, and
//! [`Settings::clamped`](crate::Settings) switches this off there.

use bytemuck::{Pod, Zeroable};
use integra_math::vec::dot;

use crate::gpu::{Tex, UniformBuffer};
use crate::math::{Mat4, Vec3};
use crate::pipelines::{Builder, DepthTest, PipelineSpec, Shader, Target};

/// Its shader module's label (`tier.rs`).
pub(crate) const MODULE: &str = "clouds";
/// The target's format: premultiplied light and coverage.
pub(crate) const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// Which pixel of each 2×2 block (`x + 2y`) is marched on each frame of a cycle: diagonally
/// opposite ones in turn, so a frame's marched pixels are spread evenly.
pub(crate) const BAYER: [u32; 4] = [0, 3, 1, 2];
/// Frames in which every pixel is marched once.
pub(crate) const CYCLE: u32 = BAYER.len() as u32;
/// The most the camera may turn in a frame, radians, and still take the frame before's clouds.
pub(crate) const CUT_TURN: f32 = 0.35;
/// The most the camera may move in a frame, metres, and still take the frame before's clouds.
pub(crate) const CUT_STEP: f32 = 4.0;
/// The most the clouds' coverage may change in a frame and still take the frame before's.
/// Smooth weather transitions change coverage gradually (well below this), keeping temporal
/// reuse active instead of triggering full-screen re-marches on every frame; genuine scene cuts
/// jump past it.
pub(crate) const CUT_COVER: f32 = 0.15;
/// The most the sun (what lights the clouds) may move in a frame, radians.
pub(crate) const CUT_SUN: f32 = 0.02;

/// The clouds' group 1: their target, its sampler and the schedule.
pub(crate) fn layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    use crate::pipelines::{sampler_entry, texture_entry, uniform_entry};
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("clouds"),
        entries: &[
            texture_entry(0, wgpu::TextureSampleType::Float { filterable: true }),
            sampler_entry(1, wgpu::SamplerBindingType::Filtering),
            uniform_entry(2, false),
            texture_entry(3, wgpu::TextureSampleType::Float { filterable: true }),
        ],
    })
}

/// The march's group 1: the schedule alone.
pub(crate) fn march_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("cloud march"),
        entries: &[crate::pipelines::uniform_entry(2, false)],
    })
}

/// A pass into one of the clouds' targets (no depth, one sample): the march of what is due
/// (`fs_cloud_march`), or the half-resolution clouds from it (`fs_clouds`).
pub(crate) async fn pipeline(
    b: &Builder<'_>,
    label: &'static str,
    layout: &wgpu::PipelineLayout,
    module: &Shader,
    fragment: &'static str,
) -> crate::RenderPipeline {
    b.pipeline(PipelineSpec {
        label,
        layout,
        module,
        vertex: "vs_clouds",
        fragment: Some(fragment),
        buffers: &[],
        cull: None,
        target: Target { color: Some(FORMAT), depth: None, samples: 1, shadow: false },
        depth_write: false,
        depth_test: DepthTest::Always,
        blend: None,
        color_writes: wgpu::ColorWrites::ALL,
        alpha_to_coverage: false,
        strip: false,
        solid: false,
    })
    .await
}

/// The schedule as clouds_reuse.wgsl reads it (`CloudReuse`).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ReuseUniform {
    previous: [[f32; 4]; 4],
    schedule: [f32; 4],
    size: [f32; 4],
    /// rgb: frame-to-frame cloud lighting ratio applied to reprojected history so weather
    /// darkening/brightening moves all 4 pixels of every 2×2 block together;
    /// w: 0..1 transition softness (blends the upsample toward bilinear while clouds change so
    /// 2×2 Bayer updates never checkerboard).
    gain: [f32; 4],
}

/// What a frame's clouds were marched from: what decides whether the next may take them.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Seen {
    /// The camera's view-projection, unjittered.
    pub(crate) view_proj: Mat4,
    pub(crate) eye: Vec3,
    pub(crate) forward: Vec3,
    /// The scene uniform's `clouds`: coverage, altitude, 1 / size, shadows.
    pub(crate) clouds: [f32; 4],
    /// Towards the sun, and the steady light lighting the clouds (sun + sky, without transient
    /// lightning flashes, which are applied over the upsampled clouds outside temporal history).
    pub(crate) sun: Vec3,
    pub(crate) light: [f32; 3],
}

impl Seen {
    /// Whether `next` may not take the clouds marched for this frame: a cut.
    pub(crate) fn cut(&self, next: &Seen) -> bool {
        let moved = integra_math::vec::sub(next.eye, self.eye);
        dot(self.forward, next.forward) < CUT_TURN.cos()
            || dot(moved, moved) > CUT_STEP * CUT_STEP
            || self.clouds[1..3] != next.clouds[1..3]
            || (self.clouds[0] - next.clouds[0]).abs() > CUT_COVER
            || dot(self.sun, next.sun) < CUT_SUN.cos()
    }

    /// Frame-to-frame cloud lighting gain (`next.light / self.light`, clamped to `[0.5, 2.0]`).
    fn gain_to(&self, next: &Seen) -> [f32; 3] {
        [0, 1, 2].map(|k| {
            let prev = self.light[k].max(1e-4);
            let curr = next.light[k].max(1e-4);
            (curr / prev).clamp(0.5, 2.0)
        })
    }
}

/// What a frame does with the clouds' target.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CloudWork {
    /// The target marched into (and composited from); the other holds the frame before's.
    pub(crate) into: usize,
    /// Every pixel is marched (no history), there and then.
    all: bool,
    seen: Seen,
    /// Transition softness to remember if this frame is drawn (`CloudTargets::transition`).
    transition: f32,
}

/// The half-resolution target, twice (this frame's and the previous one's, in turn), with what
/// the frames drawn into it saw.
pub(crate) struct CloudTargets {
    targets: [Tex; 2],
    /// Group `i` binds target `i`: what the sky reads after marching into it, what the march
    /// reads while marching into the other.
    groups: [wgpu::BindGroup; 2],
    /// What the last march wrote, a texel for each 2×2 block, and the march's own group.
    marched: Tex,
    march_group: wgpu::BindGroup,
    uniform: UniformBuffer,
    /// The target the last frame drew into, and what it saw (none: no history).
    written: usize,
    last: Option<Seen>,
    /// Frames drawn, for the schedule.
    frame: u32,
    /// Smoothly decaying transition weight (0..1) while coverage or lighting moves across frames.
    transition: f32,
}

impl CloudTargets {
    /// The targets for a scene of `size`.
    pub(crate) fn new(
        device: &wgpu::Device,
        [layout, march]: [&wgpu::BindGroupLayout; 2],
        sampler: &wgpu::Sampler,
        size: (u32, u32),
    ) -> Self {
        let half = (size.0.div_ceil(2).max(1), size.1.div_ceil(2).max(1));
        let targets = [Tex::new(device, "clouds", half, FORMAT, 1), Tex::new(device, "clouds", half, FORMAT, 1)];
        let marched = Tex::new(device, "cloud march", (half.0.div_ceil(2), half.1.div_ceil(2)), FORMAT, 1);
        let uniform = UniformBuffer::new(device, "cloud schedule", size_of::<ReuseUniform>() as u64);
        let march_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("cloud march"),
            layout: march,
            entries: &[wgpu::BindGroupEntry { binding: 2, resource: uniform.as_entire_binding() }],
        });
        let groups = [0, 1].map(|i| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("clouds"),
                layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&targets[i].view) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(sampler) },
                    wgpu::BindGroupEntry { binding: 2, resource: uniform.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&marched.view) },
                ],
            })
        });
        CloudTargets { targets, groups, marched, march_group, uniform, written: 1, last: None, frame: 0, transition: 0.0 }
    }

    pub(crate) fn textures(&self) -> impl Iterator<Item = &wgpu::Texture> {
        self.targets.iter().chain([&self.marched]).map(|t| &t.texture)
    }

    /// Its schedule's uniform (the targets are counted with the others, `Targets::textures`).
    pub(crate) fn walk(&self, walk: &mut crate::memory::Walk) {
        walk.buffer(crate::memory::GpuUse::Frame, &self.uniform);
    }

    /// This frame's work for a camera and clouds as `seen`, its schedule written.
    pub(crate) fn plan(&mut self, queue: &wgpu::Queue, seen: Seen) -> CloudWork {
        let all = self.last.is_none_or(|last| last.cut(&seen));
        // (Read only where the schedule takes history.)
        let previous = self.last.map_or([[0.0; 4]; 4], |last| last.view_proj.0);
        let phase = BAYER[(self.frame % CYCLE) as usize];
        // A camera that has not moved takes each texel as it is: projected back, the texel's
        // centre lands on itself only to within rounding, and resampled frame after frame it
        // would drift.
        let held = self.last.is_some_and(|last| last.view_proj == seen.view_proj);
        let (gain, transition) = match self.last {
            Some(last) if !all => {
                let gain = last.gain_to(&seen);
                let cover_step = (seen.clouds[0] - last.clouds[0]).abs();
                let light_step = gain.iter().map(|&g| (g - 1.0).abs()).fold(0.0f32, f32::max);
                // Any active coverage or lighting drift softens the upsample over the 4-frame
                // Bayer cycle so neighboring phases blend evenly instead of checkerboarding; once
                // steady for a full cycle it returns cleanly to 0 (sharp clamped Catmull-Rom).
                let moving = (cover_step / 0.002).max(light_step / 0.015).clamp(0.0, 1.0);
                let next = moving.max((self.transition - 1.0 / CYCLE as f32).max(0.0));
                (gain, next)
            }
            _ => ([1.0; 3], 0.0),
        };
        let flag = |on: bool| if on { 1.0 } else { 0.0 };
        let (w, h) = (self.targets[0].texture.width() as f32, self.targets[0].texture.height() as f32);
        let uniform = ReuseUniform {
            previous,
            schedule: [phase as f32, flag(all), flag(held), 0.0],
            size: [w, h, 1.0 / w, 1.0 / h],
            gain: [gain[0], gain[1], gain[2], transition],
        };
        self.uniform.write(queue, 0, bytemuck::bytes_of(&uniform));
        CloudWork { into: 1 - self.written, all, seen, transition }
    }

    /// `work` was drawn: its target is the history now.
    pub(crate) fn drawn(&mut self, work: &CloudWork) {
        self.written = work.into;
        self.last = Some(work.seen);
        self.frame = self.frame.wrapping_add(1);
        self.transition = work.transition;
    }

    /// A frame was drawn without the clouds: what the target holds is no longer the last frame's.
    pub(crate) fn forget(&mut self) {
        self.last = None;
        self.transition = 0.0;
    }

    /// March this frame's clouds (with `march` what is due, then with `pipeline`) into their target
    /// (the scene's group 0 is `view_b`).
    pub(crate) fn encode(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        work: &CloudWork,
        march: &wgpu::RenderPipeline,
        pipeline: &wgpu::RenderPipeline,
        view_b: &wgpu::BindGroup,
        profiler: &crate::timing::Profiler,
    ) {
        let mut draw = |label, into: &Tex, pipeline, group| {
            let stamp = profiler.pass(label);
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(label),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &into.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: stamp.as_ref().map(crate::timing::Stamp::render),
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, view_b, &[0]);
            pass.set_bind_group(1, group, &[]);
            pass.draw(0..3, 0..1);
            profiler.draw(1, 1);
        };
        if !work.all {
            draw("cloud march", &self.marched, march, &self.march_group);
        }
        draw("clouds", &self.targets[work.into], pipeline, &self.groups[1 - work.into]);
    }

    /// What the sky reads this frame's clouds with (its group 1).
    pub(crate) fn sky_group(&self, work: &CloudWork) -> &wgpu::BindGroup {
        &self.groups[work.into]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen() -> Seen {
        Seen {
            view_proj: Mat4([[0.0; 4]; 4]),
            eye: [0.0, 2.0, 0.0],
            forward: [0.0, 0.0, -1.0],
            clouds: [0.4, 1000.0, 1.0 / 1100.0, 0.4],
            sun: [0.0, 1.0, 0.0],
            light: [1.0, 1.0, 1.0],
        }
    }

    #[test]
    fn the_schedule_marches_every_pixel_once_a_cycle() {
        let mut marched = [0; 4];
        for &phase in &BAYER {
            marched[phase as usize] += 1;
        }
        assert_eq!(marched, [1; 4]);
    }

    #[test]
    fn a_cut_drops_the_history_and_small_changes_keep_it() {
        let a = seen();
        let turn = |angle: f32| [angle.sin(), 0.0, -angle.cos()];
        assert!(!a.cut(&a));
        assert!(!a.cut(&Seen { forward: turn(CUT_TURN * 0.5), eye: [0.5, 2.0, 0.0], ..a }), "a small turn and step");
        assert!(!a.cut(&Seen { clouds: [0.45, a.clouds[1], a.clouds[2], 0.2], ..a }), "weather rising smoothly keeps history");
        assert!(a.cut(&Seen { clouds: [0.7, a.clouds[1], a.clouds[2], 0.4], ..a }), "a sudden jump in cloud cover cuts");
        assert!(a.cut(&Seen { forward: turn(CUT_TURN * 1.5), ..a }), "a big turn");
        assert!(a.cut(&Seen { eye: [0.0, 2.0, CUT_STEP * 2.0], ..a }), "a jump");
        assert!(a.cut(&Seen { clouds: [0.4, 1200.0, a.clouds[2], 0.4], ..a }), "other clouds");
        assert!(a.cut(&Seen { sun: [CUT_SUN.sin() * 2.0, 1.0, 0.0].map(|v| v / (1.0 + 4.0 * CUT_SUN * CUT_SUN).sqrt()), ..a }));
        // Lighting darkening during weather stays on the temporal path and rescales history.
        let darker = Seen { light: [0.6, 0.65, 0.7], ..a };
        assert!(!a.cut(&darker), "darkening weather keeps cloud history");
        assert_eq!(a.gain_to(&darker), [0.6, 0.65, 0.7]);
    }
}
