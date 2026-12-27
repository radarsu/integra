//! Regressions for a retained scene that stands still, drawn once and composited as it is after
//! (`Renderer::keeps`): it is kept only once it is whole, and what comes into it after finds
//! everything as drawing every frame leaves it.

use super::*;

/// Draws `frame` into the image as a surface is drawn onto, where the last frame's scene may be
/// kept: whether it was, and the picture.
fn shown(renderer: &mut Renderer, frame: &Frame) -> (bool, Vec<u8>) {
    let Output::Image { texture } = &renderer.output else { unreachable!() };
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    renderer.ensure_composites(IMAGE_FORMAT);
    let plan = renderer.prepare(frame, [0.0; 2], false, 1.0, true, false);
    let mut encoder = renderer.device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    renderer.encode_frame(&mut encoder, &plan, &view, IMAGE_FORMAT);
    renderer.queue.submit([encoder.finish()]);
    renderer.meshes.submitted();
    let picture = renderer.read_image().expect("reads back");
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
    (plan.kept, picture)
}

fn open(settings: Settings) -> Option<Renderer> {
    match pollster::block_on(Renderer::headless(96, 72, settings)) {
        Ok(renderer) => {
            renderer.capture_errors();
            Some(renderer)
        }
        Err(error) => {
            eprintln!("skipped: {error}");
            None
        }
    }
}

/// A yard of boxes, all of it retained.
fn yard(renderer: &mut Renderer) -> BoxSetId {
    let mut boxes = vec![Instance::new([0.0, -0.05, 0.0], [12.0, 0.05, 12.0], [0.5, 0.5, 0.45])];
    boxes.extend((0..5).map(|i| Instance::new([i as f32 * 1.4 - 2.8, 0.7, -1.0], [0.2, 0.7, 0.2], [0.7, 0.4, 0.3])));
    renderer.upload_boxes(&boxes)
}

/// What walks into a scene kept for some frames has the scene's shadows round it: the frames that
/// drew nothing did not count as drawing what stands still into the shadow cache.
#[test]
fn what_walks_into_a_scene_kept_finds_its_shadows_whole() {
    let base = on_its_own(Settings { shadow_resolution: 128, clouds: CloudDetail::Off, ..Settings::default() });
    let walked_in = |shadow_cache: bool| {
        let mut renderer = open(Settings { shadow_cache, ..base })?;
        let (yard, model) = ([yard(&mut renderer)], ball(&mut renderer));
        let empty = Frame { box_sets: &yard, ..frame(&[]) };
        let kept: Vec<bool> = (0..4).map(|_| shown(&mut renderer, &empty).0).collect();
        assert_eq!(kept, [false, true, true, true], "drawn once, then kept");
        let mut transform = IDENTITY;
        transform[3] = [0.3, 0.0, 0.6, 1.0];
        let models = [ModelInstance {
            model,
            transform,
            bones: Shared::EMPTY,
            tints: Tints::NONE,
            cloth: Shared::EMPTY,
            flash: ModelInstance::NO_FLASH,
            dissolve: ModelInstance::SOLID,
        }];
        let walked_in = Frame { box_sets: &yard, ..frame(&models) };
        Some((0..3).map(|_| shown(&mut renderer, &walked_in).1).collect::<Vec<_>>())
    };
    let (Some(cached), Some(plain)) = (walked_in(true), walked_in(false)) else { return };
    for (k, (cached, plain)) in cached.iter().zip(&plain).enumerate() {
        assert!(cached == plain, "frame {k}: the shadows kept differ by {}", mean_difference(cached, plain));
    }
}

