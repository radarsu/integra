//! How steady a picture stays while the camera moves by less than a pixel: what flicker is
//! measured by, whatever causes it.
//!
//! A surface filtered to the pixel changes a pixel smoothly as it slides under it. Over a move of
//! one pixel the pixel's light goes one way, or one way and back (an edge, a line passing). A
//! pixel that turns back again was not filtered: two faces in one plane taking turns, a layout
//! decided by a value that is a rounding error off from pixel to pixel, detail finer than a pixel,
//! a shadow's acne crawling. So a view is drawn a few times along such a move ([`sweep`]), each
//! picture is [`Steadiness::add`]ed, and what a pixel turned back beyond that first way there and
//! back is its flicker ([`Steadiness::measure`]).
//!
//! It names no cause and knows no surface: it is what a game's tools run over whole views
//! (`integra scenery --steady`), so what flickers is found before a player finds it.

use crate::Camera;
use integra_math::vec;

/// A turn of a pixel's light smaller than this (of 255) is noise (8-bit rounding, dither): not seen.
const TURN: f32 = 6.0;

/// A pixel flickers where the light it turned back adds up to this (of 255) or more.
pub const FLICKERS: f32 = 24.0;

/// The side of the tiles [`Measured::worst`] names, pixels.
const TILE: usize = 32;

/// `camera` turned in `steps` even steps to one pixel across and half of one down, for a picture
/// `height` pixels tall: the views to draw, `steps + 1` of them, the first `camera`'s own. Turned
/// and not moved, so near and far slide alike.
pub fn sweep(camera: &Camera, height: u32, steps: u32) -> Vec<Camera> {
    let ahead = vec::sub(camera.target, camera.eye);
    let reach = vec::length(ahead);
    let right = vec::normalize_or(vec::cross(ahead, camera.up), [1.0, 0.0, 0.0]);
    let up = vec::normalize_or(vec::cross(right, ahead), [0.0, 1.0, 0.0]);
    // A pixel at the middle of the picture, in metres at the target's distance.
    let pixel = 2.0 * (camera.fov_y * 0.5).tan() * reach / height.max(1) as f32;
    (0..=steps)
        .map(|k| {
            let t = pixel * k as f32 / steps.max(1) as f32;
            let aside = vec::add(vec::scale(right, t), vec::scale(up, -0.5 * t));
            Camera { target: vec::add(camera.target, aside), ..*camera }
        })
        .collect()
}

/// One pixel's light so far along a sweep.
#[derive(Clone, Copy)]
struct Seen {
    /// The light it last turned at, and the furthest it has gone since.
    from: f32,
    to: f32,
    /// Its swings, summed, and the two largest of them.
    sum: f32,
    most: [f32; 2],
}

impl Seen {
    fn swing(&mut self, by: f32) {
        self.sum += by;
        if by > self.most[0] {
            self.most = [by, self.most[0]];
        } else if by > self.most[1] {
            self.most[1] = by;
        }
    }

    fn see(&mut self, light: f32) {
        let way = self.to - self.from;
        if (light - self.to) * way >= 0.0 {
            // On the way it was going (or its first way).
            self.to = light;
        } else if (light - self.to).abs() >= TURN {
            if way.abs() >= TURN {
                self.swing(way.abs());
                self.from = self.to;
            }
            self.to = light;
        }
    }

    /// The light it turned back beyond one way there and back.
    fn flicker(mut self) -> f32 {
        let last = (self.to - self.from).abs();
        if last >= TURN {
            self.swing(last);
        }
        self.sum - self.most[0] - self.most[1]
    }
}

/// The pictures of a sweep, as they are drawn ([`sweep`]).
pub struct Steadiness {
    width: usize,
    seen: Vec<Seen>,
}

/// How steady a view was ([`Steadiness::measure`]).
pub struct Measured {
    /// The share of its pixels that flicker ([`FLICKERS`]), 0..1.
    pub share: f64,
    /// The tiles with the most of them, worst first: their corner in pixels and the share of the
    /// tile that flickers.
    pub worst: Vec<([u32; 2], f64)>,
    /// How much each pixel flickers, of 255: a grey picture, row by row.
    pub map: Vec<u8>,
}

/// How bright an RGBA pixel looks, of 255.
fn light(p: &[u8; 4]) -> f32 {
    0.2126 * f32::from(p[0]) + 0.7152 * f32::from(p[1]) + 0.0722 * f32::from(p[2])
}

