//! Regressions for the tags image (tags.rs) and the picture's layers (layers.rs): what a tagged
//! model or guide covers is what the scene shows of it, and the layers give the picture back.

use super::*;

/// A renderer drawing the tags image (and the layers, if asked), every other optional feature
/// off; none below `High`, which has no tags.
fn tagging(size: u32, msaa: bool, layers: bool) -> Option<Renderer> {
    let settings = Settings { msaa, tags: true, layers, image_samples: 1, ..all_off(Settings::default()) };
    let renderer = match pollster::block_on(Renderer::headless(size, size, settings)) {
        Ok(renderer) => renderer,
        Err(error) => {
            eprintln!("skipped: {error}");
            return None;
        }
    };
    if renderer.tier() < Tier::High {
        eprintln!("skipped: the tags image is `High`'s");
        return None;
    }
    renderer.capture_errors();
    Some(renderer)
}

fn placed_model(model: ModelId, [x, y, z]: [f32; 3]) -> ModelInstance {
    ModelInstance {
        model,
        transform: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [x, y, z, 1.0]],
        bones: Shared::EMPTY,
        tints: Tints::NONE,
        cloth: Shared::EMPTY,
        flash: ModelInstance::NO_FLASH,
        dissolve: ModelInstance::SOLID,
    }
}

/// What `layer` of `tags` covers of `tag`: its pixels (0 if none).
fn covered(tags: &TagImage, layer: TagLayer, tag: u32) -> Option<Coverage> {
    tags.coverage().into_iter().find(|c| c.layer == layer && c.tag == tag)
}

/// A tagged ball half hidden by an untagged box in front of it covers about half what it covers
/// in the open, all of it on the side the box leaves open; the box shows nowhere; half dissolved,
/// it covers about half too. With and without multisampling (the scene's depth read as samples,
/// or as pixels), the same pixels in the open: the tolerance keeps a model's own.
#[test]
fn a_tagged_model_covers_only_what_stands_in_front_leaves_of_it() {
    let mut open_by_msaa = Vec::new();
    for msaa in [false, true] {
        let Some(mut renderer) = tagging(128, msaa, false) else { return };
        let renderer = &mut renderer;
        let model = ball(renderer);
        let solid = [placed_model(model, [0.0, 0.0, 0.0])];
        let dissolved = [ModelInstance { dissolve: 0.5, ..solid[0].clone() }];
        let tags = Tags { models: &[7], guides: &[] };
        // From x = -3 to 0 between the camera (on x = 0, looking down -z) and the ball: the left
        // half of the picture.
        let wall = [Instance::new([-1.5, 1.0, 2.0], [1.5, 3.0, 0.1], [0.5, 0.5, 0.5])];
        let mut seen = Vec::new();
        for (models, boxes) in [(&solid, &[][..]), (&solid, &wall[..]), (&dissolved, &[][..])] {
            renderer.draw(&Frame { boxes, tags, ..frame(models) }).expect("draws");
            let image = renderer.read_tags().expect("reads the tags back");
            assert_eq!((image.width, image.height), renderer.render_size());
            assert!(image.stands.iter().all(|&t| t == 0 || t == 7), "only the ball is tagged");
            assert!(image.over.iter().all(|&t| t == 0), "no guide");
            seen.push(covered(&image, TagLayer::Stands, 7).expect("the ball shows"));
        }
        let (open, half, thin) = (seen[0], seen[1], seen[2]);
        assert!(open.pixels > 150, "msaa {msaa}: the ball in the open covers {} pixels", open.pixels);
        let share = half.pixels as f32 / open.pixels as f32;
        assert!((0.4..0.6).contains(&share), "msaa {msaa}: half hidden, it covers {share} of what it covers in the open");
        assert!(half.bounds[0] >= 63, "msaa {msaa}: only right of the box's edge: {:?}", half.bounds);
        assert_eq!(half.bounds[2], open.bounds[2], "msaa {msaa}: its open side is all there");
        let share = thin.pixels as f32 / open.pixels as f32;
        assert!((0.4..0.6).contains(&share), "msaa {msaa}: half dissolved, it covers {share} of what it covers solid");
        open_by_msaa.push(open.pixels);
        renderer.finish().unwrap();
        assert!(renderer.take_errors().is_empty());
    }
    let (single, multi) = (open_by_msaa[0] as f32, open_by_msaa[1] as f32);
    assert!((multi - single).abs() <= single * 0.03, "in the open: {single} pixels single-sampled, {multi} multisampled");
}

