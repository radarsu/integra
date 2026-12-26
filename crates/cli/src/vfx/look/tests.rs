//! The look's numbers on small made pictures: no renderer.

use super::*;

const STAGE: [u8; 3] = [90, 84, 72];
const ORANGE: [u8; 3] = [255, 140, 20];

fn flat(width: u32, height: u32, rgb: [u8; 3]) -> Image {
    Image::new(width, height, [rgb[0], rgb[1], rgb[2], 255])
}

fn rect(image: &mut Image, [x, y, w, h]: [u32; 4], rgb: [u8; 3]) {
    image.fill([x, y, w, h], [rgb[0], rgb[1], rgb[2], 255]);
}

/// A round blob of `rgb` over what is there: of a piece to its edge (`soft` 0), or fading from
/// its middle over that share of its radius.
fn blob(image: &mut Image, centre: [f32; 2], radius: f32, rgb: [u8; 3], soft: f32) {
    for y in 0..image.height {
        for x in 0..image.width {
            let d = ((x as f32 + 0.5 - centre[0]).powi(2) + (y as f32 + 0.5 - centre[1]).powi(2)).sqrt() / radius;
            if d < 1.0 {
                let alpha = if soft > 0.0 { ((1.0 - d) / soft).min(1.0) } else { 1.0 };
                let under = image.get(x, y);
                image.put(x, y, std::array::from_fn(|c| if c < 3 { (under[c] as f32 + (rgb[c] as f32 - under[c] as f32) * alpha).round() as u8 } else { 255 }));
            }
        }
    }
}

/// `effect` over `stage`, with no lights of its own, a pixel a tenth of a metre.
fn seen(effect: &Image, stage: &Image) -> Look {
    let thresholds = Thresholds::over(0.0);
    let mask = body(effect, stage, &thresholds);
    measure(effect, stage, stage, &mask, &mask, None, &thresholds, 0.1)
}

fn near(a: f32, b: f32, within: f32) -> bool {
    (a - b).abs() <= within
}

#[test]
fn the_empty_stage_has_no_look() {
    let stage = flat(64, 32, STAGE);
    let look = seen(&stage, &stage);
    assert_eq!(look, Look::default());
    assert_eq!(differs(&stage, &stage), 0.0);
}

#[test]
fn thresholds_stand_over_the_noise() {
    let quiet = Thresholds::over(0.0);
    assert_eq!((quiet.faint, quiet.body), (FAINT, BODY));
    let noisy = Thresholds::over(0.05);
    assert!(near(noisy.faint, FAINT + 0.1, 1e-6) && near(noisy.body, 2.0 * noisy.faint, 1e-6));
    let mut other = flat(8, 8, STAGE);
    other.put(3, 3, [STAGE[0] + 51, STAGE[1], STAGE[2], 255]);
    assert!(near(differs(&flat(8, 8, STAGE), &other), 0.2, 1e-6));
}

#[test]
fn what_differs_faintly_is_covered_and_what_differs_strongly_is_the_body() {
    let stage = flat(100, 50, STAGE);
    let mut effect = stage.clone();
    // 10/255 a channel: over the faint threshold, under the body's.
    rect(&mut effect, [10, 10, 40, 20], [STAGE[0] + 10, STAGE[1] + 10, STAGE[2] + 10]);
    rect(&mut effect, [20, 15, 20, 10], [240, 200, 60]);
    let look = seen(&effect, &stage);
    assert!(near(look.coverage, 800.0 / 5000.0, 1e-6), "{}", look.coverage);
    assert!(near(look.body, 200.0 / 5000.0, 1e-6), "{}", look.body);
    assert_eq!(look.bounds, Some([20, 15, 20, 10]));
    let extent = look.extent.unwrap();
    assert!(near(extent[0], 2.0, 1e-4) && near(extent[1], 1.0, 1e-4) && near(look.thick, 1.0, 1e-4), "{extent:?} {}", look.thick);
    // A difference under the faint threshold (4/255 here) is nothing.
    let mut barely = stage.clone();
    rect(&mut barely, [0, 0, 100, 50], [STAGE[0] + 4, STAGE[1], STAGE[2]]);
    assert_eq!(seen(&barely, &stage).coverage, 0.0);
}

#[test]
fn its_light_on_the_ground_is_covered_but_is_not_its_body() {
    let empty = flat(100, 50, [20, 20, 24]);
    // Its light alone makes a wide patch of the ground far brighter; the effect is a square in it.
    let mut lit = empty.clone();
    rect(&mut lit, [10, 20, 80, 30], [120, 90, 50]);
    let mut effect = lit.clone();
    rect(&mut effect, [40, 10, 20, 20], ORANGE);
    let thresholds = Thresholds::over(0.0);
    let mask = body(&effect, &lit, &thresholds);
    let look = measure(&effect, &empty, &lit, &mask, &mask, None, &thresholds, 0.1);
    assert_eq!(look.bounds, Some([40, 10, 20, 20]));
    assert!(near(look.body, 400.0 / 5000.0, 1e-6));
    // The patch and the part of the square above it.
    assert!(near(look.coverage, (2400.0 + 200.0) / 5000.0, 1e-6), "{}", look.coverage);
    assert!(look.brightness > 0.0);
}

