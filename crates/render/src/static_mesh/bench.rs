//! Image recovery and pass costs for compact vertices and adaptive two-phase occlusion.
//! Synthetic curved scan-like meshes, in open and heavily occluded scenes. Time on a real GPU.

use super::*;
use crate::pipelines::{Builder, DepthTest, PipelineSpec, Target};
use crate::*;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};

fn geometry() -> (Vec<MeshVertex>, Vec<u32>) {
    geometry_grid(192, 64)
}

fn geometry_grid(columns: u32, rows: u32) -> (Vec<MeshVertex>, Vec<u32>) {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    for y in 0..=rows {
        for x in 0..=columns {
            let (u, v) = (x as f32 / columns as f32, y as f32 / rows as f32);
            let (s, c) = (v * std::f32::consts::PI).sin_cos();
            let (a, b) = (u * std::f32::consts::TAU).sin_cos();
            let normal = [s * b, c, s * a];
            let radius = 0.8 + 0.07 * (u * 37.0 + v * 19.0).sin();
            vertices.push(MeshVertex {
                params: [u, v, 0.0],
                ..MeshVertex::new(normal.map(|n| n * radius), normal, [1.0; 3])
            });
            if x < columns && y < rows {
                let i = y * (columns + 1) + x;
                let j = i + columns + 1;
                indices.extend([i, i + 1, j, i + 1, j + 1, j]);
            }
        }
    }
    (vertices, indices)
}

/// A test-only reference using the production shader's previous input format. All other
/// settings, bindings, passes, geometry, indices and instance transforms are identical.
fn reference_pipelines(renderer: &Renderer) -> Pipelines {
    let mut p = renderer.pipelines.clone();
    let device = &renderer.device;
    let main = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("36-byte reference main"),
        bind_group_layouts: &[Some(&p.view_b), Some(&renderer.layouts.textured)],
        immediate_size: 0,
    });
    let depth = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("36-byte reference depth"),
        bind_group_layouts: &[Some(&renderer.layouts.view_a), Some(&renderer.layouts.textured)],
        immediate_size: 0,
    });
    let empty = HashMap::new();
    let builder =
        Builder { device, prewarm: false, pipeline_cache: None, old: &empty, new: RefCell::default(), pass: None };
    let shader = &p.shaders["static mesh"];
    let spec = |label, layout, vertex, fragment, color, shadow| PipelineSpec {
        label,
        layout,
        module: shader,
        vertex,
        fragment,
        buffers: vertex_layouts(true).meshes,
        cull: Some(wgpu::Face::Back),
        target: Target { color, depth: Some(DEPTH_FORMAT), samples: 1, shadow },
        depth_write: true,
        depth_test: DepthTest::Nearer,
        blend: None,
        color_writes: wgpu::ColorWrites::ALL,
        alpha_to_coverage: false,
        strip: false,
        solid: false,
    };
    let a = pollster::block_on(builder.pipeline(spec(
        "reference main",
        &main,
        "vs_mesh",
        Some("fs_textured"),
        Some(renderer.caps.hdr),
        false,
    )));
    let b = pollster::block_on(builder.pipeline(spec(
        "reference prepass",
        &depth,
        "vs_mesh",
        Some("fs_mesh_prepass"),
        Some(wgpu::TextureFormat::Rgba16Float),
        false,
    )));
    let c = pollster::block_on(builder.pipeline(spec("reference shadow", &depth, "vs_mesh_shadow", None, None, true)));
    p.textured_main = Some(a);
    p.textured_pre = Some(b);
    p.textured_shadow = Some(c);
    p
}

