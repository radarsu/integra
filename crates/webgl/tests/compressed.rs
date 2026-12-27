//! Compressed textures through wgpu's standard paths on a real GL context: BC7, BC5 and ASTC 4×4 mip
//! chains written with `write_texture` (rows padded) and `copy_buffer_to_texture` (rows padded
//! to buffer copies' alignment), then read back texel by texel through a shader. Runs over a CPU
//! GL context only (`scripts/soft.sh`), and only where the adapter has the formats:
//!
//!   scripts/soft.sh cargo test -p integra-webgl --test compressed

mod common;

const LOAD: &str = "
@group(0) @binding(0) var image: texture_2d<f32>;
struct Level { level: u32 }
@group(0) @binding(1) var<uniform> level: Level;

@vertex
fn vs(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    return textureLoad(image, vec2<i32>(position.xy), i32(level.level));
}
";

type Rgba = [u8; 4];

const RED: Rgba = [255, 0, 0, 255];
const GREEN: Rgba = [0, 255, 0, 255];
const BLUE: Rgba = [0, 0, 255, 255];
const WHITE: Rgba = [255, 255, 255, 255];
const GREY: Rgba = [128, 128, 128, 255];

/// An ASTC block of one colour (a void-extent block, the same in every block size).
fn astc_solid(color: Rgba) -> [u8; 16] {
    let mut block = [0xfc, 0xfd, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0, 0, 0, 0, 0];
    for (i, c) in color.iter().enumerate() {
        let unorm16 = u16::from(*c) * 257;
        block[8 + 2 * i..10 + 2 * i].copy_from_slice(&unorm16.to_le_bytes());
    }
    block
}

/// A BC7 block of one colour: mode 6 with both endpoints the colour (its high seven bits, the
/// low bit from the endpoint's p-bit, shared by its channels), so every index decodes to
/// [`bc7_decoded`].
fn bc7_solid(color: Rgba) -> [u8; 16] {
    let mut bits = 0u128;
    let mut at = 0;
    let mut put = |value: u128, width: u32| {
        bits |= value << at;
        at += width;
    };
    put(1 << 6, 7);
    for c in color {
        put(u128::from(c >> 1), 7);
        put(u128::from(c >> 1), 7);
    }
    let p = u128::from(color[0] & 1);
    put(p, 1);
    put(p, 1);
    bits.to_le_bytes()
}

/// What [`bc7_solid`] decodes to: every channel's low bit is the red channel's.
fn bc7_decoded(color: Rgba) -> Rgba {
    color.map(|c| (c & !1) | (color[0] & 1))
}

/// A BC5 block of one colour's red and green: both endpoints of each half the channel, so every index
/// decodes to it.
fn bc5_solid([r, g, ..]: Rgba) -> [u8; 16] {
    let half = |c: u8| [c, c, 0, 0, 0, 0, 0, 0];
    [half(r), half(g)].concat().try_into().expect("two halves of eight bytes")
}

/// Blocks of level 0 (2×2 blocks), row-major from the top left.
const LEVEL0: [Rgba; 4] = [RED, GREEN, BLUE, WHITE];

