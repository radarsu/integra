//! Regressions for insets: transparent round what they draw, and changing nothing else.

use super::*;

/// An inset (`inset.rs`) draws what its frame hands it transparent all round (nothing drawn: no
/// light, no cover; what is drawn: covered, its edges partly), and drawing one between two of the
/// renderer's own frames changes nothing those draw: kept shadows and held cascades, a hero
/// shadow, culling on the GPU and the eye's adaptation go on as without it.
#[test]
fn an_inset_is_transparent_round_what_it_draws_and_changes_nothing_else() {
    let base = Settings { shadow_resolution: 64, image_samples: 1, hero_shadows: 1, ..Settings::default() };
    let open = || match pollster::block_on(Renderer::headless(64, 64, base)) {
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
    let (Some(alone), Some(with)) = (open(), open()) else { return };
    let mut scenes = Vec::new();
    for renderer in [&mut *alone, &mut *with] {
        let stone = cube_mesh(renderer, Shading::Plain);
        let grid: Vec<MeshInstance> =
            (0..16).map(|i| placed((i % 4) as f32 * 0.9 - 1.4, 0.5, (i / 4) as f32 * -0.9)).collect();
        scenes.push((ball(renderer), renderer.upload_mesh_instances(stone, &grid)));
    }
    let mut inset = with.inset_image(48, 80);
    let ground = [Instance::new([0.0, -0.05, 0.0], [12.0, 0.05, 12.0], [0.5, 0.5, 0.45])];
    let lamps = [Lamp {
        shadow: true,
        ..Lamp::bare(PointLight { position: [0.0, 2.5, -1.5], radius: 8.0, color: [1.0, 0.8, 0.5], intensity: 6.0 })
    }];
    let ball_at = |model, x: f32| {
        let mut transform = IDENTITY;
        transform[3] = [x, 0.0, 1.0, 1.0];
        ModelInstance {
            model,
            transform,
            bones: Shared::EMPTY,
            tints: Tints::NONE,
            cloth: Shared::EMPTY,
            flash: ModelInstance::NO_FLASH,
            dissolve: ModelInstance::SOLID,
        }
    };
    let mut figure = Vec::new();
    for k in 0..8 {
        let camera = Camera {
            eye: [k as f32 * 0.05, 2.0, 6.0],
            target: [0.0, 0.5, 0.0],
            fov_y: 1.0,
            near: 0.1,
            far: 60.0,
            up: Camera::UP,
        };
        let mut images = Vec::new();
        for (i, (renderer, &(model, grid))) in [&mut *alone, &mut *with].into_iter().zip(&scenes).enumerate() {
            let models = [ball_at(model, (k / 2) as f32 * 0.3 - 1.0)];
            let batches = [MeshBatch::Retained(grid)];
            let effects = Effects { lamps: &lamps, ..Effects::NONE };
            let world = Frame {
                camera,
                boxes: &ground,
                models: &models,
                meshes: &batches,
                effects,
                time: k as f32 / 30.0,
                ..frame(&[])
            };
            renderer.draw(&world).expect("draws");
            images.push(renderer.read_image().expect("reads back"));
            if i == 1 {
                // The figure alone, up close, in the portrait's light, the eye not adapting.
                let lighting = Lighting {
                    grade: Grade { bloom: 0.0, vignette: 0.0, ..Lighting::portrait().grade },
                    ..Lighting::portrait()
                };
                let figure_frame = Frame {
                    camera: Camera {
                        eye: [0.0, 1.0, 3.2],
                        target: [0.0, 1.0, 1.0],
                        fov_y: 0.7,
                        near: 0.1,
                        far: 20.0,
                        up: Camera::UP,
                    },
                    models: &[ball_at(model, 0.0)],
                    lighting,
                    lens: crate::Lens { exposure: crate::Exposure::OFF, focus: None },
                    time: k as f32 / 30.0,
                    ..frame(&[])
                };
                renderer.render_inset(&mut inset, &figure_frame).expect("the inset draws");
                figure = renderer.read_inset(&mut inset).expect("the inset reads back");
            }
        }
        assert!(
            images[0] == images[1],
            "frame {k}: drawing an inset changed the next frame by {}",
            mean_difference(&images[0], &images[1])
        );
    }
    let (width, height) = with.inset_size(&inset);
    assert_eq!((width, height), (48, 80));
    write_images("INTEGRA_INSET_IMAGES", &[("inset", &figure)], width, height);
    let at = |x: u32, y: u32| &figure[((y * width + x) * 4) as usize..][..4];
    for corner in [at(0, 0), at(width - 1, 0), at(0, height - 1), at(width - 1, height - 1)] {
        assert_eq!(corner, [0, 0, 0, 0], "around what an inset draws is nothing");
    }
    let middle = at(width / 2, height / 2);
    assert_eq!(middle[3], 255, "what it draws covers its pixels");
    assert!(middle[..3].iter().any(|&c| c > 20), "and is lit: {middle:?}");
    // Premultiplied: no channel above the cover, and the ball's edge partly covered.
    assert!(figure.chunks(4).all(|p| p[..3].iter().all(|&c| c <= p[3])), "premultiplied");
    assert!(figure.chunks(4).any(|p| p[3] > 0 && p[3] < 255), "the edge is antialiased");
    with.release_inset(inset);
    for renderer in [alone, with] {
        assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
    }
}
