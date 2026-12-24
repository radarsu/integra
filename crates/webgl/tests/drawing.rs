//! What WebGL2 has another way of doing than wgpu says it (a base vertex, texels loaded without a
//! sampler, layers, rows of any length), drawn on a real GL context and read back; and what it cannot
//! do, refused by name. Runs over a CPU GL context only (`scripts/soft.sh`):
//!
//!   scripts/soft.sh cargo test -p integra-webgl --test drawing

mod common;

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const SIDE: u32 = 4;
const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
}

/// What a pipeline of [`Gpu::pipeline`] is made of besides its shaders.
#[derive(Default)]
struct Input<'a> {
    groups: &'a [Option<&'a wgpu::BindGroupLayout>],
    buffers: &'a [Option<wgpu::VertexBufferLayout<'a>>],
}

impl Gpu {
    fn new() -> Option<Gpu> {
        let (device, queue) = common::device()?;
        Some(Gpu { device, queue })
    }

    /// What `f` gives, and the validation error it raised, if any.
    fn error<T>(&self, f: impl FnOnce() -> T) -> (T, Option<String>) {
        let scope = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let value = f();
        (value, pollster::block_on(scope.pop()).map(|error| error.to_string()))
    }

    fn refuses<T>(&self, why: &str, f: impl FnOnce() -> T) -> T {
        let (value, error) = self.error(f);
        assert!(error.as_ref().is_some_and(|e| e.contains(why)), "wanted an error with {why:?}: {error:?}");
        value
    }

    fn buffer(&self, usage: wgpu::BufferUsages, bytes: &[u8]) -> wgpu::Buffer {
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: bytes.len() as u64,
            usage: usage | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&buffer, 0, bytes);
        buffer
    }

    fn texture(&self, format: wgpu::TextureFormat, side: u32, layers: u32) -> wgpu::Texture {
        let renders = if layers == 1 { wgpu::TextureUsages::RENDER_ATTACHMENT } else { wgpu::TextureUsages::empty() };
        self.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: side, height: side, depth_or_array_layers: layers },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: renders
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        })
    }

    /// `texture`'s layers from `layer` on filled from `bytes`, `row` bytes from row to row.
    fn write(&self, texture: &wgpu::Texture, layer: u32, layers: u32, bytes: &[u8], row: u32) {
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d { x: 0, y: 0, z: layer },
                aspect: wgpu::TextureAspect::All,
            },
            bytes,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(texture.height()) },
            wgpu::Extent3d { depth_or_array_layers: layers, ..texture.size() },
        );
    }

    /// The bind group of `entries`, each seen by both stages, and its layout.
    fn bind(
        &self,
        entries: &[(wgpu::BindingType, wgpu::BindingResource<'_>)],
    ) -> (wgpu::BindGroupLayout, wgpu::BindGroup) {
        let kinds: Vec<_> = (0..)
            .zip(entries)
            .map(|(binding, (ty, _))| wgpu::BindGroupLayoutEntry {
                binding,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: *ty,
                count: None,
            })
            .collect();
        let layout =
            self.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &kinds });
        let bound: Vec<_> = (0..)
            .zip(entries)
            .map(|(binding, (_, resource))| wgpu::BindGroupEntry { binding, resource: resource.clone() })
            .collect();
        let group =
            self.device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &layout, entries: &bound });
        (layout, group)
    }

    fn pipeline(&self, wgsl: &str, input: Input<'_>) -> wgpu::RenderPipeline {
        let module = self.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(wgsl.into()),
        });
        let layout = self.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: input.groups,
            immediate_size: 0,
        });
        self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("test"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: input.buffers,
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(FORMAT.into())],
            }),
            multiview_mask: None,
            cache: None,
        })
    }

    /// The texels of a target `draw` drew into, over black.
    fn drawn(&self, draw: impl FnOnce(&mut wgpu::RenderPass<'_>)) -> Vec<[u8; 4]> {
        let target = self.texture(FORMAT, SIDE, 1);
        let view = target.create_view(&Default::default());
        let mut encoder = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            draw(&mut pass);
        }
        self.queue.submit([encoder.finish()]);
        self.read(&target, 0)
    }

    /// The texels of one layer.
    fn read(&self, texture: &wgpu::Texture, layer: u32) -> Vec<[u8; 4]> {
        let (width, height) = (texture.width(), texture.height());
        let row = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(row * height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo { origin: wgpu::Origin3d { x: 0, y: 0, z: layer }, ..texture.as_image_copy() },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None },
            },
            wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        );
        self.queue.submit([encoder.finish()]);
        buffer.slice(..).map_async(wgpu::MapMode::Read, |result| result.expect("mapped"));
        self.device.poll(wgpu::PollType::wait_indefinitely()).expect("polled");
        let mapped = buffer.slice(..).get_mapped_range().expect("the readback is mapped");
        let rows = mapped.chunks(row as usize);
        rows.flat_map(|r| r[..width as usize * 4].chunks(4).map(|t| [t[0], t[1], t[2], t[3]]).collect::<Vec<_>>())
            .collect()
    }
}

