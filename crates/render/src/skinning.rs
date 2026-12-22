//! Compute skinning ([`Settings::compute_skinning`](crate::Settings::compute_skinning), `High`):
//! every model instance a frame draws (seen by the camera or casting into a cascade) is skinned
//! once, in a compute pass before the shadow maps, into a run of its own of one shared buffer:
//! each vertex posed by its bones (optimised centres of rotation, skin.wgsl's `skin_centre`) and
//! placed in the world by the instance's transform (`skinned_world`). Every pass that draws the
//! model (up to four cascades, the prepass, the scene, the outline; its hair cards too) then reads
//! the skinned vertex back by its index (skin_compute.wgsl) rather than skinning it again. The
//! skinning is the vertex shader's own functions, so the picture is the vertex-shader path's.
//!
//! A draw's run starts at `DrawUniform::params[3]`, vertices (a float holds every count a
//! buffer can); cloth drawn from the model's own vertices is drawn with their first vertex as
//! its base vertex, so its indices land in the model's run. Cloth the simulation posed is placed
//! in the vertex shader (there is no skinning to share). Strand hair keeps its own skinning (its
//! points are not the model's vertices).
//!
//! Under temporal anti-aliasing (`temporal.rs`) the skinned vertices are kept a frame longer: two
//! buffers in turn, this frame's written while the frame before's is read by the pass that draws
//! the models' motion.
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

/// One instance to skin this frame.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Job {
    /// Its draw slot (the draw uniform's dynamic offset).
    pub(crate) slot: u32,
    /// Its model's index.
    pub(crate) model: usize,
    pub(crate) vertices: u32,
}

pub(crate) struct ComputeSkin {
    device: wgpu::Device,
    pipeline_cache: Option<wgpu::PipelineCache>,
    pipeline: std::cell::OnceCell<wgpu::ComputePipeline>,
    /// Group 0: the draw uniform and the skinned vertices, written; group 1: a model's vertices.
    draws_layout: wgpu::BindGroupLayout,
    model_layout: wgpu::BindGroupLayout,
    /// The skinned vertices and how many each holds: this frame's, and while they are kept the
    /// frame before's in the other ([`ComputeSkin::prepare`]).
    buffers: Vec<(wgpu::Buffer, u64)>,
    /// The buffer this frame writes.
    current: usize,
    /// Per buffer, the compute pass's group 0 and the model pipelines' group 1
    /// (`Layouts::draw_skinned`), made for the draw uniform buffer they hold.
    groups: Vec<Option<(wgpu::Buffer, wgpu::BindGroup, wgpu::BindGroup)>>,
    /// Per model, its vertices as the compute pass reads them.
    models: HashMap<usize, wgpu::BindGroup>,
    /// This frame's instances.
    pub(crate) jobs: Vec<Job>,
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
        let capacity = 1024;
        ComputeSkin {
            device: device.clone(),
            pipeline_cache,
            pipeline: std::cell::OnceCell::new(),
            draws_layout,
            model_layout,
            buffers: vec![(skinned_buffer(device, capacity), capacity)],
            current: 0,
            groups: vec![None],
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

    /// Room for `vertices` skinned vertices, and the groups made for `draws` (the draw uniform
    /// buffer) and `layout` (`Layouts::draw_skinned`). `keep`: the frame before's skinned vertices
    /// are kept, this frame's written into the other buffer.
    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        vertices: u64,
        draws: &wgpu::Buffer,
        layout: &wgpu::BindGroupLayout,
        draw_bytes: u64,
        keep: bool,
    ) {
        if keep {
            if self.buffers.len() < 2 {
                let capacity = vertices.next_power_of_two().max(1024);
                self.buffers.push((skinned_buffer(device, capacity), capacity));
                self.groups.push(None);
            }
            self.current = 1 - self.current;
        } else {
            self.buffers.truncate(1);
            self.groups.truncate(1);
            self.current = 0;
        }
        let i = self.current;
        if vertices > self.buffers[i].1 {
            let capacity = vertices.next_power_of_two();
            self.buffers[i] = (skinned_buffer(device, capacity), capacity);
            self.groups[i] = None;
        }
        if self.groups[i].as_ref().is_some_and(|(held, _, _)| held != draws) {
            self.groups[i] = None;
        }
        if self.groups[i].is_none() {
            let buffer = &self.buffers[i].0;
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
            self.groups[i] = Some((draws.clone(), compute, render));
        }
    }

    /// The model pipelines' group 1 (after [`ComputeSkin::prepare`]).
    pub(crate) fn render_group(&self) -> &wgpu::BindGroup {
        &self.groups[self.current].as_ref().expect("skinning prepared").2
    }

    /// The skinned vertices this frame writes, and the frame before's (while they are kept: else
    /// this frame's again).
    pub(crate) fn vertices(&self) -> [&wgpu::Buffer; 2] {
        let before = self.buffers.get(1 - self.current).unwrap_or(&self.buffers[self.current]);
        [&self.buffers[self.current].0, &before.0]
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
        let Some((_, compute, _)) = &self.groups[self.current] else { return };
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
            pass.set_bind_group(0, compute, &[(job.slot as u64 * crate::DRAW_STRIDE) as u32]);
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