/// Two tagged balls, one in front of the other: each pixel goes to the one standing nearer,
/// whichever is drawn first.
#[test]
fn overlapping_tagged_models_each_pixel_goes_to_the_nearer() {
    let Some(mut renderer) = tagging(128, true, false) else { return };
    let renderer = &mut renderer;
    let model = ball(renderer);
    let (far, near) = (placed_model(model, [0.0, 0.0, 0.0]), placed_model(model, [0.35, 0.0, 1.5]));
    let read = |renderer: &mut Renderer, models: &[ModelInstance], tags: &[u32]| {
        renderer.draw(&Frame { tags: Tags { models: tags, guides: &[] }, ..frame(models) }).expect("draws");
        renderer.read_tags().expect("reads the tags back").stands
    };
    let alone_far = read(renderer, std::slice::from_ref(&far), &[1]);
    let alone_near = read(renderer, std::slice::from_ref(&near), &[2]);
    let both = [
        read(renderer, &[far.clone(), near.clone()], &[1, 2]),
        read(renderer, &[near.clone(), far.clone()], &[2, 1]),
    ];
    let overlap = alone_far.iter().zip(&alone_near).filter(|(a, b)| **a != 0 && **b != 0).count();
    assert!(overlap > 50, "the balls overlap on {overlap} pixels");
    for (order, stands) in both.iter().enumerate() {
        let (mut shown, mut farther, mut spread, mut lost) = (0, 0, 0, 0);
        for ((&a, &b), &got) in alone_far.iter().zip(&alone_near).zip(stands) {
            let expected = if b != 0 { 2 } else { a };
            shown += usize::from(expected != 0);
            farther += usize::from(b != 0 && got == 1);
            spread += usize::from(b == 0 && got == 2);
            lost += usize::from(expected != 0 && got == 0);
        }
        assert_eq!(farther, 0, "drawn in order {order}: the farther shows where the nearer stands");
        assert_eq!(spread, 0, "drawn in order {order}: the nearer shows where it does not stand");
        // Where the nearer's edge crosses the farther, a pixel whose centre it misses but whose
        // sample it covers goes to neither: the scene's nearest there is the nearer's.
        assert!(lost * 100 <= shown * 3, "drawn in order {order}: {lost} of {shown} pixels lost at an edge");
    }
    renderer.finish().unwrap();
    assert!(renderer.take_errors().is_empty());
}

/// A tagged guide disc on the ground covers pixels in the open and none behind a wall, drawn
/// faint and hatched there or not.
#[test]
fn a_tagged_guide_behind_a_wall_covers_nothing() {
    let Some(mut renderer) = tagging(128, true, false) else { return };
    let renderer = &mut renderer;
    let camera = Camera { eye: [0.0, 1.5, 5.0], target: [0.0, 0.0, -1.0], fov_y: 1.0, near: 0.1, far: 50.0, up: Camera::UP };
    let ground = Instance::new([0.0, -0.1, 0.0], [6.0, 0.1, 6.0], [0.4, 0.4, 0.38]);
    let wall = Instance::new([0.0, 1.5, 1.5], [3.0, 1.5, 0.1], [0.5, 0.45, 0.4]);
    let flat = |_: f32, _: f32| Some(0.0);
    for tint in [Tint::new([1.0, 0.4, 0.1], 1.0, 0.9), Tint::new([0.2, 0.6, 1.0], 1.0, 0.9).seen_through()] {
        let mut mesh = GuideMesh::new(camera.eye);
        mesh.disc([0.0, 0.0, -1.0], 0.8, &flat, Ring::new(0.15, 1.0), &tint);
        let tags = vec![5; mesh.vertices.len()];
        let mut over = Vec::new();
        for boxes in [vec![ground], vec![ground, wall]] {
            let drawn =
                Frame { camera, boxes: &boxes, guides: mesh.guides(), tags: Tags { models: &[], guides: &tags }, ..frame(&[]) };
            renderer.draw(&drawn).expect("draws");
            let image = renderer.read_tags().expect("reads the tags back");
            assert!(image.stands.iter().all(|&t| t == 0), "no model");
            over.push(covered(&image, TagLayer::Over, 5).map_or(0, |c| c.pixels));
        }
        assert!(over[0] > 100, "through {}: in the open the disc covers {} pixels", tint.through, over[0]);
        assert_eq!(over[1], 0, "through {}: behind the wall it covers nothing", tint.through);
    }
    renderer.finish().unwrap();
    assert!(renderer.take_errors().is_empty());
}

