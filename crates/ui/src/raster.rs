//! Drawing a [`Paint`] on the CPU, for tools that must not touch a GPU (`integra ui render`).
//!
//! This is the CPU twin of the renderer's UI shader, `crates/render/src/shaders/ui.wgsl`, and the two
//! change together. Each quad covers the pixels whose centres fall in its rectangle (shapes padded
//! for their feathered edge, glyphs and images mapped texel to pixel), and each pixel is shaded
//! with the shader's maths: distance-field coverage, borders, vertical gradients mixed in sRGB,
//! rings, clock sweeps, images turned and clipped, the atlas sampled bilinearly and clamped at its
//! edges. Quads blend back to front as premultiplied alpha in linear light into an sRGB image,
//! as the renderer's UI pass does.
//!
//! Between quads the image stays in floating point, where a GPU's sRGB target is rounded after
//! each one, so where many translucent quads stack the two can differ by a shade.

use std::f32::consts::TAU;
use std::ops::Range;

use integra_math::color::{linear_to_srgb8, srgb_to_linear};

use crate::{Atlas, Paint, Quad};

/// `paint` drawn over a flat `background` (linear RGB) on the `width` × `height` screen it was
/// laid out for: opaque RGBA8, sRGB-encoded, rows top to bottom.
pub fn draw(paint: &Paint, width: u32, height: u32, background: [f32; 3]) -> Vec<u8> {
    let (width, height) = (width as usize, height as usize);
    let mut image = vec![background.map(saturate); width * height];
    for quad in paint.quads {
        draw_quad(&mut image, width, height, quad, paint.atlas);
    }
    let mut out = Vec::with_capacity(image.len() * 4);
    // Most of a UI is its background: each run of one colour is encoded once.
    let mut last: Option<([f32; 3], [u8; 4])> = None;
    for &pixel in &image {
        let bytes = match last {
            Some((colour, bytes)) if colour == pixel => bytes,
            _ => {
                let [r, g, b] = pixel.map(linear_to_srgb8);
                last = Some((pixel, [r, g, b, 255]));
                [r, g, b, 255]
            }
        };
        out.extend_from_slice(&bytes);
    }
    out
}

/// One quad, placed as `vs_ui` places it and shaded as `fs_ui` shades each pixel it covers,
/// blended over the image.
fn draw_quad(image: &mut [[f32; 3]], width: usize, height: usize, q: &Quad, atlas: &Atlas) {
    // Shapes get room for their feathered edge; glyphs and images map texel to pixel exactly.
    let pad = if q.mode[0] < 1.5 { q.shape[3] + 1.0 } else { 0.0 };
    let [x, y, w, h] = q.rect;
    let (origin, extent) = ([x - pad, y - pad], [w + 2.0 * pad, h + 2.0 * pad]);
    let columns = covered(origin[0], origin[0] + extent[0], width);
    let rows = covered(origin[1], origin[1] + extent[1], height);
    if columns.is_empty() || rows.is_empty() {
        return;
    }
    let half = [w * 0.5, h * 0.5];
    let centre = [x + half[0], y + half[1]];
    let turn = [q.mode[3].cos(), q.mode[3].sin()];
    for row in rows {
        let py = row as f32 + 0.5;
        let local_y = py - centre[1];
        let v = mix(q.uv[1], q.uv[3], (py - origin[1]) / extent[1]);
        // The vertical gradient depends on the row alone, and so does its colour in linear light
        // wherever a pixel keeps it.
        let t = saturate(local_y / (2.0 * half[1]).max(1.0) + 0.5);
        let color = mix4(q.color, q.color_bottom, t);
        let rgb = [color[0], color[1], color[2]];
        let linear = rgb.map(srgb_to_linear);
        let line = &mut image[row * width..(row + 1) * width];
        for column in columns.clone() {
            let px = column as f32 + 0.5;
            let uv = [mix(q.uv[0], q.uv[2], (px - origin[0]) / extent[0]), v];
            let (shaded, alpha) = fragment(q, atlas, [px - centre[0], local_y], half, uv, color, turn);
            if alpha <= 0.0 {
                continue;
            }
            let shaded = if shaded == rgb { linear } else { shaded.map(srgb_to_linear) };
            // The target is fixed point, so what it blends is clamped first; then src + dst * (1 - src.a).
            let keep = 1.0 - saturate(alpha);
            for (channel, light) in line[column].iter_mut().zip(shaded) {
                *channel = (saturate(light * alpha) + *channel * keep).min(1.0);
            }
        }
    }
}

