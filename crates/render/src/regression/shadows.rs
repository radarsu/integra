//! Regressions for shadows: kept shadows drawing what drawing everything draws, a held cascade's
//! cache, and far cascades keeping what sways in the wind.

use super::*;

/// Kept shadows (`shadow_cache`) draw, frame by frame, exactly what drawing every caster into
/// every shadow map does, with static casters (boxes, a merged set, a set culled on the GPU) and
/// moving ones (a model, a transient mesh) and a camera that stands, turns a little and moves;
/// held cascades (`shadow.rs`) about the same. Once its casters stand still, the static layer is
/// drawn into the cache once and not again.
#[test]
fn kept_shadows_draw_what_drawing_everything_draws() {
    let base = Settings { shadow_resolution: 64, image_samples: 1, hero_shadows: 1, ..Settings::default() };
    let open = |settings: Settings| {
        let renderer = match pollster::block_on(Renderer::headless(64, 64, settings)) {
            Ok(renderer) => renderer,
            Err(error) => {
                eprintln!("skipped: {error}");
                return None;
            }
        };
        renderer.capture_errors();
        Some(renderer)
    };
    let ground = [Instance::new([0.0, -0.05, 0.0], [12.0, 0.05, 12.0], [0.5, 0.5, 0.45])];
    let lighting = Lighting::default();
    // A lantern over the static grid casting a hero shadow (`High`), whose casters stand still.
    let lamp = Lamp {
        shadow: true,
        ..Lamp::bare(PointLight { position: [0.0, 2.5, -2.5], radius: 8.0, color: [1.0, 0.8, 0.5], intensity: 6.0 })
    };
    let lamps = [lamp];
    let (mut drew_cache, mut drew_heroes, mut tier) = (0, 0, None);
    // Plain, cached and held, each drawing every frame in turn, one renderer at a time (each holds
    // its own pipelines); their frames are compared after.
    let mut runs: Vec<Vec<Vec<u8>>> = Vec::new();
    for (shadow_cache, shadow_stagger) in [(false, false), (true, false), (true, true)] {
        let Some(mut renderer) = open(Settings { shadow_cache, shadow_stagger, ..base }) else { return };
        let renderer = &mut renderer;
        let bark = cube_mesh(renderer, Shading::Bark);
        let stone = cube_mesh(renderer, Shading::Plain);
        let grid: Vec<MeshInstance> = (0..64).map(|i| placed((i % 8) as f32 * 0.7 - 2.5, 0.5, (i / 8) as f32 * -0.7)).collect();
        let culled = renderer.upload_mesh_instances(bark, &grid);
        let rocks = [placed(-1.5, 0.5, 1.0), placed(1.6, 0.5, 0.5), placed(0.3, 0.5, -3.0)];
        let merged = renderer.upload_mesh_instances(stone, &rocks);
        let model = ball(renderer);
        let mut images = Vec::new();
        for k in 0..14 {
            // Standing still, then turning a little, then walking off.
            let turn = if k >= 6 { (k - 6) as f32 * 0.01 } else { 0.0 };
            let walk = if k >= 10 { (k - 10) as f32 * 0.8 } else { 0.0 };
            let camera = Camera {
                eye: [walk, 2.0, 6.0],
                target: [walk + turn * 5.0, 0.5, 0.0],
                fov_y: 1.0,
                near: 0.1,
                far: 60.0,
                up: Camera::UP,
            };
            // The model and a transient cube move every other frame.
            let x = (k / 2) as f32 * 0.3 - 1.0;
            let mut transform = IDENTITY;
            transform[3] = [x, 0.0, 1.5, 1.0];
            let models =
                [ModelInstance { model, transform, bones: Shared::EMPTY, tints: Tints::NONE, cloth: Shared::EMPTY, flash: ModelInstance::NO_FLASH, dissolve: ModelInstance::SOLID }];
            // (The cube leaves after a few frames, so the lantern's casters come to stand still.)
            let cube = [placed(-x, 1.2, 0.0)];
            let moving: &[MeshInstance] = if k < 4 { &cube } else { &[] };
            let batches =
                [MeshBatch::Retained(culled), MeshBatch::Retained(merged), MeshBatch::Transient { mesh: stone, instances: moving }];
            let effects = Effects { lamps: &lamps, ..Effects::NONE };
            let frame =
                Frame { camera, boxes: &ground, models: &models, meshes: &batches, lighting, effects, ..frame(&[]) };
            renderer.draw(&frame).expect("draws");
            images.push(renderer.read_image().expect("reads back"));
            if renderer.settings().shadow_cache && !renderer.settings().shadow_stagger {
                let passes = &renderer.frame_stats().passes;
                drew_cache += passes.iter().any(|p| p.pass == "shadow cache") as u32;
                drew_heroes += passes.iter().any(|p| p.pass == "hero shadows") as u32;
            }
        }
        assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
        tier.get_or_insert(renderer.tier());
        runs.push(images);
    }
    for k in 0..14 {
        assert!(runs[0][k] == runs[1][k], "frame {k}: the kept shadows differ by {}", mean_difference(&runs[0][k], &runs[1][k]));
        let held_off = mean_difference(&runs[0][k], &runs[2][k]);
        assert!(held_off < 0.05, "frame {k}: held cascades change the picture by {held_off}");
    }
    // The static layers are cached once when the camera has stood for two frames and again
    // whenever it turned or moved and stood again, never every frame.
    assert!((1..=8).contains(&drew_cache), "the cache was drawn on {drew_cache} frames");
    // The lantern's tile is drawn once (its casters stand still), and again only where the
    // transient cube passed through it (`High` only: hero shadows are its).
    if tier.unwrap() >= Tier::High {
        assert!((1..14).contains(&drew_heroes), "the hero tile was drawn on {drew_heroes} frames");
    }
}