/// With the layers on, the UI layer (premultiplied, sRGB-encoded) laid over the world layer in
/// linear light gives the picture drawn, but for rounding; where there is no UI the world is the
/// picture.
#[test]
fn the_ui_layer_over_the_world_layer_is_the_picture() {
    let settings = Settings { layers: true, image_samples: 1, ..all_off(Settings::default()) };
    let mut renderer = match pollster::block_on(Renderer::headless(96, 96, settings)) {
        Ok(renderer) => renderer,
        Err(error) => return eprintln!("skipped: {error}"),
    };
    let renderer = &mut renderer;
    renderer.capture_errors();
    assert!(matches!(renderer.read_tags(), Err(RenderError::Off("tags"))), "no tags image while off");
    let model = ball(renderer);
    let models = [placed_model(model, [0.0, 0.0, 0.0])];
    let atlas = integra_ui::Atlas::new(64);
    let quad = |rect: [f32; 4], color: [f32; 4], radius: f32| integra_ui::Quad {
        rect,
        color,
        color_bottom: color,
        border_color: [0.0; 4],
        uv: [0.0; 4],
        shape: [radius, 0.0, 0.0, 1.0],
        mode: [integra_ui::shape::RECT, 0.0, 1.0, 0.0],
    };
    let quads = [
        quad([8.0, 8.0, 50.0, 40.0], [0.9, 0.2, 0.1, 0.6], 6.0),
        quad([30.0, 20.0, 50.0, 50.0], [0.1, 0.3, 0.9, 0.45], 10.0),
        quad([60.0, 62.0, 24.0, 12.0], [1.0, 1.0, 1.0, 1.0], 0.0),
    ];
    let paint = integra_ui::Paint { quads: &quads, atlas: &atlas, sounds: &[] };
    let boxes = boxes();
    renderer.draw(&Frame { boxes: &boxes, ui: Some(paint), ..frame(&models) }).expect("draws");
    let (picture, world, ui) = (
        renderer.read_image().expect("the picture"),
        renderer.read_world().expect("the world layer"),
        renderer.read_ui().expect("the UI layer"),
    );
    write_images("INTEGRA_TAGS_OUT", &[("picture", &picture), ("world", &world), ("ui", &ui)], 96, 96);
    let at = |image: &[u8], x: usize, y: usize| image[(y * 96 + x) * 4..][..4].to_vec();
    assert_eq!(at(&ui, 2, 90)[3], 0, "transparent where there is no UI");
    assert_eq!(at(&ui, 70, 66)[3], 255, "opaque under the opaque quad");
    assert!((100..200).contains(&at(&ui, 12, 12)[3]), "partly covered under a translucent quad: {:?}", at(&ui, 12, 12));
    let mut most = 0u8;
    let mut bare = 0;
    for ((p, w), u) in picture.chunks(4).zip(world.chunks(4)).zip(ui.chunks(4)) {
        let cover = f32::from(u[3]) / 255.0;
        for c in 0..3 {
            let light = integra_math::color::srgb8_to_linear(u[c])
                + integra_math::color::srgb8_to_linear(w[c]) * (1.0 - cover);
            most = most.max(integra_math::color::linear_to_srgb8(light).abs_diff(p[c]));
        }
        if u[3] == 0 {
            bare += 1;
            assert_eq!(p[..3], w[..3], "no UI: the world is the picture");
        }
    }
    assert!(bare > 96 * 96 / 3, "most of the picture has no UI: {bare} pixels");
    assert!(most <= 3, "the layers composited differ from the picture by up to {most} levels");
    assert!(mean_difference(&picture, &world) > 1.0, "the UI is in the picture and not in the world");
    renderer.finish().unwrap();
    assert!(renderer.take_errors().is_empty());
}

