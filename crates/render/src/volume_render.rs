//! Headless checks that the VFX's volumes are drawn (`volume.rs`: `High` only), and a gallery of
//! them to look at.
//!
//! `INTEGRA_VFX_IMAGES=DIR` keeps the checks' pictures (as `vfx_render.rs`). The gallery is not
//! part of a test run (`cargo test -p integra-render volume_gallery -- --ignored`): it writes its
//! pictures to `INTEGRA_VOLUME_GALLERY` (or `.intentic/records/artifacts/vfx-volumes` in the
//! workspace), each shot over a night and a midday backdrop at the lean and the full setting, and
//! a sheet of each set.

use super::*;
use crate::vfx_render::{differing, frame, keep, library_layers, pixel, renderer};

fn placed(position: [f32; 3], size: [f32; 3]) -> [[f32; 4]; 4] {
    [[size[0], 0.0, 0.0, 0.0], [0.0, size[1], 0.0, 0.0], [0.0, 0.0, size[2], 0.0], [position[0], position[1], position[2], 1.0]]
}

/// A column whose foot (its wide end) lies `length` metres from `apex` along `way`, `radius` wide
/// there: a breath from a mouth.
fn breath(apex: [f32; 3], way: [f32; 3], length: f32, radius: f32) -> [[f32; 4]; 4] {
    use integra_math::vec::{cross, normalize_or_zero, scale};
    let along = normalize_or_zero(way);
    let side = normalize_or_zero(cross(along, if along[1].abs() > 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] }));
    let other = cross(side, along);
    // Its own y runs from its foot back to its apex.
    let y = scale(along, -0.5 * length);
    let (x, z) = (scale(side, radius), scale(other, radius));
    let c = [apex[0] + along[0] * 0.5 * length, apex[1] + along[1] * 0.5 * length, apex[2] + along[2] * 0.5 * length];
    [[x[0], x[1], x[2], 0.0], [y[0], y[1], y[2], 0.0], [z[0], z[1], z[2], 0.0], [c[0], c[1], c[2], 1.0]]
}

/// A ball of `radius` at `position`, its y (what it swirls about) tipped `degrees` towards +z.
fn tipped(position: [f32; 3], radius: f32, degrees: f32) -> [[f32; 4]; 4] {
    let (s, c) = degrees.to_radians().sin_cos();
    [[radius, 0.0, 0.0, 0.0], [0.0, c * radius, s * radius, 0.0], [0.0, -s * radius, c * radius, 0.0], [position[0], position[1], position[2], 1.0]]
}

/// Ramp 0 fire, ramp 1 chakra (the game's, `data/vfx/ramps.json`), with no layer or book.
fn ramps() -> Vec<[[f32; 4]; VFX_RAMP_WIDTH]> {
    vec![
        vfx_ramp(&[
            (0.0, [0.0; 3]),
            (0.12, [0.29, 0.013, 0.0]),
            (0.3, [1.15, 0.15, 0.014]),
            (0.5, [2.09, 0.75, 0.084]),
            (0.6, [2.62, 1.25, 0.16]),
            (0.72, [3.43, 2.1, 0.4]),
            (0.85, [4.5, 3.3, 1.25]),
            (1.0, [6.0, 5.2, 3.4]),
        ]),
        vfx_ramp(&[(0.0, [0.0; 3]), (0.3, [0.02, 0.12, 0.6]), (0.6, [0.2, 0.9, 3.0]), (0.85, [1.5, 4.0, 7.0]), (1.0, [6.0, 9.0, 12.0])]),
    ]
}

fn upload_ramps(renderer: &mut Renderer) {
    let ramps = ramps();
    renderer.upload_vfx(&VfxLibrary { size: 1, layers: VfxLayers::Rgba8(&[]), books: &[], ramps: &ramps });
}

// ---- the gallery --------------------------------------------------------------------------------

const WIDE: u32 = 640;
const HIGH: u32 = 360;

/// A burst at `age` (0 its flash .. 1 its last smoke), as an effect's file would run it: growing,
/// cooling, its soot thickening then thinning, rising a little.
fn burst(age: f32, seed: f32) -> VfxVolume {
    let mix = |a: f32, b: f32, t: f32| a + (b - a) * t.clamp(0.0, 1.0);
    let radius = mix(0.95, 2.3, age.powf(0.6));
    let heat = mix(1.0, 0.0, age.powf(0.7) * 1.12);
    let emissive = mix(3.0, 1.3, age * 3.0);
    let density = if age < 0.5 { mix(5.0, 11.0, age * 4.0) } else { mix(11.0, 3.0, age * 2.0 - 1.0) };
    let soot = mix(0.06, 0.2, age);
    VfxVolume::new(VfxVolumeShape::Ball, placed([0.0, 0.9 + radius * 0.75 + age * 0.6, 0.0], [radius; 3]), density)
        .with_albedo([soot * 1.05, soot, soot * 0.95])
        .with_fire(0, emissive, heat)
        .with_noise(2.1, 1.0, mix(0.0, 0.3, (age - 0.45) * 1.8), 0.5)
        .with_flow([0.0, 0.12, 0.0], 0.0)
        .with_shape(0.12, 0.0, 1.0)
        .with_time(seed + age * 0.8)
}

