//! The GPU's step held to the CPU's (the reference), and the depth buffer met.

use super::*;
use crate::Renderer;

fn device() -> Option<Renderer> {
    match pollster::block_on(Renderer::headless(32, 32, crate::Settings::default())) {
        Ok(renderer) if renderer.tier() >= crate::Tier::High => Some(renderer),
        Ok(_) => {
            eprintln!("skipped: no compute");
            None
        }
        Err(error) => {
            eprintln!("skipped: {error}");
            None
        }
    }
}

/// A simulator on `renderer`, with the pipelines it built (`Pipelines::vfx_compute`).
fn sim(renderer: &Renderer) -> GpuSim {
    GpuSim::new(
        &renderer.device,
        renderer.pipelines.vfx_compute.as_ref().expect("a world renderer at `High` builds the VFX's compute passes"),
    )
}

fn read(renderer: &Renderer, buffer: &wgpu::Buffer) -> Vec<VfxSimParticle> {
    let readback = renderer.device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: buffer.size(),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut encoder = renderer.device.create_command_encoder(&Default::default());
    encoder.copy_buffer_to_buffer(buffer, 0, &readback, 0, buffer.size());
    renderer.queue.submit([encoder.finish()]);
    readback.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
    renderer.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: None }).unwrap();
    let bytes = readback.slice(..).get_mapped_range().unwrap().to_vec();
    bytemuck::cast_slice(&bytes).to_vec()
}

/// Sparks thrown over a gentle slope (a grid of heights), bouncing, riding curl noise, a third of
/// their hits chipping off two children off the surface: the layers, the grid, the births.
fn scene() -> (Vec<VfxSimLayer>, Vec<f32>, Vec<(u32, VfxSimParticle)>) {
    let n = GROUND_CELLS;
    let mut sparks = VfxSimLayer::new([0.0, -12.0, 0.0], 1.5, 1.0);
    sparks.hit = VfxSimLayer::BOUNCE;
    (sparks.bounce, sparks.friction, sparks.rest, sparks.substeps) = (0.4, 0.3, 1.0, 2);
    sparks.with_flow(VfxSimLayer::curl(0.8, 0.6, 0.3));
    sparks.on_hit = [1, 2, 64, 1];
    sparks.chance = [0.35, 0.0];
    sparks.seed = 77;
    (sparks.first, sparks.capacity) = (0, 128);
    sparks.ground = [-4.0, -4.0, 8.0 / (n - 1) as f32, n as f32];
    let mut chips = VfxSimLayer::new([0.0, -12.0, 0.0], 3.0, 1.0);
    chips.hit = VfxSimLayer::BOUNCE;
    (chips.bounce, chips.friction) = (0.2, 0.5);
    chips.seed = 91;
    (chips.speed, chips.life, chips.spread, chips.inherit, chips.kind) = ([0.5, 1.5], [0.2, 0.4], 1.2, 0.25, VfxSimLayer::NORMAL);
    (chips.first, chips.capacity) = (128, 256);
    chips.ground = sparks.ground;
    let heights: Vec<f32> = (0..n * n).map(|i| 0.04 * (i % n) as f32 + 0.02 * (i / n) as f32).collect();
    let births = (0..96u32)
        .map(|i| {
            let h = |k: u32| emit_hash(5, k, i);
            let v = [h(1) * 6.0 - 3.0, 2.0 + h(2) * 4.0, h(3) * 6.0 - 3.0];
            let born = h(4) * 0.1;
            (i, VfxSimParticle::new(i, born, 0.8 + h(5), [0.0, 1.0, 0.0], v, [h(6), h(7), h(8), h(9), h(10), h(11)]))
        })
        .collect();
    (vec![sparks, chips], heights, births)
}

