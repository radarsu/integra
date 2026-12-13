//! A wall's face of stones: ashlar in courses, irregular polygonal stones fitted to each other,
//! or rubble; each stone bevelled and a little pillowed, its joints recessed to a mortar bed
//! behind; the whole face battered (leaning back as it rises) if asked.
//!
//! **Frame.** The face lies in the x–y plane (x across, centred on 0; y up from 0), facing +z;
//! stones stand at most `bulge` proud of z = 0, and the bed is a few centimetres behind it. Put
//! z = 0 on the face of the piece it dresses: its stones stay within `PROUD` of it.

use serde::Deserialize;

use crate::math::*;
use crate::shape::{Loft, Shaper};
use crate::{Generator, Lod, Mesh};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Bond {
    /// Cut rectangular blocks in courses, joints staggered.
    Ashlar,
    /// Irregular many-sided stones fitted to each other (cyclopean, kikko).
    Polygonal,
    /// Small rough stones, irregular, in rough courses.
    Rubble,
}

/// A face of stones `width` by `height` (see the module docs).
///
/// Levels: near, each stone bevelled and pillowed with its sides down into the joints; mid,
/// each stone's flat face and sides; far, one face as wide and tall, leaning as the wall does
/// (the material's pattern draws its stones).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stones {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    pub width: f32,
    pub height: f32,
    pub bond: Bond,
    /// A course's height, metres.
    #[serde(default = "Stones::default_course")]
    pub course: f32,
    /// A stone's typical length, metres.
    #[serde(default = "Stones::default_length")]
    pub length: f32,
    #[serde(default = "Stones::default_joint")]
    pub joint: f32,
    #[serde(default = "Stones::default_bevel")]
    pub bevel: f32,
    /// How far a stone's face stands proud of the wall's at most, metres.
    #[serde(default = "Stones::default_bulge")]
    pub bulge: f32,
    /// How far the face leans back per metre it rises.
    #[serde(default)]
    pub batter: f32,
    #[serde(default = "Stones::default_seed")]
    pub seed: u32,
}

impl Stones {
    fn default_course() -> f32 {
        0.32
    }
    fn default_length() -> f32 {
        0.55
    }
    fn default_joint() -> f32 {
        0.014
    }
    fn default_bevel() -> f32 {
        0.018
    }
    fn default_bulge() -> f32 {
        0.025
    }
    fn default_seed() -> u32 {
        1
    }

    /// Every stone's outline (counter-clockwise in x–y, before its joint is taken off).
    pub fn outlines(&self) -> Vec<Vec<[f32; 2]>> {
        let (hw, h) = (self.width * 0.5, self.height);
        let r = |a: i32, b: i32| hash01(a, b, self.seed);
        let mut out = Vec::new();
        match self.bond {
            Bond::Ashlar => {
                let mut y = 0.0;
                let mut row = 0;
                while y < h - 0.02 {
                    let mut rh = self.course * (0.8 + 0.4 * r(row, -1));
                    if h - (y + rh) < self.course * 0.5 {
                        rh = h - y;
                    }
                    let mut x = -hw - self.length * (if row % 2 == 0 { 0.0 } else { 0.5 }) * (0.6 + 0.4 * r(row, -2));
                    let mut k = 0;
                    while x < hw - 0.02 {
                        let l = self.length * (0.6 + 0.8 * r(row, k));
                        let (x0, x1) = (x.max(-hw), (x + l).min(hw));
                        if x1 - x0 > 0.05 {
                            out.push(vec![[x0, y], [x1, y], [x1, y + rh], [x0, y + rh]]);
                        }
                        x += l;
                        k += 1;
                    }
                    y += rh;
                    row += 1;
                }
            }
            Bond::Polygonal | Bond::Rubble => {
                let (course, length, jitter) = if self.bond == Bond::Rubble {
                    (self.course * 0.6, self.length * 0.55, 0.38)
                } else {
                    (self.course * 1.2, self.length, 0.3)
                };
                let ny = ((h / course).round() as i32).max(1);
                let nx = ((self.width / length).round() as i32).max(1);
                let (cy, cx) = (h / ny as f32, self.width / nx as f32);
                let point = |i: i32, j: i32| -> [f32; 2] {
                    let shift = if i % 2 == 0 { 0.0 } else { cx * 0.5 };
                    let mut x = -hw + j as f32 * cx - shift;
                    let mut y = i as f32 * cy;
                    if i > 0 && i < ny {
                        y += (r(i, j * 2) - 0.5) * cy * jitter * 1.2;
                    }
                    x += (r(i * 3 + 1, j) - 0.5) * cx * jitter * 1.6;
                    [x.clamp(-hw, hw), y.clamp(0.0, h)]
                };
                // The middle of a row line between two of its points, a little up or down.
                let mid = |i: i32, j: i32| -> [f32; 2] {
                    let (a, b) = (point(i, j), point(i, j + 1));
                    let mut m = [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5];
                    if i > 0 && i < ny {
                        m[1] += (r(i * 7, j * 5 + 2) - 0.5) * cy * jitter;
                    }
                    [m[0].clamp(-hw, hw), m[1].clamp(0.0, h)]
                };
                // Each stone between two row lines and two shared side lines (every other line
                // shifted by half a stone), its top and bottom kinked at their middles: every
                // edge shared with a neighbour, so they fit.
                for i in 0..ny {
                    for j in 0..=nx + 1 {
                        let (lo, lo2) = (point(i, j), point(i, j + 1));
                        let (hi, hi2) = (point(i + 1, j), point(i + 1, j + 1));
                        let poly = vec![lo, mid(i, j), lo2, hi2, mid(i + 1, j), hi];
                        let area: f32 = (0..poly.len())
                            .map(|k| {
                                let (a, b) = (poly[k], poly[(k + 1) % poly.len()]);
                                a[0] * b[1] - b[0] * a[1]
                            })
                            .sum();
                        if area > 0.004 {
                            out.push(poly);
                        }
                    }
                }
            }
        }
        out
    }
}