struct Shot {
    name: &'static str,
    camera: Camera,
    volumes: Vec<VfxVolume>,
    /// The way to the sun at midday.
    sun: [f32; 3],
}

fn shots() -> Vec<Shot> {
    let look = |eye: [f32; 3], target: [f32; 3]| Camera { eye, target, fov_y: 0.7, near: 0.1, far: 400.0, up: Camera::UP };
    let front = look([0.0, 1.9, 9.5], [0.0, 2.1, 0.0]);
    let sun = [0.55, 0.62, 0.45];
    let mut shots: Vec<Shot> = [("a1-burst-flash", 0.04), ("a2-burst-billows", 0.3), ("a3-burst-soot", 0.58), ("a4-burst-smoke", 0.9)]
        .into_iter()
        .map(|(name, age)| Shot { name, camera: front, volumes: vec![burst(age, 3.0)], sun })
        .collect();
    // A breath of fire from a mouth at head height, five metres long.
    let mouth = [-2.6, 1.6, 0.0];
    let fire = |way: [f32; 3]| {
        VfxVolume::new(VfxVolumeShape::Column, breath(mouth, way, 5.8, 1.45), 7.0)
            .with_albedo([0.1, 0.085, 0.075])
            .with_fire(0, 1.7, 0.8)
            .with_noise(1.9, 0.8, 0.0, 0.8)
            .with_flow([0.0, -1.4, 0.0], 0.0)
            .with_shape(0.12, 0.0, 0.1)
            .with_form(1.0, 0.85, 0.55, 0.5)
            .with_time(1.0)
    };
    shots.push(Shot { name: "b1-breath-side", camera: look([0.2, 1.8, 8.5], [0.2, 1.7, 0.0]), volumes: vec![fire([1.0, 0.04, 0.0])], sun });
    // From thirty degrees off its axis, looking back along it towards the mouth.
    let (c, s) = (30f32.to_radians().cos(), 30f32.to_radians().sin());
    shots.push(Shot {
        name: "b2-breath-thirty",
        camera: look([mouth[0] + 10.5 * c, 2.0, 10.5 * s], [mouth[0] + 2.2, 1.6, 0.0]),
        volumes: vec![fire([1.0, 0.04, 0.0])],
        sun,
    });
    shots.push(Shot {
        name: "c-smoke-sunlit",
        camera: front,
        volumes: vec![
            VfxVolume::new(VfxVolumeShape::Ball, placed([0.0, 2.3, 0.0], [2.0; 3]), 6.0)
                .with_albedo([0.62, 0.61, 0.6])
                .with_noise(2.3, 1.0, 0.04, 0.45)
                .with_shape(0.12, 0.0, 1.0)
                .with_time(7.0),
        ],
        // The sun from the right, a little towards the eye.
        sun: [0.82, 0.5, 0.28],
    });
    shots.push(Shot {
        name: "d-chakra-orb",
        camera: look([0.0, 1.6, 4.6], [0.0, 1.45, 0.0]),
        volumes: vec![
            VfxVolume::new(VfxVolumeShape::Ball, tipped([0.0, 1.45, 0.0], 0.75, 55.0), 5.0)
                .with_albedo([0.0; 3])
                .with_fire(1, 1.3, 0.68)
                .with_noise(1.7, 0.0, 0.0, 0.3)
                .with_flow([0.0, 0.0, 0.0], 2.2)
                .with_shape(0.06, 0.7, 1.0)
                .with_form(0.0, 0.0, 0.7, 0.26)
                .with_time(2.0),
        ],
        sun,
    });
    shots.push(Shot {
        name: "e-dust-ring",
        camera: look([0.0, 3.4, 10.5], [0.0, 0.5, 0.0]),
        volumes: vec![
            VfxVolume::new(VfxVolumeShape::Ring, placed([0.0, 0.5, 0.0], [3.8, 2.6, 3.8]), 2.4)
                .with_albedo([0.58, 0.49, 0.38])
                .with_noise(4.0, 0.85, 0.03, 0.6)
                .with_flow([0.0, 0.05, 0.0], 0.1)
                .with_shape(0.4, 0.0, 0.24)
                .with_time(4.0),
        ],
        sun,
    });
    shots
}

/// The stage: dusty paving, a post a person's height and two crates, to judge sizes by.
fn stage() -> Vec<Instance> {
    vec![
        Instance::new([0.0, -0.1, 0.0], [60.0, 0.1, 60.0], [0.34, 0.31, 0.27]).with_pattern(Pattern::Paving, 0.7),
        Instance::new([3.4, 0.9, -0.6], [0.11, 0.9, 0.11], [0.3, 0.24, 0.18]).with_pattern(Pattern::Plain, 1.0),
        Instance::new([3.9, 0.3, 0.5], [0.3, 0.3, 0.3], [0.36, 0.28, 0.2]).with_pattern(Pattern::Plain, 1.0),
        Instance::new([-3.7, 0.25, 0.9], [0.25, 0.25, 0.25], [0.33, 0.27, 0.2]).with_pattern(Pattern::Plain, 1.0),
    ]
}

