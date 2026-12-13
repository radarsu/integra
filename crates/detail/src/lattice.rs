//! Screens: a frame round bars in a pattern, in the x–y plane (x across, centred on 0; y up from
//! 0), its depth along z centred on 0. Shoji, kumiko, carved geometric screens (jali), bamboo
//! slats.

use serde::Deserialize;

use crate::math::*;
use crate::shape::Shaper;
use crate::{Generator, Lod, Mesh};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Weave {
    /// Slender bars in a grid, taller cells than wide (a paper screen's).
    Shoji,
    /// A square grid with a star of finer bars in every cell (asanoha kumiko).
    Kumiko,
    /// Bars crossing on the diagonals: a carved stone or wooden screen of diamonds.
    Jali,
    /// Upright round bamboo slats, bound by rails, with nodes along them.
    Slats,
}

/// A framed screen `width` by `height`, `depth` thick, its frame `frame` wide, its bars `bar`
/// wide `cell` apart.
///
/// Levels: near, every bar (a kumiko's fine star, a slat's nodes); mid, the main bars only;
/// far, the frame round one panel as thick as the bars (the material's pattern, a lattice,
/// draws the rest): the same outline.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lattice {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    pub width: f32,
    pub height: f32,
    #[serde(default = "Lattice::default_depth")]
    pub depth: f32,
    #[serde(default = "Lattice::default_frame")]
    pub frame: f32,
    pub weave: Weave,
    #[serde(default = "Lattice::default_cell")]
    pub cell: f32,
    #[serde(default = "Lattice::default_bar")]
    pub bar: f32,
}

impl Lattice {
    fn default_depth() -> f32 {
        0.04
    }
    fn default_frame() -> f32 {
        0.05
    }
    fn default_cell() -> f32 {
        0.2
    }
    fn default_bar() -> f32 {
        0.014
    }
}

/// The part of the line `p + t·d` inside the rectangle, if any: its two ends.
fn clip(p: [f32; 2], d: [f32; 2], lo: [f32; 2], hi: [f32; 2]) -> Option<([f32; 2], [f32; 2])> {
    let (mut t0, mut t1) = (f32::MIN, f32::MAX);
    for k in 0..2 {
        if d[k].abs() < 1e-9 {
            if p[k] < lo[k] || p[k] > hi[k] {
                return None;
            }
        } else {
            let (a, b) = ((lo[k] - p[k]) / d[k], (hi[k] - p[k]) / d[k]);
            t0 = t0.max(a.min(b));
            t1 = t1.min(a.max(b));
        }
    }
    (t1 - t0 > 1e-4).then(|| ([p[0] + d[0] * t0, p[1] + d[1] * t0], [p[0] + d[0] * t1, p[1] + d[1] * t1]))
}

