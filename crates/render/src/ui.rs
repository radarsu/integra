//! Drawing [`integra_ui::Paint`]s: the UI goes on top of the scene in its own pass, onto the same
//! (resolved, single-sampled) target, one instanced draw for every quad. The shader antialiases
//! edges itself, so the pass needs no multisampling or depth.

use bytemuck::{Pod, Zeroable};
use integra_ui::{Paint, Quad};

use crate::tier::{self, Tier};
use crate::uploads;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Globals {
    /// Width, height, 1 if the target encodes sRGB, unused.
    viewport: [f32; 4],
}

struct GpuAtlas {
    bind_group: wgpu::BindGroup,
    texture: wgpu::Texture,
    revision: u64,
    id: usize,
}

pub(crate) struct UiLayer {
    tier: Tier,
    format: wgpu::TextureFormat,
    pipeline_cache: Option<wgpu::PipelineCache>,
    pipeline_layout: wgpu::PipelineLayout,
    pipeline: std::cell::OnceCell<wgpu::RenderPipeline>,
    layout: wgpu::BindGroupLayout,
    globals: wgpu::Buffer,
    sampler: wgpu::Sampler,
    atlas: Option<GpuAtlas>,
    instances: wgpu::Buffer,
    capacity: usize,
    uploaded: Vec<Quad>,
}

const ATTRIBUTES: [wgpu::VertexAttribute; 7] = wgpu::vertex_attr_array![
    0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4
];

impl UiLayer {
    pub fn new(
        device: &wgpu::Device,
        tier: Tier,
        format: wgpu::TextureFormat,
        pipeline_cache: Option<wgpu::PipelineCache>,
    ) -> UiLayer {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ui"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ui"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("ui globals"),
            size: size_of::<Globals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("ui atlas"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let capacity = 256;
        UiLayer {
            tier,
            format,
            pipeline_cache,
            pipeline_layout,
            pipeline: std::cell::OnceCell::new(),
            layout,
            globals,
            sampler,
            atlas: None,
            instances: allocate(device, capacity),
            capacity,
            uploaded: Vec::new(),
        }
    }

    pub(crate) fn pipeline(&self, device: &wgpu::Device) -> &wgpu::RenderPipeline {
        self.pipeline.get_or_init(|| {
            let shader = tier::shader_module(device, self.tier, "ui", crate::Variant::FULL);
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("ui"),
                layout: Some(&self.pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_ui"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: size_of::<Quad>() as u64,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &ATTRIBUTES,
                    })],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs_ui"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: self.format,
                        blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: self.pipeline_cache.as_ref(),
            })
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn encode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        paint: &Paint,
        size: (u32, u32),
        srgb_target: bool,
        stamp: Option<&crate::timing::Stamp>,
    ) {
        if paint.quads.is_empty() {
            return;
        }
        self.upload_atlas(device, queue, paint);
        let Some(atlas) = &self.atlas else { return };
        let globals = Globals { viewport: [size.0 as f32, size.1 as f32, srgb_target as u8 as f32, 0.0] };
        uploads::write_buffer(queue, &self.globals, 0, bytemuck::bytes_of(&globals));
        if paint.quads.len() > self.capacity {
            self.capacity = paint.quads.len().next_power_of_two();
            self.instances = allocate(device, self.capacity);
            self.uploaded.clear();
        }
        if let Some(range) = changed_quads(&self.uploaded, paint.quads) {
            uploads::write_buffer(queue, 
                &self.instances,
                (range.start * size_of::<Quad>()) as u64,
                bytemuck::cast_slice(&paint.quads[range.clone()]),
            );
            // Keep the unchanged prefix/suffix without copying the whole paint again.
            let common_end = range.end.min(self.uploaded.len());
            self.uploaded[range.start..common_end].copy_from_slice(&paint.quads[range.start..common_end]);
            if paint.quads.len() > self.uploaded.len() {
                self.uploaded.extend_from_slice(&paint.quads[self.uploaded.len()..]);
            }
        }
        self.uploaded.truncate(paint.quads.len());

        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("ui"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: stamp.map(crate::timing::Stamp::render),
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(self.pipeline(device));
        pass.set_bind_group(0, &atlas.bind_group, &[]);
        pass.set_vertex_buffer(0, self.instances.slice(..));
        pass.draw(0..6, 0..paint.quads.len() as u32);
    }

    /// Upload the atlas when it changed (glyphs and icons are added as they are first drawn).
    fn upload_atlas(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, paint: &Paint) {
        let source = paint.atlas;
        let (width, height) = (source.width(), source.height());
        if let Some(atlas) = &self.atlas
            && atlas.id == source.id()
            && atlas.revision == source.revision()
            && atlas.texture.width() == width
            && atlas.texture.height() == height
        {
            return;
        }
        let reuse = self.atlas.as_ref().filter(|a| a.texture.width() == width && a.texture.height() == height);
        // Only what changed since the last upload, when the atlas can say (a picture rewritten
        // in place, a few new glyphs); everything otherwise.
        let changed = reuse
            .filter(|a| a.id == source.id())
            .and_then(|a| source.changed_since(a.revision))
            .unwrap_or([0, 0, width, height]);
        let reused = reuse.is_some();
        let texture = match reuse {
            Some(atlas) => atlas.texture.clone(),
            None => device.create_texture(&wgpu::TextureDescriptor {
                label: Some("ui atlas"),
                size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            }),
        };
        let [x, y, w, h] = changed;
        if w > 0 && h > 0 {
            uploads::write_texture(queue, 
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d { x, y, z: 0 },
                    aspect: wgpu::TextureAspect::All,
                },
                source.pixels(),
                wgpu::TexelCopyBufferLayout {
                    offset: ((y * width + x) * 4) as u64,
                    bytes_per_row: Some(width * 4),
                    rows_per_image: Some(h),
                },
                wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            );
        }
        if reused && let Some(atlas) = &mut self.atlas {
            atlas.revision = source.revision();
            atlas.id = source.id();
            return;
        }
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ui"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: self.globals.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&view) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&self.sampler) },
            ],
        });
        self.atlas = Some(GpuAtlas { bind_group, texture, revision: source.revision(), id: source.id() });
    }
}

/// Only the span containing changed quads needs uploading. A shorter identical prefix needs
/// no upload; the draw's instance count already hides the old tail.
fn changed_quads(old: &[Quad], new: &[Quad]) -> Option<std::ops::Range<usize>> {
    let start = old.iter().zip(new).position(|(a, b)| a != b).unwrap_or(old.len().min(new.len()));
    if start == new.len() {
        return None;
    }
    let end = if old.len() == new.len() {
        old.iter().zip(new).rposition(|(a, b)| a != b).map_or(start, |i| i + 1)
    } else {
        new.len()
    };
    Some(start..end)
}

fn allocate(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("ui quads"),
        size: (capacity * size_of::<Quad>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

impl UiLayer {
    pub(crate) fn walk(&self, walk: &mut crate::memory::Walk) {
        walk.buffer(crate::GpuUse::Frame, &self.globals);
        walk.buffer(crate::GpuUse::Frame, &self.instances);
        if let Some(atlas) = &self.atlas {
            walk.texture(crate::GpuUse::Interface, &atlas.texture);
        }
    }
}