fn night() -> Lighting {
    Lighting::outdoors(&Outdoors::fair(Daytime {
        sun: Bearing { elevation: -18.0, azimuth: 40.0 },
        moon: Bearing { elevation: 38.0, azimuth: 200.0 },
        moon_light: 1.0,
    }))
}

fn save(path: &std::path::Path, image: &[u8], width: u32, height: u32) {
    let file = std::fs::File::create(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut png = png::Encoder::new(file, width, height);
    png.set_color(png::ColorType::Rgba);
    png.set_depth(png::BitDepth::Eight);
    png.write_header().and_then(|mut w| w.write_image_data(image)).expect("png written");
}

/// The gallery (see the module's documentation). `INTEGRA_VOLUME_SHOTS=a,c` draws only the shots
/// whose names start so; `INTEGRA_VOLUME_DETAIL=full` only that setting.
#[test]
#[ignore = "a gallery to look at: slow in software"]
fn volume_gallery() {
    let directory = std::env::var("INTEGRA_VOLUME_GALLERY")
        .unwrap_or_else(|_| concat!(env!("CARGO_MANIFEST_DIR"), "/../../../.intentic/records/artifacts/vfx-volumes").to_string());
    let directory = std::path::PathBuf::from(directory);
    std::fs::create_dir_all(&directory).expect("gallery directory");
    let only: Option<Vec<String>> = std::env::var("INTEGRA_VOLUME_SHOTS").ok().map(|s| s.split(',').map(str::to_string).collect());
    let detail = std::env::var("INTEGRA_VOLUME_DETAIL").ok();
    let shots: Vec<Shot> =
        shots().into_iter().filter(|s| only.as_ref().is_none_or(|o| o.iter().any(|p| s.name.starts_with(p.as_str())))).collect();
    let stage = stage();
    for (label, setting) in [("high", VolumeDetail::Lean), ("max", VolumeDetail::Full)] {
        if detail.as_deref().is_some_and(|d| d != label) {
            continue;
        }
        // As the game's presets draw them: multisampled, at the scene's resolution, one frame.
        let settings = Settings { vfx_volumes: setting, image_samples: 1, auto_exposure: false, ..Settings::default() };
        let Ok(mut renderer) = pollster::block_on(Renderer::headless(WIDE, HIGH, settings)) else { return };
        renderer.capture_errors();
        if renderer.tier() < Tier::High {
            eprintln!("volumes are drawn at High only");
            return;
        }
        upload_ramps(&mut renderer);
        for (backdrop, by_night) in [("night", true), ("midday", false)] {
            let cols = 3;
            let rows = (shots.len() as u32).div_ceil(cols);
            let mut sheet = vec![0u8; (WIDE * cols * HIGH * rows * 4) as usize];
            for (k, shot) in shots.iter().enumerate() {
                let lighting = if by_night { night() } else { Lighting::daylight(shot.sun) };
                if k == 0 {
                    eprintln!("{backdrop}: exposure {:+.2} stops, saturation {:.2}", lighting.grade.exposure, lighting.grade.saturation);
                }
                let draw = |renderer: &mut Renderer, vfx: Vfx| {
                    let scene = Frame { time: 3.0, lens: Lens::PLAY, ..frame(shot.camera, lighting, &stage, vfx) };
                    let start = std::time::Instant::now();
                    let image = renderer.render_image(&scene).expect("rendered");
                    (image, start.elapsed().as_secs_f64() * 1e3)
                };
                let (image, with) = draw(&mut renderer, Vfx { volumes: &shot.volumes, ..Vfx::NONE });
                let (_, without) = draw(&mut renderer, Vfx::NONE);
                let covered: f32 = shot.volumes.iter().map(|v| v.screens(&shot.camera, WIDE as f32 / HIGH as f32)).sum();
                eprintln!(
                    "{label} {backdrop} {}: {with:.0} ms a frame in software, {without:.0} ms without it; its box covers {covered:.2} of the picture",
                    shot.name
                );
                save(&directory.join(format!("{}-{backdrop}-{label}.png", shot.name)), &image, WIDE, HIGH);
                let (ox, oy) = ((k as u32 % cols) * WIDE, (k as u32 / cols) * HIGH);
                for y in 0..HIGH {
                    let from = (y * WIDE * 4) as usize;
                    let to = (((oy + y) * WIDE * cols + ox) * 4) as usize;
                    sheet[to..to + (WIDE * 4) as usize].copy_from_slice(&image[from..from + (WIDE * 4) as usize]);
                }
            }
            let part = if only.is_some() { "-part" } else { "" };
            save(&directory.join(format!("sheet{part}-{backdrop}-{label}.png")), &sheet, WIDE * cols, HIGH * rows);
        }
        let errors = renderer.take_errors();
        assert!(errors.is_empty(), "{errors:?}");
    }
}

// ---- the checks ---------------------------------------------------------------------------------

const SIZE: u32 = 96;

fn luma(p: [f32; 3]) -> f32 {
    0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2]
}

