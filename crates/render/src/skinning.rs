//! Compute skinning ([`Settings::compute_skinning`](crate::Settings::compute_skinning), `High`):
//! every model instance a frame draws (seen by the camera or casting into a cascade) is skinned
//! once, in a compute pass before the shadow maps, into a run of its own of a shared buffer:
//! each vertex posed by its bones (optimised centres of rotation, skin.wgsl's `skin_centre`) and
//! placed in the world by the instance's transform (`skinned_world`). Every pass that draws the
//! model (up to four cascades, the prepass, the scene, the outline; its hair cards too) then reads
//! the skinned vertex back by its index (skin_compute.wgsl) rather than skinning it again. The
//! skinning is the vertex shader's own functions, so the picture is the vertex-shader path's.
//!
//! A crowd of more vertices than one binding may hold (128 MiB is all WebGPU promises: 2.8 million
//! vertices) is spread over several buffers ([`ComputeSkin::place`]), and each draw binds the one
//! its model is in.
//!
//! A draw's run starts at `DrawUniform::params[3]`, vertices (a float holds every count a
//! buffer is given, [`MOST_VERTICES`]); cloth drawn from the model's own vertices is drawn with
//! their first vertex as its base vertex, so its indices land in the model's run. Cloth the
//! simulation posed is placed in the vertex shader (there is no skinning to share). Strand hair
//! keeps its own skinning (its points are not the model's vertices).
//!
//! Under temporal anti-aliasing (`temporal.rs`) the skinned vertices are kept a frame longer: two
//! frames' buffers in turn, this frame's written while the frame before's are read by the pass that
//! draws the models' motion.
//!
//! `Fallback` (no compute) and the setting off skin in every pass's vertex shader
//! (skin_vertex.wgsl), with none of this held.

use std::collections::HashMap;
use std::num::NonZeroU64;

use crate::tier::{self, Tier, Variant};

/// Invocations per workgroup (skin_pass.wgsl `WORKGROUP`).
const WORKGROUP: u32 = 64;
/// Bytes of one skinned vertex: position, normal, tangent and up, in three vec4s.
pub(crate) const SKINNED_BYTES: u64 = 48;
/// The most vertices a buffer is given, whatever a binding may hold: what a float counts exactly.
const MOST_VERTICES: u64 = 1 << f32::MANTISSA_DIGITS;

/// One instance to skin this frame.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Job {
    /// Its draw slot (the draw uniform's dynamic offset).
    pub(crate) slot: u32,
    /// Its model's index.
    pub(crate) model: usize,
    pub(crate) vertices: u32,
    pub(crate) place: Place,
}

/// Where an instance's skinned vertices are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Place {
    /// Which of its frame's buffers they are in.
    pub(crate) buffer: usize,
    /// The first of them there.
    pub(crate) first: u32,
}

/// One of a frame's buffers of skinned vertices.
struct Skinned {
    buffer: wgpu::Buffer,
    /// How many vertices it holds.
    capacity: u64,
    /// The compute pass's group 0 and the model pipelines' group 1 (`Layouts::draw_skinned`), and
    /// the draw uniform buffer they were made for.
    groups: Option<(wgpu::Buffer, wgpu::BindGroup, wgpu::BindGroup)>,
}

pub(crate) struct ComputeSkin {
    device: wgpu::Device,
    pipeline_cache: Option<wgpu::PipelineCache>,
    pipeline: std::cell::OnceCell<wgpu::ComputePipeline>,
    /// Group 0: the draw uniform and the skinned vertices, written; group 1: a model's vertices.
    draws_layout: wgpu::BindGroupLayout,
    model_layout: wgpu::BindGroupLayout,
    /// The skinned vertices: this frame's, and while they are kept the frame before's in the other
    /// ([`ComputeSkin::prepare`]).
    frames: Vec<Vec<Skinned>>,
    /// The one this frame writes.
    current: usize,
    /// The most vertices one buffer holds: what a binding may.
    most: u64,
    /// How many vertices this frame places in each buffer.
    placed: Vec<u64>,
    /// Per model, its vertices as the compute pass reads them.
    models: HashMap<usize, wgpu::BindGroup>,
    /// This frame's instances, one per draw slot.
    jobs: Vec<Job>,
}

