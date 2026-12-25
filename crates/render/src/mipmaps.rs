//! Mipmaps on the GPU, one render pass per level, on WebGPU and WebGL2 alike: a model's three
//! surface maps (area-weighted, odd dimensions included), and an impostor's atlas
//! (`covered_levels`: albedo and detail weighted by coverage, impostor_mips.wgsl, its pipeline made
//! with the first impostor). Pipelines are shared by all models and impostors.
//!
//! Each surface pass samples the levels above the one it writes (the shader picks the source
//! level), so on WebGL2 a level costs three attachments, each map's `TEXTURE_MAX_LEVEL` and one
//! draw: the framebuffer is made once for the whole chain and attachments write without clearing
//! first.
use crate::Tier;
use crate::uploads;
use integra_model::bake::Textures;

const FORMATS: [wgpu::TextureFormat; 3] =
    [wgpu::TextureFormat::Rgba8UnormSrgb, wgpu::TextureFormat::Rgba8Unorm, wgpu::TextureFormat::Rgba8Unorm];

pub(crate) struct Mipmaps {
    tier: Tier,
    pipeline_cache: Option<wgpu::PipelineCache>,
    layout: wgpu::BindGroupLayout,
    pipeline: std::cell::OnceCell<wgpu::RenderPipeline>,
    sampler: wgpu::Sampler,
    /// An impostor atlas's levels: their sources' layout and the pipeline (`covered_levels`).
    covered: std::cell::OnceCell<(wgpu::BindGroupLayout, wgpu::RenderPipeline)>,
}
impl Mipmaps {
    pub(crate) fn new(device: &wgpu::Device, tier: Tier, pipeline_cache: Option<wgpu::PipelineCache>) -> Self {
        let mut entries: Vec<_> = (0..3)
            .map(|binding| wgpu::BindGroupLayoutEntry {
                binding,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            })
            .collect();
        entries.push(wgpu::BindGroupLayoutEntry {
            binding: 3,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("mipmap box filter"),
            min_filter: wgpu::FilterMode::Linear,
            mag_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("mipmap sources"),
            entries: &entries,
        });
        Self {
            tier,
            pipeline_cache,
            layout,
            pipeline: std::cell::OnceCell::new(),
            sampler,
            covered: std::cell::OnceCell::new(),
        }
    }