/// The mean colour of `image` (`size` a side) within the share `[x0, y0, x1, y1]` of the picture.
fn mean(image: &[u8], size: u32, [x0, y0, x1, y1]: [f32; 4]) -> [f32; 3] {
    let s = size as f32;
    let (mut sum, mut n) = ([0.0f32; 3], 0.0f32);
    for y in (y0 * s) as u32..((y1 * s) as u32).min(size) {
        for x in (x0 * s) as u32..((x1 * s) as u32).min(size) {
            let p = pixel(image, size, x, y);
            sum = [sum[0] + p[0], sum[1] + p[1], sum[2] + p[2]];
            n += 1.0;
        }
    }
    sum.map(|c| c / n.max(1.0))
}

/// How far `a` and `b` are apart at `point` as `camera` sees it: the largest difference of a
/// channel at its pixel.
fn change_at(a: &[u8], b: &[u8], size: u32, camera: &Camera, point: [f32; 3]) -> f32 {
    let ([u, v], _) = camera.project(point, 1.0).expect("in view");
    let (x, y) = (((u * size as f32) as u32).min(size - 1), ((v * size as f32) as u32).min(size - 1));
    let (p, q) = (pixel(a, size, x, y), pixel(b, size, x, y));
    (0..3).map(|c| (p[c] - q[c]).abs()).fold(0.0, f32::max)
}

fn front_camera() -> Camera {
    Camera { eye: [0.0, 1.0, 3.0], target: [0.0, 1.0, 0.0], fov_y: 0.8, near: 0.1, far: 50.0, up: Camera::UP }
}

fn back_wall() -> [Instance; 1] {
    [Instance::new([0.0, 1.0, -2.0], [6.0, 6.0, 0.05], [0.3, 0.3, 0.3]).with_pattern(Pattern::Plain, 1.0)]
}

fn smoke(position: [f32; 3], radius: f32, density: f32) -> VfxVolume {
    VfxVolume::new(VfxVolumeShape::Ball, placed(position, [radius; 3]), density).with_albedo([0.6; 3]).with_shape(0.15, 0.0, 1.0)
}

/// A renderer of volumes, or none where they are not drawn (`Fallback`, or no adapter).
fn marching(size: u32, tweak: impl FnOnce(&mut Settings)) -> Option<Renderer> {
    let mut renderer = renderer(size, tweak)?;
    if renderer.tier() < Tier::High {
        return None;
    }
    upload_ramps(&mut renderer);
    Some(renderer)
}

/// A ball of smoke before a wall changes the picture where it stands and nowhere else; with the
/// setting off (and at `Fallback`) it is left out, and nothing is held for it.
#[test]
fn a_volume_draws_where_it_stands_and_not_at_all_with_the_setting_off() {
    let Some(mut renderer) = renderer(SIZE, |_| {}) else { return };
    upload_ramps(&mut renderer);
    let wall = back_wall();
    let volumes = [smoke([0.0, 1.0, 0.0], 0.6, 6.0)];
    // (The sun from behind the eye: its shadow on the wall lies behind it, in the middle too.)
    let lighting = Lighting::daylight([0.0, 0.45, 0.9]);
    let draw = |renderer: &mut Renderer, vfx: Vfx| renderer.render_image(&frame(front_camera(), lighting, &wall, vfx)).expect("rendered");
    let plain = draw(&mut renderer, Vfx::NONE);
    let with = draw(&mut renderer, Vfx { volumes: &volumes, ..Vfx::NONE });
    keep(&renderer, "volume-smoke", &with, SIZE);
    if renderer.tier() < Tier::High {
        assert_eq!(differing(&plain, &with, SIZE, [0.0, 0.0, 1.0, 1.0], 0), 0, "no volume at Fallback");
        assert!(renderer.pipelines.vfx_volume.is_none() && !renderer.volumes.made(), "nothing held at Fallback");
        return;
    }
    let drawn = differing(&plain, &with, SIZE, [0.35, 0.35, 0.65, 0.65], 20);
    assert!(drawn > 500, "the smoke stands in the middle: {drawn} pixels changed");
    for corner in [[0.0, 0.0, 0.1, 0.1], [0.9, 0.0, 1.0, 0.1], [0.0, 0.9, 0.1, 1.0], [0.9, 0.9, 1.0, 1.0]] {
        assert_eq!(differing(&plain, &with, SIZE, corner, 2), 0, "nothing at {corner:?}");
    }
    // The same picture frame after frame: nothing is carried over, and its dither does not move.
    let again = draw(&mut renderer, Vfx { volumes: &volumes, ..Vfx::NONE });
    assert_eq!(differing(&with, &again, SIZE, [0.0, 0.0, 1.0, 1.0], 0), 0, "a still picture is still");
    assert!(renderer.volumes.made() && renderer.targets.volume_depth.is_some());
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
    // Off: left out, and nothing held.
    let mut settings = renderer.settings();
    settings.vfx_volumes = VolumeDetail::Off;
    pollster::block_on(renderer.set_settings(settings));
    let off = draw(&mut renderer, Vfx { volumes: &volumes, ..Vfx::NONE });
    assert_eq!(differing(&plain, &off, SIZE, [0.0, 0.0, 1.0, 1.0], 0), 0, "switched off, no volume is drawn");
    assert!(renderer.pipelines.vfx_volume.is_none() && renderer.targets.volume_depth.is_none() && !renderer.volumes.made());
    assert!(!renderer.pipelines.shaders.contains_key(crate::volume::MODULE));
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
}