/// A lamp's kept tile is drawn again for what changes in the lamp's own light, not for what comes
/// into or leaves another view: a camera turning past boxes that stand in the light draws it once.
#[test]
fn a_kept_tile_follows_what_its_own_view_sees() {
    let settings = Settings { shadow_resolution: 64, image_samples: 1, hero_shadows: 1, shadow_cache: true, ..Settings::default() };
    let Ok(mut renderer) = pollster::block_on(Renderer::headless(64, 64, settings)) else { return };
    if renderer.tier() < Tier::High {
        return;
    }
    let mut boxes = vec![Instance::new([0.0, -0.05, 0.0], [12.0, 0.05, 12.0], [0.5, 0.5, 0.45])];
    boxes.extend((0..5).map(|i| Instance::new([i as f32 * 2.0 - 4.0, 0.5, -3.0], [0.4, 0.5, 0.3], [0.6; 3])));
    let light = PointLight { position: [0.0, 3.0, -1.0], radius: 10.0, color: [1.0, 0.8, 0.5], intensity: 20.0 };
    let lamps = [Lamp { shadow: true, ..Lamp::bare(light) }];
    let drawn: Vec<bool> = (0..8)
        .map(|k| {
            let camera = Camera { target: [(k as f32 * 0.9).sin() * 3.0, 0.5, 0.0], eye: [0.0, 2.0, 6.0], fov_y: 0.6, near: 0.1, far: 60.0, up: Camera::UP };
            let effects = Effects { lamps: &lamps, ..Effects::NONE };
            renderer.draw(&Frame { camera, boxes: &boxes, lighting: Lighting::default(), effects, ..frame(&[]) }).expect("draws");
            renderer.frame_stats().passes.iter().any(|p| p.pass == "hero shadows")
        })
        .collect();
    assert_eq!(drawn, [true, false, false, false, false, false, false, false], "the frames that draw the lamp's tile");
}

