//! Regressions for clouds: reused clouds drawing what the full-resolution march draws, measured over
//! the sky, and the before-and-after pictures.

use super::*;

/// How far the reused clouds may be from the full-resolution march, in levels of 255 per
/// channel: the mean over the sky, the most anywhere, and the share of the sky's pixels off by
/// more than [`CLOUD_NEAR`]. What half resolution blurs off the clouds' crisp edges against the
/// blue (an edge a pixel wide becomes two): at this test's small size edges are a large share of
/// the sky.
const CLOUD_MEAN: f32 = 2.5;
const CLOUD_MOST: u8 = 128;
const CLOUD_MISSED: f32 = 0.04;
const CLOUD_NEAR: u8 = 12;

/// A cloudy sky looked up into, with a box standing in front of it.
fn cloudy(eye: [f32; 3], yaw: f32, time: f32, boxes: &[Instance]) -> Frame<'_> {
    let mut lighting = Lighting::default();
    lighting.sky.clouds.coverage = 0.6;
    let target = [eye[0] + yaw.sin(), eye[1] + 0.55, eye[2] - yaw.cos()];
    let camera = Camera { eye, target, fov_y: 1.1, near: 0.1, far: 200.0, up: Camera::UP };
    Frame { camera, boxes, lighting, time, ..frame(&[]) }
}

/// Pixels of `with` that differ from `without` (what the box covers), less a pixel round them
/// (their edges are resolved with the sky behind them).
fn covered(with: &[u8], without: &[u8], width: usize, height: usize) -> Vec<bool> {
    let differs: Vec<bool> = with.chunks(4).zip(without.chunks(4)).map(|(a, b)| a != b).collect();
    (0..width * height)
        .map(|i| {
            let (x, y) = ((i % width) as i64, (i / width) as i64);
            (-1..=1).all(|dy| {
                (-1..=1).all(|dx| {
                    let (u, v) = (x + dx, y + dy);
                    u >= 0 && v >= 0 && u < width as i64 && v < height as i64 && differs[(v * width as i64 + u) as usize]
                })
            })
        })
        .collect()
}

/// How far `a` is from `b` (RGBA8 pixels) outside `mask`: the mean difference per channel, the
/// most, and the share of pixels off by more than [`CLOUD_NEAR`].
fn sky_difference(a: &[u8], b: &[u8], mask: &[bool]) -> (f32, u8, f32) {
    let (mut sum, mut most, mut far, mut count) = (0.0, 0u8, 0usize, 0usize);
    for ((p, q), &masked) in a.chunks(4).zip(b.chunks(4)).zip(mask) {
        if masked {
            continue;
        }
        let off = (0..3).map(|c| p[c].abs_diff(q[c])).max().unwrap();
        sum += (0..3).map(|c| p[c].abs_diff(q[c]) as f32).sum::<f32>() / 3.0;
        most = most.max(off);
        far += (off > CLOUD_NEAR) as usize;
        count += 1;
    }
    (sum / count.max(1) as f32, most, far as f32 / count.max(1) as f32)
}

/// Writes `images` as PNGs into the directory `INTEGRA_CLOUD_IMAGES` names, if it does.
fn write_cloud_images(images: &[(&str, &[u8])], width: u32, height: u32) {
    write_images("INTEGRA_CLOUD_IMAGES", images, width, height);
}

