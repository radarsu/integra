//! The sky's environment map ([`Settings::environment`](crate::Settings::environment), `High`): image-based
//! lighting for what surfaces reflect.
//!
//! What the sky shows, whatever it is drawn from (the atmosphere's tables, a panorama
//! ([`Renderer::set_sky_panorama`](crate::Renderer::set_sky_panorama)), the gradient sky) and
//! with its clouds, is captured in HDR into the first of [`LEVELS`] layers, equirectangular; each
//! layer after it is the one before gathered over a GGX lobe, so layer `k` is the sky as a surface of
//! roughness `k / (LEVELS - 1)` reflects it (environment.wgsl). A surface samples the two layers
//! either side of its roughness (`environment_light` in air_high.wgsl): a sharp sky on wet stone and
//! lacquer, its glow on worn wood, one lookup each, with no analytic sky evaluated per pixel. Where
//! something on screen is in the way of the reflection, its ray finds that first (screen_light.rs).
//!
//! **What it costs.** A frame redoes one layer, going round them as the clouds drift and the sun
//! moves ([`Refresh::Step`]); all of them at once where there is nothing to go on from (the first
//! frame, a still, a cut) or the sky changed at once (another place: [`Key::jumps`]). A lightning flash
//! is over before the layers have gone round, so the map is made without it and it is added as the map
//! is looked up.
//!
//! The layers share a texture array with the air's transmittance table (air.rs), whose size they
//! take: the scene's group 0 has no room for another texture.

use std::num::NonZeroU64;

use crate::lighting::Lighting;
use crate::math::Vec3;
use crate::temporal::CUT_STEP;

/// The shader module (`tier.rs`).
pub(crate) const MODULE: &str = "environment";
/// The environment's layers: the sky as it is, then for rougher and rougher surfaces, evenly
/// spaced to a roughness of 1.
pub(crate) const LEVELS: u32 = 6;
/// Between the lobes' uniforms: WebGPU's offset alignment.
const LOBE_STRIDE: u64 = 256;
/// How far a light may turn (the cosine) and how much the sky's colours may change (their share)
/// from the frame the map was begun for, before all of it is redone at once.
const TURNED: f32 = 0.996;
const CHANGED: f32 = 0.25;

/// What of the map a frame redoes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refresh {
    All,
    /// One layer.
    Step(u32),
}

/// What the sky was as the map was last begun.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Key {
    sun: Vec3,
    zenith: Vec3,
    horizon: Vec3,
    clouds: f32,
    panorama: bool,
}

impl Key {
    fn of(lighting: &Lighting, panorama: bool) -> Key {
        let sky = &lighting.sky;
        Key {
            sun: integra_math::vec::normalize_or_zero(lighting.sun.direction),
            zenith: sky.zenith,
            horizon: sky.horizon,
            clouds: sky.clouds.coverage,
            panorama,
        }
    }

    /// Whether `next` is another sky, not this one a moment later.
    fn jumps(&self, next: &Key) -> bool {
        let differs = |a: Vec3, b: Vec3| {
            (0..3).any(|i| (a[i] - b[i]).abs() > CHANGED * a[i].abs().max(b[i].abs()).max(1e-4))
        };
        self.panorama != next.panorama
            || integra_math::vec::dot(self.sun, next.sun) < TURNED
            || differs(self.zenith, next.zenith)
            || differs(self.horizon, next.horizon)
            || (self.clouds - next.clouds).abs() > CHANGED
    }
}

/// The lobe (GGX alpha) that takes the layer before `level` to `level`: what the two roughnesses'
/// own differ by, their widths adding as squares.
fn lobe(level: u32) -> f32 {
    let alpha = |level: u32| (level as f32 / (LEVELS - 1) as f32).powi(2);
    (alpha(level).powi(2) - alpha(level - 1).powi(2)).max(0.0).sqrt()
}

struct Pipelines {
    capture: wgpu::ComputePipeline,
    prefilter: wgpu::ComputePipeline,
}

