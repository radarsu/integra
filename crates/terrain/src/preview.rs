//! A top-down picture of a map, drawn on the CPU: zone colours under hill shading, contour lines,
//! water by depth, props as dots, and marks a caller adds (sites, spawns). How an author, an agent
//! included, sees a recipe at a glance. Presentation only.

use integra_math::color::{MISSING, hex_linear, linear_to_srgb8};

use crate::mesh::colors;
use crate::num::{clamp01, max, min};
use crate::{Land, Props};

/// A point to mark on the picture, with a linear RGB colour and a radius in metres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mark {
    pub x: f32,
    pub z: f32,
    pub radius: f32,
    pub color: [f32; 3],
}

/// An RGBA8 (sRGB) image, rows top (−Z) to bottom (+Z), X left to right.
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// Draw `land` (and `props`, and `marks`) at `pixels_per_metre`, with contours every `contour`
/// metres (0: none).
pub fn top_down(land: &Land, props: Option<&Props>, marks: &[Mark], pixels_per_metre: f32, contour: f32) -> Image {
    let frame = land.frame();
    let [x0, z0, x1, z1] = frame.bounds();
    let width = (((x1 - x0) * pixels_per_metre).round() as u32).max(1);
    let height = (((z1 - z0) * pixels_per_metre).round() as u32).max(1);
    let ground_colors = colors(land);
    let [shallow, deep] = land.recipe.water.colors.each_ref().map(|c| hex_linear(c).unwrap_or(MISSING));
    // Light from the north-west, high: the usual direction for reading relief.
    let sun = {
        let (x, y, z) = (-0.5f32, 0.75f32, -0.45f32);
        let l = (x * x + y * y + z * z).sqrt();
        [x / l, y / l, z / l]
    };
    let mut rgb = vec![[0.0f32; 3]; (width * height) as usize];
    for py in 0..height {
        for px in 0..width {
            let x = x0 + (px as f32 + 0.5) / pixels_per_metre;
            let z = z0 + (py as f32 + 0.5) / pixels_per_metre;
            let (i, j, fx, fz) = frame.cell_at(x, z);
            let surface = land.surface_at(x, z);
            // Bilinear colour and normal from the samples around.
            let corners = [
                (i, j, (1.0 - fx) * (1.0 - fz)),
                (i + 1, j, fx * (1.0 - fz)),
                (i, j + 1, (1.0 - fx) * fz),
                (i + 1, j + 1, fx * fz),
            ];
            let mut color = [0.0f32; 3];
            let mut normal = [0.0f32; 3];
            for &(a, b, w) in &corners {
                let c = ground_colors.get(a, b);
                let n = land.ground.normal(a, b).into_array();
                for k in 0..3 {
                    color[k] += c[k] * w;
                    normal[k] += n[k] * w;
                }
            }
            let lambert = clamp01(normal[0] * sun[0] + normal[1] * sun[1] + normal[2] * sun[2]);
            let shade = 0.35 + 0.85 * lambert;
            let mut c = color.map(|v| v * shade);
            if surface.on_water() {
                let depth = surface.height - surface.ground;
                let t = clamp01(depth / 7.0);
                let t = t * (2.0 - t);
                let water = [0, 1, 2].map(|k| shallow[k] + (deep[k] - shallow[k]) * t);
                // A little of the bed shows through the shallows.
                let clear = 0.35 * (1.0 - t);
                c = [0, 1, 2].map(|k| water[k] * (1.0 - clear) + c[k] * clear);
            } else if contour > 0.0 {
                let h = surface.ground / contour;
                let band = h - h.floor();
                let (slope_x, slope_z) = land.ground.gradient(i, j);
                let per_pixel = (slope_x * slope_x + slope_z * slope_z).sqrt() / (contour * pixels_per_metre);
                let distance = min(band, 1.0 - band) / max(per_pixel, 1e-4);
                if distance < 0.6 {
                    let major = (surface.ground / (contour * 5.0)).round() * 5.0 == (surface.ground / contour).round();
                    let ink = if major { 0.55 } else { 0.78 };
                    c = c.map(|v| v * ink);
                }
            }
            rgb[(py * width + px) as usize] = c;
        }
    }
    let mut disc = |x: f32, z: f32, radius: f32, color: [f32; 3], outline: bool| {
        let r = max(radius * pixels_per_metre, 1.0);
        let (cx, cy) = ((x - x0) * pixels_per_metre, (z - z0) * pixels_per_metre);
        let (lo_x, hi_x) = ((cx - r - 1.0).floor().max(0.0) as u32, ((cx + r + 1.0).ceil() as u32).min(width));
        let (lo_y, hi_y) = ((cy - r - 1.0).floor().max(0.0) as u32, ((cy + r + 1.0).ceil() as u32).min(height));
        for py in lo_y..hi_y {
            for px in lo_x..hi_x {
                let (dx, dy) = (px as f32 + 0.5 - cx, py as f32 + 0.5 - cy);
                let d = (dx * dx + dy * dy).sqrt();
                if d <= r {
                    rgb[(py * width + px) as usize] = color;
                } else if outline && d <= r + 1.2 {
                    rgb[(py * width + px) as usize] = [0.0; 3];
                }
            }
        }
    };
    if let Some(props) = props {
        for p in &props.items {
            let layer = &props.layers[p.layer as usize];
            let (i, j) = frame.nearest(p.x, p.z);
            let ground = ground_colors.get(i, j);
            // Tall things (trees) as dark crowns, low ones (rocks, bushes) as pale specks.
            let (color, radius) = if layer.height >= 2.5 {
                (ground.map(|v| v * 0.42), max(props.radius(p) * 4.0, 0.9))
            } else {
                (ground.map(|v| v * 0.6 + 0.12), max(props.radius(p), 0.35))
            };
            disc(p.x, p.z, radius, color, false);
        }
    }
    for m in marks {
        disc(m.x, m.z, m.radius, m.color, true);
    }
    let mut pixels = Vec::with_capacity(rgb.len() * 4);
    for c in rgb {
        pixels.extend(c.map(linear_to_srgb8));
        pixels.push(255);
    }
    Image { width, height, pixels }
}