fn frame<'a>(camera: Camera, meshes: &'a [MeshBatch<'a>], boxes: &'a [Instance]) -> Frame<'a> {
    Frame {
        vfx: crate::Vfx::NONE,
        camera,
        meshes,
        boxes,
        box_sets: &[],
        spheres: &[],
        models: &[],
        blades: Blades::NONE,
        particles: &[],
        effects: Effects::NONE,
        guides: Guides::NONE,
        lighting: Lighting::default(),
        outlines: false,
        ui: None,
        time: 0.0,
        wind: [0.0; 2],
        speed: Speed::NONE,
        engulf: Engulf::NONE,
        slow: Slow::NONE,
        impacts: [ImpactPulse::NONE; 2],
        edge: EdgePulse::NONE,
        weather: Weather::NONE,
        lens: Lens::PLAY,
        clearing: crate::Clearing::NONE,
        tags: crate::Tags::NONE,
        handover: Handover::NONE,
    }
}

fn median(samples: &mut [f32]) -> f32 {
    samples.sort_unstable_by(f32::total_cmp);
    samples[samples.len() / 2]
}

#[test]
#[ignore = "measures a real GPU; run by hand"]
fn textured_vertex_gpu_cost() {
    let settings = Settings {
        msaa: false,
        shadow_resolution: 256,
        shadow_cache: false,
        shadow_stagger: false,
        image_samples: 1,
        clouds: CloudDetail::Off,
        gpu_timing: true,
        ..Settings::default()
    };
    let mut renderer = pollster::block_on(Renderer::headless(960, 540, settings)).expect("adapter");
    renderer.capture_errors();
    assert!(renderer.gpu_timed(), "GPU timestamps required");
    println!("adapter: {}", renderer.adapter_name());
    let (vertices, indices) = geometry();
    let maps = renderer.upload_surface_maps(&crate::scenery::tests::maps(256, [130, 120, 105])).unwrap();
    let compact_mesh = renderer.upload_textured_mesh(&vertices, &indices, maps).unwrap();
    let reference_mesh = renderer.upload_textured_mesh(&vertices, &indices, maps).unwrap();
    let reference = Mesh::new(
        &renderer.device,
        &renderer.queue,
        "36-byte reference",
        &vertices.iter().map(packed::vertex).collect::<Vec<_>>(),
        &indices,
    );
    renderer.meshes.meshes[reference_mesh.0].as_mut().unwrap().0 = reference;
    let instances: Vec<_> = (0..64)
        .map(|i| {
            let mut transform = crate::IDENTITY;
            transform[3] = [(i % 8) as f32 * 2.4 - 8.4, 1.0, -(i / 8) as f32 * 2.4, 1.0];
            MeshInstance { transform, color: [1.0, 1.0, 1.0, 0.0] }
        })
        .collect();
    let sets = [
        renderer.upload_mesh_instances(reference_mesh, &instances),
        renderer.upload_mesh_instances(compact_mesh, &instances),
    ];
    let compact_pipelines = renderer.pipelines.clone();
    let reference_pipelines = reference_pipelines(&renderer);
    let camera =
        Camera { eye: [0.0, 5.0, 16.0], target: [0.0, 1.0, -8.0], fov_y: 1.0, near: 0.1, far: 100.0, up: Camera::UP };
    for occluded in [false, true] {
        let boxes = if occluded { vec![Instance::new([0.0, 4.0, 7.0], [14.0, 6.0, 0.5], [0.3; 3])] } else { vec![] };
        let mut samples: [BTreeMap<&str, Vec<f32>>; 2] = Default::default();
        // Alternate order to reduce GPU clock/temperature drift between formats.
        for iteration in 0..32 {
            for format in [iteration % 2, 1 - iteration % 2] {
                renderer.pipelines = if format == 0 { reference_pipelines.clone() } else { compact_pipelines.clone() };
                let batches = [MeshBatch::Retained(sets[format])];
                let frame = frame(camera, &batches, &boxes);
                let Output::Image { texture } = &renderer.output else { unreachable!() };
                let view = texture.create_view(&Default::default());
                renderer.ensure_composites(IMAGE_FORMAT);
                renderer.scene_key = None;
                let plan = renderer.prepare(&frame, [0.0; 2], false, 1.0, true, false);
                let mut encoder = renderer.device.create_command_encoder(&Default::default());
                renderer.profiler.begin();
                renderer.encode(&mut encoder, &plan, &view, IMAGE_FORMAT, true);
                renderer.clouds_drawn(&plan);
                renderer.finish_profile(&mut encoder, &plan);
                renderer.queue.submit([encoder.finish()]);
                renderer.profiler.submitted();
                renderer.meshes.submitted();
                renderer.submitted_frames += 1;
                renderer.finish().unwrap();
                let timing = renderer.gpu_timings().unwrap();
                if iteration >= 8 {
                    samples[format].entry("total").or_default().push(timing.total_ms);
                    for pass in &timing.passes {
                        samples[format].entry(pass.pass).or_default().push(pass.ms);
                    }
                }
            }
        }
        for (format, values) in samples.iter_mut().enumerate() {
            println!(
                "textured {} bytes, {} scene, {} vertices per mesh, {} triangles per instance:",
                if format == 0 { 36 } else { 24 },
                if occluded { "occluded" } else { "open" },
                vertices.len(),
                indices.len() / 3
            );
            for (pass, times) in values {
                println!("  {pass}: {:.6} ms", median(times));
            }
        }
    }
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
}