/// A wall before half of a ball of smoke hides that half; a ball sunk in the ground thins to
/// nothing where it meets it (its march stops at the ground: none of what is buried shows).
#[test]
fn a_volume_is_hidden_behind_a_wall_and_cut_softly_by_the_ground() {
    // (With no bloom and no light on screen: the smoke would light the wall beside it.)
    let alone = |s: &mut Settings| {
        (s.bloom, s.bounce, s.surface_reflections) = (false, ScreenDetail::Off, ScreenDetail::Off);
    };
    let Some(mut renderer) = marching(SIZE, alone) else { return };
    let lighting = Lighting::daylight([0.5, 0.7, 0.5]);
    // The wall stands between the eye and the left half of the ball.
    let scene = [back_wall()[0], Instance::new([-1.5, 1.0, 1.2], [1.5, 2.0, 0.05], [0.4, 0.3, 0.2]).with_pattern(Pattern::Plain, 1.0)];
    let volumes = [smoke([0.0, 1.0, 0.0], 0.7, 6.0)];
    let plain = renderer.render_image(&frame(front_camera(), lighting, &scene, Vfx::NONE)).expect("rendered");
    let with = renderer.render_image(&frame(front_camera(), lighting, &scene, Vfx { volumes: &volumes, ..Vfx::NONE })).expect("rendered");
    keep(&renderer, "volume-wall", &with, SIZE);
    assert_eq!(differing(&plain, &with, SIZE, [0.0, 0.0, 0.47, 1.0], 2), 0, "nothing of it shows through the wall");
    assert!(differing(&plain, &with, SIZE, [0.53, 0.3, 0.8, 0.7], 20) > 200, "its other half shows beside the wall");

    // Half sunk in the ground, seen from above.
    let ground = [Instance::new([0.0, -0.05, 0.0], [8.0, 0.05, 8.0], [0.35, 0.33, 0.3]).with_pattern(Pattern::Plain, 1.0)];
    let camera = Camera { eye: [0.0, 2.5, 6.0], target: [0.0, 0.3, 0.0], fov_y: 0.8, near: 0.1, far: 50.0, up: Camera::UP };
    let volumes = [smoke([0.0, 0.0, 0.0], 1.5, 6.0)];
    let plain = renderer.render_image(&frame(camera, lighting, &ground, Vfx::NONE)).expect("rendered");
    let with = renderer.render_image(&frame(camera, lighting, &ground, Vfx { volumes: &volumes, ..Vfx::NONE })).expect("rendered");
    keep(&renderer, "volume-ground", &with, SIZE);
    let dome = change_at(&plain, &with, SIZE, &camera, [0.0, 0.9, 0.0]);
    let contact = change_at(&plain, &with, SIZE, &camera, [0.0, 0.0, 1.38]);
    let beyond = change_at(&plain, &with, SIZE, &camera, [0.0, 0.0, 2.3]);
    assert!(dome > 40.0, "the dome above the ground shows: {dome}");
    assert!(contact < 0.4 * dome, "it thins out where it meets the ground: {contact} against {dome}");
    assert!(beyond < 3.0, "the ground before it is left alone: {beyond}");
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
}

/// The eye inside a cloud of smoke sees it over the whole picture.
#[test]
fn a_volume_is_seen_from_inside() {
    let Some(mut renderer) = marching(SIZE, |_| {}) else { return };
    let wall = back_wall();
    let lighting = Lighting::daylight([0.5, 0.7, 0.5]);
    let camera = front_camera();
    let volumes = [smoke(camera.eye, 3.0, 0.9).with_shape(0.5, 0.0, 1.0)];
    let plain = renderer.render_image(&frame(camera, lighting, &wall, Vfx::NONE)).expect("rendered");
    let with = renderer.render_image(&frame(camera, lighting, &wall, Vfx { volumes: &volumes, ..Vfx::NONE })).expect("rendered");
    keep(&renderer, "volume-inside", &with, SIZE);
    let changed = differing(&plain, &with, SIZE, [0.0, 0.0, 1.0, 1.0], 8);
    assert!(changed > (SIZE * SIZE * 9 / 10) as usize, "the smoke fills the picture from inside: {changed} pixels");
    assert!((volumes[0].screens(&camera, 1.0) - 1.0).abs() < 1e-3, "and is counted as all of it");
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
}