#[test]
fn the_box_leaves_out_stray_sparks() {
    let stage = flat(120, 80, STAGE);
    let mut effect = stage.clone();
    rect(&mut effect, [40, 20, 40, 40], ORANGE);
    for (x, y) in [(2, 3), (117, 70), (100, 5)] {
        effect.put(x, y, [255, 255, 200, 255]);
    }
    let look = seen(&effect, &stage);
    assert_eq!(look.bounds, Some([40, 20, 40, 40]));
    assert!(near(look.body, 1603.0 / 9600.0, 1e-6));
    // A ball with a long thin trail: its box is the trail's, its thickness the ball's.
    let mut shot = stage.clone();
    rect(&mut shot, [70, 30, 30, 30], ORANGE);
    for k in 0..60 {
        rect(&mut shot, [10 + k, 70 - k / 2, 1, 4], ORANGE);
    }
    let look = seen(&shot, &stage);
    assert!(look.extent.unwrap()[1] > 4.0 && near(look.thick, 3.0, 0.01), "{:?} {}", look.extent, look.thick);
}

#[test]
fn luminance_and_clipping_are_the_bodys() {
    let stage = flat(40, 20, [0, 0, 0]);
    let mut effect = stage.clone();
    rect(&mut effect, [0, 0, 10, 20], [255, 255, 255]);
    rect(&mut effect, [10, 0, 10, 20], [255, 120, 0]);
    let look = seen(&effect, &stage);
    assert!(near(look.clipped, 0.5, 1e-6) && near(look.hot, 1.0, 1e-6), "{} {}", look.clipped, look.hot);
    // White is 1; (255, 120, 0) is 0.2126 + 0.7152 * 0.1878 = 0.347 in linear light.
    assert!(near(look.luma, (1.0 + 0.347) / 2.0, 0.005), "{}", look.luma);
    assert!(near(look.luma_p99, 1.0, 1e-4));
    // The heart of a warm flash as the tone map leaves it is white-out, and hot.
    let mut flash = stage.clone();
    rect(&mut flash, [0, 0, 20, 20], [253, 244, 229]);
    let look = seen(&flash, &stage);
    assert_eq!((look.clipped, look.hot), (1.0, 1.0));
    // Pale, but not white: neither.
    let mut pale = stage.clone();
    rect(&mut pale, [0, 0, 20, 20], [TOP - 1, 230, WHITE - 1]);
    let look = seen(&pale, &stage);
    assert_eq!((look.clipped, look.hot), (0.0, 0.0));
}

#[test]
fn hue_and_saturation_tell_orange_fire_from_pink() {
    let stage = flat(40, 40, [10, 10, 12]);
    let colour = |rgb: [u8; 3]| {
        let mut effect = stage.clone();
        rect(&mut effect, [10, 10, 20, 20], rgb);
        seen(&effect, &stage)
    };
    let orange = colour(ORANGE);
    assert!(near(orange.hue.unwrap(), 30.6, 1.0) && orange.saturation > 0.9 && orange.fire == 1.0, "{orange:?}");
    // Orange with a channel at the top is driven flat; a shade under the top it is fire as it should be.
    assert!(pink(&orange) && !pink(&colour([TOP - 1, 137, 20])));
    let salmon = colour([250, 128, 114]);
    assert!(near(salmon.hue.unwrap(), 6.2, 1.0) && near(salmon.saturation, 0.544, 0.01), "{salmon:?}");
    let blue = colour([60, 120, 255]);
    assert!(near(blue.hue.unwrap(), 221.5, 1.0) && blue.fire == 0.0);
    // Fire with a washed-out heart: orange round a large pale pink middle. Its bright part is the
    // middle, and it reads pink; all orange with a small white core does not.
    let mut washed = stage.clone();
    rect(&mut washed, [4, 4, 32, 32], [200, 70, 10]);
    rect(&mut washed, [10, 10, 20, 20], [255, 190, 180]);
    let look = seen(&washed, &stage);
    assert!(look.fire >= FIRE_SHARE && look.saturation < PINK_SATURATION && pink(&look), "{look:?}");
    // Fire driven into the top of the display: saturated still, but flat red where a channel clips.
    let mut driven = stage.clone();
    rect(&mut driven, [4, 4, 32, 32], [255, 60, 20]);
    let look = seen(&driven, &stage);
    assert!(look.saturation > 0.9 && look.hot == 1.0 && pink(&look), "{look:?}");
    // Pale smoke with no fire in it is not pink fire, pale as it is.
    let smoke = colour([200, 190, 180]);
    assert!(smoke.saturation < PINK_SATURATION && !pink(&smoke), "{smoke:?}");
}

