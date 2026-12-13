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
