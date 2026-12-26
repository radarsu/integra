//! Regressions for the trails blades leave (trails.rs): a cut is drawn, thin and mostly clear,
//! whatever it is drawn over still seen through it; the same at any frame rate; and it bends what
//! is behind it only where distortions are drawn.
//!
//! `INTEGRA_TRAIL_IMAGES=DIR` keeps the pictures; `INTEGRA_TRAIL_SIDE=N` draws them N pixels high.

use super::*;
use integra_math::vec::{add, scale};

const HIGH: u32 = 270;

/// The four cuts of the picture, left to right: a great blade's, a thin one's, a heavy head's far
/// out on its haft, a fan's soft air.
fn looks() -> [TrailSpec; 4] {
    let sword = TrailSpec::default();
    [
        TrailSpec {
            blade: [0.35, 1.0],
            life: 0.15,
            body: TrailBody { cover: 0.42, lean: 1.2, streaks: 18.0, length: 1.6, ..sword.body },
            edge: TrailEdge { width: 0.022, ..sword.edge },
            distortion: 0.012,
            ..sword
        },
        TrailSpec {
            blade: [0.8, 1.0],
            life: 0.1,
            tint: [0.7, 0.85, 1.0],
            edge: TrailEdge { width: 0.01, tint: [0.75, 0.9, 1.0], glow: 1.8, life: 1.0, ..sword.edge },
            body: TrailBody { cover: 0.2, ..sword.body },
            ..sword
        },
        TrailSpec {
            blade: [0.7, 1.05],
            life: 0.16,
            tint: [1.0, 0.82, 0.8],
            edge: TrailEdge { width: 0.016, tint: [1.0, 0.6, 0.5], ..sword.edge },
            ..sword
        },
        TrailSpec {
            blade: [0.2, 1.5],
            life: 0.22,
            edge: TrailEdge { glow: 0.0, shine: 0.1, life: 0.3, ..sword.edge },
            body: TrailBody { cover: 0.3, fill: 0.6, lean: 0.8, streaks: 9.0, shine: 0.0, ..sword.body },
            distortion: 0.02,
            ..sword
        },
    ]
}

/// `trails` as they are `time` seconds into four swings side by side, drawn `fps` frames a second.
fn cut(trails: &mut Trails, fps: f32, time: f32) {
    let looks = looks();
    let frames = (time * fps).round() as usize;
    for i in 0..=frames {
        let now = time - (frames - i) as f32 / fps;
        trails.begin(f64::from(now));
        for (k, look) in looks.iter().enumerate() {
            // A blow from over the right shoulder down across the body to the left, its hilt
            // drawn round in front: 170° in a fifth of a second, the most of it in the middle.
            let t = (now / 0.2).clamp(0.0, 1.0);
            let swung = (t * t * (3.0 - 2.0 * t)) * 2.97 - 0.5;
            let (sin, cos) = swung.sin_cos();
            let body = [-4.2 + 2.8 * k as f32, 1.25, 0.3];
            let out = [0.93 * sin, 0.86 * cos, 0.38 * sin + 0.34];
            let long = [1.5, 0.95, 1.7, 0.6][k];
            let hilt = add(body, scale(out, 0.55));
            trails.blade(
                k as u64,
                look,
                TrailBlade { hilt, tip: add(hilt, scale(out, long)), carrier: body, cut: 1.0 },
            );
        }
    }
}

fn stage() -> Vec<Instance> {
    let mut stage = vec![
        Instance::new([0.0, -0.05, 0.0], [14.0, 0.05, 9.0], [0.42, 0.4, 0.34]).with_pattern(Pattern::Paving, 0.7),
        Instance::new([0.0, 2.0, -3.5], [14.0, 2.0, 0.2], [0.6, 0.55, 0.48]).with_pattern(Pattern::Masonry, 0.5),
    ];
    for k in 0..4 {
        // Who is struck, behind the cut.
        let x = -4.2 + 2.8 * k as f32;
        stage.push(Instance::new([x + 0.1, 0.9, -0.9], [0.34, 0.9, 0.24], [0.5, 0.14, 0.1]));
        stage.push(Instance::new([x + 0.1, 2.02, -0.9], [0.17, 0.2, 0.17], [0.75, 0.55, 0.42]));
    }
    stage
}