/// A held cascade keeps its cached static layer while a nearer one is drawn into the cache anew:
/// the camera turns a little and stands again (the near cascades follow and are cached again, the
/// far ones hold), while a model walks between static casters a held cascade covers, so it
/// restores its static layer round the model from the cache every frame. Kept shadows draw
/// exactly what drawing every caster into the same held cascades draws.
#[test]
fn a_held_cascade_keeps_its_cache_while_another_refills() {
    let base = Settings { shadow_resolution: 128, image_samples: 1, shadow_stagger: true, ..Settings::default() };
    let open = |settings: Settings| match pollster::block_on(Renderer::headless(128, 96, settings)) {
        Ok(renderer) => {
            renderer.capture_errors();
            Some(renderer)
        }
        Err(error) => {
            eprintln!("skipped: {error}");
            None
        }
    };
    let ground = [Instance::new([0.0, -0.05, -10.0], [30.0, 0.05, 30.0], [0.5, 0.5, 0.45])];
    let lighting = Lighting { shadow_distance: 40.0, ..Lighting::default() };
    // Plain, then cached, each drawing every frame in turn, one renderer at a time (each holds its
    // own pipelines); their frames are compared after.
    let mut runs: Vec<Vec<Vec<u8>>> = Vec::new();
    for shadow_cache in [false, true] {
        let Some(mut renderer) = open(Settings { shadow_cache, ..base }) else { return };
        let renderer = &mut renderer;
        let stone = cube_mesh(renderer, Shading::Plain);
        // Two rows of static casters either side of the model's walk, where a held cascade
        // covers (a view depth of 5 to 12 metres), and one standing near the camera.
        let mut pillars: Vec<MeshInstance> =
            (0..14).map(|i| placed((i % 7) as f32 - 3.0, 0.5, -1.0 - (i / 7) as f32 * 2.0)).collect();
        pillars.push(placed(1.5, 0.5, 5.0));
        let model = ball(renderer);
        let pillars = renderer.upload_mesh_instances(stone, &pillars);
        let mut images = Vec::new();
        for k in 0..9 {
            // Standing, turning a little at frame 3, then standing again.
            let turn = if k >= 3 { 0.03 } else { 0.0 };
            let target = [turn * 20.0, 0.5, -12.0];
            let camera = Camera { eye: [0.0, 3.0, 8.0], target, fov_y: 1.0, near: 0.1, far: 80.0, up: Camera::UP };
            // The model walks between the rows every frame.
            let mut transform = IDENTITY;
            transform[3] = [k as f32 * 0.3 - 1.5, 0.0, -2.0, 1.0];
            let models =
                [ModelInstance { model, transform, bones: Shared::EMPTY, tints: Tints::NONE, cloth: Shared::EMPTY, flash: ModelInstance::NO_FLASH, dissolve: ModelInstance::SOLID }];
            let batches = [MeshBatch::Retained(pillars)];
            let frame = Frame { camera, boxes: &ground, models: &models, meshes: &batches, lighting, ..frame(&[]) };
            renderer.draw(&frame).expect("draws");
            images.push(renderer.read_image().expect("reads back"));
        }
        assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
        runs.push(images);
    }
    for k in 0..9 {
        assert!(runs[0][k] == runs[1][k], "frame {k}: the kept shadows differ by {}", mean_difference(&runs[0][k], &runs[1][k]));
    }
}