/// `fs_ui` at one pixel, `local` to the quad's centre, short of its last step: the colour it
/// draws (sRGB, straight alpha) and the alpha it draws it with.
fn fragment(
    q: &Quad,
    atlas: &Atlas,
    local: [f32; 2],
    half: [f32; 2],
    uv: [f32; 2],
    color: [f32; 4],
    turn: [f32; 2],
) -> ([f32; 3], f32) {
    let kind = q.mode[0];
    let mut color = color;
    let mut alpha;
    if kind < 0.5 {
        let radius = q.shape[0].min(half[0].min(half[1]));
        let d = round_rect_distance(local, half, radius);
        let coverage = saturate(0.5 - d / q.shape[3].max(1.0));
        let border = q.shape[1];
        if border > 0.0 {
            let interior = saturate(0.5 - (d + border));
            color = mix4(q.border_color, color, interior);
        }
        alpha = color[3] * coverage;
    } else if kind < 1.5 {
        let radius = half[0].min(half[1]);
        let dist = length(local);
        let thickness = q.shape[2];
        let mut d = dist - radius;
        if thickness > 0.0 {
            d = (dist - (radius - thickness * 0.5)).abs() - thickness * 0.5;
        }
        alpha = color[3] * saturate(0.5 - d / q.shape[3].max(1.0));
    } else if kind < 2.5 {
        alpha = color[3] * sample(atlas, uv, 3);
    } else {
        // Turned: sample where this pixel was before the turn, nothing where that is outside.
        let [c, s] = turn;
        let source = [local[0] * c + local[1] * s, local[1] * c - local[0] * s];
        let at = [source[0] / (2.0 * half[0]).max(1.0) + 0.5, source[1] / (2.0 * half[1]).max(1.0) + 0.5];
        let uv = [mix(q.uv[0], q.uv[2], at[0]), mix(q.uv[1], q.uv[3], at[1])];
        let texel = [0, 1, 2, 3].map(|channel| sample(atlas, uv, channel));
        let a = texel[3].max(0.0001);
        color = [texel[0] / a * color[0], texel[1] / a * color[1], texel[2] / a * color[2], color[3]];
        alpha = texel[3] * color[3];
        if q.mode[3].abs() > 0.00001 {
            let outside = [source[0].abs() - half[0], source[1].abs() - half[1]];
            alpha *= saturate(0.5 - outside[0].max(outside[1]));
        }
        if q.shape[0] > 0.0 {
            let radius = q.shape[0].min(half[0].min(half[1]));
            let d = round_rect_distance(local, half, radius);
            alpha *= saturate(0.5 - d / q.shape[3].max(1.0));
        }
    }
    if q.mode[2].abs() < 0.9999 {
        alpha *= sweep_mask(local, q.mode[1], q.mode[2]);
    }
    ([color[0], color[1], color[2]], alpha)
}

/// The pixels whose centres lie in `[a, b)` (either way round), within `0..limit`: what a GPU
/// rasterises between two edges, by its top-left rule. None for an edge that is not finite.
fn covered(a: f32, b: f32, limit: usize) -> Range<usize> {
    let (low, high) = if a <= b { (a, b) } else { (b, a) };
    if !(low.is_finite() && high.is_finite()) {
        return 0..0;
    }
    let start = (low - 0.5).ceil().max(0.0);
    let end = (high - 0.5).ceil().min(limit as f32);
    if start < end { start as usize..end as usize } else { 0..0 }
}