    pub(crate) fn surface_pipeline(&self, device: &wgpu::Device) -> &wgpu::RenderPipeline {
        self.pipeline.get_or_init(|| {
            let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("mipmaps"),
                bind_group_layouts: &[Some(&self.layout)],
                immediate_size: 0,
            });
            let shader = crate::tier::shader_module(device, self.tier, "mipmaps", crate::Variant::FULL);
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("surface mipmaps"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_mip"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs_mip"),
                    compilation_options: Default::default(),
                    targets: &FORMATS.map(|format| {
                        Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })
                    }),
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: self.pipeline_cache.as_ref(),
            })
        })
    }

    /// Fill levels 1.. of an impostor's atlas (`[albedo, detail]`, impostor.rs's formats, square
    /// and a power of two) from level 0: each from the one below, both at once, albedo and
    /// detail weighted by coverage so the empty texels round a silhouette do not darken it.
    pub(crate) fn covered_levels(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        [albedo, detail]: [&wgpu::Texture; 2],
    ) {
        let (layout, pipeline) = self.covered.get_or_init(|| {
            let texture = |binding| wgpu::BindGroupLayoutEntry {
                binding,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            };
            let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("impostor level"),
                entries: &[texture(0), texture(1)],
            });
            let module = crate::tier::shader_module(device, self.tier, "impostor mips", crate::Variant::FULL);
            let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("impostor levels"),
                bind_group_layouts: &[Some(&layout)],
                immediate_size: 0,
            });
            let target =
                |format| Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL });
            let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("impostor levels"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_level"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs_level"),
                    compilation_options: Default::default(),
                    targets: &[target(albedo.format()), target(detail.format())],
                }),
                multiview_mask: None,
                cache: None,
            });
            (layout, pipeline)
        });
        let level = |t: &wgpu::Texture, l: u32| {
            t.create_view(&wgpu::TextureViewDescriptor { base_mip_level: l, mip_level_count: Some(1), ..Default::default() })
        };
        for l in 1..albedo.mip_level_count() {
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("impostor level"),
                layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&level(albedo, l - 1)) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&level(detail, l - 1)) },
                ],
            });
            let (a, d) = (level(albedo, l), level(detail, l));
            let attachment = |view| {
                Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                })
            };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("impostor level"),
                color_attachments: &[attachment(&a), attachment(&d)],
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.draw(0..3, 0..1);
        }
    }
    /// The three maps on the GPU with their mip chains, filtered here; levels whose longer side
    /// is over `most` texels are left out (the chain starts at the first that fits).
    pub(crate) fn upload(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        maps: &Textures,
        most: u32,
    ) -> [wgpu::Texture; 3] {
        let levels = maps.width.max(maps.height).ilog2() + 1;
        let size = wgpu::Extent3d { width: maps.width, height: maps.height, depth_or_array_layers: 1 };
        let mut bytes = [&maps.base_color, &maps.normal, &maps.orm].into_iter();
        // Each map written as soon as it is made, while it is still the texture being set up.
        let textures = FORMATS.map(|format| {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("surface mip chain"),
                size,
                mip_level_count: levels,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_DST
                    | wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            uploads::write_texture(
                queue,
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                bytes.next().expect("three maps"),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(maps.width * 4),
                    rows_per_image: Some(maps.height),
                },
                size,
            );
            texture
        });
        if levels > 1 {
            let mut encoder =
                device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("surface mipmaps") });
            let view = |t: &wgpu::Texture, levels: std::ops::Range<u32>| {
                t.create_view(&wgpu::TextureViewDescriptor {
                    base_mip_level: levels.start,
                    mip_level_count: Some(levels.len() as u32),
                    ..Default::default()
                })
            };
            for level in 1..levels {
                let sources = textures.each_ref().map(|t| view(t, 0..level));
                let targets = textures.each_ref().map(|t| view(t, level..level + 1));
                let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("mipmap sources"),
                    layout: &self.layout,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&sources[0]) },
                        wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&sources[1]) },
                        wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&sources[2]) },
                        wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                    ],
                });
                let attachments = targets.each_ref().map(|view| {
                    Some(wgpu::RenderPassColorAttachment {
                        view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            // SAFETY: the pass's triangle covers the whole level, without blending,
                            // so every texel is written before it is stored.
                            load: wgpu::LoadOp::DontCare(unsafe { wgpu::LoadOpDontCare::enabled() }),
                            store: wgpu::StoreOp::Store,
                        },
                    })
                });
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("surface mip level"),
                    color_attachments: &attachments,
                    ..Default::default()
                });
                pass.set_pipeline(self.surface_pipeline(device));
                pass.set_bind_group(0, &group, &[]);
                // The vertex range names the source level (see mipmaps.wgsl).
                pass.draw(3 * (level - 1)..3 * level, 0..1);
            }
            queue.submit([encoder.finish()]);
        }
        let mut dropped = 0;
        while dropped + 1 < levels && (maps.width.max(maps.height) >> dropped) > most {
            dropped += 1;
        }
        if dropped == 0 {
            return textures;
        }
        // The levels kept, copied into textures of their own (the full chain is freed).
        let size = wgpu::Extent3d { width: maps.width, height: maps.height, depth_or_array_layers: 1 }
            .mip_level_size(dropped, wgpu::TextureDimension::D2);
        let mut encoder =
            device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("surface mip drop") });
        let kept = textures.each_ref().map(|full| {
            let kept = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("surface mip chain"),
                size,
                mip_level_count: levels - dropped,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: full.format(),
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            for level in 0..levels - dropped {
                encoder.copy_texture_to_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: full,
                        mip_level: level + dropped,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: wgpu::TextureAspect::All,
                    },
                    wgpu::TexelCopyTextureInfo {
                        texture: &kept,
                        mip_level: level,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: wgpu::TextureAspect::All,
                    },
                    size.mip_level_size(level, wgpu::TextureDimension::D2),
                );
            }
            kept
        });
        queue.submit([encoder.finish()]);
        // The full chain goes once the copies have run (gpu.rs, *What is let go is destroyed*).
        for full in &textures {
            full.destroy();
        }
        kept
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Independent continuous-area reference, in f64. In particular it centers integer normal
    // bytes before summing, so perfectly opposing normals have no invented direction. The surface
    // map (2) is widened by how far `normals` part under each texel.
    fn reference(bytes: &[u8], normals: &[u8], w: u32, h: u32, map: usize) -> Vec<u8> {
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        let mut out = Vec::new();
        for y in 0..nh {
            for x in 0..nw {
                let (left, right) = (x as f64 * w as f64 / nw as f64, (x + 1) as f64 * w as f64 / nw as f64);
                let (top, bottom) = (y as f64 * h as f64 / nh as f64, (y + 1) as f64 * h as f64 / nh as f64);
                let mut sum = [0.0f64; 4];
                let mut weight = 0.0;
                let (mut mean, mut lengths) = ([0.0f64; 3], 0.0);
                for sy in top.floor() as u32..bottom.ceil() as u32 {
                    for sx in left.floor() as u32..right.ceil() as u32 {
                        let a = (right.min(sx as f64 + 1.0) - left.max(sx as f64))
                            * (bottom.min(sy as f64 + 1.0) - top.max(sy as f64));
                        for c in 0..4 {
                            let b = bytes[((sy * w + sx) * 4) as usize + c] as f64;
                            let v = if map == 0 && c < 3 {
                                let v = b / 255.0;
                                if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
                            } else if map == 1 && c < 3 {
                                b * 2.0 - 255.0
                            } else {
                                b / 255.0
                            };
                            sum[c] += v * a;
                        }
                        let n: [f64; 3] =
                            std::array::from_fn(|c| normals[((sy * w + sx) * 4) as usize + c] as f64 * 2.0 - 255.0);
                        (0..3).for_each(|c| mean[c] += n[c] * a);
                        lengths += n.iter().map(|v| v * v).sum::<f64>().sqrt() * a;
                        weight += a;
                    }
                }
                if map == 1 {
                    let len = sum[..3].iter().map(|v| v * v).sum::<f64>().sqrt();
                    for v in &mut sum[..3] {
                        *v = if len == 0.0 { 0.5 } else { *v / len * 0.5 + 0.5 };
                    }
                    sum[3] /= weight;
                } else {
                    for v in &mut sum {
                        *v /= weight;
                    }
                }
                if map == 2 {
                    let agree = mean.iter().map(|v| v * v).sum::<f64>().sqrt() / lengths;
                    sum[1] = integra_model::tiers::widened(sum[1], agree);
                }
                if map == 0 {
                    for v in &mut sum[..3] {
                        *v = if *v <= 0.0031308 { *v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
                    }
                }
                out.extend(sum.map(|v| (v * 255.0).round().clamp(0.0, 255.0) as u8));
            }
        }
        out
    }

    fn read(device: &wgpu::Device, queue: &wgpu::Queue, texture: &wgpu::Texture, level: u32) -> Vec<u8> {
        let (width, height) = ((texture.width() >> level).max(1), (texture.height() >> level).max(1));
        let row = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("mip test readback"),
            size: (row * height) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: level,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        );
        queue.submit([encoder.finish()]);
        let (tx, rx) = std::sync::mpsc::channel();
        buffer.map_async(wgpu::MapMode::Read, .., move |r| tx.send(r).unwrap());
        device.poll(wgpu::PollType::Wait { submission_index: None, timeout: None }).unwrap();
        rx.recv().unwrap().unwrap();
        let mapped = buffer.get_mapped_range(..).unwrap();
        mapped.chunks_exact(row as usize).flat_map(|r| r[..width as usize * 4].iter().copied()).collect()
    }

    #[test]
    fn gpu_mips_preserve_semantics_odd_borders_and_cancelling_normals() {
        // The headless renderer's device (on integra-webgl with `INTEGRA_BACKEND=webgl`), without the
        // renderer's own pipelines.
        let gpu = match pollster::block_on(crate::Gpu::headless(1, 1)) {
            Ok(gpu) => gpu,
            Err(error) => {
                eprintln!("skipped: {error}");
                return;
            }
        };
        let (device, queue) = (&gpu.device, &gpu.queue);
        for tier in [Tier::High, Tier::Fallback] {
            let filter = Mipmaps::new(device, tier, gpu.pipeline_cache.clone());
            for coherent in [false, true] {
                for (width, height) in [(1, 1), (2, 2), (8, 8), (6, 10), (7, 5), (31, 17), (1, 9), (9, 1)] {
                    let bytes = (width * height * 4) as usize;
                    let mut maps = Textures {
                        width,
                        height,
                        base_color: (0..bytes).map(|i| ((i * 71 + 37) % 256) as u8).collect(),
                        normal: if width == 2 {
                            [[0, 127, 255, 13], [255, 128, 0, 127], [255, 128, 0, 251], [0, 127, 255, 255]].concat()
                        } else {
                            (0..bytes).map(|i| ((i * 43 + 11) % 256) as u8).collect()
                        },
                        orm: (0..bytes).map(|i| ((i * 131 + 19) % 256) as u8).collect(),
                    };
                    if coherent {
                        for (i, n) in maps.normal.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                            let x = ((i * 17 % 101) as f32 / 100.0 - 0.5) * 0.2;
                            let y = ((i * 37 % 103) as f32 / 102.0 - 0.5) * 0.2;
                            let z = (1.0 - x * x - y * y).sqrt();
                            n[..3].copy_from_slice(&[x, y, z].map(|v| ((v * 0.5 + 0.5) * 255.0).round() as u8));
                        }
                    }
                    let textures = filter.upload(device, queue, &maps, u32::MAX);
                    let mut previous = [maps.base_color, maps.normal, maps.orm];
                    let (mut w, mut h) = (width, height);
                    let mut total = (width * height * 4) as u64;
                    for level in 1..width.max(height).ilog2() + 1 {
                        let normals = previous[1].clone();
                        for map in 0..3 {
                            let expected = reference(&previous[map], &normals, w, h, map);
                            let actual = read(device, queue, &textures[map], level);
                            let error = actual.iter().zip(expected).map(|(a, b)| a.abs_diff(b)).max().unwrap();
                            assert!(
                                error <= 1,
                                "{tier:?} {width}x{height} map {map} level {level}: max byte error {error}"
                            );
                            previous[map] = actual;
                        }
                        (w, h) = ((w / 2).max(1), (h / 2).max(1));
                        total += (w * h * 4) as u64;
                    }
                    assert_eq!(total, crate::textures::mip_bytes(width, height));
                }
            }
        }
    }
}