#[test]
fn contrast_is_how_far_it_looks_from_what_is_behind_it() {
    let over = |stage: [u8; 3], rgb: [u8; 3]| {
        let stage = flat(40, 40, stage);
        let mut effect = stage.clone();
        rect(&mut effect, [10, 10, 20, 20], rgb);
        seen(&effect, &stage)
    };
    let white = over([0, 0, 0], [255, 255, 255]);
    assert!(near(white.contrast, 1.0, 0.01) && near(white.footprint, 0.25, 1e-6), "{}", white.contrast);
    // Pale smoke over a pale sky stands out far less than over the night.
    let (day, night) = (over([190, 180, 160], [150, 145, 140]), over([12, 12, 16], [150, 145, 140]));
    assert!(day.contrast < 0.15 && night.contrast > 0.5, "{} {}", day.contrast, night.contrast);
    // Orange over tan earth as light as it is still stands out, by its colour.
    let fire = over([186, 160, 120], [255, 140, 20]);
    assert!(fire.contrast > 0.12, "{}", fire.contrast);
}

#[test]
fn contrast_is_taken_over_the_footprint_it_is_given() {
    // Its body over the night, measured over the day where almost nothing of it shows.
    let stage = flat(40, 40, [190, 180, 160]);
    let mut effect = stage.clone();
    rect(&mut effect, [10, 10, 20, 20], [196, 186, 166]);
    let thresholds = Thresholds::over(0.0);
    let mask = body(&effect, &stage, &thresholds);
    let footprint: Vec<bool> = (0..1600).map(|i| (10..30).contains(&(i % 40)) && (10..30).contains(&(i / 40))).collect();
    let look = measure(&effect, &stage, &stage, &mask, &footprint, None, &thresholds, 0.1);
    assert_eq!(look.body, 0.0);
    assert!(near(look.footprint, 0.25, 1e-6) && look.contrast > 0.0 && look.contrast < 0.03, "{}", look.contrast);
}

#[test]
fn a_cut_is_hard_and_a_fade_is_soft() {
    let stage = flat(160, 120, [10, 10, 12]);
    let mut hard = stage.clone();
    blob(&mut hard, [80.0, 60.0], 40.0, ORANGE, 0.0);
    let look = seen(&hard, &stage);
    assert!(look.edge.hard > 0.95 && look.edge.border == 0.0, "{:?}", look.edge);
    // A round thing's underside is level for a short way only.
    assert!(look.edge.line < CUT_SHARE, "{:?}", look.edge);

    let mut soft = stage.clone();
    blob(&mut soft, [80.0, 60.0], 50.0, ORANGE, 1.0);
    let look = seen(&soft, &stage);
    assert!(look.edge.hard < 0.05 && look.edge.line == 0.0, "{:?}", look.edge);

    // The same fade cut off level where it meets the ground.
    let mut cut = soft.clone();
    rect(&mut cut, [0, 70, 160, 50], [10, 10, 12]);
    let look = seen(&cut, &stage);
    assert!(look.edge.line > 0.8 && look.edge.line_pixels >= CUT_PIXELS, "{:?}", look.edge);
    assert!(look.edge.hard > 0.2 && look.edge.hard < 0.6, "{:?}", look.edge);
}

#[test]
fn the_pictures_border_cutting_it_is_told() {
    let stage = flat(100, 60, [10, 10, 12]);
    let mut effect = stage.clone();
    rect(&mut effect, [70, 0, 30, 40], ORANGE);
    let look = seen(&effect, &stage);
    // 30 + 40 - 1 pixels of it on the border; 29 + 39 steps of outline inside the picture.
    assert!(near(look.edge.border, 69.0 / (69.0 + 68.0), 0.02), "{:?}", look.edge);
}

#[test]
fn grain_is_speckle_inside_the_body() {
    let stage = flat(80, 80, [10, 10, 12]);
    let mut smooth = stage.clone();
    blob(&mut smooth, [40.0, 40.0], 36.0, ORANGE, 1.0);
    assert!(seen(&smooth, &stage).grain < 0.01, "{}", seen(&smooth, &stage).grain);
    // Every other pixel 24/255 darker: a dither.
    let mut speckled = smooth.clone();
    for y in 0..80 {
        for x in 0..80 {
            if (x + y) % 2 == 0 {
                let p = speckled.get(x, y);
                speckled.put(x, y, [p[0].saturating_sub(24), p[1].saturating_sub(24), p[2].saturating_sub(24), 255]);
            }
        }
    }
    let look = seen(&speckled, &stage);
    assert!(look.grain > GRAIN, "{}", look.grain);
    // Thin cracks and sparks have no inside: detail, not grain.
    let mut cracks = stage.clone();
    for y in (10..70).step_by(6) {
        rect(&mut cracks, [10, y, 60, 2], ORANGE);
    }
    assert_eq!(seen(&cracks, &stage).grain, 0.0);
}

fn sample(body: f32) -> Look {
    Look { body, coverage: body * 2.0, brightness: body, ..Look::default() }
}

fn filmed(bodies: &[f32]) -> Series {
    Series { backdrop: "dark", film: Some(30), samples: bodies.iter().enumerate().map(|(k, b)| (k as f32 / 30.0, sample(*b))).collect(), pops: Vec::new() }
}