/// A ball of smoke in the sun is brighter on the side towards it: its own shadow falls across it.
#[test]
fn a_volume_is_lit_on_the_side_towards_the_sun() {
    let Some(mut renderer) = marching(SIZE, |_| {}) else { return };
    let wall = back_wall();
    let volumes = [smoke([0.0, 1.0, 0.0], 0.75, 8.0)];
    let mut sides = Vec::new();
    for (name, sun) in [("left", [-0.9, 0.35, 0.25]), ("right", [0.9, 0.35, 0.25])] {
        let lighting = Lighting::daylight(sun);
        let image = renderer.render_image(&frame(front_camera(), lighting, &wall, Vfx { volumes: &volumes, ..Vfx::NONE })).expect("rendered");
        keep(&renderer, &format!("volume-sun-{name}"), &image, SIZE);
        sides.push((luma(mean(&image, SIZE, [0.3, 0.38, 0.42, 0.62])), luma(mean(&image, SIZE, [0.58, 0.38, 0.7, 0.62]))));
    }
    let [(left_lit, left_shaded), (right_shaded, right_lit)] = sides[..] else { unreachable!() };
    assert!(left_lit > left_shaded + 15.0, "the sun on its left: {left_lit} against {left_shaded}");
    assert!(right_lit > right_shaded + 15.0, "the sun on its right: {right_lit} against {right_shaded}");
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
}

/// Hot gas gives off its ramp's light: warm through the fire ramp and cold through the chakra one,
/// brighter as `fire.y` says, and none of it where `fire.z` says none of it is hot.
#[test]
fn a_volume_glows_through_its_ramp_as_much_as_it_is_hot() {
    let Some(mut renderer) = marching(SIZE, |_| {}) else { return };
    let wall = back_wall();
    let lighting = Lighting::studio();
    let body = smoke([0.0, 1.0, 0.0], 0.6, 5.0).with_albedo([0.1; 3]);
    let mut draw = |name: &str, volume: VfxVolume| {
        let volumes = [volume];
        let image = renderer.render_image(&frame(front_camera(), lighting, &wall, Vfx { volumes: &volumes, ..Vfx::NONE })).expect("rendered");
        keep(&renderer, &format!("volume-{name}"), &image, SIZE);
        mean(&image, SIZE, [0.4, 0.4, 0.6, 0.6])
    };
    let cold = draw("cold", body);
    let fire = draw("fire", body.with_fire(0, 0.5, 0.6));
    let dim = draw("fire-dim", body.with_fire(0, 0.12, 0.6));
    let chakra = draw("chakra", body.with_fire(1, 0.3, 0.6));
    let cooled = draw("cooled", body.with_fire(0, 0.5, 0.0));
    assert!(fire[0] > cold[0] + 60.0 && fire[0] > fire[2] + 40.0, "fire glows warm: {fire:?} against {cold:?}");
    assert!(chakra[2] > cold[2] + 60.0 && chakra[2] > chakra[0] + 20.0, "chakra glows cold: {chakra:?}");
    assert!(luma(dim) < luma(fire) - 15.0 && luma(dim) > luma(cold) + 5.0, "as bright as it is told: {dim:?} against {fire:?}");
    assert!((0..3).all(|c| (cooled[c] - cold[c]).abs() < 3.0), "none of it hot, it gives off nothing: {cooled:?} against {cold:?}");
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
}

/// A glowing sprite before a ball of thick smoke shows over it; behind it, it is hidden by it:
/// volumes are a kind in the soft sprites' one order, marched at half resolution whether the
/// flipbooks are drawn there (with them) or at the scene's.
#[test]
fn a_volume_keeps_its_place_among_the_sprites_at_full_and_at_half_resolution() {
    for (name, resolution) in [("full", VfxResolution::Full), ("half", VfxResolution::Half)] {
        let Some(mut renderer) = renderer(SIZE, |s| s.vfx_resolution = resolution) else { return };
        if renderer.tier() < Tier::High {
            return;
        }
        let (layers, books, ramps) = library_layers();
        let slices: Vec<&[u8]> = layers.iter().map(Vec::as_slice).collect();
        renderer.upload_vfx(&VfxLibrary { size: 64, layers: VfxLayers::Rgba8(&slices), books: &books, ramps: &ramps });
        let wall = back_wall();
        let lighting = Lighting::daylight([0.5, 0.7, 0.5]);
        let volumes = [smoke([0.0, 1.0, 0.0], 0.6, 12.0).with_albedo([0.15; 3])];
        let spark = |z: f32| [VfxSprite::new(0, [0.0, 1.0, z], 0.3).with_frame(1.0).with_glow(0, 4.0).with_soft(0.0).with_lit(0.0)];
        let mut draw = |sprites: &[VfxSprite], label: &str| {
            let vfx = Vfx { sprites, volumes: &volumes, ..Vfx::NONE };
            let image = renderer.render_image(&frame(front_camera(), lighting, &wall, vfx)).expect("rendered");
            keep(&renderer, &format!("volume-order-{name}-{label}"), &image, SIZE);
            pixel(&image, SIZE, SIZE / 2, SIZE / 2)
        };
        let alone = draw(&[], "alone");
        let before = draw(&spark(0.9), "before");
        let behind = draw(&spark(-0.9), "behind");
        assert!(before[0] > alone[0] + 60.0, "{name}: the spark before the smoke shows over it: {before:?} against {alone:?}");
        assert!((0..3).all(|c| (behind[c] - alone[c]).abs() < 12.0), "{name}: behind it, it is hidden: {behind:?} against {alone:?}");
        // Where they are drawn: at half resolution either way.
        let sprites = spark(0.9);
        renderer.draw(&frame(front_camera(), lighting, &wall, Vfx { sprites: &sprites, volumes: &volumes, ..Vfx::NONE })).expect("drawn");
        let passes: Vec<&str> = renderer.frame_stats().passes.iter().map(|p| p.pass).collect();
        assert!(passes.contains(&"soft half"), "{name}: {passes:?}");
        // Without a volume in view, nothing goes to half resolution but the flipbooks set to.
        renderer.draw(&frame(front_camera(), lighting, &wall, Vfx { sprites: &sprites, ..Vfx::NONE })).expect("drawn");
        let halved = renderer.frame_stats().passes.iter().any(|p| p.pass == "soft half");
        assert_eq!(halved, name == "half", "{name}: half resolution without a volume only for the flipbooks");
        assert!(renderer.take_errors().is_empty(), "{name}: {:?}", renderer.take_errors());
    }
}