/// How much fine detail an RGBA picture `width` pixels wide shows: how far each pixel's light is from
/// the mean of the four beside it, of 255, over the picture. Blur takes it away before anything
/// else, so the same view drawn moving and standing says what the move cost.
pub fn detail(width: u32, rgba: &[u8]) -> f32 {
    let width = width as usize;
    let lights: Vec<f32> = rgba.as_chunks::<4>().0.iter().map(light).collect();
    let height = lights.len() / width;
    let (mut sum, mut count) = (0.0f64, 0u32);
    for y in 1..height.saturating_sub(1) {
        for x in 1..width.saturating_sub(1) {
            let i = y * width + x;
            let beside = (lights[i - 1] + lights[i + 1] + lights[i - width] + lights[i + width]) / 4.0;
            sum += f64::from((lights[i] - beside).abs());
            count += 1;
        }
    }
    (sum / f64::from(count.max(1))) as f32
}

impl Steadiness {
    /// Of a sweep whose first picture is `rgba`, `width` pixels wide.
    pub fn new(width: u32, rgba: &[u8]) -> Steadiness {
        let seen = rgba.as_chunks::<4>().0.iter().map(|p| {
            let l = light(p);
            Seen { from: l, to: l, sum: 0.0, most: [0.0; 2] }
        });
        Steadiness { width: width as usize, seen: seen.collect() }
    }

    /// The sweep's next picture, of the same size.
    pub fn add(&mut self, rgba: &[u8]) {
        let pixels = rgba.as_chunks::<4>().0;
        assert_eq!(pixels.len(), self.seen.len(), "every picture of a sweep is of one size");
        for (seen, p) in self.seen.iter_mut().zip(pixels) {
            seen.see(light(p));
        }
    }

    /// How steady it was, `tiles` of its worst named.
    pub fn measure(&self, tiles: usize) -> Measured {
        let map: Vec<f32> = self.seen.iter().map(|s| s.flicker()).collect();
        let across = self.width.div_ceil(TILE);
        let mut counts = vec![[0u32; 2]; across * (map.len() / self.width).div_ceil(TILE)];
        for (i, &f) in map.iter().enumerate() {
            let tile = &mut counts[i / self.width / TILE * across + i % self.width / TILE];
            tile[0] += u32::from(f >= FLICKERS);
            tile[1] += 1;
        }
        let flickering: u32 = counts.iter().map(|t| t[0]).sum();
        let mut worst: Vec<([u32; 2], f64)> = counts
            .iter()
            .enumerate()
            .filter(|(_, t)| t[0] > 0)
            .map(|(k, t)| ([k % across, k / across].map(|v| (v * TILE) as u32), f64::from(t[0]) / f64::from(t[1])))
            .collect();
        worst.sort_by(|a, b| b.1.total_cmp(&a.1));
        worst.truncate(tiles);
        Measured {
            share: f64::from(flickering) / map.len().max(1) as f64,
            worst,
            map: map.iter().map(|f| f.min(255.0) as u8).collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The flicker of one pixel whose light goes through `lights`.
    fn flicker(lights: &[u8]) -> u8 {
        let mut s = Steadiness::new(1, &[lights[0]; 4]);
        for &l in &lights[1..] {
            s.add(&[l; 4]);
        }
        s.measure(1).map[0]
    }

    #[test]
    fn an_edge_and_a_line_passing_are_steady_and_what_turns_again_is_not() {
        assert_eq!(flicker(&[40, 40, 90, 140, 200, 200]), 0, "an edge");
        assert_eq!(flicker(&[200, 150, 60, 60, 120, 200]), 0, "a dark line");
        assert_eq!(flicker(&[100, 102, 99, 103, 100, 102]), 0, "rounding");
        assert_eq!(flicker(&[200, 60, 200, 60, 200, 60]), 255, "two faces taking turns");
        assert_eq!(flicker(&[100, 130, 100, 130]), 30, "one turn too many");
    }

    #[test]
    fn a_blurred_picture_shows_less_detail() {
        let grey = |light: fn(usize) -> u8| {
            (0..64).flat_map(|i| [light(i % 8), light(i % 8), light(i % 8), 255]).collect::<Vec<u8>>()
        };
        let (lines, soft, flat) =
            (grey(|x| if x % 2 == 0 { 200 } else { 100 }), grey(|x| if x % 2 == 0 { 160 } else { 140 }), grey(|_| 150));
        assert_eq!(detail(8, &flat), 0.0);
        assert!((detail(8, &lines) - 50.0).abs() < 1e-3 && (detail(8, &soft) - 10.0).abs() < 1e-3);
    }

    #[test]
    fn a_sweep_turns_by_a_pixel() {
        let camera =
            Camera { eye: [0.0; 3], target: [0.0, 0.0, -10.0], fov_y: 1.0, near: 0.1, far: 100.0, up: Camera::UP };
        let views = sweep(&camera, 500, 8);
        assert_eq!((views.len(), views[0].target), (9, camera.target));
        let pixel = 2.0 * 0.5f32.tan() * 10.0 / 500.0;
        assert!((views[8].target[0] - pixel).abs() < 1e-5 && (views[8].target[1] + 0.5 * pixel).abs() < 1e-5);
    }
}