/// A mesh of it shaded anew where it stands (`Renderer::write_built`) is drawn so in the next frame, and
/// kept again after.
#[test]
fn a_scene_kept_is_drawn_again_when_a_mesh_of_it_is_shaded_anew() {
    let base = on_its_own(Settings { shadow_resolution: 128, clouds: CloudDetail::Off, ..Settings::default() });
    let Some(mut renderer) = open(base) else { return };
    let built = Built {
        pattern: Pattern::Masonry,
        unit: 0.6,
        roughness: 0.7,
        emissive: 0.0,
        weathering: WeatheringId::NONE,
        along_level: true,
        seed: 7,
        ground: -1.5,
    };
    let (vertices, indices) = built_quad(&built);
    let mesh = renderer.upload_built(&vertices, &indices);
    let wall = [MeshBatch::Retained(renderer.upload_mesh_instances(mesh, &[placed(0.0, 0.0, -1.0)]))];
    let scene = Frame { meshes: &wall, ..frame(&[]) };
    let stood: Vec<_> = (0..3).map(|_| shown(&mut renderer, &scene)).collect();
    assert_eq!(stood.iter().map(|(kept, _)| *kept).collect::<Vec<_>>(), [false, true, true], "drawn once, then kept");
    let dark: Vec<BuiltVertex> = vertices.iter().map(|v| BuiltVertex { color: [0.02; 3], ..*v }).collect();
    renderer.write_built(mesh, 0, &dark);
    let after: Vec<_> = (0..2).map(|_| shown(&mut renderer, &scene)).collect();
    assert_eq!(after.iter().map(|(kept, _)| *kept).collect::<Vec<_>>(), [false, true], "drawn anew, then kept");
    assert!(mean_difference(&stood[2].1, &after[0].1) > 1.0, "it is darker");
}

/// Light bouncing out of the picture before is gathered on until it has settled (screen_light.rs);
/// then the scene is kept, as it stood.
#[test]
fn a_scene_is_kept_once_the_light_on_screen_has_settled() {
    let settings = Settings { shadow_resolution: 64, clouds: CloudDetail::Off, ..Settings::default() };
    let Some(mut renderer) = open(settings) else { return };
    if renderer.targets.screen.is_none() {
        return;
    }
    let yard = [yard(&mut renderer)];
    let still = Frame { box_sets: &yard, ..frame(&[]) };
    // (The first frame has no picture before it: the settling starts at the next.)
    let settles = 1 + crate::screen_light::SETTLES as usize;
    let frames: Vec<_> = (0..settles + 2).map(|_| shown(&mut renderer, &still)).collect();
    assert_eq!(frames.iter().position(|(kept, _)| *kept), Some(settles), "drawn until it settles, then kept");
    let step = |k: usize| mean_difference(&frames[k].1, &frames[k - 1].1);
    assert!(step(1) > 0.0, "nothing bounces: the test proves nothing");
    assert!(step(settles - 1) < 0.1, "kept while the light still changes by {}", step(settles - 1));
    assert!(frames[settles].1 == frames[settles - 1].1 && frames[settles + 1].1 == frames[settles].1, "kept as it stood");
}

/// Clouds carried over from a view the camera has turned from (clouds.rs) are drawn on until every
/// pixel was marched for this one; then the scene is kept, showing what marching them all shows.
#[test]
fn a_scene_is_kept_once_its_clouds_are_its_own() {
    // (Held cascades follow the camera some frames later: another scene each.)
    let settings = on_its_own(Settings { shadow_resolution: 64, shadow_stagger: false, ..Settings::default() });
    let Some(mut renderer) = open(settings) else { return };
    if renderer.targets.clouds.is_none() {
        return;
    }
    let yard = [yard(&mut renderer)];
    let looking = |yaw: f32| {
        let mut lighting = Lighting::default();
        lighting.sky.clouds.coverage = 0.6;
        let eye = [0.0, 2.0, 0.0];
        let target = [yaw.sin(), 2.55, -yaw.cos()];
        let camera = Camera { eye, target, fov_y: 1.1, near: 0.1, far: 200.0, up: Camera::UP };
        Frame { camera, box_sets: &yard, lighting, ..frame(&[]) }
    };
    let cycle = crate::clouds::CYCLE as usize;
    shown(&mut renderer, &looking(0.0));
    let turned = looking(0.05);
    let frames: Vec<_> = (0..cycle + 2).map(|_| shown(&mut renderer, &turned)).collect();
    let kept = frames.iter().position(|(kept, _)| *kept);
    assert_eq!(kept, Some(cycle), "drawn for a cycle, then kept");
    // Drawn afresh, every pixel of the clouds marched at once.
    renderer.scene_key = None;
    renderer.targets.clouds.as_mut().unwrap().forget();
    let (_, afresh) = shown(&mut renderer, &turned);
    assert!(frames[0].1 != afresh, "the clouds are not carried over: the test proves nothing");
    let kept = &frames[cycle].1;
    assert!(*kept == afresh, "the clouds kept differ by {}", mean_difference(kept, &afresh));
}
