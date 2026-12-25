//! A thousand draws a frame on the Rust's `integra-webgl`: the scenes of `../ours/bench.blood`, drawn the same.
//! `../run.mjs bench` builds both and times them in one browser.

use wasm_bindgen::prelude::*;

const DRAWS: u32 = 1000;
const MESHES: u32 = 16;
const STEP: u32 = 256;
const ALIKE: u32 = 16;

#[wasm_bindgen]
pub struct Bench {
    device: wgpu::Device,
    queue: wgpu::Queue,
    surface: wgpu::Surface<'static>,
    pipelines: Vec<wgpu::RenderPipeline>,
    instanced: Vec<wgpu::RenderPipeline>,
    frame: wgpu::BindGroup,
    each: wgpu::BindGroup,
    frame_buffer: wgpu::Buffer,
    each_buffer: wgpu::Buffer,
    places: wgpu::Buffer,
    still: wgpu::Buffer,
    meshes: Vec<(wgpu::Buffer, wgpu::Buffer)>,
    numbers: Vec<f32>,
    ticks: u32,
}

fn buffer(device: &wgpu::Device, queue: &wgpu::Queue, usage: wgpu::BufferUsages, bytes: &[u8]) -> wgpu::Buffer {
    let usage = usage | wgpu::BufferUsages::COPY_DST;
    let size = bytes.len() as u64;
    let buffer = device.create_buffer(&wgpu::BufferDescriptor { label: None, size, usage, mapped_at_creation: false });
    queue.write_buffer(&buffer, 0, bytes);
    buffer
}

fn bytes<T>(items: &[T]) -> &[u8] {
    // SAFETY: numbers, without padding.
    unsafe { std::slice::from_raw_parts(items.as_ptr().cast(), std::mem::size_of_val(items)) }
}

#[wasm_bindgen]
pub async fn open(canvas: web_sys::HtmlCanvasElement, wgsl: String) -> Bench {
    let (width, height) = (canvas.width(), canvas.height());
    let instance = wgpu::Instance::from_custom(integra_webgl::Instance::default());
    let surface = instance.create_surface(wgpu::SurfaceTarget::Canvas(canvas)).unwrap();
    let options = wgpu::RequestAdapterOptions { compatible_surface: Some(&surface), ..Default::default() };
    let adapter = instance.request_adapter(&options).await.unwrap();
    let wanted = wgpu::DeviceDescriptor { required_limits: adapter.limits(), ..Default::default() };
    let (device, queue) = adapter.request_device(&wanted).await.unwrap();
    let mut config = surface.get_default_config(&adapter, width, height).unwrap();
    config.format = wgpu::TextureFormat::Rgba8Unorm;
    surface.configure(&device, &config);
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl(wgsl.into()),
    });
    let entry = |binding, visibility, ty| wgpu::BindGroupLayoutEntry { binding, visibility, ty, count: None };
    let uniform = |has_dynamic_offset| wgpu::BindingType::Buffer {
        ty: wgpu::BufferBindingType::Uniform,
        has_dynamic_offset,
        min_binding_size: None,
    };
    let both = wgpu::ShaderStages::VERTEX_FRAGMENT;
    let layout = |entries: &[_]| {
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries })
    };
    let frame_layout = layout(&[
        entry(0, both, uniform(false)),
        entry(1, both, wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        }),
        entry(2, both, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering)),
    ]);
    let each_layout = layout(&[entry(0, both, uniform(true))]);
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: None,
        bind_group_layouts: &[Some(&frame_layout), Some(&each_layout)],
        immediate_size: 0,
    });
    let corner = wgpu::VertexBufferLayout {
        array_stride: 8,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &wgpu::vertex_attr_array![0 => Float32x2],
    };
    let place = wgpu::VertexBufferLayout {
        array_stride: 16,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &wgpu::vertex_attr_array![1 => Float32x4],
    };
    let build = |entry_point, buffers: &[_], tint: f64| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None,
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some(entry_point),
                compilation_options: Default::default(),
                buffers,
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("shade"),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &[("tint", tint)],
                    ..Default::default()
                },
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        })
    };
    let tints = [0.25, 0.5, 0.75, 1.0];
    let pipelines = tints.map(|tint| build("placed", &[Some(corner.clone())], tint)).into();
    let instanced = tints.map(|tint| build("instanced", &[Some(corner.clone()), Some(place.clone())], tint)).into();
    let frame_buffer = buffer(&device, &queue, wgpu::BufferUsages::UNIFORM, &[0; 64]);
    let each_buffer = buffer(&device, &queue, wgpu::BufferUsages::UNIFORM, &vec![0; (DRAWS * STEP) as usize]);
    let places = buffer(&device, &queue, wgpu::BufferUsages::VERTEX, &vec![0; DRAWS as usize * 16]);
    let at_rest: Vec<[f32; 4]> = (0..DRAWS * ALIKE)
        .map(|i| i / ALIKE)
        .map(|i| [(i % 40) as f32 * 0.05 - 0.95, (i / 40) as f32 * 0.075 - 0.95, 1.0, 1.0])
        .collect();
    let still = buffer(&device, &queue, wgpu::BufferUsages::VERTEX, bytes(&at_rest));
    let size = wgpu::Extent3d { width: 4, height: 4, depth_or_array_layers: 1 };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let rows = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(16), rows_per_image: None };
    queue.write_texture(texture.as_image_copy(), &[255; 64], rows, size);
    let view = texture.create_view(&Default::default());
    let sampler = device.create_sampler(&Default::default());
    let frame = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &frame_layout,
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: frame_buffer.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&view) },
            wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&sampler) },
        ],
    });
    let one = wgpu::BufferBinding { buffer: &each_buffer, offset: 0, size: std::num::NonZeroU64::new(16) };
    let each = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &each_layout,
        entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::Buffer(one) }],
    });
    let meshes = (0..MESHES)
        .map(|_| {
            let corners = [-0.01f32, -0.01, 0.01, -0.01, 0.0, 0.01];
            (
                buffer(&device, &queue, wgpu::BufferUsages::VERTEX, bytes(&corners)),
                buffer(&device, &queue, wgpu::BufferUsages::INDEX, bytes(&[0u16, 1, 2, 0])),
            )
        })
        .collect();
    let numbers = vec![0.0; (DRAWS * STEP / 4) as usize];
    Bench {
        device, queue, surface, pipelines, instanced, frame, each, frame_buffer, each_buffer, places, still, meshes, numbers,
        ticks: 0,
    }
}