/// The map's passes, and what it was last made for.
pub(crate) struct Environment {
    device: wgpu::Device,
    pipeline_cache: Option<wgpu::PipelineCache>,
    size: (u32, u32),
    sky_layout: wgpu::BindGroupLayout,
    capture_layout: wgpu::BindGroupLayout,
    filter_layout: wgpu::BindGroupLayout,
    capture_group: wgpu::BindGroup,
    /// Layer `k + 1` from layer `k`.
    filter_groups: Vec<wgpu::BindGroup>,
    lobes: wgpu::Buffer,
    pipelines: std::cell::OnceCell<Pipelines>,
    begun: Option<Key>,
    /// Where the last frame's camera stood.
    eye: Option<Vec3>,
    next: u32,
}

impl Environment {
    /// The passes writing `layers` (each `size`, [`LEVELS`] of them), sampled with `sampler` (which
    /// wraps round the azimuth).
    pub(crate) fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        pipeline_cache: Option<wgpu::PipelineCache>,
        layers: &[wgpu::TextureView],
        size: (u32, u32),
        sampler: &wgpu::Sampler,
    ) -> Environment {
        use crate::air::{entry, sampled, sampler_at, storage, uniform_at};
        use wgpu::TextureViewDimension::{D2, D2Array};
        let compute = wgpu::ShaderStages::COMPUTE;
        let layout = |label, entries: &[wgpu::BindGroupLayoutEntry]| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some(label), entries })
        };
        let sky_layout = layout(
            "environment sky",
            &[
                uniform_at(0),
                uniform_at(1),
                sampler_at(9, compute),
                sampled(10, D2Array, compute),
                sampled(11, D2, compute),
            ],
        );
        let capture_layout = layout("environment capture", &[storage(2, D2)]);
        let filter_layout =
            layout("environment filter", &[sampler_at(0, compute), sampled(1, D2, compute), storage(2, D2), uniform_at(3)]);
        let lobes = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("environment lobes"),
            size: LOBE_STRIDE * u64::from(LEVELS - 1),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        for level in 1..LEVELS {
            let lobe = [lobe(level), 0.0, 0.0, 0.0f32];
            crate::uploads::write_buffer(queue, &lobes, LOBE_STRIDE * u64::from(level - 1), bytemuck::cast_slice(&lobe));
        }
        let capture_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("environment capture"),
            layout: &capture_layout,
            entries: &[entry(2, &layers[0])],
        });
        let filter_groups = (1..LEVELS as usize)
            .map(|level| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("environment filter"),
                    layout: &filter_layout,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::Sampler(sampler) },
                        entry(1, &layers[level - 1]),
                        entry(2, &layers[level]),
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                                buffer: &lobes,
                                offset: LOBE_STRIDE * (level as u64 - 1),
                                size: NonZeroU64::new(16),
                            }),
                        },
                    ],
                })
            })
            .collect();
        Environment {
            device: device.clone(),
            pipeline_cache,
            size,
            sky_layout,
            capture_layout,
            filter_layout,
            capture_group,
            filter_groups,
            lobes,
            pipelines: std::cell::OnceCell::new(),
            begun: None,
            eye: None,
            next: 0,
        }
    }

    pub(crate) fn prewarm(&self) {
        self.pipelines();
    }

    fn pipelines(&self) -> &Pipelines {
        self.pipelines.get_or_init(|| {
            let module = crate::tier::shader_module(&self.device, crate::Tier::High, MODULE, crate::tier::Variant::FULL);
            let pipeline = |entry: &str, groups: &[Option<&wgpu::BindGroupLayout>]| {
                let layout = self.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some(entry),
                    bind_group_layouts: groups,
                    immediate_size: 0,
                });
                self.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: Some(entry),
                    layout: Some(&layout),
                    module: &module,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    cache: self.pipeline_cache.as_ref(),
                })
            };
            Pipelines {
                capture: pipeline("cs_capture", &[Some(&self.sky_layout), Some(&self.capture_layout)]),
                prefilter: pipeline("cs_filter", &[None, Some(&self.filter_layout)]),
            }
        })
    }

    /// What the capture reads the sky from: the frame's view and scene, the transmittance table (an
    /// array of that one layer) and the sky view or the panorama in its place.
    pub(crate) fn sky_group(
        &self,
        view: wgpu::BindGroupEntry<'_>,
        scene: &wgpu::Buffer,
        sampler: &wgpu::Sampler,
        transmittance: &wgpu::TextureView,
        sky: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("environment sky"),
            layout: &self.sky_layout,
            entries: &[
                view,
                wgpu::BindGroupEntry { binding: 1, resource: scene.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 9, resource: wgpu::BindingResource::Sampler(sampler) },
                crate::air::entry(10, transmittance),
                crate::air::entry(11, sky),
            ],
        })
    }

    /// The next frame has no map to go on from.
    pub(crate) fn forget(&mut self) {
        self.begun = None;
    }

    /// What this frame redoes for `lighting` seen from `eye` (`panorama`: its sky is one),
    /// remembered as done; all of it for a `still`, which must not depend on the frames before it.
    pub(crate) fn plan(&mut self, lighting: &Lighting, eye: Vec3, panorama: bool, still: bool) -> Refresh {
        let key = Key::of(lighting, panorama);
        // A jump of the camera (another place, under other clouds) is a cut, as it is to the history.
        let jumped = self.eye.replace(eye).is_none_or(|last| {
            let step = integra_math::vec::sub(eye, last);
            integra_math::vec::dot(step, step) > CUT_STEP * CUT_STEP
        });
        if still || jumped || self.begun.is_none_or(|begun| begun.jumps(&key)) {
            (self.begun, self.next) = (Some(key), 0);
            return Refresh::All;
        }
        let step = self.next;
        if step == 0 {
            self.begun = Some(key);
        }
        self.next = (step + 1) % LEVELS;
        Refresh::Step(step)
    }

    /// Redo what `refresh` says, the sky read through `sky` ([`Environment::sky_group`]).
    pub(crate) fn encode(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        profiler: &crate::timing::Profiler,
        refresh: Refresh,
        sky: &wgpu::BindGroup,
    ) {
        let pipelines = self.pipelines();
        let stamp = profiler.pass("environment");
        let steps = match refresh {
            Refresh::All => 0..LEVELS,
            Refresh::Step(step) => step..step + 1,
        };
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("environment"),
            timestamp_writes: stamp.as_ref().map(crate::timing::Stamp::compute),
        });
        for step in steps {
            if step == 0 {
                pass.set_pipeline(&pipelines.capture);
                pass.set_bind_group(0, sky, &[]);
                pass.set_bind_group(1, &self.capture_group, &[]);
            } else {
                pass.set_pipeline(&pipelines.prefilter);
                pass.set_bind_group(1, &self.filter_groups[step as usize - 1], &[]);
            }
            pass.dispatch_workgroups(self.size.0.div_ceil(8), self.size.1.div_ceil(8), 1);
        }
    }

    pub(crate) fn walk(&self, walk: &mut crate::memory::Walk) {
        walk.buffer(crate::GpuUse::Tables, &self.lobes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each layer's lobe over the one before adds up to its own roughness's.
    #[test]
    fn the_lobes_add_up_to_each_layers_roughness() {
        let mut squared = 0.0;
        for level in 1..LEVELS {
            squared += lobe(level).powi(2);
            let alpha = (level as f32 / (LEVELS - 1) as f32).powi(2);
            assert!((squared.sqrt() - alpha).abs() < 1e-5, "layer {level}: {} for {alpha}", squared.sqrt());
        }
    }

    /// The map goes round its layers while the sky drifts, and is redone whole for another sky.
    #[test]
    fn a_drifting_sky_is_redone_a_layer_at_a_time() {
        let noon = Lighting::studio();
        let key = Key::of(&noon, false);
        assert!(!key.jumps(&key));
        let mut drifted = noon;
        drifted.sky.clouds.coverage += 0.01;
        drifted.sky.zenith = drifted.sky.zenith.map(|c| c * 1.02);
        assert!(!key.jumps(&Key::of(&drifted, false)));
        let mut dark = noon;
        dark.sky.zenith = dark.sky.zenith.map(|c| c * 0.1);
        assert!(key.jumps(&Key::of(&dark, false)));
        assert!(key.jumps(&Key::of(&noon, true)));
    }
}
