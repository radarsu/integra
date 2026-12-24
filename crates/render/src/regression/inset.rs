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
            renderer.capture_errors();
            Some(renderer)
        }
        Err(error) => {
            eprintln!("skipped: {error}");
            None
        }
    };
    let scene = |renderer: &mut Renderer| {
        let stone = cube_mesh(renderer, Shading::Plain);
        let grid: Vec<MeshInstance> =
            (0..16).map(|i| placed((i % 4) as f32 * 0.9 - 1.4, 0.5, (i / 4) as f32 * -0.9)).collect();
        (ball(renderer), renderer.upload_mesh_instances(stone, &grid))
    };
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
    // Frame `k` of the world, drawn by `renderer` and read back.
    let draw = |renderer: &mut Renderer, k: usize, model, grid| {
        let camera = Camera {
            eye: [k as f32 * 0.05, 2.0, 6.0],
            target: [0.0, 0.5, 0.0],
            fov_y: 1.0,
            near: 0.1,
            far: 60.0,
            up: Camera::UP,
        };
        let models = [ball_at(model, (k / 2) as f32 * 0.3 - 1.0)];
        let batches = [MeshBatch::Retained(grid)];
        let effects = Effects { lamps: &lamps, ..Effects::NONE };
        let world =
            Frame { camera, boxes: &ground, models: &models, meshes: &batches, effects, time: k as f32 / 30.0, ..frame(&[]) };
        renderer.draw(&world).expect("draws");
        renderer.read_image().expect("reads back")
    };
    // The renderer alone, then one drawing an inset after each frame, one renderer at a time (each
    // holds its own pipelines); their frames are compared after.
    let Some(mut alone) = open() else { return };
    let (model, grid) = scene(&mut alone);
    let by_alone: Vec<Vec<u8>> = (0..8).map(|k| draw(&mut alone, k, model, grid)).collect();
    assert!(alone.take_errors().is_empty(), "{:?}", alone.take_errors());
    drop(alone);
    let Some(mut with) = open() else { return };
    let (model, grid) = scene(&mut with);
    let mut inset = with.inset_image(48, 80);
    let mut figure = Vec::new();
    let mut by_with = Vec::new();
    for k in 0..8 {
        by_with.push(draw(&mut with, k, model, grid));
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
        with.render_inset(&mut inset, &figure_frame).expect("the inset draws");
        figure = with.read_inset(&mut inset).expect("the inset reads back");
    }
    for (k, (a, b)) in by_alone.iter().zip(&by_with).enumerate() {
        assert!(a == b, "frame {k}: drawing an inset changed the next frame by {}", mean_difference(a, b));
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
    assert!(with.take_errors().is_empty(), "{:?}", with.take_errors());
}

/// An inset is lit by what its frame asks: a panorama the renderer's own picture is under
/// ([`Renderer::set_sky_panorama`]), put up, changed or taken down between two of the inset's
/// frames, changes nothing it draws, and the inset nothing of the panorama's picture.
#[test]
fn an_inset_is_not_lit_by_the_panorama_of_the_renderers_picture() {
    let Some(mut renderer) = renderer(32) else { return };
    if renderer.tier() < Tier::High {
        return;
    }
    renderer.capture_errors();
    let red = (16 << 27) | 256;
    let blue = (16 << 27) | (256 << 18);
    let subject = boxes();
    let scene = Frame { boxes: &subject, lighting: Lighting::studio(), ..frame(&[]) };
    let mut inset = renderer.inset_image(32, 32);
    let drawn = |renderer: &mut Renderer, inset: &mut Inset| {
        renderer.render_inset(inset, &scene).expect("the inset draws");
        renderer.read_inset(inset).expect("the inset reads back")
    };
    let alone = drawn(&mut renderer, &mut inset);
    renderer.set_sky_panorama(1, 1, &[red]).expect("a panorama");
    let under_red = drawn(&mut renderer, &mut inset);
    write_images("INTEGRA_INSET_IMAGES", &[("alone", &alone), ("under_red", &under_red)], 32, 32);
    assert!(under_red == alone, "lit by the panorama: {}", mean_difference(&under_red, &alone));
    // One made under it, too; and the renderer's own picture keeps its panorama.
    let world = renderer.render_image(&scene).expect("draws");
    let mut later = renderer.inset_image(32, 32);
    assert!(drawn(&mut renderer, &mut later) == alone, "made under a panorama, lit by it");
    assert!(renderer.render_image(&scene).expect("draws") == world, "the panorama is the renderer's still");
    renderer.set_sky_panorama(1, 1, &[blue]).expect("another");
    assert!(drawn(&mut renderer, &mut inset) == alone, "lit by the panorama put in its place");
    renderer.clear_sky_panorama();
    assert!(drawn(&mut renderer, &mut inset) == alone && drawn(&mut renderer, &mut later) == alone);
    renderer.release_inset(inset);
    renderer.release_inset(later);
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
}
