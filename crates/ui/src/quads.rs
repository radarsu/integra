//! Quads in the making: a rectangle's and a ring's quad, rectangles grown about a point, and the
//! bands a sliced picture is cut into.

use crate::{Quad, shape};

/// No sweep mask: the whole shape.
pub(crate) const FULL: (f32, f32) = (0.0, 1.0);

/// `rect` grown `k` times about its centre (as it is for 1).
pub(crate) fn grown(rect: [f32; 4], k: f32) -> [f32; 4] {
    if k == 1.0 {
        return rect;
    }
    let (w, h) = (rect[2] * k, rect[3] * k);
    [rect[0] + (rect[2] - w) / 2.0, rect[1] + (rect[3] - h) / 2.0, w, h]
}

/// `rect` as a picture magnified `k` times about the point `about` has it (as it is for 1): `k`
/// times as large, `k` times as far from there. What grows several rectangles as one picture (a
/// text's glyphs about its node's middle).
pub(crate) fn grown_about(rect: [f32; 4], about: [f32; 2], k: f32) -> [f32; 4] {
    if k == 1.0 {
        return rect;
    }
    [about[0] + (rect[0] - about[0]) * k, about[1] + (rect[1] - about[1]) * k, rect[2] * k, rect[3] * k]
}

/// The rectangle that holds all of `quads` (nothing at the origin for none).
pub(crate) fn bounds(quads: &[Quad]) -> [f32; 4] {
    let Some(first) = quads.first() else { return [0.0; 4] };
    let [mut x0, mut y0, w, h] = first.rect;
    let (mut x1, mut y1) = (x0 + w, y0 + h);
    for q in &quads[1..] {
        let [x, y, w, h] = q.rect;
        (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + w), y1.max(y + h));
    }
    [x0, y0, x1 - x0, y1 - y0]
}

/// Two opposite bands of a sliced picture, `whole` texels long, cut down alike so they leave at
/// least one texel between them for the middle (or the whole of it, for a picture of one texel).
pub(crate) fn fit_bands(a: f32, b: f32, whole: f32) -> (f32, f32) {
    let room = (whole - 1.0).max(0.0);
    if a + b <= room || a + b == 0.0 {
        return (a, b);
    }
    let k = room / (a + b);
    ((a * k).floor(), (b * k).floor())
}

/// Two opposite corners of a sliced picture on a node `span` pixels long: as they are, or squeezed
/// alike (to whole pixels) when the node is shorter than both.
pub(crate) fn squeeze(a: f32, b: f32, span: f32) -> (f32, f32) {
    if a + b <= span {
        return (a, b);
    }
    let a = (a * span / (a + b)).round();
    (a, span - a)
}

/// How a part of a sliced picture, `part` texels long, covers a span `span` pixels long, as
/// (offset, length on screen, texels read). The middle and the edges along it `repeat`: one after
/// another at one texel a pixel, the last cut short. A corner band is drawn once over its span: as
/// it is, or squeezed when the node is too small for both corners.
pub(crate) fn repeats(span: f32, part: f32, repeat: bool) -> impl Iterator<Item = (f32, f32, f32)> {
    let count = if repeat { (span / part).ceil() as usize } else { 1 };
    (0..count).map(move |i| {
        if !repeat {
            return (0.0, span, part);
        }
        let at = i as f32 * part;
        let len = part.min(span - at);
        (at, len, len)
    })
}

pub(crate) fn rect_quad(
    rect: [f32; 4],
    top: [f32; 4],
    bottom: [f32; 4],
    radius: f32,
    border: Option<(f32, [f32; 4])>,
    feather: f32,
    sweep: (f32, f32),
) -> Quad {
    let (border_width, border_color) = border.unwrap_or((0.0, [0.0; 4]));
    Quad {
        rect,
        color: top,
        color_bottom: bottom,
        border_color,
        uv: [0.0; 4],
        shape: [radius, border_width, 0.0, feather],
        mode: [shape::RECT, sweep.0, sweep.1, 0.0],
    }
}

pub(crate) fn ring_quad(rect: [f32; 4], color: [f32; 4], thickness: f32, feather: f32, sweep: (f32, f32)) -> Quad {
    Quad {
        rect,
        color,
        color_bottom: color,
        border_color: [0.0; 4],
        uv: [0.0; 4],
        shape: [0.0, 0.0, thickness, feather],
        mode: [shape::RING, sweep.0, sweep.1, 0.0],
    }
}