/// In the wind, what sways moves only in the cascades near the camera: a cascade whose slice
/// begins past [`SWAY_SHADOWS`] draws it as it stands, so the cache keeps it and a camera standing
/// in a windy wood draws its far trees' shadows once, not every frame. Near ones still sway, so
/// they are drawn every frame.
#[test]
fn far_cascades_keep_what_sways_in_the_wind() {
    let settings = Settings { shadow_resolution: 64, image_samples: 1, shadow_stagger: false, ..Settings::default() };
    let mut renderer = match pollster::block_on(Renderer::headless(64, 64, settings)) {
        Ok(renderer) => renderer,
        Err(error) => return eprintln!("skipped: {error}"),
    };
    let renderer = &mut renderer;
    renderer.capture_errors();
    let cube = mesh::cube();
    let vertices: Vec<MeshVertex> = cube
        .vertices
        .iter()
        .map(|v| MeshVertex { sway: 1.0, ..MeshVertex::new(v.position, v.normal, [0.4, 0.5, 0.3]) })
        .collect();
    let indices: Vec<u32> = cube.indices.iter().map(|&i| i as u32).collect();
    let plant = renderer.upload_mesh(&vertices, &indices, Shading::Bark);
    let far: Vec<MeshInstance> = (0..20).map(|i| placed((i % 5) as f32 * 3.0 - 6.0, 0.5, -80.0 - (i / 5) as f32 * 3.0)).collect();
    let near: Vec<MeshInstance> = (0..20).map(|i| placed((i % 5) as f32 * 0.8 - 1.6, 0.5, -3.0 - (i / 5) as f32 * 0.8)).collect();
    let far = renderer.upload_mesh_instances(plant, &far);
    let near = renderer.upload_mesh_instances(plant, &near);
    let camera = Camera { eye: [0.0, 2.0, 4.0], target: [0.0, 1.0, -10.0], fov_y: 1.0, near: 0.1, far: 300.0, up: Camera::UP };
    let ground = [Instance::new([0.0, -0.05, -40.0], [40.0, 0.05, 60.0], [0.5, 0.5, 0.45])];
    // The shadows pass's triangles in each of a few frames standing still in the wind.
    let stand = |renderer: &mut Renderer, sets: &[MeshInstancesId]| -> Vec<u64> {
        let batches: Vec<MeshBatch> = sets.iter().map(|&id| MeshBatch::Retained(id)).collect();
        (0..5)
            .map(|k| {
                let frame = Frame { camera, boxes: &ground, meshes: &batches, wind: [3.0, 1.0], time: k as f32 * 0.1, ..frame(&[]) };
                renderer.draw(&frame).expect("draws");
                renderer.frame_stats().passes.iter().filter(|p| p.pass == "shadows").map(|p| p.triangles).sum()
            })
            .collect()
    };
    let alone = stand(renderer, &[far]);
    let rigid = renderer.meshes.rigid;
    assert!(rigid != 0 && rigid & 0b10 == 0, "the far cascades stand still, the nearest sways: {rigid:b}");
    assert!(alone[0] > 0, "the first frame draws every caster: {alone:?}");
    // (A tile restored from the cache counts one triangle; a plant is twelve.)
    let plant = indices.len() as u64 / 3;
    assert!(alone[2..].iter().all(|&t| t < plant), "the far plants are kept once drawn: {alone:?}");
    let both = stand(renderer, &[far, near]);
    assert!(both.iter().all(|&t| t > 0), "the near plants sway, drawn every frame: {both:?}");
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
}