/// Switched on, the tags image and the layers add exactly their own: the tags module and its
/// three pipelines (models, hair cards, guides), the tags target (8 bytes a pixel), the two layers
/// (4 bytes a pixel each), and the tags pass between the scene and its composite; switched off
/// again, the renderer holds what it held, and reading either says which setting is off.
#[test]
fn tags_and_layers_add_only_their_own() {
    let gpu = match pollster::block_on(Gpu::headless(64, 64)) {
        Ok(gpu) => gpu,
        Err(error) => return eprintln!("skipped: {error}"),
    };
    let cheap = all_off(Settings { image_samples: 1, ..Settings::default() });
    let mut renderer = pollster::block_on(Renderer::new_prewarmed(gpu, cheap));
    let renderer = &mut renderer;
    renderer.capture_errors();
    let off = renderer.footprint();
    let passes = |renderer: &mut Renderer| {
        renderer.draw(&frame(&[])).expect("draws");
        renderer.frame_stats().passes.iter().map(|p| p.pass).collect::<Vec<_>>()
    };
    assert!(matches!(renderer.read_tags(), Err(RenderError::Off("tags"))));
    assert!(matches!(renderer.read_world(), Err(RenderError::Off("layers"))));
    assert!(matches!(renderer.read_ui(), Err(RenderError::Off("layers"))));
    passes(renderer);
    assert_eq!(passes(renderer), ["scene", "composite"]);

    pollster::block_on(renderer.set_settings(Settings { tags: true, layers: true, ..cheap }));
    let high = renderer.tier() >= Tier::High;
    let on = renderer.footprint();
    let tags = if high { 64 * 64 * 8 } else { 0 };
    assert_eq!(on.pipelines, off.pipelines + if high { 3 } else { 0 }, "{on:?} vs {off:?}");
    assert_eq!(on.shader_modules, off.shader_modules + usize::from(high), "{on:?} vs {off:?}");
    assert_eq!(on.shader_bytes > off.shader_bytes, high, "{on:?} vs {off:?}");
    assert_eq!(on.bindings, off.bindings, "nothing more bound by the scene");
    assert_eq!(on.targets, off.targets + 2 + usize::from(high), "{on:?} vs {off:?}");
    assert_eq!(on.target_bytes, off.target_bytes + 2 * 64 * 64 * 4 + tags, "{on:?} vs {off:?}");
    assert_eq!(renderer.settings().tags, high, "tags are `High`'s");
    let drawn = passes(renderer);
    assert_eq!(drawn, if high { &["scene", "tags", "composite"][..] } else { &["scene", "composite"][..] });
    assert_eq!(renderer.read_tags().is_ok(), high);
    assert_eq!(renderer.read_world().expect("the world layer").len(), 64 * 64 * 4);
    assert_eq!(renderer.read_ui().expect("the UI layer").len(), 64 * 64 * 4);

    pollster::block_on(renderer.set_settings(cheap));
    assert_eq!(renderer.footprint(), off, "switched off again, the renderer holds what it held");
    assert_eq!(passes(renderer), ["scene", "composite"]);
    assert!(renderer.pipelines.tags.is_none() && renderer.targets.tags.is_none() && renderer.targets.layers.is_none());
    renderer.finish().unwrap();
    assert!(renderer.take_errors().is_empty());
}
