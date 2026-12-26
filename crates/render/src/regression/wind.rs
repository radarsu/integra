//! Regressions for what drifts on the wind (`carried.rs`): a wind that rises moves it on a little
//! quicker, never somewhere else.

use super::*;

const SIZE: u32 = 96;
const FRAME: f32 = 1.0 / 60.0;
/// How long the page has been open, seconds: what `wind * time` would throw everything by, times how
/// much the wind has risen.
const OPEN: f32 = 600.0;
/// How much a gale rises in a frame, metres a second.
const RISE: f32 = 0.15;

/// How far from the frame before each of a few frames of `weather` and a sky of `coverage` is
/// (its mean level), ten minutes after the page opened, under a wind that rises by `rise` a frame.
fn changes(renderer: &mut Renderer, weather: Weather, coverage: f32, rise: f32) -> f32 {
    let mut last: Option<Vec<u8>> = None;
    let mut most = 0.0f32;
    for n in 0..5 {
        let mut lighting = Lighting::default();
        lighting.sky.clouds.coverage = coverage;
        let camera = Camera {
            eye: [0.0, 2.0, 0.0],
            target: [0.0, 2.5, -1.0],
            fov_y: 1.1,
            near: 0.1,
            far: 200.0,
            up: Camera::UP,
        };
        let n = n as f32;
        let wind = [3.0 + rise * n, 1.0];
        let frame = Frame { camera, lighting, weather, wind, time: OPEN + n * FRAME, ..frame(&[]) };
        renderer.draw(&frame).expect("draws");
        let image = renderer.read_image().expect("reads back");
        if let Some(last) = last.replace(image.clone()) {
            most = most.max(mean_difference(&last, &image));
        }
    }
    most
}

/// A gale called ten minutes in: the clouds and the snow go on from where they were, so a frame is as
/// near the one before it as under a wind that never changes.
#[test]
fn a_rising_wind_moves_the_sky_on_and_never_throws_it() {
    let settings =
        Settings { weather: 1.0, clouds: CloudDetail::Marched, image_samples: 1, ..all_off(Settings::default()) };
    let Ok(mut renderer) = pollster::block_on(Renderer::headless(SIZE, SIZE, settings)) else {
        eprintln!("skipped: no adapter");
        return;
    };
    renderer.capture_errors();
    let snow = Weather { snow: 1.0, ..Weather::NONE };
    for (what, weather, coverage) in [("clouds", Weather::NONE, 0.6), ("snow", snow, 0.0)] {
        let steady = changes(&mut renderer, weather, coverage, 0.0);
        let rising = changes(&mut renderer, weather, coverage, RISE);
        println!(
            "{what}: a frame is {steady:.3} levels from the one before in a steady wind, {rising:.3} in a rising one"
        );
        assert!(rising <= steady * 1.25 + 0.1, "{what} thrown by the rising wind: {rising} against {steady}");
    }
}