#[test]
fn motion_times_the_rise_and_the_fall() {
    // Up over 3 frames, held, down over 10 frames.
    let mut bodies = vec![0.02, 0.1, 0.18, 0.2, 0.2, 0.2];
    bodies.extend((1..=10).map(|k| (0.2 * (1.0 - k as f32 / 10.0) - 0.001).max(0.0)));
    let motion = motion(&filmed(&bodies), Some(1.0), None);
    assert!(near(motion.peak, 0.2, 1e-6) && near(motion.peak_age, 3.0 / 30.0, 1e-6));
    // 0.18 is the first at 80 % of the peak; the last at 80 % is frame 6 (0.179), and frame 14
    // (0.019) the first at 10 %.
    assert!(near(motion.attack.unwrap(), 2.0 / 30.0, 1e-6), "{:?}", motion.attack);
    assert!(near(motion.decay.unwrap(), 8.0 / 30.0, 1e-4), "{:?}", motion.decay);
    // The first frames' falls are the flash's; after it, each frame takes a tenth.
    let pop = motion.pop.unwrap();
    assert!(near(pop.share, 0.1, 1e-4) && pop.age > FLASH, "{pop:?}");
    assert!(motion.flicker.unwrap() < 0.05, "{:?}", motion.flicker);
    assert_eq!(motion.tail, Some(0.0));
    assert!(motion.whiteout.is_none() && motion.pink.is_none());
}

#[test]
fn a_body_gone_in_one_frame_is_a_pop_unless_it_is_let_go() {
    let bodies = [0.1, 0.2, 0.2, 0.2, 0.2, 0.2, 0.2, 0.2, 0.19, 0.18, 0.0, 0.0];
    let popped = motion(&filmed(&bodies), Some(1.0), None);
    let pop = popped.pop.unwrap();
    assert!(near(pop.share, 0.9, 1e-4) && near(pop.age, 10.0 / 30.0, 1e-6) && near(pop.from, 0.18, 1e-6) && pop.to == 0.0, "{pop:?}");
    assert!(popped.let_go.is_none());
    // A flash going in its first fifth of a second is meant to: the fall after it is what counts.
    let flashed = motion(&filmed(&[0.5, 0.5, 0.5, 0.1, 0.1, 0.1, 0.1, 0.1, 0.08, 0.06, 0.03, 0.0]), Some(1.0), None);
    assert!(near(flashed.pop.unwrap().share, 0.06, 1e-4), "{:?}", flashed.pop);
    // The same drop as it is let go (a shot that struck at 0.32 s): by design.
    let struck = motion(&filmed(&bodies), Some(1.0), Some(0.32));
    assert!(near(struck.let_go.unwrap().share, 0.9, 1e-4), "{:?}", struck.let_go);
    assert!(struck.pop.unwrap().share < 0.1, "{:?}", struck.pop);
    // Still whole at its last frame, and it ends there: gone at once.
    let whole = [0.1, 0.2, 0.2, 0.2, 0.2, 0.2, 0.2, 0.2, 0.2];
    let cut = motion(&filmed(&whole), Some(9.0 / 30.0), None);
    let pop = cut.pop.unwrap();
    assert!(near(pop.share, 1.0, 1e-6) && near(pop.age, 9.0 / 30.0, 1e-6), "{pop:?}");
    assert!(near(cut.decay.unwrap(), 1.0 / 30.0, 1e-6));
    // One kept as long as its player likes does not end.
    assert!(motion(&filmed(&whole), None, None).pop.is_none());
}

#[test]
fn a_sheets_ages_time_no_flicker_and_pops_only_where_they_were_looked_for() {
    let samples = vec![(0.1, sample(0.2)), (0.5, sample(0.0)), (1.0, sample(0.0))];
    let mut series = Series { backdrop: "bright", film: None, samples, pops: Vec::new() };
    let unprobed = motion(&series, Some(1.2), None);
    assert!(unprobed.pop.is_none() && unprobed.flicker.is_none());
    assert!(near(unprobed.decay.unwrap(), 0.4, 1e-6));
    // The gap it falls over is the one to look into; the gaps it does not fall over are not.
    assert_eq!(suspects(&series.samples, Some(1.2)), vec![(0.1, 0.2, 0.5, 0.0)]);
    series.pops = vec![Drop { share: 0.9, age: 0.4, from: 0.19, to: 0.01 }];
    assert_eq!(motion(&series, Some(1.2), None).pop, Some(series.pops[0]));
    // Found where it is let go, it is the let-go's.
    let struck = motion(&series, Some(1.2), Some(0.39));
    assert!(struck.pop.is_none() && struck.let_go == Some(series.pops[0]));
}