/// One channel of the atlas at `uv` as the renderer's sampler reads it: bilinear between the four
/// nearest texels, clamped to the edge, the bytes taken as they are (sRGB-encoded, premultiplied).
fn sample(atlas: &Atlas, uv: [f32; 2], channel: usize) -> f32 {
    let (width, height) = (atlas.width() as usize, atlas.height() as usize);
    if width == 0 || height == 0 {
        return 0.0;
    }
    let x = uv[0] * width as f32 - 0.5;
    let y = uv[1] * height as f32 - 0.5;
    let (x0, y0) = (x.floor(), y.floor());
    let index = |at: f32, size: usize| (at.max(0.0) as usize).min(size - 1);
    let (left, right) = (index(x0, width), index(x0 + 1.0, width));
    let (top, bottom) = (index(y0, height), index(y0 + 1.0, height));
    let pixels = atlas.pixels();
    let texel = |column: usize, row: usize| pixels[(row * width + column) * 4 + channel] as f32 / 255.0;
    let (fx, fy) = (x - x0, y - y0);
    mix(mix(texel(left, top), texel(right, top), fx), mix(texel(left, bottom), texel(right, bottom), fx), fy)
}

fn round_rect_distance(p: [f32; 2], half: [f32; 2], radius: f32) -> f32 {
    let q = [p[0].abs() - half[0] + radius, p[1].abs() - half[1] + radius];
    length([q[0].max(0.0), q[1].max(0.0)]) + q[0].max(q[1]).min(0.0) - radius
}

/// 1 inside the wedge that starts at `start` (radians clockwise from up) and covers `fraction` of
/// the turn (counter-clockwise when negative), 0 outside, antialiased along both edges.
fn sweep_mask(p: [f32; 2], start: f32, fraction: f32) -> f32 {
    let f = fraction.abs();
    if f < 0.0001 {
        return 0.0;
    }
    let angle = p[0].atan2(-p[1]);
    let mut rel = (angle - start) / TAU;
    if fraction < 0.0 {
        rel = (start - angle) / TAU;
    }
    rel -= rel.floor();
    let r = length(p).max(1.0);
    if rel <= f {
        return saturate((f - rel).min(rel) * TAU * r + 0.5);
    }
    saturate(0.5 - (rel - f).min(1.0 - rel) * TAU * r)
}

/// WGSL's `mix`.
fn mix(a: f32, b: f32, t: f32) -> f32 {
    a * (1.0 - t) + b * t
}

fn mix4(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    [mix(a[0], b[0], t), mix(a[1], b[1], t), mix(a[2], b[2], t), mix(a[3], b[3], t)]
}

fn length(p: [f32; 2]) -> f32 {
    (p[0] * p[0] + p[1] * p[1]).sqrt()
}

