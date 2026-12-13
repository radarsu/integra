//! What a crowded frame costs the CPU to prepare and encode (ignored: run by hand, it times the
//! machine it runs on). A battle's frame, roughly as a client hands it in: hundreds of retained
//! placement sets of props (merged, culled on the CPU and culled on the GPU), transient batches,
//! boxes and spheres, posed models, thousands of particles and dozens of lights, seen by a camera
//! turning a little every frame, with the sun's cascades, hero shadows and the prepass.
//!
//! `cargo test -p integra-render --lib crowd -- --ignored --nocapture`

use super::*;

/// Distinct static meshes the sets are drawn from.
const MESHES: usize = 48;
/// Retained placement sets, transient batches.
const SETS: usize = 1600;
const TRANSIENT: usize = 200;
const BOXES: usize = 1200;
const SPHERES: usize = 60;
const MODELS: usize = 120;
const PARTICLES: usize = 3000;
const LIGHTS: usize = 60;
const WARMUP: usize = 6;
const FRAMES: usize = 30;

/// A unit cube as a static mesh, coloured `shade`.
fn cube(renderer: &mut Renderer, shading: Shading, shade: f32) -> MeshId {
    let data = mesh::cube();
    let vertices: Vec<MeshVertex> = data
        .vertices
        .iter()
        .map(|v| MeshVertex::new(v.position, v.normal, [shade, shade * 0.9, shade * 0.8]))
        .collect();
    let indices: Vec<u32> = data.indices.iter().map(|&i| i as u32).collect();
    renderer.upload_mesh(&vertices, &indices, shading)
}

fn model(renderer: &mut Renderer) -> ModelId {
    let recipe = r##"{ "name": "pair", "resolution": 0.06,
        "bones": [ { "name": "hips", "at": [0, 0.8, 0] }, { "name": "chest", "parent": "hips", "at": [0, 1.3, 0] } ],
        "materials": { "skin": { "color": "#a08070", "roughness": 0.6 } },
        "parts": [ { "name": "low", "bone": "hips", "material": "skin",
                     "shape": { "sphere": { "c": [0, 0.8, 0], "r": 0.35 } } },
                   { "name": "high", "bone": "chest", "material": "skin",
                     "shape": { "sphere": { "c": [0, 1.35, 0], "r": 0.28 } } } ] }"##;
    let read = |p: &str| (p == "pair.json").then(|| recipe.to_string());
    let baked = integra_model::bake(&integra_model::load("pair.json", &read).expect("recipe")).expect("bakes");
    renderer.upload_model(&baked)
}

/// A deterministic spread in -1..1.
fn spread(i: usize, k: u32) -> f32 {
    let mut x = (i as u32).wrapping_mul(0x9E37_79B9) ^ k.wrapping_mul(0x85EB_CA6B);
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^= x >> 12;
    (x & 0xFFFF) as f32 / 32767.5 - 1.0
}

fn placed(x: f32, y: f32, z: f32, scale: f32) -> MeshInstance {
    let mut transform = IDENTITY;
    for (c, column) in transform.iter_mut().take(3).enumerate() {
        column[c] = scale;
    }
    transform[3] = [x, y, z, 1.0];
    MeshInstance { transform, color: [1.0, 1.0, 1.0, 0.0] }
}

fn median(mut samples: Vec<f64>) -> f64 {
    samples.sort_by(f64::total_cmp);
    samples[samples.len() / 2]
}