#[test]
fn simulated_particles_step_on_the_gpu_as_on_the_cpu() {
    let Some(renderer) = device() else { return };
    let (layers, heights, births) = scene();
    let mut gpu = sim(&renderer);
    let mut encoder = renderer.device.create_command_encoder(&Default::default());
    gpu.reset(&mut encoder);
    renderer.queue.submit([encoder.finish()]);
    // On the CPU: the same steps, the children born where the GPU would put them by count.
    let ground = |x: f32, z: f32| grid_height(&layers[0], &heights, x, z);
    let mut cpu: Vec<Vec<VfxSimParticle>> = vec![births.iter().map(|(_, p)| *p).collect(), Vec::new()];
    let step_s = 1.0 / 60.0;
    let frames = 6;
    let per_frame = 12;
    for f in 0..frames {
        let steps: Vec<(f32, f32)> = (0..per_frame).map(|k| ((f * per_frame + k) as f32 * step_s, (f * per_frame + k + 1) as f32 * step_s)).collect();
        let mut placed = layers.clone();
        for l in &mut placed {
            (l.start, l.steps) = (steps[0].0, steps.len() as u32);
        }
        let frame = VfxSimFrame {
            layers: &placed,
            heights: &heights,
            births: if f == 0 { &births } else { &[] },
            steps: steps.len() as u32,
            dt: step_s,
            serial: f as u64 + 1,
            ..VfxSimFrame::NONE
        };
        gpu.prepare(&renderer.device, &renderer.queue, &frame, None, [0.0; 3], [0.0, 0.0, -1.0], 1.0);
        let mut encoder = renderer.device.create_command_encoder(&Default::default());
        gpu.encode(&mut encoder, &renderer.profiler);
        renderer.queue.submit([encoder.finish()]);
        for &(t0, t1) in &steps {
            let mut spawned = Vec::new();
            for (li, layer) in layers.iter().enumerate() {
                let mut events = Vec::new();
                for p in cpu[li].iter_mut().filter(|p| p.alive() && p.born < t1) {
                    let from = t0.max(p.born);
                    step(layer, p, from, t1, &ground, &mut events);
                }
                let mut fired = [0u32; 2];
                for e in &events {
                    if !fires(layer, e) {
                        continue;
                    }
                    let spec = if e.hit { layer.on_hit } else { layer.on_death };
                    for j in 0..spec[1] {
                        let k = &mut fired[e.hit as usize];
                        if *k < spec[2] {
                            *k += 1;
                            spawned.push((spec[0] as usize, *e, j));
                        }
                    }
                }
            }
            for (li, e, j) in spawned {
                cpu[li].push(child(&layers[li], &e, j, t1, &ground));
            }
        }
    }
    let pool = read(&renderer, &gpu.particles);
    // The sparks, slot by slot.
    let near = |a: [f32; 3], b: [f32; 3]| (0..3).all(|i| (a[i] - b[i]).abs() <= 2e-3 * (1.0 + b[i].abs()));
    let (mut same, mut alive) = (0, 0);
    let mut worst = 0.0f32;
    for (i, ours) in cpu[0].iter().enumerate() {
        let theirs = &pool[i];
        assert_eq!(theirs.id, ours.id);
        if ours.alive() != theirs.alive() {
            continue;
        }
        alive += ours.alive() as u32;
        worst = worst.max(integra_math::vec::distance(theirs.position, ours.position));
        if near(theirs.position, ours.position) && near(theirs.velocity, ours.velocity) && theirs.state() == ours.state() {
            same += 1;
        }
    }
    eprintln!("sparks: {same} of {} the same ({alive} alive), the furthest apart {worst:e} m", cpu[0].len());
    assert!(alive > 10, "some still alive");
    assert!(same as f32 >= 0.95 * cpu[0].len() as f32, "the GPU's sparks are the CPU's: {same} of {}", cpu[0].len());
    // Their children, by id (where the GPU put each is its atomics' business).
    let theirs: std::collections::HashMap<u32, VfxSimParticle> = pool[128..384].iter().filter(|p| p.id != 0).map(|p| (p.id, *p)).collect();
    let ours = &cpu[1];
    assert!(ours.len() > 10, "hits spawn children: {}", ours.len());
    let found = ours.iter().filter(|c| theirs.get(&c.id).is_some_and(|t| near(t.position, c.position) || !c.alive())).count();
    eprintln!("children: {} on the CPU, {} on the GPU, {found} found alike", ours.len(), theirs.len());
    assert!(found as f32 >= 0.9 * ours.len() as f32, "the GPU's children are the CPU's: {found} of {}", ours.len());
}