#[wasm_bindgen]
impl Bench {
    /// Draws a frame of a scene: 0 a uniform for each draw, 1 an instance for each draw, 2 an instance from
    /// another place in the buffer than the frame before.
    pub fn frame(&mut self, scene: u32) {
        self.ticks += 1;
        let step = if scene == 0 { STEP / 4 } else { 4 };
        let written = if scene == 2 { 0 } else { DRAWS };
        for i in 0..written {
            let at = (i * step) as usize;
            let turn = (self.ticks + i) as f32 * 0.01;
            self.numbers[at] = (i % 40) as f32 * 0.05 - 0.95 + turn.fract() * 0.02;
            self.numbers[at + 1] = (i / 40) as f32 * 0.075 - 0.95;
            self.numbers[at + 2] = 1.0;
            self.numbers[at + 3] = 1.0;
        }
        self.queue.write_buffer(&self.frame_buffer, 0, bytes(&[self.ticks as f32, 1.0, 1.0, 1.0]));
        let into = if scene == 0 { &self.each_buffer } else { &self.places };
        self.queue.write_buffer(into, 0, bytes(&self.numbers[..(written * step) as usize]));
        let wgpu::CurrentSurfaceTexture::Success(shown) = self.surface.get_current_texture() else { return };
        let view = shown.texture.create_view(&Default::default());
        let mut encoder = self.device.create_command_encoder(&Default::default());
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: None,
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        let pipelines = if scene == 0 { &self.pipelines } else { &self.instanced };
        pass.set_bind_group(0, &self.frame, &[]);
        pass.set_bind_group(1, &self.each, &[0]);
        if scene > 0 {
            pass.set_vertex_buffer(1, if scene == 1 { &self.places } else { &self.still }.slice(..));
        }
        for i in 0..DRAWS {
            if i % 10 == 0 {
                pass.set_pipeline(&pipelines[(i / 10 % 4) as usize]);
            }
            let (corners, indices) = &self.meshes[(i % MESHES) as usize];
            pass.set_vertex_buffer(0, corners.slice(..));
            pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint16);
            if scene == 0 {
                pass.set_bind_group(1, &self.each, &[i * STEP]);
                pass.draw_indexed(0..3, 0, 0..1);
            } else {
                let first = if scene == 1 { i } else { i * ALIKE + self.ticks % ALIKE };
                pass.draw_indexed(0..3, 0, first..first + 1);
            }
        }
        drop(pass);
        self.queue.submit([encoder.finish()]);
        self.queue.present(shown);
    }
}