/// Clouds marched at half resolution and carried over between frames (`High`, clouds.rs): a
/// still camera's sky, once every pixel has been marched, is the full-resolution march's to
/// within half resolution's blur, and exactly what marching every pixel at once draws; a turning
/// camera's stays as close, and a box in front of the sky is drawn exactly as without reuse;
/// stills are the same with and without it, and the same each time.
#[test]
fn reused_clouds_draw_what_the_full_march_draws() {
    let (width, height) = (128usize, 96usize);
    // (Bloom and the eye adapting spread the sky's light over the box, and the light shafts the
    // box's shadow over the sky: off, so the box's pixels are its own shading alone and the
    // sky's are the sky.)
    let base = on_its_own(Settings {
        shadow_resolution: 64,
        image_samples: 1,
        bloom: false,
        auto_exposure: false,
        volumetrics: Volumetrics::Off,
        ..Settings::default()
    });
    let open = |settings: Settings| match pollster::block_on(Renderer::headless(width as u32, height as u32, settings)) {
        Ok(renderer) => {
            renderer.capture_errors();
            Some(renderer)
        }
        Err(error) => {
            eprintln!("skipped: {error}");
            None
        }
    };
    let block = [Instance::new([0.6, 3.2, -6.0], [0.7, 0.7, 0.7], [0.75, 0.3, 0.2])];
    let eye = [0.0, 2.0, 0.0];
    let draw = |renderer: &mut Renderer, frame: &Frame| {
        renderer.draw(frame).expect("draws");
        renderer.read_image().expect("reads back")
    };
    let cycle = crate::clouds::CYCLE as usize;
    // Where the camera looks each frame: standing still (the first frame marches every pixel, the
    // rest a quarter each), then turning (and the clouds drifting), each frame taking most of its
    // clouds from the one before.
    let still_frames = cycle + 2;
    let (mut yaw, mut time) = (0.0, 0.0);
    let mut views = vec![(yaw, time); still_frames];
    for _ in 0..10 {
        yaw += 0.03;
        time += 1.0 / 60.0;
        views.push((yaw, time));
    }
    // Then standing still again, and a cut (a half turn).
    let frame = cloudy(eye, yaw, time, &block);
    let cut = cloudy(eye, yaw + 3.0, time, &block);
    // Stills march every pixel at full resolution, whatever came before.
    let still = |renderer: &mut Renderer| renderer.render_image(&frame).expect("draws a still");

    // One renderer at a time (each holds its own pipelines), each drawing its frames in the order
    // the comparisons take them: the full march first, then a fresh renderer with reuse, then the
    // renderer with reuse whose frames are compared with theirs.
    let Some(mut off) = open(Settings { cloud_reuse: false, ..base }) else { return };
    if off.tier() < Tier::High {
        drop(off);
        let Some(on) = open(base) else { return };
        assert!(!on.settings().cloud_reuse && on.targets.clouds.is_none(), "cloud reuse is `High`'s");
        return;
    }
    assert!(off.targets.clouds.is_none() && off.pipelines.cloud_march.is_none() && off.pipelines.sky_reused.is_none());
    assert!(!off.pipelines.shaders.contains_key(crate::clouds::MODULE), "the clouds' module while reuse is off");
    // Each view marched in full, and where the box hides the sky in it.
    let mut full = Vec::new();
    for (k, &(yaw, time)) in views.iter().enumerate() {
        let b = draw(&mut off, &cloudy(eye, yaw, time, &block));
        let mask = covered(&b, &draw(&mut off, &cloudy(eye, yaw, time, &[])), width, height);
        if k < still_frames {
            assert!(mask.iter().filter(|&&m| m).count() > 100, "the box is in view");
            assert!(!off.frame_stats().passes.iter().any(|p| p.pass == "clouds"));
        }
        full.push((b, mask));
    }
    let full_still = still(&mut off);
    assert!(off.take_errors().is_empty(), "{:?}", off.take_errors());
    drop(off);

    let Some(mut fresh) = open(base) else { return };
    let (reference, cut_reference) = (draw(&mut fresh, &frame), draw(&mut fresh, &cut));
    assert!(fresh.take_errors().is_empty(), "{:?}", fresh.take_errors());
    drop(fresh);

    let Some(mut on) = open(base) else { return };
    assert!(on.settings().cloud_reuse && on.targets.clouds.is_some() && on.pipelines.cloud_march.is_some());
    let mut first = Vec::new();
    for (k, (&(yaw, time), (b, mask))) in views.iter().zip(&full).enumerate().take(still_frames) {
        let a = draw(&mut on, &cloudy(eye, yaw, time, &block));
        let (mean, most, missed) = sky_difference(&a, b, mask);
        eprintln!("still frame {k}: mean {mean:.3}, most {most}, missed {missed:.4}");
        if k == 0 {
            write_cloud_images(
                &[("full-march", b), ("reused", &a), ("difference-x8", &difference_image(&a, b, 8.0))],
                width as u32,
                height as u32,
            );
        }
        assert!(mean < CLOUD_MEAN && most <= CLOUD_MOST && missed < CLOUD_MISSED, "still frame {k}: the sky differs by {mean} (most {most}, {missed} missed)");
        let box_off = a.chunks(4).zip(b.chunks(4)).zip(mask).filter(|((p, q), m)| **m && p != q).count();
        assert_eq!(box_off, 0, "still frame {k}: the box differs in {box_off} pixels");
        if k == 0 {
            first = a;
        } else {
            assert!(a == first, "still frame {k}: a still camera's clouds change");
        }
        assert!(on.frame_stats().passes.iter().any(|p| p.pass == "clouds"), "the clouds marched in their own pass");
    }
    for (k, (&(yaw, time), (b, mask))) in views.iter().zip(&full).skip(still_frames).enumerate() {
        let a = draw(&mut on, &cloudy(eye, yaw, time, &block));
        let (mean, most, missed) = sky_difference(&a, b, mask);
        eprintln!("turning frame {k}: mean {mean:.3}, most {most}, missed {missed:.4}");
        if k == 9 {
            write_cloud_images(
                &[("turning-full-march", b), ("turning-reused", &a), ("turning-difference-x8", &difference_image(&a, b, 8.0))],
                width as u32,
                height as u32,
            );
        }
        assert!(mean < CLOUD_MEAN && most <= CLOUD_MOST && missed < CLOUD_MISSED, "turning frame {k}: the sky differs by {mean} (most {most}, {missed} missed)");
        let box_off = a.chunks(4).zip(b.chunks(4)).zip(mask).filter(|((p, q), m)| **m && p != q).count();
        assert_eq!(box_off, 0, "turning frame {k}: the box smears over {box_off} pixels");
    }

    // Standing still again: once every pixel has been marched since, the clouds are what a
    // renderer marching every pixel at once draws.
    let mut settled = Vec::new();
    for _ in 0..cycle {
        settled = draw(&mut on, &frame);
    }
    assert!(settled == reference, "settled clouds differ by {}", mean_difference(&settled, &reference));

    // A cut marches every pixel at once.
    assert!(draw(&mut on, &cut) == cut_reference, "a cut keeps history");

    let a = still(&mut on);
    assert!(a == full_still, "stills differ by {} with reuse", mean_difference(&a, &full_still));
    draw(&mut on, &cut);
    assert!(still(&mut on) == a, "a still depends on the frames before it");
    assert!(on.take_errors().is_empty(), "{:?}", on.take_errors());
}