/// A vertex shader of one triangle over the whole target, asking for the vertex index.
const WHOLE: &str = "
@vertex fn vs(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}
";

fn texture_type(sample_type: wgpu::TextureSampleType, view_dimension: wgpu::TextureViewDimension) -> wgpu::BindingType {
    wgpu::BindingType::Texture { sample_type, view_dimension, multisampled: false }
}

/// Four vertices of nothing, then a triangle over the whole target; three instances' colours. Drawn
/// from its base vertex and first instance, then from the base alone, so that each moves its own buffers.
#[test]
fn a_base_vertex_reads_the_vertex_buffers_from_further_on() {
    let Some(gpu) = Gpu::new() else { return };
    let positions: [[f32; 2]; 7] = [[9.0; 2], [9.0; 2], [9.0; 2], [9.0; 2], [-1.0, -1.0], [3.0, -1.0], [-1.0, 3.0]];
    let positions: Vec<u8> = positions.iter().flatten().flat_map(|v| v.to_ne_bytes()).collect();
    let vertices = gpu.buffer(wgpu::BufferUsages::VERTEX, &positions);
    let colours = gpu.buffer(wgpu::BufferUsages::VERTEX, &[RED, GREEN, BLUE].concat());
    let indices = gpu.buffer(wgpu::BufferUsages::INDEX, &[0, 0, 1, 0, 2, 0, 0, 0]);
    let layout =
        |stride, step_mode, attributes| Some(wgpu::VertexBufferLayout { array_stride: stride, step_mode, attributes });
    let buffers = [
        layout(8, wgpu::VertexStepMode::Vertex, &wgpu::vertex_attr_array![0 => Float32x2]),
        layout(4, wgpu::VertexStepMode::Instance, &wgpu::vertex_attr_array![1 => Unorm8x4]),
    ];
    let wgsl = "
struct Out { @builtin(position) at: vec4<f32>, @location(0) colour: vec4<f32> }
@vertex fn vs(@location(0) at: vec2<f32>, @location(1) colour: vec4<f32>) -> Out {
    return Out(vec4<f32>(at, 0.0, 1.0), colour);
}
@fragment fn fs(in: Out) -> @location(0) vec4<f32> { return in.colour; }
";
    let pipeline = gpu.pipeline(wgsl, Input { buffers: &buffers, ..Default::default() });
    let drawn = |base: i32, instance: u32| {
        gpu.drawn(|pass| {
            pass.set_pipeline(&pipeline);
            pass.set_vertex_buffer(0, vertices.slice(..));
            pass.set_vertex_buffer(1, colours.slice(..));
            pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint16);
            pass.draw_indexed(0..3, 0, 2..3);
            pass.draw_indexed(0..3, base, instance..instance + 1);
        })
    };
    assert_eq!(drawn(4, 1), [GREEN; 16]);
    assert_eq!(drawn(4, 0), [RED; 16]);
    assert_eq!(drawn(0, 1), [[0, 0, 0, 255]; 16], "the four vertices before it draw nothing");
    gpu.refuses("vertex buffer 0 is read from byte -8 on", || drawn(-1, 0));
}

#[test]
fn a_base_vertex_is_refused_where_the_shader_asks_for_the_vertex_index() {
    let Some(gpu) = Gpu::new() else { return };
    let indices = gpu.buffer(wgpu::BufferUsages::INDEX, &[0, 0, 1, 0, 2, 0, 0, 0]);
    let wgsl =
        format!("{WHOLE} @fragment fn fs() -> @location(0) vec4<f32> {{ return vec4<f32>(1.0, 0.0, 0.0, 1.0); }}");
    let pipeline = gpu.pipeline(&wgsl, Input::default());
    let drawn = |base| {
        gpu.drawn(|pass| {
            pass.set_pipeline(&pipeline);
            pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint16);
            pass.draw_indexed(0..3, base, 0..1);
        })
    };
    assert_eq!(drawn(0), [RED; 16]);
    gpu.refuses("a base vertex for a shader that asks for the vertex index", || drawn(1));
}

