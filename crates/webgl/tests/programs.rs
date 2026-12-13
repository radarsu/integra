//! The program cache on a real GL context: identical pipelines share a program, a pipeline
//! rebuilt from a new module of the same source reuses it, and the program is deleted once the
//! last pipeline using it is gone. Runs over a CPU GL context only (`scripts/soft.sh`):
//!
//!   scripts/soft.sh cargo test -p integra-webgl --test programs

mod common;

const SHADER: &str = "
struct Tint { color: vec4<f32> }
@group(0) @binding(0) var<uniform> tint: Tint;

@vertex
fn vs(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs() -> @location(0) vec4<f32> {
    return tint.color;
}

@fragment
fn fs_other() -> @location(0) vec4<f32> {
    return tint.color.bgra;
}
";

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    layout: wgpu::PipelineLayout,
    bind_group: wgpu::BindGroup,
}

fn gpu() -> Option<Gpu> {
    let (device, queue) = common::device()?;
    let group = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: None,
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        }],
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: None,
        bind_group_layouts: &[Some(&group)],
        immediate_size: 0,
    });
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: 16,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    queue.write_buffer(&buffer, 0, &[0, 0, 0x80, 0x3f].repeat(4));
    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &group,
        entries: &[wgpu::BindGroupEntry { binding: 0, resource: buffer.as_entire_binding() }],
    });
    Some(Gpu { device, queue, layout, bind_group })
}

impl Gpu {
    fn module(&self) -> wgpu::ShaderModule {
        self.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("test"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        })
    }

    fn pipeline(&self, module: &wgpu::ShaderModule, fragment: &str) -> wgpu::RenderPipeline {
        self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("test"),
            layout: Some(&self.layout),
            vertex: wgpu::VertexState {
                module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module,
                entry_point: Some(fragment),
                compilation_options: Default::default(),
                targets: &[Some(FORMAT.into())],
            }),
            multiview_mask: None,
            cache: None,
        })
    }

    fn stats(&self) -> integra_webgl::Stats {
        integra_webgl::stats(&self.device).expect("an integra-webgl device")
    }

    /// Draw once with `pipeline` (its program's first use) and submit.
    fn draw(&self, pipeline: &wgpu::RenderPipeline) {
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: 4, height: 4, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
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
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &self.bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        self.queue.submit([encoder.finish()]);
    }

    /// Run a submit, after which the objects whose owners went are deleted.
    fn collect(&self) {
        self.queue.submit([]);
    }
}

#[test]
fn identical_pipelines_share_a_program() {
    let Some(gpu) = gpu() else { return };
    let module = gpu.module();
    let first = gpu.pipeline(&module, "fs");
    let second = gpu.pipeline(&module, "fs");
    let stats = gpu.stats();
    assert_eq!((stats.programs_linked, stats.programs), (1, 1));
    // Another fragment entry point is another program.
    let other = gpu.pipeline(&module, "fs_other");
    assert_eq!((gpu.stats().programs_linked, gpu.stats().programs), (2, 2));
    for pipeline in [&first, &second, &other] {
        gpu.draw(pipeline);
    }
    assert_eq!(gpu.stats().programs_pending, 0, "a draw finishes its program's link");
}

#[test]
fn a_rebuilt_pipeline_reuses_the_program_and_the_parse() {
    let Some(gpu) = gpu() else { return };
    let old_module = gpu.module();
    let old = gpu.pipeline(&old_module, "fs");
    // A rebuild: new modules of the same source, new pipelines, then the old ones go.
    let module = gpu.module();
    assert_eq!(gpu.stats().sources, 1, "modules of one source share its parse");
    let pipeline = gpu.pipeline(&module, "fs");
    drop((old, old_module));
    gpu.collect();
    let stats = gpu.stats();
    assert_eq!((stats.programs_linked, stats.programs), (1, 1));
    gpu.draw(&pipeline);
}

#[test]
fn the_program_goes_with_its_last_pipeline() {
    let Some(gpu) = gpu() else { return };
    let module = gpu.module();
    let first = gpu.pipeline(&module, "fs");
    let second = gpu.pipeline(&module, "fs");
    gpu.draw(&first);
    drop(first);
    gpu.collect();
    assert_eq!(gpu.stats().programs, 1, "a pipeline still uses it");
    drop(second);
    gpu.collect();
    assert_eq!(gpu.stats().programs, 0);
    drop(module);
    assert_eq!(gpu.stats().sources, 0, "the parse goes with its last module");
    // Made again, it is linked again.
    let module = gpu.module();
    let again = gpu.pipeline(&module, "fs");
    gpu.draw(&again);
    assert_eq!((gpu.stats().programs_linked, gpu.stats().programs), (2, 1));
}

#[test]
fn a_shader_that_does_not_compile_is_an_error() {
    let Some(gpu) = gpu() else { return };
    let scope = gpu.device.push_error_scope(wgpu::ErrorFilter::Validation);
    let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("broken"),
        source: wgpu::ShaderSource::Wgsl("@vertex fn vs() -> vec4<f32> {".into()),
    });
    let pipeline = gpu.pipeline(&module, "fs");
    gpu.draw(&pipeline);
    let error = pollster::block_on(scope.pop());
    assert!(matches!(error, Some(wgpu::Error::Validation { .. })), "{error:?}");
}