impl Generator for Lattice {
    fn mesh(&self, lod: Lod, material: u16) -> Mesh {
        let mut mesh = Mesh::default();
        let mut s = Shaper { mesh: &mut mesh, material };
        let (hw, h, d) = (self.width * 0.5, self.height, self.depth * 0.5);
        let f = self.frame.min(hw * 0.4).min(h * 0.4);
        // The frame: stiles full height, rails between them.
        s.block([-hw, 0.0, -d], [-hw + f, h, d], Some([0.0, 1.0, 0.0]));
        s.block([hw - f, 0.0, -d], [hw, h, d], Some([0.0, 1.0, 0.0]));
        s.block([-hw + f, 0.0, -d], [hw - f, f, d], Some([1.0, 0.0, 0.0]));
        s.block([-hw + f, h - f, -d], [hw - f, h, d], Some([1.0, 0.0, 0.0]));
        let (lo, hi) = ([-hw + f, f], [hw - f, h - f]);
        let bd = d * 0.8;
        if lod == Lod::Far {
            s.block([lo[0], lo[1], -bd * 0.5], [hi[0], hi[1], bd * 0.5], None);
            return mesh;
        }
        let bar = self.bar;
        let cell = self.cell.max(bar * 3.0);
        // A bar in the screen's plane between two points of it.
        let flat = |s: &mut Shaper, a: [f32; 2], b: [f32; 2], w: f32, depth: f32| {
            s.bar([a[0], a[1], 0.0], [b[0], b[1], 0.0], w, depth, [0.0, 0.0, 1.0]);
        };
        let (iw, ih) = (hi[0] - lo[0], hi[1] - lo[1]);
        let fit = |span: f32, cell: f32| ((span / cell).round() as usize).max(1);
        match self.weave {
            Weave::Shoji | Weave::Kumiko => {
                let (nx, ny) = if self.weave == Weave::Shoji {
                    (fit(iw, cell), fit(ih, cell * 1.5))
                } else {
                    (fit(iw, cell), fit(ih, cell))
                };
                let (cx, cy) = (iw / nx as f32, ih / ny as f32);
                for i in 1..nx {
                    let x = lo[0] + cx * i as f32;
                    flat(&mut s, [x, lo[1]], [x, hi[1]], bar, bd * 2.0);
                }
                for j in 1..ny {
                    let y = lo[1] + cy * j as f32;
                    flat(&mut s, [lo[0], y], [hi[0], y], bar, bd * 2.0);
                }
                if self.weave == Weave::Kumiko && lod == Lod::Near {
                    // A star in every cell: from each corner and each side's middle to the centre.
                    for i in 0..nx {
                        for j in 0..ny {
                            let (x0, y0) = (lo[0] + cx * i as f32, lo[1] + cy * j as f32);
                            let c = [x0 + cx * 0.5, y0 + cy * 0.5];
                            let inset = bar * 0.5;
                            for p in [
                                [x0 + inset, y0 + inset],
                                [x0 + cx - inset, y0 + inset],
                                [x0 + cx - inset, y0 + cy - inset],
                                [x0 + inset, y0 + cy - inset],
                                [x0 + cx * 0.5, y0 + inset],
                                [x0 + cx - inset, y0 + cy * 0.5],
                                [x0 + cx * 0.5, y0 + cy - inset],
                                [x0 + inset, y0 + cy * 0.5],
                            ] {
                                flat(&mut s, p, c, bar * 0.6, bd * 1.2);
                            }
                        }
                    }
                }
            }
            Weave::Jali => {
                let step = cell * std::f32::consts::FRAC_1_SQRT_2;
                let reach = iw + ih;
                let n = (reach / step).ceil() as i32;
                let w = if lod == Lod::Near { bar * 2.2 } else { bar * 2.6 };
                for k in -n..=n {
                    let o = k as f32 * step * std::f32::consts::SQRT_2;
                    for (p, dir) in [([lo[0] + o, lo[1]], [1.0, 1.0]), ([lo[0] + o, lo[1]], [-1.0, 1.0])] {
                        if let Some((a, b)) = clip(p, dir, lo, hi) {
                            flat(&mut s, a, b, w, bd * 2.0);
                        }
                    }
                }
            }
            Weave::Slats => {
                let n = fit(iw, cell);
                let r = (iw / n as f32) * 0.45;
                let sides = if lod == Lod::Near { 8 } else { 5 };
                for i in 0..n {
                    let x = lo[0] + iw * (i as f32 + 0.5) / n as f32;
                    s.tube([x, lo[1], 0.0], [x, hi[1], 0.0], r, sides, false);
                    if lod == Lod::Near {
                        // Nodes along each culm, staggered.
                        let gap = 0.32 + 0.06 * hash01(i as i32, 0, 3);
                        let mut y = lo[1] + gap * (0.3 + 0.5 * hash01(i as i32, 1, 3));
                        while y < hi[1] - 0.03 {
                            s.tube([x, y - 0.008, 0.0], [x, y + 0.008, 0.0], r * 1.08, sides, false);
                            y += gap;
                        }
                    }
                }
                // Binding rails across, front and back.
                for y in [lo[1] + ih * 0.22, lo[1] + ih * 0.78] {
                    for z in [-r - 0.008, r + 0.008] {
                        s.tube([lo[0], y, z], [hi[0], y, z], 0.012, 6, true);
                    }
                }
            }
        }
        mesh
    }
}
