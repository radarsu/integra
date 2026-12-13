//! Rounded earthen masses: mud-brick and rammed-earth walls, buttresses, benches and parapets,
//! their edges softened, their faces battered and a little uneven as hands left them.

use serde::Deserialize;

use crate::math::*;
use crate::shape::{Loft, Shaper};
use crate::{Generator, Lod, Mesh};

/// A mass `width` across (x, centred), `depth` deep (z, centred) and `height` tall (y from 0),
/// each side leaning in by `batter` per metre it rises and its front (+z) by `lean` more (a
/// buttress), its edges rounded by `round`, its faces pushed in by up to `lumps` metres of
/// hand-made unevenness. Its bottom is open (it stands on something); its top is flat inside its
/// rounded edge.
///
/// Levels: near, corners rounded in five steps and faces in rows fine enough for the lumps; mid,
/// three steps; far, one: the same outline, edges chamfered.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Earthen {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    pub width: f32,
    pub depth: f32,
    pub height: f32,
    #[serde(default)]
    pub batter: f32,
    #[serde(default)]
    pub lean: f32,
    #[serde(default = "Earthen::default_round")]
    pub round: f32,
    #[serde(default)]
    pub lumps: f32,
    #[serde(default = "Earthen::default_seed")]
    pub seed: u32,
}

impl Earthen {
    fn default_round() -> f32 {
        0.12
    }
    fn default_seed() -> u32 {
        1
    }
}

/// A rounded rectangle's outline, counter-clockwise seen from above, from the front's middle:
/// `x` half-width, `z` its back and front, corners of radius `r` in `arc` steps, sides in
/// `edge` steps. Each point with how far round the outline it is, metres.
fn outline(x: f32, z: [f32; 2], r: f32, arc: u32, edge: u32) -> Vec<([f32; 2], f32)> {
    let r = r.min(x * 0.98).min((z[1] - z[0]) * 0.49).max(0.0);
    let centres = [[x - r, z[1] - r], [x - r, z[0] + r], [-x + r, z[0] + r], [-x + r, z[1] - r]];
    let mut out: Vec<[f32; 2]> = Vec::with_capacity(4 * (edge + arc.max(1)) as usize);
    let mut start = [-x + r, z[1]];
    for (k, c) in centres.iter().enumerate() {
        // The side running into this corner, then its arc (each without its end: the next
        // begins there).
        let from = k as f32 * std::f32::consts::FRAC_PI_2;
        let side_end = [c[0] + r * from.sin(), c[1] + r * from.cos()];
        for e in 0..edge {
            let t = e as f32 / edge as f32;
            out.push([start[0] + (side_end[0] - start[0]) * t, start[1] + (side_end[1] - start[1]) * t]);
        }
        for a in 0..arc.max(1) {
            let phi = from + a as f32 / arc.max(1) as f32 * std::f32::consts::FRAC_PI_2;
            out.push([c[0] + r * phi.sin(), c[1] + r * phi.cos()]);
        }
        let to = from + std::f32::consts::FRAC_PI_2;
        start = [c[0] + r * to.sin(), c[1] + r * to.cos()];
    }
    let mut walked = 0.0;
    let mut last = out[0];
    out.into_iter()
        .map(|p| {
            walked += ((p[0] - last[0]).powi(2) + (p[1] - last[1]).powi(2)).sqrt();
            last = p;
            (p, walked)
        })
        .collect()
}

impl Generator for Earthen {
    fn mesh(&self, lod: Lod, material: u16) -> Mesh {
        let mut mesh = Mesh::default();
        let h = self.height;
        let r = self.round.min(h * 0.45).max(0.0);
        let arc = lod.pick([5, 3, 1]);
        let edge = if self.lumps > 0.0 { lod.pick([6, 3, 1]) } else { 1 };
        let body = lod.pick([if self.lumps > 0.0 { 8 } else { 3 }, 3, 1]);
        // Heights and how far in (the top's rounding) each ring is.
        let mut levels: Vec<(f32, f32)> = (0..=body).map(|k| ((h - r) * k as f32 / body as f32, 0.0)).collect();
        for k in 1..=arc {
            let a = k as f32 / arc as f32 * std::f32::consts::FRAC_PI_2;
            levels.push((h - r + r * a.sin(), r * (1.0 - a.cos())));
        }
        let rings: Vec<Vec<[f32; 3]>> = levels
            .iter()
            .map(|&(y, inward)| {
                let x = self.width * 0.5 - self.batter * y - inward;
                let z = [-self.depth * 0.5 + self.batter * y + inward, self.depth * 0.5 - (self.batter + self.lean) * y - inward];
                let x = x.max(0.02);
                let z = if z[1] - z[0] < 0.04 { [(z[0] + z[1]) * 0.5 - 0.02, (z[0] + z[1]) * 0.5 + 0.02] } else { z };
                let ring = outline(x, z, (r - inward).max(r * 0.15), arc, edge);
                ring.into_iter()
                    .map(|(p, walked)| {
                        let push = if self.lumps > 0.0 && lod != Lod::Far {
                            self.lumps * noise2(walked * 1.7, y * 1.7, self.seed)
                        } else {
                            0.0
                        };
                        // In towards the middle by the lump.
                        let l = (p[0] * p[0] + p[1] * p[1]).sqrt().max(1e-4);
                        [p[0] - p[0] / l * push, y, p[1] - p[1] / l * push]
                    })
                    .collect()
            })
            .collect();
        let mut s = Shaper { mesh: &mut mesh, material };
        s.loft(&rings, &Loft { closed: true, around_is_u: true, ..Loft::default() });
        s.polygon(&rings[rings.len() - 1], None);
        mesh
    }
}
