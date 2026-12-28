//! Regressions for temporal anti-aliasing and upscaling (`temporal.rs`): a still camera converges on
//! the supersampled picture, a cut drops the history (a change of render scale does not), neither a
//! moving model nor a thin line the camera steps past leaves a trail, light that writes no depth
//! neither lags nor trails, and off it holds nothing.

use super::*;

const SIZE: (u32, u32) = (128, 96);

/// What these pictures are drawn with: nothing that spreads light between pixels (bloom, the eye
/// adapting, the light shafts), so each pixel is its own surface's.
fn base() -> Settings {
    Settings {
        shadow_resolution: 128,
        image_samples: 32,
        bloom: false,
        auto_exposure: false,
        volumetrics: Volumetrics::Off,
        ..Settings::default()
    }
}

/// None where temporal anti-aliasing is not drawn: multisampling stands in for it below `High`.
fn open(settings: Settings) -> Option<Renderer> {
    match pollster::block_on(Renderer::headless(SIZE.0, SIZE.1, settings)) {
        Ok(renderer) if renderer.tier() < Tier::High => {
            eprintln!("skipped: {:?} has no temporal anti-aliasing", renderer.tier());
            None
        }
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

/// Fine detail to alias: a dressed wall and floor, thin rails before them, a lattice screen, and
/// a far row of thin posts.
fn detail() -> Vec<Instance> {
    let mut boxes = vec![
        Instance::new([0.0, -0.05, -2.0], [8.0, 0.05, 8.0], [0.55, 0.5, 0.42]).with_pattern(Pattern::Planks, 0.4),
        Instance::new([0.0, 1.5, -4.0], [6.0, 1.5, 0.2], [0.7, 0.68, 0.62]).with_pattern(Pattern::Masonry, 0.5),
        Instance::new([1.6, 1.0, -2.5], [0.6, 0.9, 0.03], [0.9, 0.85, 0.7]).with_pattern(Pattern::Lattice, 0.25),
    ];
    for i in 0..9 {
        let y = 0.25 + i as f32 * 0.09;
        boxes.push(Instance::new([-1.2, y, -1.5], [1.4, 0.008, 0.008], [0.15, 0.1, 0.08]));
    }
    for i in 0..24 {
        let x = -5.0 + i as f32 * 0.42;
        boxes.push(Instance::new([x, 0.9, -3.6], [0.012, 0.9, 0.012], [0.2, 0.15, 0.1]));
    }
    boxes
}

fn camera(eye: [f32; 3]) -> Camera {
    Camera { eye, target: [eye[0] * 0.5, 0.9, -3.0], fov_y: 0.9, near: 0.1, far: 60.0, up: Camera::UP }
}

/// The mean difference of two pictures per channel (levels of 255), and their PSNR (dB).
fn compare(a: &[u8], b: &[u8]) -> (f32, f32) {
    let (mut sum, mut squares, mut n) = (0.0f64, 0.0f64, 0usize);
    for (p, q) in a.chunks(4).zip(b.chunks(4)) {
        for c in 0..3 {
            let d = p[c] as f64 - q[c] as f64;
            sum += d.abs();
            squares += d * d;
            n += 1;
        }
    }
    let mse = squares / n.max(1) as f64;
    ((sum / n.max(1) as f64) as f32, (10.0 * (255.0f64 * 255.0 / mse.max(1e-9)).log10()) as f32)
}

fn draw(renderer: &mut Renderer, frame: &Frame) -> Vec<u8> {
    renderer.draw(frame).expect("draws");
    renderer.read_image().expect("reads back")
}

/// A still camera's picture converges on the supersampled still (32 jittered samples averaged):
/// at the output's resolution nearer it than one sample a pixel is, and drawn at two thirds of it
/// nearer than the spatial upscale is, and stills are the same with it on or off.
#[test]
fn a_still_camera_converges_on_the_supersampled_picture() {
    let boxes = detail();
    let frame = Frame { camera: camera([0.3, 1.3, 2.2]), boxes: &boxes, ..frame(&[]) };
    let Some(mut reference) = open(Settings { msaa: false, ..base() }) else { return };
    let truth = reference.render_image(&frame).expect("draws a still");
    let aliased = draw(&mut reference, &frame);
    drop(reference);
    let Some(mut msaa) = open(base()) else { return };
    let multisampled = draw(&mut msaa, &frame);
    drop(msaa);
    let Some(mut spatial) = open(Settings { msaa: false, render_scale: 0.67, ..base() }) else { return };
    let upscaled = draw(&mut spatial, &frame);
    drop(spatial);

    let settle = |settings: Settings| {
        let mut renderer = open(Settings { temporal: true, ..settings })?;
        let mut drawn = Vec::new();
        for _ in 0..48 {
            drawn = draw(&mut renderer, &frame);
        }
        let still = renderer.render_image(&frame).expect("draws a still");
        assert!(renderer.take_errors().is_empty());
        Some((drawn, still))
    };
    let Some((native, still)) = settle(base()) else { return };
    let Some((scaled, _)) = settle(Settings { render_scale: 0.67, ..base() }) else { return };
    write_images(
        "INTEGRA_TEMPORAL_IMAGES",
        &[
            ("still-truth", &truth),
            ("still-aliased", &aliased),
            ("still-msaa", &multisampled),
            ("still-spatial-067", &upscaled),
            ("still-temporal-100", &native),
            ("still-temporal-067", &scaled),
        ],
        SIZE.0,
        SIZE.1,
    );
    let (aliased_off, aliased_db) = compare(&aliased, &truth);
    let (msaa_off, msaa_db) = compare(&multisampled, &truth);
    let (native_off, native_db) = compare(&native, &truth);
    let (spatial_off, spatial_db) = compare(&upscaled, &truth);
    let (scaled_off, scaled_db) = compare(&scaled, &truth);
    eprintln!(
        "against the supersampled still: one sample {aliased_off:.2} ({aliased_db:.1} dB), 4x MSAA {msaa_off:.2} \
         ({msaa_db:.1} dB), temporal {native_off:.2} ({native_db:.1} dB); at 0.67 spatial {spatial_off:.2} \
         ({spatial_db:.1} dB), temporal {scaled_off:.2} ({scaled_db:.1} dB)"
    );
    assert!(native_off < aliased_off * 0.6, "temporal {native_off} against one sample {aliased_off}");
    assert!(native_db > 32.0, "temporal at the output's size: {native_db} dB");
    assert!(scaled_off < spatial_off * 0.8, "temporal at 0.67 {scaled_off} against spatial {spatial_off}");
    assert_eq!(still, truth, "a still is drawn as without temporal anti-aliasing");
}

/// A cut (a jump of the camera, or one its caller announces) takes nothing from the frames
/// before: the frame after it is the one a renderer that never drew them draws.
#[test]
fn a_cut_drops_the_history() {
    let boxes = detail();
    // (Nothing else kept from frame to frame: the shadows' held cascades and cached layers, the
    // clouds carried over.)
    let settings =
        Settings { temporal: true, shadow_stagger: false, shadow_cache: false, cloud_reuse: false, ..base() };
    let here = |eye| Frame { camera: camera(eye), boxes: &boxes, ..frame(&[]) };
    let frames = 6;
    // Both draw as many frames before the one compared (the jitter is the frame's), elsewhere.
    let draw_from = |before: [f32; 3], announce: bool, after: [f32; 3]| {
        let mut renderer = open(settings)?;
        for _ in 0..frames {
            draw(&mut renderer, &here(before));
        }
        if announce {
            renderer.cut();
        }
        let picture = draw(&mut renderer, &here(after));
        let errors = renderer.take_errors();
        assert!(errors.is_empty(), "{errors:?}");
        Some(picture)
    };
    let at = [0.3, 1.3, 2.2];
    let far = [40.0, 1.3, 30.0];
    let Some(fresh) = draw_from(far, false, at) else { return };
    let Some(jumped) = draw_from([at[0] + crate::temporal::CUT_STEP + 1.0, at[1], at[2]], false, at) else { return };
    assert_eq!(jumped, fresh, "a jump is a cut");
    let near = [at[0] + 0.4, at[1], at[2]];
    let Some(announced) = draw_from(near, true, at) else { return };
    assert_eq!(announced, fresh, "the caller's cut");
    let Some(walked) = draw_from(near, false, at) else { return };
    assert_ne!(walked, fresh, "a step takes the history");

    // A change of render scale (dynamic resolution) keeps it: the history is at the output's size.
    let scaled = Settings { render_scale: 0.8, ..settings };
    let Some(mut renderer) = open(scaled) else { return };
    for _ in 0..frames {
        draw(&mut renderer, &here(far));
    }
    let fresh = draw(&mut renderer, &here(at));
    let Some(mut renderer) = open(settings) else { return };
    for _ in 0..frames {
        draw(&mut renderer, &here(near));
    }
    if let Some(build) = renderer.change_settings(scaled) {
        renderer.install_pipelines(pollster::block_on(build.build()));
    }
    let rescaled = draw(&mut renderer, &here(at));
    let errors = renderer.take_errors();
    assert!(errors.is_empty(), "{errors:?}");
    assert_ne!(rescaled, fresh, "a change of render scale takes the history");
}

/// A model moving across a busy background, and the camera moving with it, leave no trail: each
/// frame is near the supersampled still of that frame, where the model is and where it was.
#[test]
fn a_moving_model_leaves_no_trail() {
    let boxes = detail();
    let Some(mut renderer) = open(Settings { temporal: true, ..base() }) else { return };
    let Some(mut reference) = open(Settings { msaa: false, ..base() }) else { return };
    let model = ball(&mut renderer);
    let same = ball(&mut reference);
    let place = |model: ModelId, k: usize| {
        let mut transform = IDENTITY;
        transform[3] = [-1.6 + 0.12 * k as f32, 0.0, -1.0, 1.0];
        ModelInstance {
            model,
            transform,
            bones: Shared::from(vec![integra_model::Rigid::IDENTITY]),
            tints: Tints::NONE,
            cloth: Shared::EMPTY,
            flash: ModelInstance::NO_FLASH,
            dissolve: ModelInstance::SOLID,
        }
    };
    let eye = |k: usize| [0.3 + 0.03 * k as f32, 1.3, 2.2];
    let mut moving = Vec::new();
    let steps = 24;
    for k in 0..steps {
        let models = [place(model, k)];
        moving = draw(&mut renderer, &Frame { camera: camera(eye(k)), boxes: &boxes, models: &models, ..frame(&[]) });
    }
    let models = [place(same, steps - 1)];
    let last = Frame { camera: camera(eye(steps - 1)), boxes: &boxes, models: &models, ..frame(&[]) };
    let truth = reference.render_image(&last).expect("draws a still");
    let aliased = draw(&mut reference, &last);
    // The same last frame, the camera and the model having stood there all along.
    let models = [place(model, steps - 1)];
    let mut fixed = Vec::new();
    for _ in 0..steps {
        fixed = draw(
            &mut renderer,
            &Frame { camera: camera(eye(steps - 1)), boxes: &boxes, models: &models, ..frame(&[]) },
        );
    }
    assert!(renderer.take_errors().is_empty());
    write_images(
        "INTEGRA_TEMPORAL_IMAGES",
        &[("moving-truth", &truth), ("moving-temporal", &moving), ("moving-settled", &fixed)],
        SIZE.0,
        SIZE.1,
    );
    let (moving_off, moving_db) = compare(&moving, &truth);
    let (fixed_off, fixed_db) = compare(&fixed, &truth);
    let (aliased_off, aliased_db) = compare(&aliased, &truth);
    eprintln!(
        "moving {moving_off:.2} ({moving_db:.1} dB), settled {fixed_off:.2} ({fixed_db:.1} dB), one sample \
         {aliased_off:.2} ({aliased_db:.1} dB)"
    );
    let (trail, settled) = (worst_column(&moving, &truth), worst_column(&fixed, &truth));
    eprintln!("worst column: moving {trail:.2}, settled {settled:.2}");
    // Moving, lines thinner than a pixel fade (the history is resampled every frame and the
    // locks hold only where a line was seen): no further off than one sample a pixel, and a tenth.
    assert!(moving_off < aliased_off * 1.1, "moving {moving_off} against one sample {aliased_off}");
    assert!(trail < settled * 2.0 + 2.0, "a trail: column {trail} against {settled}");
}

/// The camera walking past fine detail keeps it: what a frame shows on the way has most of the
/// detail of the same view stood in, for all that the history is read between its pixels every frame
/// (what is lost is lines thinner than a pixel, which fade on the move).
#[test]
fn a_walking_camera_keeps_the_detail() {
    let boxes = detail();
    let Some(mut renderer) = open(Settings { temporal: true, ..base() }) else { return };
    let steps = 24;
    let here = |k: usize| Frame { camera: camera([-0.9 + 0.05 * k as f32, 1.3, 2.2]), boxes: &boxes, ..frame(&[]) };
    let mut walking = Vec::new();
    for k in 0..steps {
        walking = draw(&mut renderer, &here(k));
    }
    let mut standing = Vec::new();
    for _ in 0..steps {
        standing = draw(&mut renderer, &here(steps - 1));
    }
    assert!(renderer.take_errors().is_empty());
    let kept = crate::steady::detail(SIZE.0, &walking) / crate::steady::detail(SIZE.0, &standing);
    eprintln!("walking keeps {kept:.3} of the detail");
    assert!(kept > 0.7, "walking keeps {kept} of the detail");
}

/// What moves is smeared along its way, as an open shutter shows it (`Settings::motion_blur`), what
/// stands still round it stays as sharp as without, and once it stands nothing is.
#[test]
fn what_moves_is_blurred_and_what_stands_is_not() {
    let boxes = detail();
    let picture = |motion_blur: f32, stops: bool| {
        let mut renderer = open(Settings { temporal: true, motion_blur, ..on_its_own(base()) })?;
        if motion_blur > 0.0 && renderer.targets.blur.is_none() {
            return None;
        }
        let model = ball(&mut renderer);
        let mut last = Vec::new();
        for k in 0..if stops { 24 } else { 12 } {
            let mut transform = IDENTITY;
            transform[3] = [-1.4 + 0.12 * k.min(11) as f32, 0.0, -1.0, 1.0];
            let models = [ModelInstance {
                model,
                transform,
                bones: Shared::from(vec![integra_model::Rigid::IDENTITY]),
                tints: Tints::NONE,
                cloth: Shared::EMPTY,
                flash: ModelInstance::NO_FLASH,
                dissolve: ModelInstance::SOLID,
            }];
            let at = Frame { camera: camera([0.3, 1.3, 2.2]), boxes: &boxes, time: k as f32 / 60.0, ..frame(&models) };
            last = draw(&mut renderer, &at);
        }
        let errors = renderer.take_errors();
        assert!(errors.is_empty(), "{errors:?}");
        Some(last)
    };
    let Some(blurred) = picture(1.0, false) else { return };
    let (sharp, stood) = (picture(0.0, false).unwrap(), picture(1.0, true).unwrap());
    write_images("INTEGRA_TEMPORAL_IMAGES", &[("motion-sharp", &sharp), ("motion-blurred", &blurred)], SIZE.0, SIZE.1);
    let differ = |a: &[u8], b: &[u8], columns: std::ops::Range<usize>| {
        a.chunks(4)
            .zip(b.chunks(4))
            .enumerate()
            .filter(|(i, (p, q))| {
                columns.contains(&(i % SIZE.0 as usize)) && p.iter().zip(*q).any(|(a, b)| a.abs_diff(*b) > 6)
            })
            .count()
    };
    let (width, third) = (SIZE.0 as usize, SIZE.0 as usize / 4);
    let (smeared, still) =
        (differ(&blurred, &sharp, third..width - third), differ(&blurred, &sharp, width - third..width));
    assert!(smeared > 40, "the ball's rims smear: {smeared} pixels differ");
    assert_eq!(still, 0, "what stands still is as sharp as without");
    let settled = picture(0.0, true).unwrap();
    assert_eq!(differ(&stood, &settled, 0..width), 0, "nothing is blurred once it stands");
}

/// The most any column of picture `a` is off `b` (the mean over its pixels, levels of 255): a
/// trail is a band of what moved behind it.
fn worst_column(a: &[u8], b: &[u8]) -> f32 {
    (0..SIZE.0 as usize)
        .map(|x| {
            (0..SIZE.1 as usize)
                .map(|y| {
                    let i = (y * SIZE.0 as usize + x) * 4;
                    (0..3).map(|c| a[i + c].abs_diff(b[i + c]) as f32).sum::<f32>() / 3.0
                })
                .sum::<f32>()
                / SIZE.1 as f32
        })
        .fold(0.0f32, f32::max)
}

/// The camera stepping past red posts thinner than a pixel, a few metres before a pale wall,
/// leaves no trail of them: the posts move apart from the wall, and what holds a line the samples
/// miss (its lock) holds it only where the camera's move takes it with the wall. (Moving so, posts
/// this thin mostly fade: the samples miss them in most frames, and nothing holds them then.)
#[test]
fn a_line_the_camera_steps_past_leaves_no_trail() {
    let mut boxes = vec![
        Instance::new([0.0, -0.05, -2.0], [8.0, 0.05, 8.0], [0.55, 0.5, 0.42]),
        Instance::new([0.0, 1.5, -4.0], [6.0, 1.5, 0.2], [0.8, 0.78, 0.72]),
    ];
    for i in 0..8 {
        boxes.push(Instance::new([-1.4 + i as f32 * 0.4, 0.8, -1.0], [0.006, 0.8, 0.006], [0.85, 0.2, 0.12]));
    }
    let Some(mut renderer) = open(Settings { temporal: true, ..base() }) else { return };
    let Some(mut reference) = open(Settings { msaa: false, ..base() }) else { return };
    let here = |k: usize| Frame { camera: camera([-0.4 + 0.06 * k as f32, 1.3, 2.2]), boxes: &boxes, ..frame(&[]) };
    let steps = 24;
    let mut moving = Vec::new();
    for k in 0..steps {
        moving = draw(&mut renderer, &here(k));
    }
    let truth = reference.render_image(&here(steps - 1)).expect("draws a still");
    let aliased = draw(&mut reference, &here(steps - 1));
    let mut fixed = Vec::new();
    for _ in 0..steps {
        fixed = draw(&mut renderer, &here(steps - 1));
    }
    assert!(renderer.take_errors().is_empty());
    write_images(
        "INTEGRA_TEMPORAL_IMAGES",
        &[("posts-truth", &truth), ("posts-temporal", &moving), ("posts-settled", &fixed), ("posts-aliased", &aliased)],
        SIZE.0,
        SIZE.1,
    );
    // The posts' red (above the wall's own) a picture adds where the still has less of it, and
    // keeps of the still's, as shares of the still's.
    let red = |p: &[u8]| (p[0] as f32 - (p[1] as f32 + p[2] as f32) / 2.0 - 15.0).max(0.0);
    let posts = |a: &[u8]| {
        let (mut all, mut added, mut kept) = (0.0, 0.0, 0.0);
        for (p, q) in a.chunks(4).zip(truth.chunks(4)) {
            let (r, s) = (red(p), red(q));
            all += s;
            added += (r - s).max(0.0);
            kept += r.min(s);
        }
        (added / all, kept / all)
    };
    let ((trail, kept), (settled, settled_kept)) = (posts(&moving), posts(&fixed));
    let (aliased_added, aliased_kept) = posts(&aliased);
    eprintln!(
        "posts' red, added and kept: moving {trail:.3} {kept:.3}, settled {settled:.3} {settled_kept:.3}, one sample \
         {aliased_added:.3} {aliased_kept:.3}"
    );
    assert!(trail < settled * 2.0 + 0.05, "a trail: {trail} of the posts' red added, settled {settled}");
}

/// Off, nothing of it is held: no pipelines, no targets, no skinned vertices kept a frame longer.
#[test]
fn off_it_holds_nothing() {
    let Some(mut renderer) = open(base()) else { return };
    let model = ball(&mut renderer);
    let models = [ModelInstance {
        model,
        transform: IDENTITY,
        bones: Shared::from(vec![integra_model::Rigid::IDENTITY]),
        tints: Tints::NONE,
        cloth: Shared::EMPTY,
        flash: ModelInstance::NO_FLASH,
        dissolve: ModelInstance::SOLID,
    }];
    draw(&mut renderer, &frame(&models));
    draw(&mut renderer, &frame(&models));
    assert!(renderer.temporal.is_none() && renderer.targets.temporal.is_none());
    assert!(renderer.moved.runs.is_empty());
    assert!(renderer.skin.as_ref().is_none_or(|skin| skin.held().0 == 1), "one skinned buffer");
    let off = renderer.footprint();
    // On, and off again: the same footprint as never on.
    if let Some(build) = renderer.change_settings(Settings { temporal: true, ..base() }) {
        renderer.install_pipelines(pollster::block_on(build.build()));
    }
    assert!(renderer.settings().temporal && renderer.targets.temporal.is_some());
    draw(&mut renderer, &frame(&models));
    if let Some(build) = renderer.change_settings(base()) {
        renderer.install_pipelines(pollster::block_on(build.build()));
    }
    draw(&mut renderer, &frame(&models));
    assert!(renderer.temporal.is_none() && renderer.targets.temporal.is_none());
    assert_eq!((renderer.footprint().targets, renderer.footprint().target_bytes), (off.targets, off.target_bytes));
    let errors = renderer.take_errors();
    assert!(errors.is_empty(), "{errors:?}");
}

fn ringed<'a>(boxes: &'a [Instance], particles: &'a [Particle]) -> Frame<'a> {
    Frame { camera: camera([0.3, 1.3, 2.2]), boxes, particles, ..frame(&[]) }
}

/// Light that writes no depth (a ring on the ground, as a telegraph's, moving every frame) is the
/// frame's own: where it is, as the still shows it, not lagging; where it was, nothing of it.
#[test]
fn light_that_writes_no_depth_is_the_frames_own() {
    let boxes = detail();
    let settings = Settings { temporal: true, ..base() };
    let Some(mut with) = open(settings) else { return };
    let Some(mut without) = open(settings) else { return };
    let Some(mut reference) = open(Settings { msaa: false, ..base() }) else { return };
    let ring = |k: usize| Particle {
        normal: [0.0, 1.0, 0.0],
        ..Particle::new([-1.2 + 0.2 * k as f32, 0.02, -0.8], 0.7, [3.0, 1.2, 0.3], 0.0, Sprite::Ring)
    };
    let steps = 12;
    let (mut ringed_now, mut bare_now) = (Vec::new(), Vec::new());
    for k in 0..steps {
        let particles = [ring(k)];
        ringed_now = draw(&mut with, &ringed(&boxes, &particles));
        bare_now = draw(&mut without, &ringed(&boxes, &[]));
    }
    let errors = with.take_errors();
    assert!(errors.is_empty(), "{errors:?}");
    let particles = [ring(steps - 1)];
    let truth = reference.render_image(&ringed(&boxes, &particles)).expect("draws a still");
    let truth_bare = reference.render_image(&ringed(&boxes, &[])).expect("draws a still");
    write_images(
        "INTEGRA_TEMPORAL_IMAGES",
        &[("ring-temporal", &ringed_now), ("ring-truth", &truth), ("ring-bare", &bare_now)],
        SIZE.0,
        SIZE.1,
    );
    // The ring's light is the red it adds over the picture drawn without it. Where the still shows
    // it, as much of it (not faded, not lagging behind); elsewhere, by columns, none left behind.
    let (mut lit, mut shown, mut truly) = (0usize, 0.0f32, 0.0f32);
    let (width, height) = (SIZE.0 as usize, SIZE.1 as usize);
    let mut columns = vec![(0.0f32, 0usize); width];
    for y in 0..height {
        for x in 0..width {
            let i = (y * width + x) * 4;
            let added = ringed_now[i] as f32 - bare_now[i] as f32;
            let still = truth[i] as f32 - truth_bare[i] as f32;
            if still > 4.0 {
                (lit, shown, truly) = (lit + 1, shown + added, truly + still);
            } else {
                columns[x].0 += added;
                columns[x].1 += 1;
            }
        }
    }
    let left = columns.iter().map(|&(sum, n)| sum / n.max(1) as f32).fold(0.0f32, f32::max);
    eprintln!(
        "the ring: {lit} pixels, {:.0} levels of red where the still has {truly:.0}; its most left in a column {left:.2}",
        shown
    );
    assert!(lit > 30, "the still shows the ring");
    assert!((0.75..1.25).contains(&(shown / truly)), "the ring shows {shown} levels of red, the still {truly}");
    assert!(left < 2.0, "the ring leaves a trail: {left} levels of red in a column");
}

/// How many levels lighter than the picture that never flashed a pixel still shows a flash by.
const LIT: u8 = 10;

/// The most of the picture that may, a frame after it: relighting the history leaves the finest lines a
/// little crisper for some frames (a flash left in the history lights nearly half of the picture).
const STILL_LIT: f32 = 0.05;

/// Lightning is gone from the picture as soon as it is over: its light is not held in the history, on
/// the thin lines a lock holds least of all. And the history is lit up and down by no more than the
/// lightning is, so a faint flicker does not set the picture shimmering.
#[test]
fn a_flash_is_gone_with_its_light() {
    let boxes = detail();
    let mut lighting = Lighting::default();
    lighting.sun.intensity *= 0.1;
    for c in [&mut lighting.sky.zenith, &mut lighting.sky.horizon, &mut lighting.sky.ground] {
        *c = c.map(|v| v * 0.2);
    }
    let lit = |flash: f32| Frame {
        camera: camera([0.3, 1.3, 2.2]),
        boxes: &boxes,
        lighting,
        weather: Weather { flash, ..Weather::NONE },
        ..frame(&[])
    };
    let mut first = Vec::new();
    for render_scale in [1.0, 0.67] {
        // The six frames after a bolt's strokes, a frame each: the same frames of the jitter, with and
        // without the light of them.
        let after = |strokes: [f32; 6]| -> Option<Vec<Vec<u8>>> {
            let mut renderer = open(on_its_own(Settings { temporal: true, render_scale, ..base() }))?;
            for flash in [0.0; 40].into_iter().chain(strokes) {
                draw(&mut renderer, &lit(flash));
            }
            Some((0..6).map(|_| draw(&mut renderer, &lit(0.0))).collect())
        };
        let Some(dark) = after([0.0; 6]) else { return };
        let Some(flashed) = after([1.0, 0.45, 0.1, 0.7, 0.3, 0.05]) else { return };
        write_images(
            "INTEGRA_TEMPORAL_IMAGES",
            &[("flash-never", &dark[0]), ("flash-after-1", &flashed[0]), ("flash-after-6", &flashed[5])],
            SIZE.0,
            SIZE.1,
        );
        let still_lit = |flashed: &Vec<u8>, dark: &Vec<u8>| {
            let lit = flashed
                .chunks(4)
                .zip(dark.chunks(4))
                .filter(|(p, q)| (0..3).any(|c| p[c] > q[c].saturating_add(LIT)))
                .count();
            lit as f32 / (SIZE.0 * SIZE.1) as f32
        };
        let shares: Vec<f32> = flashed.iter().zip(&dark).map(|(flashed, dark)| still_lit(flashed, dark)).collect();
        eprintln!(
            "at {render_scale}: the share of the picture still lit, a frame on frame after a flash: {shares:.4?}"
        );
        first.push(shares[0]);
        // A flicker too faint to see: the picture holds as still as one level a frame.
        let Some(mut renderer) = open(on_its_own(Settings { temporal: true, render_scale, ..base() })) else { return };
        let faint: Vec<Vec<u8>> =
            (0..40).map(|i| draw(&mut renderer, &lit(0.2 + 0.002 * (i % 2) as f32))).skip(28).collect();
        let jump =
            |a: &[u8], b: &[u8]| a.iter().zip(b).map(|(a, b)| a.abs_diff(*b) as f32).sum::<f32>() / a.len() as f32;
        let jumps = faint.windows(2).map(|f| jump(&f[0], &f[1])).sum::<f32>() / (faint.len() - 1) as f32;
        eprintln!("at {render_scale}: {jumps:.3} levels a frame in a faint flicker");
        assert!(jumps < 1.0, "a faint flicker shimmers: {jumps} levels a frame");
    }
    assert!(
        first.iter().all(|share| *share < STILL_LIT),
        "a frame after the flash the picture still shows it: {first:?}"
    );
}