#[test]
fn a_pop_may_hide_where_the_body_falls_far_between_two_ages() {
    let ages = |bodies: &[f32]| bodies.iter().enumerate().map(|(k, b)| (k as f32 * 0.2, sample(*b))).collect::<Vec<_>>();
    // A slow death: no gap falls by enough of the peak.
    assert_eq!(suspects(&ages(&[0.2, 0.15, 0.1, 0.05, 0.0]), Some(1.0)), vec![]);
    // Still large at its last age, and it ends: the gap to its end is one; the largest two.
    let gaps = suspects(&ages(&[0.3, 0.12, 0.12]), Some(0.6));
    assert_eq!(gaps.len(), 2);
    assert!(near(gaps[0].0, 0.0, 1e-6) && near(gaps[0].2, 0.2, 1e-6) && near(gaps[1].0, 0.4, 1e-6) && gaps[1].2 == 0.6 && gaps[1].3 == 0.0, "{gaps:?}");
    // One kept as long as its player likes has no end to pop at; nothing has no pops.
    assert_eq!(suspects(&ages(&[0.3, 0.3]), None), vec![]);
    assert_eq!(suspects(&ages(&[0.0, 0.0]), Some(1.0)), vec![]);
}

#[test]
fn flicker_is_the_turning_of_its_brightness() {
    let steady: Vec<f32> = (0..20).map(|k| 0.2 - k as f32 * 0.01).collect();
    assert!(motion(&filmed(&steady), None, None).flicker.unwrap() < 1e-4);
    let strobe: Vec<f32> = (0..20).map(|k| if k % 2 == 0 { 0.2 } else { 0.1 }).collect();
    // Each frame turns by twice the swing of 0.1: 0.2 / 2 / 0.2.
    assert!(near(motion(&filmed(&strobe), None, None).flicker.unwrap(), 0.5, 1e-4));
}

#[test]
fn the_tail_is_what_lingers_faintly_after_the_body() {
    let mut series = filmed(&[0.1, 0.2, 0.1, 0.0, 0.0, 0.0, 0.0, 0.0]);
    for k in 3..7 {
        series.samples[k].1.coverage = 0.01;
    }
    let motion = motion(&series, Some(8.0 / 30.0), None);
    assert!(near(motion.body_until.unwrap(), 2.0 / 30.0, 1e-6) && near(motion.tail.unwrap(), 4.0 / 30.0, 1e-6), "{motion:?}");
}

#[test]
fn a_whiteout_is_held_longer_than_a_flash() {
    let white = |frames: usize| {
        let mut series = filmed(&[0.2; 12]);
        for sample in &mut series.samples[..frames] {
            sample.1.clipped = 0.6;
        }
        motion(&series, None, None).whiteout
    };
    assert!(white(0).is_none());
    // Three frames: a flash, a tenth of a second.
    let flash = white(3).unwrap();
    assert!(near(flash.seconds, 0.1, 1e-4) && flash.seconds < SUSTAINED);
    assert!(white(6).unwrap().seconds >= SUSTAINED);
    // Clipped, but a speck of the picture: not a white-out.
    let mut small = filmed(&[0.01; 12]);
    small.samples.iter_mut().for_each(|s| s.1.clipped = 0.9);
    assert!(motion(&small, None, None).whiteout.is_none());
}

fn picture(age: f32, backdrop: &'static str, look: Look) -> Picture {
    Picture { age, backdrop, look }
}

fn context(quality: &str) -> Context<'_> {
    Context { quality, size: 1.0, moving: false, hides: false, until: None, ends: Some(1.0), span: 1.0 }
}

/// A body 20 % of the picture, 2 m across (its reach 1 m), readable, on both backdrops at 0.1 s.
fn sound() -> Look {
    Look { body: 0.2, coverage: 0.3, extent: Some([2.0, 2.0]), bounds: Some([10, 10, 100, 100]), luma: 0.4, contrast: 0.4, footprint: 0.2, ..Look::default() }
}

fn judged(quality: &str, context: &Context, looks: [Look; 2], film: Option<Series>) -> Report {
    let pictures = vec![picture(0.1, "dark", looks[0].clone()), picture(0.1, "bright", looks[1].clone())];
    let [dark, bright] = looks;
    let series = vec![
        film.unwrap_or(Series { backdrop: "dark", film: None, samples: vec![(0.1, dark)], pops: Vec::new() }),
        Series { backdrop: "bright", film: None, samples: vec![(0.1, bright)], pops: Vec::new() },
    ];
    let _ = quality;
    Report::new(context, Thresholds::over(0.0), 0.0, pictures, series)
}

fn codes(report: &Report) -> Vec<(&'static str, Option<&'static str>)> {
    report.findings.iter().map(|f| (f.code, f.backdrop)).collect()
}

#[test]
fn a_sound_effect_raises_nothing() {
    let report = judged("high", &context("high"), [sound(), sound()], None);
    assert_eq!(codes(&report), vec![]);
    assert!(near(report.reach.unwrap(), 1.0, 1e-6) && near(report.area, 0.2, 1e-6) && near(report.light, 0.4, 1e-6));
    assert!(report.readable.iter().map(|r| r.backdrop).eq(["dark", "bright"]));
    assert!(report.readable.iter().all(|r| near(r.contrast, 0.4, 1e-6) && near(r.area, 0.2, 1e-6)));
}