impl ComputeSkin {
    pub(crate) fn new(device: &wgpu::Device, pipeline_cache: Option<wgpu::PipelineCache>) -> ComputeSkin {
        let storage = |binding, read_only| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let draws_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("skinning"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: None,
                    },
                    count: None,
                },
                storage(1, false),
            ],
        });
        let model_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("skinned model"),
            entries: &[storage(0, true)],
        });
        let limits = device.limits();
        let bytes = limits.max_storage_buffer_binding_size.min(limits.max_buffer_size);
        ComputeSkin {
            device: device.clone(),
            pipeline_cache,
            pipeline: std::cell::OnceCell::new(),
            draws_layout,
            model_layout,
            frames: vec![Vec::new()],
            current: 0,
            most: (bytes / SKINNED_BYTES).min(MOST_VERTICES),
            placed: Vec::new(),
            models: HashMap::new(),
            jobs: Vec::new(),
        }
    }

    pub(crate) fn pipeline(&self) -> &wgpu::ComputePipeline {
        self.pipeline.get_or_init(|| {
            let layout = self.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("skinning"),
                bind_group_layouts: &[Some(&self.draws_layout), Some(&self.model_layout)],
                immediate_size: 0,
            });
            let module = tier::shader_module(&self.device, Tier::High, "skin", Variant::FULL);
            self.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("skinning"),
                layout: Some(&layout),
                module: &module,
                entry_point: Some("cs_skin"),
                compilation_options: Default::default(),
                cache: self.pipeline_cache.as_ref(),
            })
        })
    }

    /// A new frame: nothing to skin yet.
    pub(crate) fn begin(&mut self) {
        self.jobs.clear();
        self.placed.clear();
    }

    /// The next draw slot's instance, of `model` (`vertices` of them), skinned this frame: where
    /// its skinned vertices go. A buffer takes models until the next is more than a binding may
    /// hold. (One model always fits: its own vertices are larger, and bound whole.)
    pub(crate) fn place(&mut self, model: usize, vertices: u32) -> Place {
        let count = vertices as u64;
        if self.placed.last().is_none_or(|placed| placed + count > self.most) {
            self.placed.push(0);
        }
        let buffer = self.placed.len() - 1;
        let place = Place { buffer, first: self.placed[buffer] as u32 };
        self.placed[buffer] += count;
        self.jobs.push(Job { slot: self.jobs.len() as u32, model, vertices, place });
        place
    }

    /// Room for the skinned vertices placed ([`ComputeSkin::place`]), and the groups made for
    /// `draws` (the draw uniform buffer) and `layout` (`Layouts::draw_skinned`). `keep`: the frame
    /// before's skinned vertices are kept, this frame's written into the other frame's buffers.
    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        draws: &wgpu::Buffer,
        layout: &wgpu::BindGroupLayout,
        draw_bytes: u64,
        keep: bool,
    ) {
        if keep {
            self.frames.resize_with(2, Vec::new);
            self.current = 1 - self.current;
        } else {
            self.frames.truncate(1);
            self.current = 0;
        }
        for (i, &vertices) in self.placed.iter().enumerate() {
            let buffers = &mut self.frames[self.current];
            if buffers.get(i).is_none_or(|held| held.capacity < vertices) {
                let capacity = vertices.next_power_of_two().max(1024).min(self.most);
                let made = Skinned { buffer: skinned_buffer(device, capacity), capacity, groups: None };
                match buffers.get_mut(i) {
                    Some(held) => *held = made,
                    None => buffers.push(made),
                }
            }
            let Skinned { buffer, groups, .. } = &mut buffers[i];
            if groups.as_ref().is_some_and(|(held, _, _)| held == draws) {
                continue;
            }
            let uniform = wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                buffer: draws,
                offset: 0,
                size: NonZeroU64::new(draw_bytes),
            });
            let compute = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("skinning"),
                layout: &self.draws_layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: uniform.clone() },
                    wgpu::BindGroupEntry { binding: 1, resource: buffer.as_entire_binding() },
                ],
            });
            let render = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("model draws, skinned"),
                layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: uniform },
                    wgpu::BindGroupEntry { binding: 1, resource: buffer.as_entire_binding() },
                ],
            });
            *groups = Some((draws.clone(), compute, render));
        }
    }

    /// The model pipelines' group 1 for the model in draw slot `slot` (after
    /// [`ComputeSkin::prepare`]).
    pub(crate) fn render_group(&self, slot: u32) -> &wgpu::BindGroup {
        self.groups(self.jobs[slot as usize].place).1
    }

    /// The compute pass's group 0 and the model pipelines' group 1 for what is skinned at `place`.
    fn groups(&self, place: Place) -> (&wgpu::BindGroup, &wgpu::BindGroup) {
        let (_, compute, render) = self.frames[self.current][place.buffer].groups.as_ref().expect("skinning prepared");
        (compute, render)
    }

    /// The buffer with what was skinned at `now` this frame, and the one with what was at `before`
    /// a frame before (while those are kept).
    pub(crate) fn vertices(&self, now: Place, before: Place) -> [&wgpu::Buffer; 2] {
        let [now, before] = [(self.current, now), (1 - self.current, before)];
        [now, before].map(|(frame, place)| &self.frames[frame][place.buffer].buffer)
    }

    /// How many buffers hold skinned vertices, and the most vertices one has room for.
    #[cfg(test)]
    pub(crate) fn held(&self) -> (usize, u64) {
        let held = self.frames.iter().flatten().map(|skinned| skinned.capacity);
        (held.clone().count(), held.max().unwrap_or(0))
    }

    /// The group the compute pass reads `model`'s `vertices` through, made when first asked for.
    pub(crate) fn model(&mut self, device: &wgpu::Device, model: usize, vertices: &wgpu::Buffer) {
        self.models.entry(model).or_insert_with(|| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("skinned model"),
                layout: &self.model_layout,
                entries: &[wgpu::BindGroupEntry { binding: 0, resource: vertices.as_entire_binding() }],
            })
        });
    }

    /// A model released: its group is dropped.
    pub(crate) fn forget(&mut self, model: usize) {
        self.models.remove(&model);
    }

    /// The frame's skinning, before anything draws a model.
    pub(crate) fn encode(&self, encoder: &mut wgpu::CommandEncoder, profiler: &crate::timing::Profiler) {
        if self.jobs.is_empty() {
            return;
        }
        let stamp = profiler.pass("skinning");
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("skinning"),
            timestamp_writes: stamp.as_ref().map(crate::timing::Stamp::compute),
        });
        pass.set_pipeline(self.pipeline());
        for job in &self.jobs {
            pass.set_bind_group(0, self.groups(job.place).0, &[(job.slot as u64 * crate::DRAW_STRIDE) as u32]);
            pass.set_bind_group(1, &self.models[&job.model], &[]);
            pass.dispatch_workgroups(job.vertices.div_ceil(WORKGROUP), 1, 1);
        }
    }
}

fn skinned_buffer(device: &wgpu::Device, vertices: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("skinned vertices"),
        size: vertices * SKINNED_BYTES,
        usage: wgpu::BufferUsages::STORAGE,
        mapped_at_creation: false,
    })
}

#[cfg(test)]
mod tests {
    use integra_model::recipe::MAX_BONES;

    /// The shaders hold every bone a model may have: one past what they hold is drawn by another
    /// bone's turn, and nothing else says so.
    #[test]
    fn the_shaders_hold_as_many_bones_as_a_model_may_have() {
        let draw = include_str!("shaders/draw.wgsl");
        assert!(draw.contains(&format!("const MAX_BONES: u32 = {MAX_BONES}u;")));
        assert!(draw.contains(&format!("bones: array<vec4<f32>, {}>,", MAX_BONES * 2)));
        for shader in [include_str!("shaders/model.wgsl"), include_str!("shaders/skin_pass.wgsl")] {
            assert!(shader.contains("min(j, MAX_BONES - 1u) * 2u"));
        }
    }
}
