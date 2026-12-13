//! Regressions for passes: counted and timed, the scene drawn at its render scale and upscaled, the
//! eye adapting, and depth of field.

use super::*;

#[test]
fn passes_are_counted_and_timed() {
    let Some(mut renderer) = renderer(64) else { return };
    let renderer = &mut renderer;
    renderer.capture_errors();
    let boxes = boxes();
    let frame = Frame { boxes: &boxes, ..frame(&[]) };
    let mut timed = None;
    for _ in 0..6 {
        renderer.draw(&frame).expect("draws");
        renderer.finish().expect("finishes");
        if let Some(timings) = renderer.gpu_timings() {
            timed = Some(timings.clone());
        }
    }
    let stats = renderer.frame_stats();
    let scene = stats.passes.iter().find(|p| p.pass == "scene").expect("the scene pass is counted");
    // Both boxes in one instanced draw (12 triangles each), and the sky.
    assert!(scene.draws >= 2 && scene.triangles >= 25 && scene.instances >= 3, "{scene:?}");
    assert!(stats.passes.iter().any(|p| p.pass == "composite" && p.draws == 1), "{stats:?}");
    assert_eq!((stats.size, stats.output), ((64, 64), (64, 64)));
    if renderer.gpu_timed() {
        let timings = timed.expect("timestamps came back within a few frames");
        let scene = timings.passes.iter().find(|p| p.pass == "scene").expect("the scene pass is timed");
        assert!(scene.ms.is_finite() && scene.ms >= 0.0 && timings.total_ms >= scene.ms, "{timings:?}");
        assert!(timings.passes.iter().any(|p| p.pass == "composite"), "{timings:?}");
    } else {
        assert!(timed.is_none());
    }
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
}

#[test]
fn render_scale_draws_the_scene_at_its_share_and_upscales() {
    let Some(mut renderer) = renderer(64) else { return };
    let renderer = &mut renderer;
    renderer.capture_errors();
    let boxes = boxes();
    let frame = Frame { boxes: &boxes, ..frame(&[]) };
    let native = renderer.render_image(&frame).expect("draws");
    for scale in [0.5, 1.5] {
        let settings = Settings { render_scale: scale, ..renderer.settings() };
        pollster::block_on(renderer.set_settings(settings));
        let side = (64.0 * scale) as u32;
        assert_eq!(renderer.render_size(), (side, side));
        let image = renderer.render_image(&frame).expect("draws a still");
        assert_eq!(image.len(), native.len());
        let difference = mean_difference(&image, &native);
        assert!(difference < 10.0, "scale {scale}: {difference} from the native picture");
        renderer.draw(&frame).expect("draws a real-time frame");
        let drawn = renderer.read_image().expect("reads back");
        assert!(mean_difference(&drawn, &native) < 10.0, "scale {scale}, real time");
        assert_eq!(renderer.frame_stats().size, (side, side));
        assert!(renderer.frame_stats().passes.iter().any(|p| p.pass == "upscale"));
    }
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
}

#[test]
fn the_eye_adapts_where_the_tier_can() {
    let Some(mut renderer) = renderer(32) else { return };
    let renderer = &mut renderer;
    renderer.capture_errors();
    let mut lighting = Lighting::default();
    lighting.grade.exposure -= 3.0;
    let boxes = boxes();
    let dark = Frame { boxes: &boxes, lighting, ..frame(&[]) };
    let adapted = renderer.render_image(&dark).expect("draws");
    let fixed =
        renderer.render_image(&Frame { lens: Lens { exposure: Exposure::OFF, focus: None }, ..dark }).expect("draws");
    if renderer.tier() >= Tier::High {
        assert!(mean(&adapted) > mean(&fixed) + 5.0, "adapted {} vs fixed {}", mean(&adapted), mean(&fixed));
    } else {
        assert_eq!(adapted, fixed, "Fallback draws the grade's exposure as it is");
    }
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
}

#[test]
fn depth_of_field_blurs_what_is_out_of_focus() {
    let Some(mut renderer) = renderer(64) else { return };
    let renderer = &mut renderer;
    renderer.capture_errors();
    let boxes = boxes();
    let frame = Frame { boxes: &boxes, ..frame(&[]) };
    let sharp = renderer.render_image(&frame).expect("draws");
    let focus = Lens { focus: Some(Focus { distance: 0.5, aperture: 400.0 }), ..Lens::PLAY };
    let soft = renderer.render_image(&Frame { lens: focus, ..frame }).expect("draws");
    if renderer.caps.float {
        assert!(fine_detail(&soft, 64) < fine_detail(&sharp, 64), "depth of field softens the picture");
    }
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
}