/// A texture of numbers, which cannot be filtered, loaded on the unit a linear sampler was left on.
#[test]
fn texels_are_loaded_past_the_sampler_an_earlier_draw_left() {
    let Some(gpu) = Gpu::new() else { return };
    let sampler = gpu.device.create_sampler(&wgpu::SamplerDescriptor {
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        mipmap_filter: wgpu::MipmapFilterMode::Linear,
        ..Default::default()
    });
    let filtered = gpu.texture(FORMAT, 1, 1);
    gpu.write(&filtered, 0, 1, &GREEN, 4);
    let numbers = gpu.texture(wgpu::TextureFormat::Rgba8Uint, 1, 1);
    gpu.write(&numbers, 0, 1, &[255, 0, 0, 1], 4);
    let two = wgpu::TextureViewDimension::D2;
    let (sampled_layout, sampled) = gpu.bind(&[
        (
            texture_type(wgpu::TextureSampleType::Float { filterable: true }, two),
            wgpu::BindingResource::TextureView(&filtered.create_view(&Default::default())),
        ),
        (wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), wgpu::BindingResource::Sampler(&sampler)),
    ]);
    let (loaded_layout, loaded) = gpu.bind(&[(
        texture_type(wgpu::TextureSampleType::Uint, two),
        wgpu::BindingResource::TextureView(&numbers.create_view(&Default::default())),
    )]);
    let sampling = gpu.pipeline(
        &format!(
            "{WHOLE}
@group(0) @binding(0) var image: texture_2d<f32>;
@group(0) @binding(1) var filtering: sampler;
@fragment fn fs() -> @location(0) vec4<f32> {{ return textureSampleLevel(image, filtering, vec2<f32>(0.5), 0.0); }}"
        ),
        Input { groups: &[Some(&sampled_layout)], ..Default::default() },
    );
    let loading = gpu.pipeline(
        &format!(
            "{WHOLE}
@group(0) @binding(0) var image: texture_2d<u32>;
@fragment fn fs() -> @location(0) vec4<f32> {{ return vec4<f32>(textureLoad(image, vec2<i32>(0), 0)); }}"
        ),
        Input { groups: &[Some(&loaded_layout)], ..Default::default() },
    );
    let texels = gpu.drawn(|pass| {
        pass.set_pipeline(&sampling);
        pass.set_bind_group(0, &sampled, &[]);
        pass.draw(0..3, 0..1);
        pass.set_pipeline(&loading);
        pass.set_bind_group(0, &loaded, &[]);
        pass.draw(0..3, 0..1);
    });
    assert_eq!(texels, [RED; 16]);
}

/// Six square layers, and twelve, which GL could as well take for cubes: the second three written in one
/// go, copied over in one go, and every layer read by a shader.
#[test]
fn six_square_layers_are_an_array() {
    let Some(gpu) = Gpu::new() else { return };
    let array = wgpu::TextureViewDimension::D2Array;
    for layers in [6, 12] {
        let (texture, copy) = (gpu.texture(FORMAT, SIDE, layers), gpu.texture(FORMAT, SIDE, layers));
        let colour = |layer: u32| [layer as u8 * 20, 255 - layer as u8 * 20, 7, 255];
        for (from, count) in [(0, 3), (3, layers - 3)] {
            let bytes: Vec<u8> = (from..from + count).flat_map(|layer| colour(layer).repeat(16)).collect();
            gpu.write(&texture, from, count, &bytes, SIDE * 4);
        }
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_texture(texture.as_image_copy(), copy.as_image_copy(), texture.size());
        gpu.queue.submit([encoder.finish()]);
        let view = copy.create_view(&wgpu::TextureViewDescriptor { dimension: Some(array), ..Default::default() });
        let (layout, group) = gpu.bind(&[(
            texture_type(wgpu::TextureSampleType::Float { filterable: true }, array),
            wgpu::BindingResource::TextureView(&view),
        )]);
        let wgsl = format!(
            "{WHOLE}
@group(0) @binding(0) var image: texture_2d_array<f32>;
@fragment fn fs(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {{
    let i = i32(at.y) * {SIDE} + i32(at.x);
    return textureLoad(image, vec2<i32>(1, 2), min(i, {layers} - 1), 0);
}}"
        );
        let pipeline = gpu.pipeline(&wgsl, Input { groups: &[Some(&layout)], ..Default::default() });
        let texels = gpu.drawn(|pass| {
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.draw(0..3, 0..1);
        });
        let expected: Vec<[u8; 4]> = (0..16).map(|i| colour(i.min(layers - 1))).collect();
        assert_eq!(texels, expected, "{layers} layers");
        for layer in 0..layers {
            assert_eq!(gpu.read(&copy, layer), [colour(layer); 16], "layer {layer} of {layers}");
        }
        let cube =
            wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::Cube), ..Default::default() };
        gpu.refuses("views of a texture's layers as a cube", || texture.create_view(&cube));
    }
}