fn check_format(format: wgpu::TextureFormat, solid: fn(Rgba) -> [u8; 16], decoded: fn(Rgba) -> Rgba) {
    let Some((device, queue)) = common::device() else { return };
    let feature =
        if format.is_bcn() { wgpu::Features::TEXTURE_COMPRESSION_BC } else { wgpu::Features::TEXTURE_COMPRESSION_ASTC };
    if !device.features().contains(feature) {
        eprintln!("skipped: the adapter has no {feature:?}");
        return;
    }
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("compressed"),
        size: wgpu::Extent3d { width: 8, height: 8, depth_or_array_layers: 1 },
        mip_level_count: 2,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    // Level 0 from memory, each row of blocks padded by 8 bytes and the data 4 bytes in.
    let mut level0 = vec![0xaau8; 4];
    for row in LEVEL0.chunks(2) {
        for &color in row {
            level0.extend_from_slice(&solid(color));
        }
        level0.extend_from_slice(&[0xaa; 8]);
    }
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: Default::default(),
        },
        &level0,
        wgpu::TexelCopyBufferLayout { offset: 4, bytes_per_row: Some(40), rows_per_image: None },
        wgpu::Extent3d { width: 8, height: 8, depth_or_array_layers: 1 },
    );
    // Level 1 (4×4, one block) from a buffer whose row is padded to 256 bytes.
    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: 256,
        usage: wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut level1 = solid(GREY).to_vec();
    level1.resize(256, 0xaa);
    queue.write_buffer(&staging, 0, &level1);
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_buffer_to_texture(
        wgpu::TexelCopyBufferInfo {
            buffer: &staging,
            layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(256), rows_per_image: Some(1) },
        },
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 1,
            origin: wgpu::Origin3d::ZERO,
            aspect: Default::default(),
        },
        wgpu::Extent3d { width: 4, height: 4, depth_or_array_layers: 1 },
    );
    queue.submit([encoder.finish()]);

    let level0 = read_level(&device, &queue, &texture, 0);
    for y in 0..8 {
        for x in 0..8 {
            let expected = decoded(LEVEL0[(y / 4) * 2 + x / 4]);
            assert_eq!(level0[y * 8 + x], expected, "{format:?} level 0 texel ({x}, {y})");
        }
    }
    let level1 = read_level(&device, &queue, &texture, 1);
    assert!(level1.iter().all(|&texel| texel == decoded(GREY)), "{format:?} level 1: {level1:?}");
    let error = pollster::block_on(scope.pop());
    assert!(error.is_none(), "{error:?}");
}

/// Every texel of `level` of `texture`, row-major from the top left, read through a shader.
fn read_level(device: &wgpu::Device, queue: &wgpu::Queue, texture: &wgpu::Texture, level: u32) -> Vec<Rgba> {
    let side = 8 >> level;
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("load"),
        source: wgpu::ShaderSource::Wgsl(LOAD.into()),
    });
    let group = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: None,
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
        ],
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: None,
        bind_group_layouts: &[Some(&group)],
        immediate_size: 0,
    });
    let target_format = wgpu::TextureFormat::Rgba8Unorm;
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("load"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs"),
            compilation_options: Default::default(),
            targets: &[Some(target_format.into())],
        }),
        multiview_mask: None,
        cache: None,
    });
    let uniform = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: 16,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    queue.write_buffer(&uniform, 0, &[level, 0, 0, 0].map(u32::to_le_bytes).concat());
    let view = texture.create_view(&Default::default());
    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &group,
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
            wgpu::BindGroupEntry { binding: 1, resource: uniform.as_entire_binding() },
        ],
    });
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width: side, height: side, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: target_format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: 256 * u64::from(side),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let target_view = target.create_view(&Default::default());
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: None,
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &target_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
    encoder.copy_texture_to_buffer(
        target.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(256), rows_per_image: None },
        },
        wgpu::Extent3d { width: side, height: side, depth_or_array_layers: 1 },
    );
    queue.submit([encoder.finish()]);
    readback.slice(..).map_async(wgpu::MapMode::Read, |result| result.expect("the readback maps"));
    device.poll(wgpu::PollType::wait_indefinitely()).expect("the device polls");
    let bytes = readback.slice(..).get_mapped_range().expect("the readback is mapped");
    (0..side as usize)
        .flat_map(|y| {
            let row = &bytes[y * 256..y * 256 + side as usize * 4];
            row.chunks(4).map(|texel| [texel[0], texel[1], texel[2], texel[3]]).collect::<Vec<_>>()
        })
        .collect()
}

#[test]
fn bc7_mip_chains_upload_through_write_texture_and_buffer_copies() {
    check_format(wgpu::TextureFormat::Bc7RgbaUnorm, bc7_solid, bc7_decoded);
}

#[test]
fn bc5_mip_chains_upload_through_write_texture_and_buffer_copies() {
    check_format(wgpu::TextureFormat::Bc5RgUnorm, bc5_solid, |[r, g, ..]| [r, g, 0, 255]);
}

#[test]
fn astc_mip_chains_upload_through_write_texture_and_buffer_copies() {
    check_format(
        wgpu::TextureFormat::Astc { block: wgpu::AstcBlock::B4x4, channel: wgpu::AstcChannel::Unorm },
        astc_solid,
        |color| color,
    );
}