#[test]
fn nothing_showing_is_empty() {
    let report = judged("low", &context("low"), [Look::default(), sound()], None);
    assert_eq!(codes(&report), vec![("empty", Some("dark"))]);
    assert!(report.findings[0].message.contains("nothing of it shows") && report.findings[0].quality == "low");
    let faint = Look { coverage: 0.05, ..Look::default() };
    let report = judged("low", &context("low"), [faint.clone(), faint], None);
    assert_eq!(codes(&report), vec![("empty", Some("dark")), ("empty", Some("bright"))]);
    assert!(report.findings[0].message.contains("only a faint difference"));
}

#[test]
fn lost_on_one_backdrop_is_told_from_dim_on_both() {
    // What is left of a body of 20 % of the picture, and how it stands where that body was.
    let dim = |body: f32, contrast: f32| Look { body, contrast, ..sound() };
    let report = judged("high", &context("high"), [sound(), dim(0.01, 0.03)], None);
    assert_eq!(codes(&report), vec![("lost-on-bright", Some("bright"))]);
    let report = judged("high", &context("high"), [dim(0.01, 0.03), sound()], None);
    assert_eq!(codes(&report), vec![("lost-on-dark", Some("dark"))]);
    // Faint on both: neither is far below the other.
    assert_eq!(codes(&judged("high", &context("high"), [dim(0.01, 0.05), dim(0.01, 0.04)], None)), vec![]);
    // Much smaller by day, but what is there stands out: fire by day.
    assert_eq!(codes(&judged("high", &context("high"), [sound(), dim(0.01, READABLE + 0.01)], None)), vec![]);
    // Low contrast over the night's wide glow, but most of its body is there by day too.
    assert_eq!(codes(&judged("high", &context("high"), [sound(), dim(0.2 * LOST_RATIO + 0.01, 0.03)], None)), vec![]);
}

#[test]
fn its_size_is_held_to_its_files() {
    let sized = |size: f32, moving: bool| {
        let context = Context { size, moving, ..context("high") };
        codes(&judged("high", &context, [sound(), sound()], None))
    };
    // Its body reaches 1 m: a file saying 0.3 m to 2 m is near enough.
    assert_eq!(sized(0.3, false), vec![]);
    assert_eq!(sized(2.0, false), vec![]);
    assert_eq!(sized(5.0, false), vec![("size-mismatch", None)]);
    assert_eq!(sized(0.2, false), vec![("size-mismatch", None)]);
    // A flying one is as thick as its ball, not as tall as its box with the trail in it.
    let flying = |size: f32| {
        let look = Look { thick: 2.0, extent: Some([9.0, 6.0]), ..sound() };
        let context = Context { size, moving: true, until: Some(1.0), ..context("high") };
        codes(&judged("high", &context, [look.clone(), look], None))
    };
    assert_eq!(flying(0.25), vec![]);
    assert_eq!(flying(0.15), vec![("size-mismatch", None)]);
    assert_eq!(flying(3.0), vec![("size-mismatch", None)]);
}

#[test]
fn pops_and_whiteouts_and_tails_are_found_in_the_film() {
    let mut film = filmed(&[0.2, 0.2, 0.2, 0.2, 0.2, 0.2, 0.2, 0.0, 0.0, 0.0]);
    for sample in &mut film.samples[..6] {
        sample.1.clipped = 0.5;
    }
    let report = judged("high", &context("high"), [sound(), sound()], Some(film));
    assert_eq!(codes(&report), vec![("whiteout", Some("dark")), ("pop-out", Some("dark"))]);
    assert!(report.findings.iter().all(|f| f.severity == "warn" && f.age.is_some()));
    // The same drop where it ends or is let go is by design, if another effect takes over: a note.
    let mut film = filmed(&[0.2, 0.2, 0.2, 0.2, 0.2, 0.2, 0.2, 0.0, 0.0, 0.0]);
    film.samples.iter_mut().for_each(|s| s.1.coverage = 0.0);
    let handed = Context { until: Some(7.0 / 30.0), ..context("high") };
    assert!(7.0 / 30.0 > FLASH);
    let report = judged("high", &handed, [sound(), sound()], Some(film));
    assert_eq!(codes(&report), vec![("pop-out", Some("dark"))]);
    assert_eq!(report.findings[0].severity, "note");
    // A drop just under the threshold is a quick death, not a pop.
    let gentle = filmed(&[0.2, 0.2, 0.2 * (1.0 - POP + 0.02), 0.07, 0.03, 0.0]);
    assert_eq!(codes(&judged("high", &context("high"), [sound(), sound()], Some(gentle))), vec![]);
    // A second and more of faint remainder after the body, most of the time it is drawn for.
    let mut long = filmed(&[0.2; 6]);
    long.samples.extend((6..60).map(|k| (k as f32 / 30.0, Look { coverage: 0.02, ..Look::default() })));
    let context = Context { ends: Some(2.0), span: 2.0, ..context("high") };
    let report = judged("high", &context, [sound(), sound()], Some(long));
    assert!(codes(&report).contains(&("long-tail", Some("dark"))), "{:?}", codes(&report));
    assert_eq!(report.findings.iter().find(|f| f.code == "long-tail").unwrap().severity, "note");
}