struct Stage {
    renderer: Renderer,
    width: u32,
    height: u32,
    boxes: Vec<Instance>,
}

impl Stage {
    fn new(distortion: bool) -> Option<Stage> {
        let height = std::env::var("INTEGRA_TRAIL_SIDE").ok().and_then(|s| s.parse().ok()).unwrap_or(HIGH);
        Stage::sized(height * 2, height, Settings { image_samples: 1, distortion, ..Settings::default() })
    }

    fn sized(width: u32, height: u32, settings: Settings) -> Option<Stage> {
        let renderer = match pollster::block_on(Renderer::headless(width, height, settings)) {
            Ok(renderer) => renderer,
            Err(error) => {
                eprintln!("skipped: {error}");
                return None;
            }
        };
        renderer.capture_errors();
        Some(Stage { renderer, width, height, boxes: stage() })
    }

    fn camera(&self) -> Camera {
        Camera { eye: [0.0, 2.1, 7.4], target: [0.0, 1.35, 0.0], fov_y: 0.78, near: 0.1, far: 80.0, up: Camera::UP }
    }

    /// The picture, drawn and read back.
    fn draw(&mut self, lighting: &Lighting, trails: Option<&mut Trails>) -> Vec<u8> {
        self.with(lighting, trails, |renderer, frame| renderer.render_image(frame).expect("rendered"))
    }

    /// A frame drawn as a game draws one, for its stats.
    fn show(&mut self, lighting: &Lighting, trails: Option<&mut Trails>) {
        self.with(lighting, trails, |renderer, frame| renderer.draw(frame).expect("drawn"));
    }

    fn with<T>(
        &mut self,
        lighting: &Lighting,
        trails: Option<&mut Trails>,
        draw: impl FnOnce(&mut Renderer, &Frame) -> T,
    ) -> T {
        let camera = self.camera();
        let trails = trails.map_or(TrailFrame::NONE, |t| t.build(&camera, self.width as f32 / self.height as f32));
        let frame =
            Frame { camera, lighting: *lighting, boxes: &self.boxes, vfx: Vfx { trails, ..Vfx::NONE }, ..frame(&[]) };
        draw(&mut self.renderer, &frame)
    }

    fn keep(&self, images: &[(&str, &[u8])]) {
        write_images("INTEGRA_TRAIL_IMAGES", images, self.width, self.height);
    }
}

fn night() -> Lighting {
    let day = Lighting::daylight([0.4, 0.7, 0.6]);
    let mut night = day;
    night.sun.color = day.sun.color.map(|c| c * 0.02);
    night.sky = Sky { zenith: day.sky.zenith.map(|c| c * 0.02), horizon: day.sky.horizon.map(|c| c * 0.02), ..day.sky };
    night
}

/// The share of the picture white all through.
fn clipped(image: &[u8]) -> f32 {
    image.chunks(4).filter(|p| p[..3].iter().all(|&c| c >= 250)).count() as f32 / (image.len() / 4) as f32
}

/// The share of the picture that differs between two by more than `most`.
fn changed(a: &[u8], b: &[u8], most: u8) -> f32 {
    let differ = a.chunks(4).zip(b.chunks(4)).filter(|(p, q)| (0..3).any(|c| p[c].abs_diff(q[c]) > most));
    differ.count() as f32 / (a.len() / 4) as f32
}

#[test]
fn a_cut_is_seen_and_so_is_what_it_is_drawn_over() {
    let Some(mut stage) = Stage::new(true) else { return };
    for (name, lighting) in [("day", Lighting::daylight([0.4, 0.7, 0.6])), ("night", night())] {
        let bare = stage.draw(&lighting, None);
        stage.keep(&[(&format!("{name}-bare"), &bare)]);
        for (moment, time) in [("early", 0.09), ("across", 0.13), ("late", 0.18), ("after", 0.26)] {
            let mut trails = Trails::default();
            cut(&mut trails, 60.0, time);
            let image = stage.draw(&lighting, Some(&mut trails));
            stage.keep(&[(&format!("{name}-{moment}"), &image)]);
            let (seen, white) = (changed(&bare, &image, 6), clipped(&image) - clipped(&bare));
            println!("{name} {moment}: {seen:.3} of the picture changed, {white:.4} of it clipped");
            if moment == "across" {
                assert!(seen > 0.02, "{name}: the cuts are seen: {seen}");
            }
            // Four cuts at once: their edges alone may burn out.
            assert!(white < 0.004, "{name} {moment}: {white} of the picture clipped white");
            assert!(changed(&bare, &image, 90) < 0.012, "{name} {moment}: what is behind is not hidden");
        }
    }
    assert!(stage.renderer.take_errors().is_empty(), "{:?}", stage.renderer.take_errors());
}