/// A column of fire cooling the way its gas travels is bright where it comes from and dark at its
/// far end; a core glows at the heart of a hollow ball.
#[test]
fn a_volume_cools_along_its_travel_and_glows_at_its_core() {
    let Some(mut renderer) = marching(SIZE, |_| {}) else { return };
    let wall = back_wall();
    let lighting = Lighting::studio();
    // Lying across the picture, its gas travelling from the left (its top) to the right.
    let column = |cool: f32| {
        VfxVolume::new(VfxVolumeShape::Column, breath([-1.2, 1.0, 0.0], [1.0, 0.0, 0.0], 2.4, 0.45), 6.0)
            .with_albedo([0.1; 3])
            .with_fire(0, 0.5, 0.8)
            .with_flow([0.0, -1.0, 0.0], 0.0)
            .with_shape(0.15, 0.0, 0.6)
            .with_form(cool, 0.0, 0.0, 0.0)
    };
    let mut draw = |name: &str, volume: VfxVolume| {
        let volumes = [volume];
        let image = renderer.render_image(&frame(front_camera(), lighting, &wall, Vfx { volumes: &volumes, ..Vfx::NONE })).expect("rendered");
        keep(&renderer, &format!("volume-{name}"), &image, SIZE);
        image
    };
    let even = draw("column-even", column(0.0));
    let cooling = draw("column-cooling", column(1.0));
    let (near, far) = ([0.22, 0.44, 0.36, 0.56], [0.64, 0.44, 0.78, 0.56]);
    let (even_near, even_far) = (luma(mean(&even, SIZE, near)), luma(mean(&even, SIZE, far)));
    let (cool_near, cool_far) = (luma(mean(&cooling, SIZE, near)), luma(mean(&cooling, SIZE, far)));
    assert!((even_near - even_far).abs() < 0.35 * even_near, "as hot all along: {even_near} and {even_far}");
    // (What is left there is its soot in the light.)
    assert!(cool_far < 0.7 * cool_near && cool_far < 0.6 * even_far, "cold at its far end: {cool_near} to {cool_far} ({even_far} uncooled)");

    let ball = smoke([0.0, 1.0, 0.0], 0.6, 3.0).with_albedo([0.0; 3]).with_fire(1, 1.5, 0.3).with_shape(0.3, 0.6, 1.0);
    let middle = [0.46, 0.46, 0.54, 0.54];
    let plain = luma(mean(&draw("core-none", ball), SIZE, middle));
    let cored = luma(mean(&draw("core", ball.with_form(0.0, 0.0, 0.0, 0.3)), SIZE, middle));
    assert!(cored > plain + 40.0, "its core glows through its hollow: {cored} against {plain}");
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
}

/// A night's grade (its exposure stops up, its picture greyed and cooled) does not wash a fire
/// out: its glow is held against the lift, so it is no brighter in the picture than by day, and
/// it stays warm.
#[test]
fn a_fire_keeps_its_colour_under_a_night_grade() {
    let Some(mut renderer) = marching(SIZE, |_| {}) else { return };
    let wall = back_wall();
    let volumes = [smoke([0.0, 1.0, 0.0], 0.6, 5.0).with_albedo([0.05; 3]).with_fire(0, 0.4, 0.5)];
    let mut draw = |name: &str, lighting: Lighting| {
        let image = renderer.render_image(&frame(front_camera(), lighting, &wall, Vfx { volumes: &volumes, ..Vfx::NONE })).expect("rendered");
        keep(&renderer, &format!("volume-fire-{name}"), &image, SIZE);
        mean(&image, SIZE, [0.42, 0.42, 0.58, 0.58])
    };
    let day = draw("day", Lighting::daylight([0.5, 0.7, 0.5]));
    let dark = night();
    assert!(dark.grade.exposure > 2.0, "the night's exposure is lifted: {}", dark.grade.exposure);
    let by_night = draw("night", dark);
    assert!(luma(by_night) < luma(day) * 1.1 + 6.0, "no brighter by night: {by_night:?} against {day:?}");
    assert!(luma(by_night) > 0.35 * luma(day), "nor put out: {by_night:?} against {day:?}");
    assert!(by_night[0] > by_night[2] + 50.0 && by_night[0] > by_night[1] + 15.0, "and warm: {by_night:?}");
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
}