/// A cascade drawn for one frame is cut down to what that frame looks up of it
/// (`shadow::Receivers`): the picture is what drawing the whole of every cascade gives, byte for
/// byte, with a camera that turns and walks, casters beside, before and behind the picture, a mist
/// whose shafts are looked up as far as the shadows reach (each cascade in its own tile alone), and
/// what is lit at a point off the picture along its edges (puffs of either kind, an impostor).
#[test]
fn cascades_cut_down_to_what_is_looked_up_draw_the_same_picture() {
    let settings = Settings { shadow_resolution: 256, image_samples: 1, shadow_stagger: true, ..Settings::default() };
    let ground = [Instance::new([0.0, -0.05, 0.0], [60.0, 0.05, 60.0], [0.5, 0.5, 0.45])];
    let fog = Fog { sun_glow: 1.0, ..Fog::uniform(0.03) };
    let mut lighting = Lighting { shadow_distance: 60.0, fog, ..Lighting::default() };
    lighting.sun.direction = [0.5, 0.35, 0.3];
    let mut runs: Vec<Vec<Vec<u8>>> = Vec::new();
    let mut triangles = [0u64; 2];
    for whole in [true, false] {
        let Ok(mut renderer) = pollster::block_on(Renderer::headless(160, 96, settings)) else {
            return eprintln!("skipped: no adapter");
        };
        renderer.capture_errors();
        renderer.whole_cascades = whole;
        let stone = cube_mesh(&mut renderer, Shading::Stone);
        // Each a set of its own, so what each cascade leaves out shows in what it draws.
        let pillars: Vec<MeshInstancesId> = (0..100)
            .map(|i| {
                let (x, z) = ((i % 10) as f32 * 5.0 - 22.0, (i / 10) as f32 * 5.0 - 24.0);
                let mut pillar = placed(x, 1.0, z);
                pillar.transform[1][1] = 2.5;
                renderer.upload_mesh_instances(stone, &[pillar])
            })
            .collect();
        let impostor = renderer.bake_impostor(&[stone]).expect("every tier bakes impostors");
        let model = ball(&mut renderer);
        let mut images = Vec::new();
        for k in 0..8 {
            let (turn, walk) = (k as f32 * 0.35, k as f32 * 0.9);
            let forward = [turn.sin(), -0.12, -turn.cos()];
            let eye = [walk - 3.0, 1.7, 4.0 - walk];
            let ahead = |metres: f32, right: f32, up: f32| {
                let at = |i: usize, side: f32| eye[i] + forward[i] * metres + side * right;
                [at(0, turn.cos()), at(1, 0.0) + up, at(2, turn.sin())]
            };
            let camera = Camera { eye, target: ahead(1.0, 0.0, 0.0), fov_y: 0.9, near: 0.1, far: 90.0, up: Camera::UP };
            let mut transform = IDENTITY;
            transform[3][..3].copy_from_slice(&ahead(6.0, -3.0, -1.5));
            let models = [ModelInstance {
                model,
                transform,
                bones: Shared::EMPTY,
                tints: Tints::NONE,
                cloth: Shared::EMPTY,
                flash: ModelInstance::NO_FLASH,
                dissolve: ModelInstance::SOLID,
            }];
            // Their centres either side of the picture's edges, near and far.
            let edge = |metres: f32| metres * (0.45f32).tan() * 160.0 / 96.0;
            let grey = [0.6; 3];
            let particles = [
                Particle::new(ahead(3.0, edge(3.0) + 0.3, 0.0), 0.8, grey, 0.8, Sprite::Puff),
                Particle::new(ahead(14.0, -edge(14.0) - 0.8, 0.0), 1.6, grey, 0.8, Sprite::Puff),
            ];
            let puffs = [EffectParticle::new(EffectSprite::Smoke, ahead(8.0, edge(8.0) + 0.5, 0.0), 1.2, grey)];
            let effects = Effects { particles: &puffs, ..Effects::NONE };
            let far = ahead(20.0, edge(20.0), 0.0);
            let card = [placed(far[0], 1.0, far[2])];
            let mut batches: Vec<MeshBatch> = pillars.iter().map(|&id| MeshBatch::Retained(id)).collect();
            // (An impostor of no known distance asks for whole cascades: only on some frames.)
            if k % 4 == 3 {
                batches.push(MeshBatch::Transient { mesh: impostor, instances: &card });
            }
            let frame = Frame {
                camera,
                boxes: &ground,
                models: &models,
                meshes: &batches,
                particles: &particles,
                effects,
                lighting,
                ..frame(&[])
            };
            renderer.draw(&frame).expect("draws");
            images.push(renderer.read_image().expect("reads back"));
            let shadows = renderer.frame_stats().passes.iter().find(|p| p.pass == "shadows").map_or(0, |p| p.triangles);
            triangles[usize::from(whole)] += shadows;
        }
        assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
        runs.push(images);
    }
    for (k, (all, cut)) in runs[0].iter().zip(&runs[1]).enumerate() {
        assert!(all == cut, "frame {k}: differs by {}", mean_difference(all, cut));
    }
    // (The far cascades are held, and drawn whole.)
    assert!(triangles[0] * 20 < triangles[1] * 19, "casters are left out: {triangles:?}");
}