/// Rows 18 bytes apart, of texels of 4: GL is told of rows by the texel.
#[test]
fn rows_a_part_of_a_texel_apart_land_whole() {
    let Some(gpu) = Gpu::new() else { return };
    let texture = gpu.texture(FORMAT, SIDE, 2);
    let texel = |i: u32| [i as u8, 100 + i as u8, 200, 255];
    let mut bytes = Vec::new();
    for row in 0..8 {
        bytes.extend((0..4).flat_map(|x| texel(row * 4 + x)));
        bytes.extend([99, 99]);
    }
    gpu.write(&texture, 0, 2, &bytes, 18);
    for layer in 0..2 {
        let expected: Vec<[u8; 4]> = (0..16).map(|i| texel(layer * 16 + i)).collect();
        assert_eq!(gpu.read(&texture, layer), expected, "layer {layer}");
    }
}

/// WebGL2 has no name for texels in this order; what is drawn into them needs none.
#[test]
fn texels_of_bgra_are_neither_written_nor_read_back() {
    let Some(gpu) = Gpu::new() else { return };
    let texture = gpu.texture(wgpu::TextureFormat::Bgra8Unorm, SIDE, 1);
    let why = "writing or reading back the texels of Bgra8Unorm";
    gpu.refuses(why, || gpu.write(&texture, 0, 1, &[0; 64], 16));
    gpu.refuses(why, || gpu.read(&texture, 0));
    let bytes = gpu.buffer(wgpu::BufferUsages::COPY_SRC, &[0; 1024]);
    gpu.refuses(why, || {
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        encoder.copy_buffer_to_texture(
            wgpu::TexelCopyBufferInfo {
                buffer: &bytes,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(256), rows_per_image: None },
            },
            texture.as_image_copy(),
            texture.size(),
        );
    });
}

/// A storage buffer before a uniform one: refused, and the uniform keeps its slot.
#[test]
fn a_storage_binding_is_refused_and_leaves_the_uniforms_alone() {
    let Some(gpu) = Gpu::new() else { return };
    let uniform = |values: [f32; 4]| {
        let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_ne_bytes()).collect();
        gpu.buffer(wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::STORAGE, &bytes)
    };
    let (green, red) = (uniform([0.0, 1.0, 0.0, 1.0]), uniform([1.0, 0.0, 0.0, 1.0]));
    let kind = |ty| wgpu::BindingType::Buffer { ty, has_dynamic_offset: false, min_binding_size: None };
    let (layout, group) = gpu.refuses("binding 1: integra-webgl: not supported: storage buffers", || {
        gpu.bind(&[
            (kind(wgpu::BufferBindingType::Uniform), green.as_entire_binding()),
            (kind(wgpu::BufferBindingType::Storage { read_only: true }), red.as_entire_binding()),
        ])
    });
    let wgsl = format!(
        "{WHOLE}
@group(0) @binding(0) var<uniform> colour: vec4<f32>;
@fragment fn fs() -> @location(0) vec4<f32> {{ return colour; }}"
    );
    let pipeline = gpu.pipeline(&wgsl, Input { groups: &[Some(&layout)], ..Default::default() });
    let texels = gpu.drawn(|pass| {
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
    });
    assert_eq!(texels, [GREEN; 16]);
}

#[test]
fn vertex_buffers_past_what_webgl_takes_are_refused() {
    let Some(gpu) = Gpu::new() else { return };
    let limits = gpu.device.limits();
    assert_eq!((limits.max_vertex_buffers, limits.max_vertex_buffer_array_stride), (8, 252));
    let wgsl = "
@vertex fn vs(@location(0) at: vec4<f32>) -> @builtin(position) vec4<f32> { return at; }
@fragment fn fs() -> @location(0) vec4<f32> { return vec4<f32>(1.0); }
";
    let attributes = wgpu::vertex_attr_array![0 => Float32x4];
    let buffer = |stride| {
        Some(wgpu::VertexBufferLayout {
            array_stride: stride,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &attributes,
        })
    };
    let (_, error) = gpu.error(|| gpu.pipeline(wgsl, Input { buffers: &[buffer(252)], ..Default::default() }));
    assert_eq!(error, None);
    gpu.refuses("vertex buffer 0: 256 bytes a vertex, of at most 252", || {
        gpu.pipeline(wgsl, Input { buffers: &[buffer(256)], ..Default::default() })
    });
    let mut nine: [Option<wgpu::VertexBufferLayout<'_>>; 9] = [const { None }; 9];
    nine[8] = buffer(16);
    gpu.refuses("at most 8 vertex buffers", || gpu.pipeline(wgsl, Input { buffers: &nine, ..Default::default() }));
}