fn draw_and_collect(renderer: &mut Renderer, frame: &Frame) -> CullStats {
    renderer.draw(frame).expect("draws");
    renderer.finish().expect("finishes");
    let culling = renderer.meshes.culling.as_mut().unwrap();
    culling.collect(&renderer.device);
    culling.stats()
}

#[test]
fn two_phase_occlusion_recovers_same_frame_images() {
    let settings = Settings {
        msaa: false,
        shadows: false,
        contact_shadows: false,
        bloom: false,
        auto_exposure: false,
        clouds: CloudDetail::Off,
        image_samples: 1,
        ..Settings::default()
    };
    let mut renderer = pollster::block_on(Renderer::headless(96, 64, settings)).expect("adapter");
    if renderer.tier() < Tier::High {
        return;
    }
    renderer.capture_errors();
    let (vertices, indices) = geometry();
    let maps = renderer.upload_surface_maps(&crate::scenery::tests::maps(32, [150, 100, 70])).unwrap();
    let mesh = renderer.upload_textured_mesh(&vertices, &indices, maps).unwrap();
    let instances: Vec<_> = (0..64)
        .map(|i| {
            let mut transform = crate::IDENTITY;
            transform[3] = [(i % 8) as f32 * 2.4 - 8.4, 1.0, -(i / 8) as f32 * 2.4, 1.0];
            MeshInstance { transform, color: [1.0, 1.0, 1.0, 0.0] }
        })
        .collect();
    let set = renderer.upload_mesh_instances(mesh, &instances);
    let batches = [MeshBatch::Retained(set)];
    let camera =
        Camera { eye: [0.0, 5.0, 16.0], target: [0.0, 1.0, -8.0], fov_y: 1.0, near: 0.1, far: 100.0, up: Camera::UP };
    let wall = [Instance::new([0.0, 4.0, 7.0], [14.0, 6.0, 0.5], [0.3; 3])];
    let covered = frame(camera, &batches, &wall);
    for _ in 0..4 {
        let engaged = !renderer.meshes.two_phase_occlusion();
        draw_and_collect(&mut renderer, &covered);
        // The first frame of two phases has no retry read back yet: its stats count nothing drawn
        // there, not every hidden instance (the retry's bound) drawn again.
        if engaged && renderer.meshes.two_phase_occlusion() {
            let retried = renderer
                .frame_stats()
                .passes
                .iter()
                .filter(|p| p.pass == "prepass retry")
                .map(|p| p.triangles)
                .sum::<u64>();
            assert_eq!(retried, 0, "the first frame of two phases counts its retry as drawn");
        }
    }
    assert!(renderer.meshes.two_phase_occlusion());
    assert_eq!(renderer.cull_stats().unwrap().prepassed, 0, "hidden geometry leaves the initial prepass");
    // A moving camera and disappearing occluder together: the very first revealed frame must
    // match one drawn with the current frame's full prepass, including ambient occlusion.
    let moved_camera = Camera { eye: [0.4, 5.0, 16.0], target: [0.4, 1.0, -8.0], ..camera };
    let open = frame(moved_camera, &batches, &[]);
    let recovered = draw_and_collect(&mut renderer, &open);
    assert!(renderer.meshes.two_phase_occlusion());
    assert_eq!(recovered.in_frustum, 64);
    assert_eq!((recovered.prepassed, recovered.retried), (0, 64));
    let actual = renderer.read_image().unwrap();
    renderer.meshes.culling.as_ref().unwrap().invalidate_history();
    draw_and_collect(&mut renderer, &open);
    let reference = renderer.read_image().unwrap();
    let mean = actual.iter().zip(&reference).map(|(a, b)| a.abs_diff(*b) as f32).sum::<f32>() / actual.len() as f32;
    assert!(mean < 0.02, "same-frame recovery differs by {mean} output codes on average");
    // Sparse placement writes need no previous-transform buffer: current spheres are queried
    // against old depth, and every rejection is retried. Move four spheres in front of the wall.
    for _ in 0..4 {
        draw_and_collect(&mut renderer, &covered);
    }
    let moved: Vec<_> = instances[..4]
        .iter()
        .map(|i| {
            let mut i = *i;
            i.transform[3] = [0.0, 4.0, 10.0, 1.0];
            i
        })
        .collect();
    renderer.write_mesh_instances(set, 0, &moved);
    let changed = draw_and_collect(&mut renderer, &covered);
    assert!(renderer.meshes.two_phase_occlusion());
    assert_eq!((changed.drawn, changed.prepassed), (4, 4));
    renderer.resize(80, 48);
    draw_and_collect(&mut renderer, &covered);
    assert!(!renderer.meshes.two_phase_occlusion(), "resize invalidates the old pyramid");
    renderer.render_image(&covered).expect("still image draws independently");
    assert!(!renderer.meshes.two_phase_occlusion());
    let errors = renderer.take_errors();
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
#[ignore = "measures a real GPU; run by hand"]
fn two_phase_occlusion_gpu_cost() {
    let settings = Settings {
        msaa: false,
        shadow_resolution: 256,
        shadow_cache: false,
        shadow_stagger: false,
        image_samples: 1,
        clouds: CloudDetail::Off,
        gpu_timing: true,
        ..Settings::default()
    };
    let mut renderer = pollster::block_on(Renderer::headless(960, 540, settings)).expect("adapter");
    renderer.capture_errors();
    assert!(renderer.gpu_timed());
    println!("adapter: {}", renderer.adapter_name());
    let maps = renderer.upload_surface_maps(&crate::scenery::tests::maps(256, [130, 120, 105])).unwrap();
    for (width, height) in [(960, 540), (1920, 1080)] {
        renderer.resize(width, height);
        for (columns, rows) in [(48, 16), (96, 32), (192, 64)] {
            let (vertices, indices) = geometry_grid(columns, rows);
            let mesh = renderer.upload_textured_mesh(&vertices, &indices, maps).unwrap();
            let instances: Vec<_> = (0..64)
                .map(|i| {
                    let mut transform = crate::IDENTITY;
                    transform[3] = [(i % 8) as f32 * 2.4 - 8.4, 1.0, -(i / 8) as f32 * 2.4, 1.0];
                    MeshInstance { transform, color: [1.0, 1.0, 1.0, 0.0] }
                })
                .collect();
            let set = renderer.upload_mesh_instances(mesh, &instances);
            let batches = [MeshBatch::Retained(set)];
            let camera = Camera {
                eye: [0.0, 5.0, 16.0],
                target: [0.0, 1.0, -8.0],
                fov_y: 1.0,
                near: 0.1,
                far: 100.0,
                up: Camera::UP,
            };
            for occluded in [false, true] {
                let boxes =
                    if occluded { vec![Instance::new([0.0, 4.0, 7.0], [14.0, 6.0, 0.5], [0.3; 3])] } else { vec![] };
                let frame = frame(camera, &batches, &boxes);
                let mut samples: [BTreeMap<&str, Vec<f32>>; 2] = Default::default();
                for iteration in 0..40 {
                    for mode in [iteration % 2, 1 - iteration % 2] {
                        if mode == 0 {
                            renderer.meshes.culling.as_ref().unwrap().invalidate_history();
                        }
                        draw_and_collect(&mut renderer, &frame);
                        if iteration >= 8 {
                            assert_eq!(renderer.meshes.two_phase_occlusion(), mode == 1 && occluded && columns == 192);
                            let timing = renderer.gpu_timings().unwrap().clone();
                            samples[mode].entry("total").or_default().push(timing.total_ms);
                            for pass in timing.passes {
                                samples[mode].entry(pass.pass).or_default().push(pass.ms);
                            }
                        }
                    }
                }
                for (mode, values) in samples.iter_mut().enumerate() {
                    println!(
                        "{} occlusion, {} scene, {} triangles, {width}×{height}:",
                        if mode == 0 { "single-phase" } else { "adaptive two-phase" },
                        if occluded { "occluded" } else { "open" },
                        indices.len() / 3 * instances.len()
                    );
                    for (pass, times) in values {
                        println!("  {pass}: {:.6} ms", median(times));
                    }
                }
            }
        }
    }
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
}

/// What the overlay costs a draw: 64 instances of the scan-like mesh, single-layer textured
/// against layered (its overlay tiled and turned against its maps), alternated frame by frame;
/// with the pipelines the renderer holds before and after its first layered mesh, and how long
/// building the layered ones took.
#[test]
#[ignore = "measures a real GPU; run by hand"]
fn layered_draw_gpu_cost() {
    let settings = Settings {
        msaa: false,
        shadow_resolution: 1024,
        shadow_cache: false,
        shadow_stagger: false,
        image_samples: 1,
        clouds: CloudDetail::Off,
        gpu_timing: true,
        ..Settings::default()
    };
    let mut renderer = pollster::block_on(Renderer::headless(1920, 1080, settings)).expect("adapter");
    renderer.capture_errors();
    assert!(renderer.gpu_timed(), "GPU timestamps required");
    println!("adapter: {} ({:?})", renderer.adapter_name(), renderer.tier());
    let (vertices, indices) = geometry();
    let maps = renderer.upload_surface_maps(&crate::scenery::tests::maps(1024, [130, 120, 105])).unwrap();
    let overlay = renderer.upload_surface_maps(&crate::scenery::tests::maps(1024, [60, 110, 50])).unwrap();
    let textured = renderer.upload_textured_mesh(&vertices, &indices, maps).unwrap();
    let before = renderer.pipelines.cache.len();
    let uv2: Vec<[f32; 2]> = vertices.iter().map(|v| [v.params[1] * 6.0, v.params[0] * 4.0]).collect();
    let start = std::time::Instant::now();
    let layered = renderer.upload_layered_mesh(&vertices, &indices, maps, overlay, &uv2).unwrap();
    println!(
        "pipelines: {before} without a layered mesh, {} with one (built in {:.1} ms)",
        renderer.pipelines.cache.len(),
        start.elapsed().as_secs_f64() * 1e3
    );
    let instances: Vec<_> = (0..64)
        .map(|i| {
            let mut transform = crate::IDENTITY;
            transform[3] = [(i % 8) as f32 * 2.4 - 8.4, 1.0, -(i / 8) as f32 * 2.4, 1.0];
            MeshInstance { transform, color: [1.0, 1.0, 1.0, 0.0] }
        })
        .collect();
    let sets =
        [renderer.upload_mesh_instances(textured, &instances), renderer.upload_mesh_instances(layered, &instances)];
    let camera =
        Camera { eye: [0.0, 5.0, 16.0], target: [0.0, 1.0, -8.0], fov_y: 1.0, near: 0.1, far: 100.0, up: Camera::UP };
    let mut samples: [BTreeMap<&str, Vec<f32>>; 2] = Default::default();
    // Alternate order to reduce GPU clock/temperature drift between the two.
    for iteration in 0..48 {
        for kind in [iteration % 2, 1 - iteration % 2] {
            let batches = [MeshBatch::Retained(sets[kind])];
            renderer.draw(&frame(camera, &batches, &[])).expect("draws");
            renderer.finish().expect("finishes");
            if iteration >= 8 {
                let timing = renderer.gpu_timings().unwrap().clone();
                samples[kind].entry("total").or_default().push(timing.total_ms);
                for pass in timing.passes {
                    samples[kind].entry(pass.pass).or_default().push(pass.ms);
                }
            }
        }
    }
    for (kind, values) in samples.iter_mut().enumerate() {
        println!("{}, 64 × {} triangles, 1920×1080:", ["single-layer textured", "layered"][kind], indices.len() / 3);
        for (pass, times) in values {
            println!("  {pass}: {:.4} ms", median(times));
        }
    }
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
}

/// What relief below the texel costs a frame (`finer_than_map`, surface/mapped.wgsl), at its worst: a
/// surface whose map is far coarser than the screen, filling it; with and without
/// [`Settings::surface_detail`], alternated frame by frame.
#[test]
#[ignore = "measures a real GPU; run by hand"]
fn finer_relief_gpu_cost() {
    let settings = Settings {
        msaa: false,
        shadow_resolution: 256,
        image_samples: 1,
        clouds: CloudDetail::Off,
        gpu_timing: true,
        ..Settings::default()
    };
    let (vertices, indices) = geometry();
    let mut renderers = [false, true].map(|surface_detail| {
        let settings = Settings { surface_detail, ..settings };
        let mut renderer = pollster::block_on(Renderer::headless(1920, 1080, settings)).expect("adapter");
        renderer.capture_errors();
        assert!(renderer.gpu_timed(), "GPU timestamps required");
        let maps = renderer.upload_surface_maps(&crate::scenery::tests::maps(64, [130, 120, 105])).unwrap();
        let mesh = renderer.upload_textured_mesh(&vertices, &indices, maps).unwrap();
        let one = MeshInstance { transform: crate::IDENTITY, color: [1.0, 1.0, 1.0, 0.0] };
        let set = renderer.upload_mesh_instances(mesh, &[one]);
        (renderer, set)
    });
    println!("adapter: {} ({:?})", renderers[0].0.adapter_name(), renderers[0].0.tier());
    let camera = Camera { eye: [0.0, 0.0, 1.15], target: [0.0; 3], fov_y: 1.0, near: 0.05, far: 100.0, up: Camera::UP };
    let mut samples: [BTreeMap<&str, Vec<f32>>; 2] = Default::default();
    for iteration in 0..48 {
        for on in [iteration % 2, 1 - iteration % 2] {
            let (renderer, set) = &mut renderers[on];
            renderer.draw(&frame(camera, &[MeshBatch::Retained(*set)], &[])).expect("draws");
            renderer.finish().expect("finishes");
            if iteration >= 8 {
                let timing = renderer.gpu_timings().unwrap().clone();
                samples[on].entry("total").or_default().push(timing.total_ms);
                for pass in timing.passes {
                    samples[on].entry(pass.pass).or_default().push(pass.ms);
                }
            }
        }
    }
    for (on, values) in samples.iter_mut().enumerate() {
        println!("{} relief below the texel, 1920×1080:", ["without", "with"][on]);
        for (pass, times) in values {
            println!("  {pass}: {:.4} ms", median(times));
        }
    }
    for (renderer, _) in &mut renderers {
        let errors = renderer.take_errors();
        assert!(errors.is_empty(), "{errors:?}");
    }
}