#[test]
fn a_spark_meets_a_wall_the_depth_buffer_holds() {
    let Some(renderer) = device() else { return };
    let device = &renderer.device;
    // A wall facing the camera 4 m away, filling the picture: a depth buffer holding it.
    let (w, h) = (64u32, 64u32);
    let view = crate::math::Mat4::look_at([0.0, 1.0, 5.0], [0.0, 1.0, 0.0], [0.0, 1.0, 0.0]);
    let proj = crate::math::Mat4::perspective(1.0, 1.0, 0.1, 100.0);
    let view_proj = proj.mul(&view);
    let wall_z = 1.0f32;
    let clip = |p: [f32; 3]| {
        let m = view_proj.0;
        let v = [p[0], p[1], p[2], 1.0];
        let c: Vec<f32> = (0..4).map(|r| (0..4).map(|k| m[k][r] * v[k]).sum()).collect();
        c[2] / c[3]
    };
    let d = clip([0.0, 1.0, wall_z]);
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Depth32Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let depth_view = texture.create_view(&Default::default());
    // Cleared to the wall's depth: a plane facing the camera.
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: None,
        color_attachments: &[],
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
            view: &depth_view,
            depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(d), store: wgpu::StoreOp::Store }),
            stencil_ops: None,
        }),
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    renderer.queue.submit([encoder.finish()]);
    let mut layer = VfxSimLayer::new([0.0; 3], 0.0, 1.0);
    layer.hit = VfxSimLayer::BOUNCE;
    (layer.bounce, layer.depth, layer.first, layer.capacity) = (0.5, 1, 0, 64);
    // Thrown at the wall from in front of it, away from the camera.
    let spark = VfxSimParticle::new(1, 0.0, 5.0, [0.0, 1.0, 3.0], [0.0, 0.0, -4.0], [0.0; 6]);
    let mut gpu = sim(&renderer);
    let mut encoder = device.create_command_encoder(&Default::default());
    gpu.reset(&mut encoder);
    renderer.queue.submit([encoder.finish()]);
    let steps: Vec<(f32, f32)> = (0..16).map(|k| (k as f32 / 16.0, (k + 1) as f32 / 16.0)).collect();
    (layer.start, layer.steps) = (0.0, steps.len() as u32);
    let frame = VfxSimFrame { layers: &[layer], births: &[(0, spark)], steps: steps.len() as u32, dt: 1.0 / 16.0, serial: 1, ..VfxSimFrame::NONE };
    gpu.prepare(device, &renderer.queue, &frame, Some(SimDepth { view: &depth_view, view_proj: view_proj.0, size: [w, h] }), [0.0; 3], [0.0, 0.0, -1.0], 1.0);
    let mut encoder = device.create_command_encoder(&Default::default());
    gpu.encode(&mut encoder, &renderer.profiler);
    renderer.queue.submit([encoder.finish()]);
    let p = read(&renderer, &gpu.particles)[0];
    eprintln!("after a second: {:?} moving {:?}, {} hits", p.position, p.velocity, p.hits());
    assert_eq!(p.hits(), 1, "it hit the wall once");
    assert!(p.position[2] > wall_z - 0.05, "it never went through: {:?}", p.position);
    assert!(p.velocity[2] > 1.5, "it bounced back off the wall at half its speed: {:?}", p.velocity);
}