#[test]
fn a_cut_by_the_ground_and_grain_are_found_in_the_pictures() {
    let cut = Look { edge: Edge { hard: 0.4, line: 0.8, line_pixels: 80.0, dark: 0.0, border: 0.0 }, ..sound() };
    assert_eq!(codes(&judged("high", &context("high"), [sound(), cut.clone()], None)), vec![("hard-edge", Some("bright"))]);
    let short = Look { edge: Edge { hard: 0.4, line: 0.8, line_pixels: CUT_PIXELS - 1.0, dark: 0.0, border: 0.0 }, ..sound() };
    assert_eq!(codes(&judged("high", &context("high"), [sound(), short], None)), vec![]);
    // The longest cut may be too little of a wide body while a shorter one cuts a small body flat.
    let wide = Look { edge: Edge { hard: 0.4, line: CUT_SHARE - 0.05, line_pixels: 120.0, dark: 0.0, border: 0.0 }, ..sound() };
    let report = Report::new(
        &context("high"),
        Thresholds::over(0.0),
        0.0,
        vec![picture(0.1, "bright", cut.clone()), picture(0.5, "bright", wide)],
        vec![Series { backdrop: "bright", film: None, samples: vec![(0.1, cut.clone())], pops: Vec::new() }],
    );
    assert_eq!(report.findings.iter().map(|f| (f.code, f.age)).collect::<Vec<_>>(), vec![("hard-edge", Some(0.1))]);
    let framed = Look { edge: Edge { border: 0.3, ..Edge::default() }, ..sound() };
    let report = judged("high", &context("high"), [framed, sound()], None);
    assert_eq!(codes(&report), vec![("cut-by-frame", Some("dark"))]);
    assert_eq!(report.findings[0].severity, "note");
    let grainy = Look { grain: GRAIN + 0.01, ..sound() };
    assert_eq!(codes(&judged("high", &context("high"), [grainy, sound()], None)), vec![("grain", Some("dark"))]);
}

#[test]
fn a_lower_quality_far_smaller_or_dimmer_than_high_has_drifted() {
    let at = |quality: &str, body: f32, luma: f32| {
        let look = Look { body, luma, footprint: body, ..sound() };
        judged(quality, &context(quality), [look.clone(), look], None)
    };
    let mut reports = vec![at("low", 0.08, 0.4), at("medium", 0.19, 0.2), at("high", 0.2, 0.4), at("max", 0.2, 0.4)];
    drift(&mut reports);
    let drifted: Vec<(&str, bool)> = reports.iter().map(|r| (r.quality.as_str(), r.findings.iter().any(|f| f.code == "quality-drift"))).collect();
    assert_eq!(drifted, vec![("low", true), ("medium", true), ("high", false), ("max", false)]);
    assert!(reports[0].findings[0].message.contains("the size") && reports[1].findings[0].message.contains("as bright"));
    // Near enough is not drift; one with nothing to show is `empty`, not drift.
    let mut near_enough = vec![at("low", 0.2 * DRIFT_SIZE + 0.01, 0.4 * DRIFT_LIGHT + 0.01), at("medium", 0.0, 0.0), at("high", 0.2, 0.4)];
    drift(&mut near_enough);
    assert!(near_enough.iter().all(|r| r.findings.iter().all(|f| f.code != "quality-drift")));
}

#[test]
fn findings_alike_at_several_qualities_are_said_once() {
    let finding = |severity, code, quality: &str, backdrop| Finding { severity, code, source: "measured", message: format!("{code} at {quality}"), quality: quality.into(), milder: None, layer: None, backdrop, age: None, target: None };
    let all = [
        finding("note", "long-tail", "low", Some("dark")),
        finding("warn", "empty", "low", Some("dark")),
        finding("warn", "empty", "medium", Some("dark")),
        finding("warn", "empty", "low", Some("bright")),
        finding("note", "long-tail", "high", Some("dark")),
    ];
    let merged = merged(all.iter());
    let said: Vec<(&str, &str, Option<&str>)> = merged.iter().map(|f| (f.code, f.quality.as_str(), f.backdrop)).collect();
    // Warnings first.
    assert_eq!(said, vec![("empty", "low, medium", Some("dark")), ("empty", "low", Some("bright")), ("long-tail", "low, high", Some("dark"))]);
    assert_eq!(merged[0].message, "empty at low");
    assert!(merged.iter().all(|f| f.milder.is_none()), "each as severe wherever it was found");
}

