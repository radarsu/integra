//! Regressions for skinning: models skinned in a compute pass draw what vertex skinning draws.

use super::*;

/// A model of two bones: a ball on the hips and a smaller one on the chest, blended between.
fn two_bones(renderer: &mut Renderer) -> ModelId {
    let recipe = r##"{ "name": "pair", "resolution": 0.04,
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

/// Compute skinning (`High`): skinned once a frame and read back by every pass (the shadow maps,
/// the prepass, the scene, the outline), a posed model draws the picture the vertex-shader path
/// draws, in real-time frames and in stills.
#[test]
fn compute_skinning_draws_what_vertex_skinning_draws() {
    let base = Settings { shadow_resolution: 128, image_samples: 2, ..Settings::default() };
    let open = |settings: Settings| match pollster::block_on(Renderer::headless(96, 96, settings)) {
        Ok(renderer) => {
            renderer.capture_errors();
            Some(renderer)
        }
        Err(error) => {
            eprintln!("skipped: {error}");
            None
        }
    };
    let ground = [Instance::new([0.0, -0.05, 0.0], [6.0, 0.05, 6.0], [0.5, 0.5, 0.45])];
    let camera = Camera { eye: [0.4, 1.2, 2.6], target: [0.0, 1.0, 0.0], fov_y: 0.9, near: 0.1, far: 30.0, up: Camera::UP };
    // Each frame and still the model is drawn in by `renderer`.
    let draw = |renderer: &mut Renderer| {
        let model = two_bones(renderer);
        (0..3)
            .map(|k| {
                // The chest bent over a little more each frame, turning about the hips' joint.
                let angle = 0.25 * (k + 1) as f32;
                let (s, c) = angle.sin_cos();
                let pivot = [0.0, 1.05, 0.0];
                let rotate = |p: [f32; 3]| [c * p[0] - s * p[1], s * p[0] + c * p[1], p[2]];
                let moved = rotate(pivot);
                let (half_s, half_c) = (angle * 0.5).sin_cos();
                let chest = integra_model::Rigid::new(
                    integra_model::Quat { x: 0.0, y: 0.0, z: half_s, w: half_c },
                    integra_model::V3::new(pivot[0] - moved[0], pivot[1] - moved[1], 0.0),
                );
                let mut transform = IDENTITY;
                transform[3] = [0.1 * k as f32, 0.0, 0.0, 1.0];
                let instance =
                    ModelInstance { model, transform, bones: Shared::from(vec![integra_model::Rigid::IDENTITY, chest]), tints: Tints::NONE, cloth: Shared::EMPTY, flash: ModelInstance::NO_FLASH, dissolve: ModelInstance::SOLID };
                let instances = [instance];
                let frame = Frame { camera, boxes: &ground, models: &instances, outlines: true, ..frame(&[]) };
                renderer.draw(&frame).expect("draws");
                let drawn = renderer.read_image().expect("reads back");
                let still = renderer.render_image(&frame).expect("draws a still");
                (drawn, still)
            })
            .collect::<Vec<_>>()
    };
    // One renderer at a time, vertex skinning then compute skinning: each holds its own pipelines.
    let Some(mut vertex) = open(Settings { compute_skinning: false, ..base }) else { return };
    if vertex.tier() < Tier::High {
        return;
    }
    assert!(vertex.skin.is_none(), "nothing held for compute skinning while it is off");
    let by_vertex = draw(&mut vertex);
    assert!(vertex.take_errors().is_empty(), "{:?}", vertex.take_errors());
    drop(vertex);
    let Some(mut compute) = open(base) else { return };
    assert!(compute.settings().compute_skinning && compute.skin.is_some() && compute.pipelines.want.skin);
    let by_compute = draw(&mut compute);
    assert!(compute.frame_stats().passes.iter().any(|p| p.pass == "skinning") || !compute.gpu_timed());
    assert!(compute.take_errors().is_empty(), "{:?}", compute.take_errors());
    let mut previous: Option<&Vec<u8>> = None;
    for (k, (a, b)) in by_vertex.iter().zip(&by_compute).enumerate() {
        for (what, x, y) in [("frame", &a.0, &b.0), ("still", &a.1, &b.1)] {
            let most = x.iter().zip(y.iter()).map(|(p, q)| p.abs_diff(*q)).max().unwrap();
            let mean = mean_difference(x, y);
            assert!(most <= 2 && mean < 0.02, "{what} {k}: compute skinning differs by up to {most} (mean {mean})");
        }
        // The model is there, and posed anew each frame.
        if let Some(previous) = previous {
            assert!(mean_difference(previous, &b.0) > 0.2, "frame {k}: the posed model does not move");
        }
        previous = Some(&b.0);
    }
}

/// A crowd of more skinned vertices than one storage binding may hold (128 MiB is all WebGPU promises,
/// 2.8 million of them) is spread over several buffers, and drawn as vertex skinning draws it. Under
/// temporal anti-aliasing its motion is read from the buffers of both frames: the picture is the one
/// a device that takes them all in one buffer draws.
#[test]
fn a_crowd_past_what_a_binding_holds_is_drawn_from_several_buffers() {
    const LIMIT: u64 = 1 << 20;
    let settings = Settings { shadow_resolution: 128, ..Settings::default() };
    let ground = [Instance::new([0.0, -0.05, 0.0], [8.0, 0.05, 8.0], [0.5, 0.5, 0.45])];
    let camera =
        Camera { eye: [0.0, 2.6, 5.6], target: [0.0, 0.8, 0.0], fov_y: 0.9, near: 0.1, far: 30.0, up: Camera::UP };
    // The crowd's pictures as it walks, the buffers its vertices were in and the most one held.
    let draw = |settings: Settings| {
        let mut renderer = match pollster::block_on(Renderer::headless(128, 96, settings)) {
            Ok(renderer) => renderer,
            Err(error) => {
                eprintln!("skipped: {error}");
                return None;
            }
        };
        if renderer.tier() < Tier::High {
            return None;
        }
        renderer.capture_errors();
        let model = two_bones(&mut renderer);
        let vertices = renderer.models[model.0].as_ref().unwrap().vertices.size() / size_of::<ModelVertex>() as u64;
        // Enough of them for three buffers under the limit.
        let crowd = (LIMIT * 5 / 2).div_ceil(vertices * crate::skinning::SKINNED_BYTES) as usize;
        let bones = Shared::from(vec![integra_model::Rigid::IDENTITY; 2]);
        let pictures: Vec<_> = (0..4)
            .map(|k| {
                let models: Vec<_> = (0..crowd)
                    .map(|i| {
                        let mut transform = IDENTITY;
                        let (row, column) = (i / 6, i % 6);
                        transform[3] = [column as f32 - 2.5 + 0.04 * k as f32, 0.0, 1.0 - row as f32, 1.0];
                        ModelInstance {
                            model,
                            transform,
                            bones: bones.clone(),
                            tints: Tints::NONE,
                            cloth: Shared::EMPTY,
                            flash: ModelInstance::NO_FLASH,
                            dissolve: ModelInstance::SOLID,
                        }
                    })
                    .collect();
                let frame = Frame { camera, boxes: &ground, models: &models, outlines: true, ..frame(&[]) };
                renderer.draw(&frame).expect("draws");
                renderer.read_image().expect("reads back")
            })
            .collect();
        let errors = renderer.take_errors();
        assert!(errors.is_empty(), "{errors:?}");
        Some((pictures, renderer.skin.as_ref().map(|skin| skin.held())))
    };
    let tight = |settings: Settings| {
        let _held = gpu::tight::Storage::of(LIMIT);
        draw(settings)
    };
    let same = |what: &str, a: &[Vec<u8>], b: &[Vec<u8>]| {
        for (k, (a, b)) in a.iter().zip(b).enumerate() {
            let most = a.iter().zip(b).map(|(p, q)| p.abs_diff(*q)).max().unwrap();
            let mean = mean_difference(a, b);
            assert!(most <= 2 && mean < 0.02, "{what}, frame {k}: differs by up to {most} (mean {mean})");
        }
        assert!(mean_difference(&a[0], &a[3]) > 0.2, "{what}: the crowd does not walk");
    };
    let Some((by_vertex, _)) = draw(Settings { compute_skinning: false, ..settings }) else { return };
    let Some((spread, held)) = tight(settings) else { return };
    let (buffers, most) = held.expect("skinned in the compute pass");
    assert!(
        buffers == 3 && most * crate::skinning::SKINNED_BYTES <= LIMIT,
        "{buffers} buffers of up to {most} vertices"
    );
    same("a frame", &by_vertex, &spread);
    let temporal = Settings { temporal: true, ..settings };
    let (Some((whole, one)), Some((spread, several))) = (draw(temporal), tight(temporal)) else { return };
    assert_eq!([one, several].map(|held| held.unwrap().0), [2, 6], "the frame's and the one before's");
    same("under temporal anti-aliasing", &whole, &spread);
}

/// A model scaled flat (a prop fitted to bounds without depth) is lit as one almost flat: its
/// normals come of what is left of its axes, not of nothing.
#[test]
fn a_model_scaled_flat_is_lit_as_one_almost_flat() {
    let Some(mut renderer) = renderer(96) else { return };
    let renderer = &mut renderer;
    renderer.capture_errors();
    let model = two_bones(renderer);
    let mut draw = |depth: f32| {
        let mut transform = IDENTITY;
        transform[2][2] = depth;
        let models = [ModelInstance {
            model,
            transform,
            bones: Shared::EMPTY,
            tints: Tints::NONE,
            cloth: Shared::EMPTY,
            flash: ModelInstance::NO_FLASH,
            dissolve: ModelInstance::SOLID,
        }];
        renderer.render_image(&frame(&models)).expect("draws")
    };
    let (none, thin, flat) = (draw(0.0), draw(1e-3), draw(1.0));
    assert!(mean_difference(&thin, &flat) > 0.5, "the model shows");
    let apart = mean_difference(&none, &thin);
    assert!(apart < 0.2, "{apart} between a model without depth and one with next to none");
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
}