#[test]
fn the_step_shader_parses_and_validates() {
    // As the GPU is given it: vfx_sample.wgsl, then vfx_sim.wgsl.
    let source = crate::tier::module_code(crate::Tier::High, "vfx sim", crate::Variant::FULL);
    let module = naga::front::wgsl::parse_str(&source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
    naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
        .validate(&module)
        .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
}

#[test]
fn simulated_layers_are_drawn_farthest_first_in_the_shared_order() {
    let Some(renderer) = device() else { return };
    let mut near = VfxSimLayer::new([0.0; 3], 0.0, 1.0);
    (near.first, near.capacity, near.start, near.steps) = (0, 64, 0.0, 1);
    let mut far = near;
    far.first = 64;
    let look = |z: f32| VfxSimLook {
        age: 0.1,
        at: 1.0 / 60.0,
        keep: 1.0,
        intensity: 1.0,
        size_random: [1.0, 1.0],
        scale: 1.0,
        curves: 0,
        colors: 1,
        fps: -1.0,
        soft: -1.0,
        count: 1.0,
        centre: [0.0, 0.0, z],
        size_mean: 0.1,
        ..bytemuck::Zeroable::zeroed()
    };
    let rows: Vec<crate::VfxRow> = vec![[[0.1, 1.0, 1.0, 0.0]; crate::VFX_ROW], [[1.0, 0.5, 0.2, 1.0]; crate::VFX_ROW]];
    let born = |z: f32, id| VfxSimParticle::new(id, 0.0, 5.0, [0.0, 0.0, z], [0.0; 3], [0.0; 6]);
    let frame = VfxSimFrame {
        layers: &[near, far],
        looks: &[look(-2.0), look(-10.0)],
        rows: &rows,
        births: &[(0, born(-2.0, 1)), (64, born(-10.0, 2))],
        steps: 1,
        serial: 1,
        ..VfxSimFrame::NONE
    };
    let mut gpu = sim(&renderer);
    gpu.prepare(&renderer.device, &renderer.queue, &frame, None, [0.0; 3], [0.0, 0.0, -1.0], 1.0);
    // The far layer's block first, then the near one's, each at its centre's depth.
    assert_eq!(gpu.particle_depths.len(), 128);
    assert!((gpu.particle_depths[0] - 10.0).abs() < 1e-4 && (gpu.particle_depths[127] - 2.0).abs() < 1e-4);
    let mut encoder = renderer.device.create_command_encoder(&Default::default());
    gpu.reset(&mut encoder);
    gpu.encode(&mut encoder, &renderer.profiler);
    renderer.queue.submit([encoder.finish()]);
    let readback = renderer.device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: gpu.drawn.size(),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut encoder = renderer.device.create_command_encoder(&Default::default());
    encoder.copy_buffer_to_buffer(&gpu.drawn, 0, &readback, 0, gpu.drawn.size());
    renderer.queue.submit([encoder.finish()]);
    readback.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
    renderer.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: None }).unwrap();
    let drawn: Vec<f32> = bytemuck::cast_slice(&readback.slice(..).get_mapped_range().unwrap()).to_vec();
    let particle = |i: usize| &drawn[i * 19..i * 19 + 19];
    assert!((particle(0)[2] + 10.0).abs() < 1e-3 && particle(0)[3] > 0.0, "the far one drawn first: {:?}", particle(0));
    assert!((particle(64)[2] + 2.0).abs() < 1e-3 && particle(64)[3] > 0.0, "the near one after: {:?}", particle(64));
    assert!(particle(1)[3] == 0.0, "an empty slot draws nothing");
}

#[test]
fn several_steps_in_a_timed_frame_write_valid_timestamps() {
    let Ok(mut renderer) = pollster::block_on(Renderer::headless(32, 32, crate::Settings { gpu_timing: true, ..crate::Settings::default() })) else {
        return eprintln!("skipped: no adapter");
    };
    if renderer.tier() < crate::Tier::High || !renderer.profiler.timed() {
        return eprintln!("skipped: no compute or no timestamps");
    }
    let mut layer = VfxSimLayer::new([0.0; 3], 0.0, 1.0);
    (layer.first, layer.capacity, layer.start, layer.steps) = (0, 64, 0.0, 3);
    let look = VfxSimLook { age: 0.1, at: 1.0 / 60.0, keep: 1.0, count: 1.0, size_mean: 0.1, ..bytemuck::Zeroable::zeroed() };
    let rows: Vec<crate::VfxRow> = vec![[[0.1, 1.0, 1.0, 0.0]; crate::VFX_ROW], [[1.0, 0.5, 0.2, 1.0]; crate::VFX_ROW]];
    let frame = VfxSimFrame {
        layers: &[layer],
        looks: &[look],
        rows: &rows,
        births: &[(0, VfxSimParticle::new(1, 0.0, 5.0, [0.0, 0.0, -2.0], [0.0; 3], [0.0; 6]))],
        // Three steps: the first writes the start, the last the end, the one between neither.
        steps: 3,
        serial: 1,
        ..VfxSimFrame::NONE
    };
    let mut gpu = sim(&renderer);
    gpu.prepare(&renderer.device, &renderer.queue, &frame, None, [0.0; 3], [0.0, 0.0, -1.0], 1.0);
    let scope = renderer.device.push_error_scope(wgpu::ErrorFilter::Validation);
    renderer.profiler.begin();
    let mut encoder = renderer.device.create_command_encoder(&Default::default());
    gpu.reset(&mut encoder);
    gpu.encode(&mut encoder, &renderer.profiler);
    renderer.profiler.finish(&mut encoder, crate::timing::FrameStats::default());
    renderer.queue.submit([encoder.finish()]);
    renderer.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: None }).unwrap();
    let error = pollster::block_on(scope.pop());
    assert!(error.is_none(), "{error:?}");
}