#[test]
fn a_note_at_one_quality_never_hides_a_warning_at_another() {
    let finding = |severity, quality: &str, backdrop| Finding { severity, code: "pop-out", source: "measured", message: format!("{severity} at {quality}"), quality: quality.into(), milder: None, layer: None, backdrop, age: None, target: None };
    // A note at low and medium (where it ends), a warning at high and max (in the middle of its life).
    let all = [
        finding("note", "low", Some("dark")),
        finding("note", "medium", Some("dark")),
        finding("warn", "high", Some("dark")),
        finding("note", "high", Some("dark")),
        finding("warn", "max", Some("dark")),
        finding("note", "max", Some("bright")),
    ];
    let merged = merged(all.iter());
    assert_eq!(merged.len(), 2);
    let stands = &merged[0];
    assert_eq!((stands.severity, stands.quality.as_str(), stands.backdrop), ("warn", "high, max", Some("dark")), "the most severe, at the qualities that raised it");
    assert_eq!(stands.message, "warn at high", "in the warning's words");
    assert_eq!(stands.milder.as_deref(), Some("note at low, medium, high"));
    assert_eq!(serde_json::to_value(stands).unwrap()["milder"], "note at low, medium, high");
    // Whichever comes first.
    let reversed = super::merged(all.iter().rev());
    assert_eq!((reversed[0].severity, reversed[0].quality.as_str(), reversed[0].milder.as_deref()), ("warn", "max, high", Some("note at high, medium, low")));
    // One that is a note everywhere stays one, and says nothing of milder.
    assert_eq!((merged[1].severity, merged[1].quality.as_str(), merged[1].milder.clone()), ("note", "max", None));
    assert!(serde_json::to_value(&merged[1]).unwrap().get("milder").is_none());
    assert_eq!(counts(&merged), (1, 1));
}

#[test]
fn only_one_held_to_the_bar_fails_on_a_warning_or_on_what_is_over_budget() {
    assert!(passes(3, 2, false), "while iterating, whatever is found");
    assert!(passes(0, 0, true));
    assert!(!passes(1, 0, true) && !passes(0, 1, true));
}

#[test]
fn a_dark_rim_all_round_is_an_outline_and_one_dark_side_is_not() {
    let stage = flat(200, 200, STAGE);
    // A pale puff cut out with a dark line round it.
    let mut outlined = stage.clone();
    blob(&mut outlined, [100.0, 100.0], 60.0, [40, 38, 34], 0.0);
    blob(&mut outlined, [100.0, 100.0], 57.0, [190, 184, 170], 0.0);
    let look = seen(&outlined, &stage);
    assert!(look.edge.dark > OUTLINED, "{}", look.edge.dark);
    // The same puff fading out, and one whose lower side is in its own shade.
    let mut soft = stage.clone();
    blob(&mut soft, [100.0, 100.0], 60.0, [190, 184, 170], 0.5);
    assert!(seen(&soft, &stage).edge.dark < 0.05);
    let mut shaded = stage.clone();
    blob(&mut shaded, [100.0, 100.0], 60.0, [40, 38, 34], 0.0);
    blob(&mut shaded, [100.0, 92.0], 52.0, [190, 184, 170], 0.2);
    assert!(seen(&shaded, &stage).edge.dark < OUTLINED, "{}", seen(&shaded, &stage).edge.dark);
}

#[test]
fn a_picture_turned_one_colour_is_a_flood() {
    let stage = flat(100, 100, STAGE);
    let mut blue = stage.clone();
    rect(&mut blue, [0, 0, 100, 70], [40, 60, 180]);
    let look = seen(&blue, &stage);
    assert!(near(look.flood, 0.7, 0.01), "{}", look.flood);
    // As much of it, half one hue and half another; and brighter, but of no colour.
    let mut two = stage.clone();
    rect(&mut two, [0, 0, 100, 35], [40, 60, 180]);
    rect(&mut two, [0, 35, 100, 35], [200, 60, 30]);
    assert!(seen(&two, &stage).flood < FLOOD);
    let mut pale = stage.clone();
    rect(&mut pale, [0, 0, 100, 70], [190, 195, 205]);
    assert_eq!(seen(&pale, &stage).flood, 0.0);
}

#[test]
fn whoever_stands_in_it_must_be_seen_unless_it_is_meant_to_hide_them() {
    let stage = flat(100, 100, STAGE);
    let mut cloud = stage.clone();
    rect(&mut cloud, [30, 20, 40, 60], [200, 196, 190]);
    let thresholds = Thresholds::over(0.0);
    let mask = body(&cloud, &stage, &thresholds);
    let covers = |person: Option<[u32; 4]>| measure(&cloud, &stage, &stage, &mask, &mask, person, &thresholds, 0.1).covers;
    assert!(near(covers(Some([40, 20, 12, 60])), 1.0, 1e-6) && near(covers(Some([25, 20, 10, 60])), 0.5, 1e-6));
    assert_eq!((covers(Some([80, 20, 12, 60])), covers(None)), (0.0, 0.0));
    // Held for half a second it is a fault, for a blow's flash it is not, and a smoke grenade's never.
    let series = |held: f32| {
        let samples = (0..15).map(|k| (k as f32 / 15.0, Look { covers: if k as f32 / 15.0 < held { 0.9 } else { 0.1 }, ..sound() })).collect();
        Series { backdrop: "dark", film: Some(15), samples, pops: Vec::new() }
    };
    let codes = |held: f32, hides: bool| {
        let report = judged("high", &Context { hides, ..context("high") }, [sound(), sound()], Some(series(held)));
        report.findings.iter().filter(|f| f.code == "covers-body").count()
    };
    assert_eq!((codes(0.5, false), codes(0.1, false), codes(0.5, true)), (1, 0, 0));
}