/// Before and after: a cloudy sky at a screen's proportions, marched at full resolution and with
/// reuse, written where `INTEGRA_CLOUD_IMAGES` says with their difference, and the time each
/// frame took (on a software rasteriser only a rough ratio). Run by hand (`--ignored`).
#[test]
#[ignore]
fn cloud_reuse_before_and_after() {
    let (width, height) = (640u32, 360u32);
    let base = Settings { shadow_resolution: 512, image_samples: 1, ..Settings::default() };
    let open = |settings| pollster::block_on(Renderer::headless(width, height, settings));
    let (Ok(mut on), Ok(mut off)) = (open(base), open(Settings { cloud_reuse: false, ..base })) else { return };
    if !on.settings().cloud_reuse {
        return eprintln!("skipped: no cloud reuse at {:?}", on.tier());
    }
    let ground = [Instance::new([0.0, -0.05, -20.0], [40.0, 0.05, 40.0], [0.45, 0.5, 0.4])];
    let mut boxes = vec![ground[0]];
    boxes.extend((0..5).map(|i| Instance::new([i as f32 * 2.5 - 5.0, 1.0 + i as f32 * 0.4, -9.0], [0.6, 1.0 + i as f32 * 0.4, 0.6], [0.7, 0.4, 0.3])));
    let shot = |yaw: f32| {
        let mut frame = cloudy([0.0, 1.7, 0.0], yaw, 0.0, &boxes);
        frame.camera.target[1] = 1.7 + 0.35;
        frame
    };
    let timed = |renderer: &mut Renderer, frame: &Frame| {
        let start = std::time::Instant::now();
        renderer.draw(frame).expect("draws");
        renderer.finish().unwrap();
        let ms = start.elapsed().as_secs_f32() * 1000.0;
        (renderer.read_image().expect("reads back"), ms)
    };
    for (name, yaw) in [("still", 0.0), ("turned", 0.12)] {
        // Reuse: a cycle standing still at the start, then turned to `yaw` by steps of a hundredth.
        let mut reused = (Vec::new(), 0.0);
        let mut times = Vec::new();
        let steps = (yaw / 0.01f32).round() as usize;
        for k in 0..crate::clouds::CYCLE as usize + steps {
            reused = timed(&mut on, &shot((k.saturating_sub(crate::clouds::CYCLE as usize - 1)) as f32 * 0.01));
            times.push(reused.1);
        }
        // (Once to warm up, so the time is a frame's like the others'.)
        timed(&mut off, &shot(yaw));
        let full = timed(&mut off, &shot(yaw));
        let (mean, most, missed) = sky_difference(&reused.0, &full.0, &vec![false; (width * height) as usize]);
        eprintln!(
            "{name}: mean {mean:.3}, most {most}, share off by more than {CLOUD_NEAR}: {missed:.4}; frame ms with reuse {:?}, full march {:.0}",
            times.iter().map(|t| t.round()).collect::<Vec<_>>(),
            full.1
        );
        write_cloud_images(
            &[
                (&format!("{name}-before-full-march"), &full.0),
                (&format!("{name}-after-reuse"), &reused.0),
                (&format!("{name}-difference-x8"), &difference_image(&reused.0, &full.0, 8.0)),
            ],
            width,
            height,
        );
    }
}