#[test]
fn a_cut_looks_the_same_at_any_frame_rate() {
    let Some(mut stage) = Stage::new(true) else { return };
    let day = Lighting::daylight([0.4, 0.7, 0.6]);
    let mut at = |fps: f32| {
        let mut trails = Trails::default();
        cut(&mut trails, fps, 0.15);
        stage.draw(&day, Some(&mut trails))
    };
    let (fine, coarse) = (at(240.0), at(30.0));
    let apart = changed(&fine, &coarse, 40);
    stage.keep(&[("rate-240", &fine), ("rate-30", &coarse)]);
    assert!(apart < 0.01, "{apart} of the picture differs between 240 and 30 frames a second");
}

#[test]
fn a_cut_bends_what_is_behind_it_only_where_distortions_are_drawn() {
    let day = Lighting::daylight([0.4, 0.7, 0.6]);
    for distortion in [true, false] {
        let Some(mut stage) = Stage::new(distortion) else { return };
        let mut trails = Trails::default();
        cut(&mut trails, 60.0, 0.13);
        stage.show(&day, Some(&mut trails));
        let drawn = stage.renderer.frame_stats().passes.iter().any(|p| p.pass == "distortion");
        assert_eq!(drawn, distortion && stage.renderer.tier() >= Tier::High);
        stage.show(&day, None);
        assert!(!stage.renderer.frame_stats().passes.iter().any(|p| p.pass == "distortion"), "none without a trail");
        assert!(stage.renderer.take_errors().is_empty(), "{:?}", stage.renderer.take_errors());
    }
}

/// What four cuts at once cost the GPU, by pass: the medians of frames with them less those of the
/// frames without that were drawn in between.
/// `scripts/render.sh <the test binary> regression::trails::cost --ignored --nocapture`
#[test]
#[ignore = "a measurement"]
fn cost() {
    let day = Lighting::daylight([0.4, 0.7, 0.6]);
    for (width, height) in [(1280, 720), (1920, 1080)] {
        for distortion in [false, true] {
            let settings = Settings { distortion, gpu_timing: true, ..Settings::default() };
            let Some(mut stage) = Stage::sized(width, height, settings) else { return };
            assert!(stage.renderer.gpu_timed(), "GPU timestamps required");
            let mut trails = Trails::default();
            cut(&mut trails, 60.0, 0.13);
            // The scene, the distortions and the whole frame, without the cuts and with them.
            let mut samples: [[Vec<f32>; 3]; 2] = Default::default();
            for i in 0..160 {
                for with in [i % 2, 1 - i % 2] {
                    stage.show(&day, (with == 1).then_some(&mut trails));
                    stage.renderer.finish().expect("finished");
                    let drawn = stage.renderer.frame_stats().frame;
                    let Some(timings) = stage.renderer.gpu_timings().filter(|t| t.frame == drawn) else { continue };
                    let of =
                        |pass: &str| timings.passes.iter().filter(|p| p.pass.contains(pass)).map(|p| p.ms).sum::<f32>();
                    let now = [of("scene"), of("distort"), timings.total_ms];
                    // The first ones make what later frames keep.
                    if i >= 32 {
                        samples[with].iter_mut().zip(now).for_each(|(s, ms)| s.push(ms));
                    }
                }
            }
            let [without, with] = samples.map(|s| {
                s.map(|mut s| {
                    s.sort_by(f32::total_cmp);
                    s.get(s.len() / 2).copied().unwrap_or(f32::NAN)
                })
            });
            let passes: Vec<_> = stage.renderer.frame_stats().passes.iter().map(|p| p.pass).collect();
            println!("{} at {width}x{height}, distortion {distortion} ({passes:?})", stage.renderer.adapter_name());
            for (k, name) in ["scene", "distortion", "frame"].iter().enumerate() {
                println!("  {name}: {:.3} ms without, {:.3} with: {:+.3}", without[k], with[k], with[k] - without[k]);
            }
        }
    }
}