#[test]
#[ignore = "times the CPU: run by hand"]
fn a_crowded_frame_prepares_and_encodes() {
    let settings = Settings { shadow_resolution: 512, image_samples: 1, gpu_timing: false, ..Settings::default() };
    let mut renderer = match pollster::block_on(Renderer::headless(480, 270, settings)) {
        Ok(renderer) => renderer,
        Err(error) => {
            eprintln!("skipped: {error}");
            return;
        }
    };
    renderer.capture_errors();
    let shadings = [Shading::Plain, Shading::Stone, Shading::Bark, Shading::Ground, Shading::Plain, Shading::Bark];
    let meshes: Vec<MeshId> =
        (0..MESHES).map(|m| cube(&mut renderer, shadings[m % shadings.len()], 0.3 + 0.01 * m as f32)).collect();
    // Props over a pass two hundred metres long: most sets a few instances (culled on the CPU, or
    // merged), every sixth a cluster of many (culled on the GPU).
    let sets: Vec<MeshInstancesId> = (0..SETS)
        .map(|s| {
            let (cx, cz) = (spread(s, 1) * 90.0, spread(s, 2) * 100.0);
            let count = if s % 6 == 0 { 24 } else { 1 + s % 5 };
            let instances: Vec<MeshInstance> = (0..count)
                .map(|i| placed(cx + spread(s * 31 + i, 3) * 4.0, 0.5, cz + spread(s * 31 + i, 4) * 4.0, 0.6))
                .collect();
            renderer.upload_mesh_instances(meshes[s % MESHES], &instances)
        })
        .collect();
    let transient: Vec<(MeshId, Vec<MeshInstance>)> = (0..TRANSIENT)
        .map(|t| {
            let instances = (0..1 + t % 4)
                .map(|i| placed(spread(t * 7 + i, 5) * 40.0, 0.4, spread(t * 7 + i, 6) * 40.0, 0.4))
                .collect();
            (meshes[(t * 5) % MESHES], instances)
        })
        .collect();
    let boxes: Vec<Instance> = (0..BOXES)
        .map(|b| Instance::new([spread(b, 7) * 80.0, 1.0, spread(b, 8) * 90.0], [0.5, 1.0, 0.5], [0.5, 0.45, 0.4]))
        .collect();
    let spheres: Vec<Instance> = (0..SPHERES)
        .map(|b| Instance::new([spread(b, 9) * 20.0, 1.0, spread(b, 10) * 20.0], [0.3; 3], [0.8, 0.3, 0.2]))
        .collect();
    let figure = model(&mut renderer);
    let models: Vec<ModelInstance> = (0..MODELS)
        .map(|m| {
            let mut transform = IDENTITY;
            transform[3] = [spread(m, 11) * 30.0, 0.0, spread(m, 12) * 30.0, 1.0];
            ModelInstance {
                model: figure,
                transform,
                bones: Shared::from(vec![integra_model::Rigid::IDENTITY; 2]),
                tints: Tints::NONE,
                cloth: Shared::EMPTY,
                flash: ModelInstance::NO_FLASH,
                dissolve: ModelInstance::SOLID,
            }
        })
        .collect();
    let particles: Vec<Particle> = (0..PARTICLES)
        .map(|p| {
            let sprite = [Sprite::Glow, Sprite::Puff, Sprite::Spark][p % 3];
            Particle::new(
                [spread(p, 13) * 15.0, 1.0 + spread(p, 14).abs() * 4.0, spread(p, 15) * 15.0],
                0.3,
                [1.0, 0.6, 0.3],
                0.5,
                sprite,
            )
        })
        .collect();
    let lights: Vec<PointLight> = (0..LIGHTS)
        .map(|l| PointLight {
            position: [spread(l, 16) * 30.0, 1.5, spread(l, 17) * 30.0],
            radius: 6.0,
            color: [1.0, 0.7, 0.4],
            intensity: 3.0,
        })
        .collect();
    let lamps: Vec<Lamp> = (0..4)
        .map(|l| Lamp {
            shadow: true,
            ..Lamp::bare(PointLight {
                position: [l as f32 * 6.0 - 9.0, 3.0, -4.0],
                radius: 10.0,
                color: [1.0, 0.8, 0.5],
                intensity: 5.0,
            })
        })
        .collect();
    let mut batches: Vec<MeshBatch> = sets.iter().map(|&id| MeshBatch::Retained(id)).collect();
    batches.extend(transient.iter().map(|(mesh, instances)| MeshBatch::Transient { mesh: *mesh, instances }));

    let (mut prepare, mut encode, mut submit) = (Vec::new(), Vec::new(), Vec::new());
    for k in 0..WARMUP + FRAMES {
        let yaw = k as f32 * 0.01;
        let camera = Camera {
            eye: [0.0, 6.0, 45.0],
            target: [45.0 * yaw.sin(), 1.0, 45.0 - 45.0 * yaw.cos()],
            fov_y: 1.0,
            near: 0.1,
            far: 300.0,
            up: Camera::UP,
        };
        let frame = Frame {
            vfx: crate::Vfx::NONE,
            camera,
            meshes: &batches,
            blades: Blades::NONE,
            boxes: &boxes,
            box_sets: &[],
            spheres: &spheres,
            models: &models,
            particles: &particles,
            guides: Guides::NONE,
            effects: Effects { lights: &lights, lamps: &lamps, ..Effects::NONE },
            lighting: Lighting::default(),
            outlines: false,
            ui: None,
            time: k as f32 / 60.0,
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
        };
        // As `Renderer::draw` does it, each part timed; the GPU's own work waited for untimed.
        let Output::Image { texture } = &renderer.output else { unreachable!() };
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        renderer.ensure_composites(IMAGE_FORMAT);
        let start = std::time::Instant::now();
        let plan = renderer.prepare(&frame, [0.0, 0.0], false, 1.0, true, false);
        let prepared = std::time::Instant::now();
        let mut encoder =
            renderer.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("draw") });
        renderer.profiler.begin();
        renderer.encode(&mut encoder, &plan, &view, IMAGE_FORMAT, true);
        renderer.clouds_drawn(&plan);
        renderer.finish_profile(&mut encoder, &plan);
        let commands = encoder.finish();
        let encoded = std::time::Instant::now();
        renderer.queue.submit([commands]);
        renderer.profiler.submitted();
        renderer.meshes.submitted();
        renderer.submitted_frames += 1;
        let submitted = std::time::Instant::now();
        renderer.finish().expect("finishes");
        if k >= WARMUP {
            prepare.push((prepared - start).as_secs_f64() * 1e3);
            encode.push((encoded - prepared).as_secs_f64() * 1e3);
            submit.push((submitted - encoded).as_secs_f64() * 1e3);
        }
    }
    let stats = renderer.frame_stats();
    let draws = stats.draws();
    println!(
        "tier {:?}: {} draws, {} lights; median ms: prepare {:.2}, encode {:.2}, submit {:.2}",
        renderer.tier(),
        draws,
        stats.lights,
        median(prepare),
        median(encode),
        median(submit),
    );
    for pass in &stats.passes {
        println!("  {:>20}: {:>5} draws", pass.pass, pass.draws);
    }
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
}