/// An outline taken in by `by` all round (towards its middle, as far as its nearest edge allows).
fn inset(poly: &[[f32; 2]], by: f32) -> Vec<[f32; 2]> {
    let n = poly.len() as f32;
    let c = poly.iter().fold([0.0, 0.0], |a, p| [a[0] + p[0] / n, a[1] + p[1] / n]);
    let nearest = (0..poly.len())
        .map(|k| {
            let (a, b) = (poly[k], poly[(k + 1) % poly.len()]);
            let d = [b[0] - a[0], b[1] - a[1]];
            let l = (d[0] * d[0] + d[1] * d[1]).sqrt().max(1e-6);
            ((c[0] - a[0]) * d[1] - (c[1] - a[1]) * d[0]).abs() / l
        })
        .fold(f32::MAX, f32::min);
    let k = (1.0 - by / nearest.max(1e-4)).clamp(0.2, 1.0);
    poly.iter().map(|p| [c[0] + (p[0] - c[0]) * k, c[1] + (p[1] - c[1]) * k]).collect()
}

impl Generator for Stones {
    fn mesh(&self, lod: Lod, material: u16) -> Mesh {
        let mut mesh = Mesh::default();
        let mut s = Shaper { mesh: &mut mesh, material };
        let batter = self.batter;
        let at = |p: [f32; 2], z: f32| [p[0], p[1], z - batter * p[1]];
        let (hw, h) = (self.width * 0.5, self.height);
        if lod == Lod::Far {
            let z = self.bulge * 0.5;
            s.quad(at([-hw, 0.0], z), at([hw, 0.0], z), at([hw, h], z), at([-hw, h], z), None);
            return mesh;
        }
        let bed = -0.025;
        s.quad(at([-hw, 0.0], bed), at([hw, 0.0], bed), at([hw, h], bed), at([-hw, h], bed), None);
        for (k, outline) in self.outlines().iter().enumerate() {
            let stone = inset(outline, self.joint * 0.5);
            let proud = self.bulge * (0.45 + 0.55 * hash01(k as i32, 11, self.seed));
            let ring = |p: &[[f32; 2]], z: f32| -> Vec<[f32; 3]> { p.iter().map(|&q| at(q, z)).collect() };
            if lod == Lod::Mid {
                let rings = vec![ring(&stone, bed - 0.005), ring(&stone, proud)];
                let n = stone.len();
                s.loft(&rings, &Loft { closed: true, sharp_around: vec![true; n], ..Loft::default() });
                s.polygon(&rings[1], None);
                continue;
            }
            let face = inset(&stone, self.bevel);
            let shoulder = (proud - self.bevel).max(bed + 0.004);
            let rings = vec![ring(&stone, bed - 0.005), ring(&stone, shoulder), ring(&face, proud)];
            let n = stone.len();
            s.loft(
                &rings,
                &Loft { closed: true, sharp_around: vec![true; n], sharp_along: vec![true, true, true], ..Loft::default() },
            );
            // Its face, pillowed: rising a little towards its middle.
            let m = face.len() as f32;
            let c = face.iter().fold([0.0, 0.0], |a, p| [a[0] + p[0] / m, a[1] + p[1] / m]);
            let middle = vec![at(c, proud + self.bevel * 0.35); face.len()];
            s.loft(&[ring(&face, proud), middle], &Loft { closed: true, ..Loft::default() });
        }
        mesh
    }
}