/// A volume shadows the ground under it from the sun (`volumes_shadow` in common.wgsl): a ball of
/// thick smoke high overhead, out of the picture, darkens the ground where its shadow falls and
/// nowhere else; with volumes off it casts none.
#[test]
fn a_volume_shadows_the_ground_from_the_sun() {
    let ground = [Instance::new([0.0, -0.1, 0.0], [30.0, 0.1, 30.0], [0.4, 0.38, 0.35]).with_pattern(Pattern::Plain, 1.0)];
    let camera = Camera { eye: [0.0, 6.0, 0.5], target: [0.0, 0.0, 0.0], fov_y: 0.8, near: 0.1, far: 80.0, up: Camera::UP };
    // The sun up and to the side; the ball on the way to it from the middle of the picture, ten
    // metres up and well out of it.
    let sun = integra_math::vec::normalize_or_zero([0.6, 0.8, 0.0]);
    let lighting = Lighting::daylight(sun);
    let up = 10.0 / sun[1];
    let volumes = [smoke([sun[0] * up, 10.0, sun[2] * up], 1.2, 4.0).with_albedo([0.2; 3])];
    let middle = [0.4, 0.4, 0.6, 0.6];
    let corner = [0.0, 0.0, 0.12, 0.12];
    for (name, detail) in [("on", VolumeDetail::Full), ("off", VolumeDetail::Off)] {
        let Some(mut renderer) = renderer(SIZE, |s| s.vfx_volumes = detail) else { return };
        if renderer.tier() < Tier::High {
            return;
        }
        let mut draw = |label: &str, volumes: &[VfxVolume]| {
            let image = renderer.render_image(&frame(camera, lighting, &ground, Vfx { volumes, ..Vfx::NONE })).expect("rendered");
            keep(&renderer, &format!("volume-shadow-{name}-{label}"), &image, SIZE);
            image
        };
        let bare = draw("bare", &[]);
        let shadowed = draw("shadowed", &volumes);
        let (lit, under) = (luma(mean(&bare, SIZE, middle)), luma(mean(&shadowed, SIZE, middle)));
        let (far_lit, far_under) = (luma(mean(&bare, SIZE, corner)), luma(mean(&shadowed, SIZE, corner)));
        if detail == VolumeDetail::Off {
            assert!((lit - under).abs() < 2.0, "volumes off cast nothing: {under} against {lit}");
        } else {
            assert!(under < 0.75 * lit, "the ground under it is in its shadow: {under} against {lit}");
            assert!((far_lit - far_under).abs() < 3.0, "and only there: {far_under} against {far_lit}");
        }
        assert!(renderer.take_errors().is_empty(), "{name}: {:?}", renderer.take_errors());
    }
}

/// A long body of smoke whose left half lies under a roof's shadow: at `Full`, where the scene's
/// sun is looked up along the eye's ray ([`VolumeDetail::segments`]), that half is darker than the
/// half in the sun; at `Lean`, where it is looked up once at its centre, both halves are lit alike.
#[test]
fn a_volume_half_in_shadow_is_half_lit_at_full() {
    let roof = Instance::new([-3.0, 3.4, 0.0], [3.0, 0.05, 3.0], [0.3, 0.3, 0.3]).with_pattern(Pattern::Plain, 1.0);
    let scene = [back_wall()[0], roof];
    let sun = integra_math::vec::normalize_or_zero([0.0, 1.0, 0.25]);
    let lighting = Lighting::daylight(sun);
    let volumes = [VfxVolume::new(VfxVolumeShape::Ball, placed([0.0, 1.0, 0.0], [1.8, 0.6, 0.6]), 2.5)
        .with_albedo([0.8; 3])
        .with_shape(0.15, 0.0, 1.0)];
    let (left, right) = ([0.18, 0.42, 0.36, 0.58], [0.64, 0.42, 0.82, 0.58]);
    for detail in [VolumeDetail::Lean, VolumeDetail::Full] {
        let Some(mut renderer) = marching(SIZE, |s| s.vfx_volumes = detail) else { return };
        let image = renderer.render_image(&frame(front_camera(), lighting, &scene, Vfx { volumes: &volumes, ..Vfx::NONE })).expect("rendered");
        keep(&renderer, &format!("volume-half-shadow-{detail:?}"), &image, SIZE);
        let (shaded, lit) = (luma(mean(&image, SIZE, left)), luma(mean(&image, SIZE, right)));
        eprintln!("{detail:?}: under the roof {shaded:.1}, in the sun {lit:.1}");
        if detail == VolumeDetail::Full {
            assert!(lit > shaded + 12.0, "at Full the half under the roof is in its shadow: {shaded} against {lit}");
        } else {
            assert!((lit - shaded).abs() < 6.0, "at Lean both halves are lit alike: {shaded} against {lit}");
        }
        assert!(renderer.take_errors().is_empty(), "{detail:?}: {:?}", renderer.take_errors());
    }
}