/// Clamped to `[0, 1]`, NaN to 0 (as a GPU's `clamp` and fixed-point targets treat it).
fn saturate(x: f32) -> f32 {
    if x > 0.0 { x.min(1.0) } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use std::f32::consts::FRAC_PI_2;

    use super::*;
    use crate::quads::{FULL, rect_quad, ring_quad};
    use crate::shape;

    const OPAQUE_BLACK: [u8; 4] = [0, 0, 0, 255];
    const OPAQUE_WHITE: [u8; 4] = [255; 4];
    const WHITE: [f32; 4] = [1.0; 4];

    /// `quads` drawn over black: the pixel at `x`, `y`.
    fn drawn(quads: &[Quad], atlas: &Atlas, width: u32, height: u32) -> impl Fn(u32, u32) -> [u8; 4] + use<> {
        let image = draw(&Paint { quads, atlas, sounds: &[] }, width, height, [0.0; 3]);
        move |x, y| {
            let i = ((y * width + x) * 4) as usize;
            image[i..i + 4].try_into().unwrap()
        }
    }

    /// The light an sRGB byte stands for, worked out apart from the code under test.
    fn light(byte: u8) -> f64 {
        let c = byte as f64 / 255.0;
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    }

    fn solid(rgba: [f32; 4], rect: [f32; 4]) -> Quad {
        rect_quad(rect, rgba, rgba, 0.0, None, 1.0, FULL)
    }

    #[test]
    fn a_rect_is_its_colour_inside_and_half_covers_the_pixel_its_edge_halves() {
        let colour = [0x33 as f32 / 255.0, 0x66 as f32 / 255.0, 0xcc as f32 / 255.0, 1.0];
        // The left edge on a pixel boundary, the right one through the middle of a pixel.
        let at = drawn(&[solid(colour, [10.0, 10.0, 20.5, 20.0])], &Atlas::new(4), 40, 40);
        assert_eq!(at(20, 20), [0x33, 0x66, 0xcc, 255], "its own colour inside");
        assert_eq!(at(10, 20), [0x33, 0x66, 0xcc, 255], "an edge on a pixel boundary is crisp");
        assert_eq!(at(9, 20), OPAQUE_BLACK);
        let edge = at(30, 20);
        for (got, full) in edge.into_iter().zip([0x33, 0x66, 0xcc]) {
            assert!((light(got) - light(full) / 2.0).abs() < 0.005, "half the light where half covered: {edge:?}");
        }
        assert_eq!(at(31, 20), OPAQUE_BLACK);
    }

    #[test]
    fn a_border_is_drawn_inside_the_edge_in_its_own_colour() {
        let (fill, border) = ([0.0, 0.0, 1.0, 1.0], [1.0, 0.0, 0.0, 1.0]);
        let quad = rect_quad([10.0, 10.0, 20.0, 20.0], fill, fill, 0.0, Some((2.0, border)), 1.0, FULL);
        let at = drawn(&[quad], &Atlas::new(4), 40, 40);
        let (red, blue) = ([255, 0, 0, 255], [0, 0, 255, 255]);
        assert_eq!([at(9, 20), at(10, 20), at(11, 20), at(12, 20), at(20, 20)], [OPAQUE_BLACK, red, red, blue, blue]);
        assert_eq!([at(20, 27), at(20, 28), at(20, 29), at(20, 30)], [blue, red, red, OPAQUE_BLACK]);
    }

    #[test]
    fn a_gradient_runs_from_top_to_bottom_mixed_in_srgb() {
        let quad = rect_quad([0.0, 0.0, 4.0, 100.0], [0.0, 0.0, 0.0, 1.0], WHITE, 0.0, None, 1.0, FULL);
        let at = drawn(&[quad], &Atlas::new(4), 4, 100);
        let column: Vec<u8> = (0..100).map(|y| at(2, y)[0]).collect();
        assert!(column.windows(2).all(|w| w[0] <= w[1]), "darkest at the top: {column:?}");
        assert!(column[0] <= 2 && column[99] >= 253, "{column:?}");
        // Halfway down is halfway in sRGB (as CSS mixes), not halfway in light.
        let middle = (column[49] as f32 + column[50] as f32) / 2.0;
        assert!((middle - 127.5).abs() <= 1.5, "{column:?}");
    }

    #[test]
    fn a_ring_with_thickness_is_a_band_round_the_circle_in_its_quad() {
        let ring = ring_quad([0.0, 0.0, 40.0, 40.0], WHITE, 4.0, 1.0, FULL);
        let at = drawn(&[ring], &Atlas::new(4), 40, 40);
        for (x, y) in [(20, 2), (2, 20), (37, 20), (20, 37)] {
            assert_eq!(at(x, y), OPAQUE_WHITE, "on the band at {x},{y}");
        }
        for (x, y) in [(20, 20), (20, 10), (1, 1), (38, 38)] {
            assert_eq!(at(x, y), OPAQUE_BLACK, "off the band at {x},{y}");
        }
        let disc = ring_quad([0.0, 0.0, 40.0, 40.0], WHITE, 0.0, 1.0, FULL);
        assert_eq!(drawn(&[disc], &Atlas::new(4), 40, 40)(20, 20), OPAQUE_WHITE, "no thickness: a disc");
    }

    #[test]
    fn a_half_sweep_keeps_the_half_turn_from_its_start() {
        let disc = |start, fraction| ring_quad([0.0, 0.0, 40.0, 40.0], WHITE, 0.0, 1.0, (start, fraction));
        let atlas = Atlas::new(4);
        // From straight up, clockwise: the right half.
        let at = drawn(&[disc(0.0, 0.5)], &atlas, 40, 40);
        assert_eq!([at(30, 20), at(10, 20)], [OPAQUE_WHITE, OPAQUE_BLACK]);
        // Counter-clockwise: the left half.
        let at = drawn(&[disc(0.0, -0.5)], &atlas, 40, 40);
        assert_eq!([at(30, 20), at(10, 20)], [OPAQUE_BLACK, OPAQUE_WHITE]);
        // From the right, clockwise: the bottom half.
        let at = drawn(&[disc(FRAC_PI_2, 0.5)], &atlas, 40, 40);
        assert_eq!([at(20, 30), at(20, 10)], [OPAQUE_WHITE, OPAQUE_BLACK]);
    }

    #[test]
    fn quads_blend_back_to_front_in_linear_light() {
        let red = solid([1.0, 0.0, 0.0, 1.0], [0.0, 0.0, 10.0, 10.0]);
        let veil = solid([1.0, 1.0, 1.0, 0.5], [0.0, 0.0, 10.0, 10.0]);
        let atlas = Atlas::new(4);
        let veiled = drawn(&[red, veil], &atlas, 10, 10)(5, 5);
        assert!(
            veiled[0] == 255 && veiled[1] == veiled[2] && (light(veiled[1]) - 0.5).abs() < 0.005,
            "half white over red is half the light of white in green and blue: {veiled:?}"
        );
        assert_eq!(drawn(&[veil, red], &atlas, 10, 10)(5, 5), [255, 0, 0, 255], "red over the veil hides it");
    }

    #[test]
    fn atlas_texels_land_on_their_pixels_premultiplied_once() {
        let mut atlas = Atlas::new(8);
        // Premultiplied: opaque red, white at half alpha; nothing, opaque blue.
        let picture = atlas.insert(2, 2, &[255, 0, 0, 255, 128, 128, 128, 128, 0, 0, 0, 0, 0, 0, 255, 255]).unwrap();
        let coverage = atlas.insert(1, 1, &[255; 4]).unwrap();
        let image = Quad {
            rect: [1.0, 1.0, 2.0, 2.0],
            color: WHITE,
            color_bottom: WHITE,
            border_color: [0.0; 4],
            uv: atlas.uv(picture),
            shape: [0.0; 4],
            mode: [shape::IMAGE, 0.0, 1.0, 0.0],
        };
        let green = [0.0, 1.0, 0.0, 1.0];
        let glyph = Quad {
            rect: [3.0, 3.0, 1.0, 1.0],
            color: green,
            color_bottom: green,
            uv: atlas.uv(coverage),
            mode: [shape::GLYPH, 0.0, 1.0, 0.0],
            ..image
        };
        let at = drawn(&[image, glyph], &atlas, 4, 4);
        assert_eq!(
            [at(1, 1), at(1, 2), at(2, 2), at(0, 0)],
            [[255, 0, 0, 255], OPAQUE_BLACK, [0, 0, 255, 255], OPAQUE_BLACK]
        );
        let half = at(2, 1);
        assert!(
            half[0] == half[1] && half[1] == half[2] && (light(half[0]) - 128.0 / 255.0).abs() < 0.005,
            "white at half alpha: {half:?}"
        );
        assert_eq!(at(3, 3), [0, 255, 0, 255], "a glyph's coverage, in its quad's colour");
    }
}