/// The edge of a shadow lying aslant over the map's texels fades alike all along it, and evenly across:
/// the ground under a straight edge, seen from right above, so that a column of the picture is a
/// line as far from the edge, and what light it lets by is that of the same picture without it (neither
/// through a tone curve, whose steep parts stretch what is uneven). (Three by
/// three comparisons weighed without regard to where between texels the point lies made it a row of steps:
/// 0.19 of the shadow's depth from one to the next.)
#[test]
fn a_straight_edge_casts_a_smooth_shadow() {
    const SIDE: usize = 192;
    let settings = Settings {
        shadows: true,
        cascades: 1,
        shadow_resolution: 256,
        image_samples: 1,
        tone_mapping: ToneMapping::Linear,
        ..all_off(Settings::default())
    };
    let Ok(mut renderer) = pollster::block_on(Renderer::headless(SIDE as u32, SIDE as u32, settings)) else {
        return eprintln!("skipped: no adapter");
    };
    let mut lighting = Lighting { shadow_distance: 40.0, ..Lighting::default() };
    lighting.sun.direction = [0.55, 0.75, 0.3];
    let grey = [0.5; 3];
    let boxes = [
        Instance::new([0.0, -0.05, 0.0], [60.0, 0.05, 60.0], grey),
        Instance::new([11.5, 5.5, 0.0], [10.0, 0.1, 40.0], grey),
    ];
    // (Its lower edge towards the sun's side is what the ground sees end: at x = 1.5 less the way the light
    // goes across in 5.4 m of height.)
    let edge = 1.5 - 5.4 * 0.55 / 0.75;
    let camera = Camera { eye: [edge, 4.0, 0.0], target: [edge, 0.0, 0.0], fov_y: 1.0, near: 0.1, far: 60.0, up: [0.0, 0.0, -1.0] };
    let drawn = |boxes: &[Instance]| {
        renderer.draw(&Frame { camera, boxes, lighting, ..frame(&[]) }).expect("draws");
        renderer.read_image().expect("reads back")
    };
    let [bare, picture] = [&boxes[..1], &boxes].map(drawn);
    let light = |picture: &[u8], i: usize| integra_math::color::srgb_to_linear(f32::from(picture[i * 4 + 1]) / 255.0);
    let at = |x: usize, y: usize| light(&picture, y * SIDE + x) / light(&bare, y * SIDE + x);
    let column = |x: usize| (0..SIDE).map(|y| at(x, y)).collect::<Vec<_>>();
    let mean = |v: &[f32]| v.iter().sum::<f32>() / v.len() as f32;
    let across: Vec<f32> = (0..SIDE).map(|x| mean(&column(x))).collect();
    let (dark, lit) = across.iter().fold((f32::MAX, 0.0f32), |(a, b), &v| (a.min(v), b.max(v)));
    assert!(lit > 1.5 * dark, "an edge of a shadow in view: {dark} to {lit}");
    let uneven = (0..SIDE)
        .map(|x| column(x).iter().fold((f32::MAX, 0.0f32), |(a, b), &v| (a.min(v), b.max(v))))
        .fold(0.0f32, |most, (a, b)| most.max((b - a) / (lit - dark)));
    eprintln!("along the edge: {uneven:.3} of the shadow's depth");
    write_images("INTEGRA_SHADOW_IMAGES", &[("edge", &picture)], SIDE as u32, SIDE as u32);
    assert!(uneven < 0.14, "along the edge the shadow varies by {uneven} of its depth");
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
}

