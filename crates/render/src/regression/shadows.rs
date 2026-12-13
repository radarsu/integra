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
            Ok(renderer) => Box::leak(Box::new(renderer)),
            Err(error) => {
                eprintln!("skipped: {error}");
                return None;
            }
        };
        renderer.capture_errors();
        Some(renderer)
    };
    let Some(plain) = open(Settings { shadow_cache: false, shadow_stagger: false, ..base }) else { return };
    let Some(cached) = open(Settings { shadow_cache: true, shadow_stagger: false, ..base }) else { return };
    let Some(held) = open(Settings { shadow_cache: true, shadow_stagger: true, ..base }) else { return };
    let mut scenes = Vec::new();
    for renderer in [&mut *plain, &mut *cached, &mut *held] {
        let bark = cube_mesh(renderer, Shading::Bark);
        let stone = cube_mesh(renderer, Shading::Plain);
        let grid: Vec<MeshInstance> = (0..64).map(|i| placed((i % 8) as f32 * 0.7 - 2.5, 0.5, (i / 8) as f32 * -0.7)).collect();
        let culled = renderer.upload_mesh_instances(bark, &grid);
        let rocks = [placed(-1.5, 0.5, 1.0), placed(1.6, 0.5, 0.5), placed(0.3, 0.5, -3.0)];
        let merged = renderer.upload_mesh_instances(stone, &rocks);
        scenes.push((ball(renderer), stone, culled, merged));
    }
    let ground = [Instance::new([0.0, -0.05, 0.0], [12.0, 0.05, 12.0], [0.5, 0.5, 0.45])];
    let lighting = Lighting::default();
    // A lantern over the static grid casting a hero shadow (`High`), whose casters stand still.
    let lamp = Lamp {
        shadow: true,
        ..Lamp::bare(PointLight { position: [0.0, 2.5, -2.5], radius: 8.0, color: [1.0, 0.8, 0.5], intensity: 6.0 })
    };
    let lamps = [lamp];
    let (mut drew_cache, mut drew_heroes) = (0, 0);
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
        let mut images = Vec::new();
        for (renderer, &(model, stone, culled, merged)) in [&mut *plain, &mut *cached, &mut *held].into_iter().zip(&scenes) {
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
        assert!(images[0] == images[1], "frame {k}: the kept shadows differ by {}", mean_difference(&images[0], &images[1]));
        let held_off = mean_difference(&images[0], &images[2]);
        assert!(held_off < 0.05, "frame {k}: held cascades change the picture by {held_off}");
    }
    // The static layers are cached once when the camera has stood for two frames and again
    // whenever it turned or moved and stood again, never every frame.
    assert!((1..=8).contains(&drew_cache), "the cache was drawn on {drew_cache} frames");
    // The lantern's tile is drawn once (its casters stand still), and again only where the
    // transient cube passed through it (`High` only: hero shadows are its).
    if plain.tier() >= Tier::High {
        assert!((1..14).contains(&drew_heroes), "the hero tile was drawn on {drew_heroes} frames");
    }
    for renderer in [plain, cached, held] {
        assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
    }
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
            let renderer = Box::leak(Box::new(renderer));
            renderer.capture_errors();
            Some(renderer)
        }
        Err(error) => {
            eprintln!("skipped: {error}");
            None
        }
    };
    let Some(plain) = open(Settings { shadow_cache: false, ..base }) else { return };
    let Some(cached) = open(Settings { shadow_cache: true, ..base }) else { return };
    let mut scenes = Vec::new();
    for renderer in [&mut *plain, &mut *cached] {
        let stone = cube_mesh(renderer, Shading::Plain);
        // Two rows of static casters either side of the model's walk, where a held cascade
        // covers (a view depth of 5 to 12 metres), and one standing near the camera.
        let mut pillars: Vec<MeshInstance> =
            (0..14).map(|i| placed((i % 7) as f32 - 3.0, 0.5, -1.0 - (i / 7) as f32 * 2.0)).collect();
        pillars.push(placed(1.5, 0.5, 5.0));
        scenes.push((ball(renderer), renderer.upload_mesh_instances(stone, &pillars)));
    }
    let ground = [Instance::new([0.0, -0.05, -10.0], [30.0, 0.05, 30.0], [0.5, 0.5, 0.45])];
    let lighting = Lighting { shadow_distance: 40.0, ..Lighting::default() };
    for k in 0..9 {
        // Standing, turning a little at frame 3, then standing again.
        let turn = if k >= 3 { 0.03 } else { 0.0 };
        let target = [turn * 20.0, 0.5, -12.0];
        let camera = Camera { eye: [0.0, 3.0, 8.0], target, fov_y: 1.0, near: 0.1, far: 80.0, up: Camera::UP };
        let mut images = Vec::new();
        for (renderer, &(model, pillars)) in [&mut *plain, &mut *cached].into_iter().zip(&scenes) {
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
        assert!(images[0] == images[1], "frame {k}: the kept shadows differ by {}", mean_difference(&images[0], &images[1]));
    }
    for renderer in [plain, cached] {
        assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
    }
}

/// In the wind, what sways moves only in the cascades near the camera: a cascade whose slice
/// begins past [`SWAY_SHADOWS`] draws it as it stands, so the cache keeps it and a camera standing
/// in a windy wood draws its far trees' shadows once, not every frame. Near ones still sway, so
/// they are drawn every frame.
#[test]
fn far_cascades_keep_what_sways_in_the_wind() {
    let settings = Settings { shadow_resolution: 64, image_samples: 1, shadow_stagger: false, ..Settings::default() };
    let renderer = match pollster::block_on(Renderer::headless(64, 64, settings)) {
        Ok(renderer) => Box::leak(Box::new(renderer)),
        Err(error) => return eprintln!("skipped: {error}"),
    };
    renderer.capture_errors();
    let cube = mesh::cube();
    let vertices: Vec<MeshVertex> = cube
        .vertices
        .iter()
        .map(|v| MeshVertex { sway: 1.0, ..MeshVertex::new(v.position, v.normal, [0.4, 0.5, 0.3]) })
        .collect();
    let indices: Vec<u32> = cube.indices.iter().map(|&i| i as u32).collect();
    let plant = renderer.upload_mesh(&vertices, &indices, Shading::Bark);
    let far: Vec<MeshInstance> = (0..20).map(|i| placed((i % 5) as f32 * 3.0 - 6.0, 0.5, -70.0 - (i / 5) as f32 * 3.0)).collect();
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