/// The mist's shafts look a cascade up to its very edge and never past it: the tile beside it in the map is
/// another cascade's.
#[test]
fn shafts_look_up_their_own_cascade_alone() {
    let Some(gpu) = ask::computer() else { return };
    // Four tiles of 4 texels, by turns all lit and all dark.
    let size = wgpu::Extent3d { width: 8, height: 8, depth_or_array_layers: 1 };
    let map = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("shadow map"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Depth16Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let texels: Vec<u16> = (0..64).map(|i| if (i % 8 / 4 + i / 32) % 2 == 0 { u16::MAX } else { 0 }).collect();
    let rows = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(16), rows_per_image: None };
    gpu.queue.write_texture(map.as_image_copy(), bytemuck::cast_slice(&texels), rows, size);
    let sampler = gpu.device.create_sampler(&wgpu::SamplerDescriptor {
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        compare: Some(wgpu::CompareFunction::LessEqual),
        ..Default::default()
    });
    let library = format!(
        "struct Scene {{ sun_dir: vec4<f32>, shadow: vec4<f32>, splits: vec4<f32>, cascades: array<mat4x4<f32>, 4> }}
         var<private> scene: Scene;
         @group(0) @binding(1) var shadow_map: texture_depth_2d;
         @group(0) @binding(2) var shadow_sampler: sampler_comparison;
         {}",
        ask::function(include_str!("../shaders/air_luts.wgsl"), "volume_shadow"),
    );
    // Every cascade the same square of the world, each looked up from edge to edge.
    let statements = "
        let same = mat4x4<f32>(1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0);
        scene = Scene(vec4<f32>(1.0), vec4<f32>(0.125, 4.0, 90.0, 99.0), vec4<f32>(1.0, 2.0, 3.0, 4.0),
            array<mat4x4<f32>, 4>(same, same, same, same));
        let world = vec3<f32>(vec2<f32>(id.xy) / 16.0 * 2.0 - 1.0, 0.5);
        for (var c = 0; c < 4; c++) { out[c] = volume_shadow(world, f32(c) + 0.5); }";
    let view = map.create_view(&Default::default());
    let bound = [wgpu::BindingResource::TextureView(&view), wgpu::BindingResource::Sampler(&sampler)];
    for (i, lit) in ask::answers(&gpu, &library, statements, 17, &bound).iter().enumerate() {
        assert_eq!(lit, &[1.0, 0.0, 0.0, 1.0], "at {}, {} sixteenths of a tile", i % 17, i / 17);
    }
}

/// An LOD set that casts nothing (`Lods::casts`) is drawn in the camera's view and in no shadow
/// map, picked on the CPU or on the GPU; one that casts is drawn in both.
#[test]
fn a_set_that_casts_nothing_is_in_the_cameras_view_alone() {
    let settings = Settings { shadow_resolution: 64, image_samples: 1, shadows: true, shadow_cache: false, ..all_off(Settings::default()) };
    let Ok(mut renderer) = pollster::block_on(Renderer::headless(64, 64, settings)) else { return };
    let renderer = &mut renderer;
    renderer.capture_errors();
    let mesh = cube_mesh(renderer, Shading::Bark);
    for count in [8usize, crate::static_mesh::lods::LOD_GPU_MIN + 40] {
        let grid: Vec<MeshInstance> = (0..count).map(|i| placed((i % 8) as f32 * 0.7 - 2.5, 0.5, (i / 8) as f32 * -0.1)).collect();
        for casts in [true, false] {
            let lods = Lods::new(vec![Level::new(vec![mesh], 50.0)]).casting(casts);
            let set = renderer.upload_lod_instances(&lods, &grid);
            let batches = [MeshBatch::Retained(set)];
            renderer.draw(&Frame { meshes: &batches, ..frame(&[]) }).expect("draws");
            let draws = |pass: &str| -> u32 {
                renderer.frame_stats().passes.iter().filter(|p| p.pass == pass).map(|p| p.draws).sum()
            };
            assert!(draws("scene") > 0, "{count} cubes, casting {casts}: seen");
            assert_eq!(draws("shadows") > 0, casts, "{count} cubes, casting {casts}: in the shadow maps");
            renderer.remove_mesh_instances(set);
        }
    }
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
}
