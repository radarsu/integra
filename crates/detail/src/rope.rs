//! Rope: strands laid round a path in a helix (a sacred rope's twist, a well's rope, lashing),
//! and zigzag paper streamers hung from one.

use integra_math::polyline::resample;
use integra_math::vec::*;
use serde::Deserialize;

use crate::shape::{Loft, Shaper};
use crate::sweep::{Path, frames};
use crate::{Generator, Lod, Mesh};

/// A rope of `strands` twisted round `path`, `radius` metres in all, a strand going once round
/// every `lay` metres; `fat` makes it thicker towards its middle (a sacred rope's belly, as a
/// share of its radius).
///
/// Levels: near, every strand round in eight sides along a fine helix; mid, five sides on a
/// coarser one; far, one round core of the rope's radius (its silhouette).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rope {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    pub path: Path,
    pub radius: f32,
    #[serde(default = "Rope::default_strands")]
    pub strands: u32,
    /// Metres along the rope per turn of a strand (default: six radii).
    #[serde(default)]
    pub lay: Option<f32>,
    #[serde(default)]
    pub fat: f32,
}

impl Rope {
    fn default_strands() -> u32 {
        3
    }
}

impl Generator for Rope {
    fn mesh(&self, lod: Lod, material: u16) -> Mesh {
        let mut mesh = Mesh::default();
        let (centre, _) = self.path.points(Lod::Near);
        if centre.len() < 2 {
            return mesh;
        }
        let lay = self.lay.unwrap_or(self.radius * 6.0).max(0.01);
        let total: f32 = centre.windows(2).map(|w| length(sub(w[1], w[0]))).sum();
        let radius_at = |s: f32| self.radius * (1.0 + self.fat * (std::f32::consts::PI * s / total.max(1e-6)).sin());
        let mut sh = Shaper { mesh: &mut mesh, material };
        let ring = |c: [f32; 3], x: [f32; 3], y: [f32; 3], r: f32, sides: u32| -> Vec<[f32; 3]> {
            (0..sides)
                .map(|k| {
                    let t = k as f32 / sides as f32 * std::f32::consts::TAU;
                    on(c, x, r * t.cos(), y, r * t.sin())
                })
                .collect()
        };
        if lod == Lod::Far || self.strands < 2 {
            let points = resample(&centre, (total / 12.0).max(lay));
            let f = frames(&points, [0.0, 1.0, 0.0]);
            let mut s = 0.0;
            let mut rings = Vec::new();
            for (k, p) in points.iter().enumerate() {
                if k > 0 {
                    s += length(sub(*p, points[k - 1]));
                }
                rings.push(ring(*p, f[k].x, f[k].y, radius_at(s), 6));
            }
            sh.loft(&rings, &Loft { closed: true, along_level: true, ..Loft::default() });
            return mesh;
        }
        let (sides, per_lay) = if lod == Lod::Near { (8, 10.0) } else { (5, 5.0) };
        let points = resample(&centre, lay / per_lay);
        let f = frames(&points, [0.0, 1.0, 0.0]);
        let strand = 0.58;
        for k in 0..self.strands {
            let mut s = 0.0;
            let mut path = Vec::with_capacity(points.len());
            for (i, p) in points.iter().enumerate() {
                if i > 0 {
                    s += length(sub(*p, points[i - 1]));
                }
                let phi = s / lay * std::f32::consts::TAU + k as f32 / self.strands as f32 * std::f32::consts::TAU;
                let r = radius_at(s) * (1.0 - strand);
                path.push((on(*p, f[i].x, r * phi.cos(), f[i].y, r * phi.sin()), radius_at(s) * strand));
            }
            let positions: Vec<[f32; 3]> = path.iter().map(|(p, _)| *p).collect();
            let g = frames(&positions, f[0].y);
            let rings: Vec<Vec<[f32; 3]>> =
                path.iter().zip(&g).map(|((p, r), fr)| ring(*p, fr.x, fr.y, *r, sides)).collect();
            sh.loft(&rings, &Loft { closed: true, along_level: true, ..Loft::default() });
        }
        mesh
    }
}

/// Zigzag paper streamers (shide) hung from points along `path`: `count` of them, each `length`
/// metres down and `width` across, folded `folds` times.
///
/// Levels: near and mid zigzag (both sides of the paper); far, each a flat strip as long.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Streamers {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    pub path: Path,
    pub count: u32,
    pub length: f32,
    pub width: f32,
    #[serde(default = "Streamers::default_folds")]
    pub folds: u32,
}

impl Streamers {
    fn default_folds() -> u32 {
        4
    }
}

impl Generator for Streamers {
    fn mesh(&self, lod: Lod, material: u16) -> Mesh {
        let mut mesh = Mesh::default();
        let (points, _) = self.path.points(Lod::Near);
        if points.len() < 2 || self.count == 0 {
            return mesh;
        }
        let total: f32 = points.windows(2).map(|w| length(sub(w[1], w[0]))).sum();
        let dense = resample(&points, total / 64.0);
        let mut sh = Shaper { mesh: &mut mesh, material };
        for k in 0..self.count {
            let t = (k as f32 + 0.5) / self.count as f32;
            let i = ((dense.len() - 1) as f32 * t).round() as usize;
            let i = i.min(dense.len() - 2);
            let (top, along) = (dense[i], normalize_or(sub(dense[i + 1], dense[i]), UP));
            let along = normalize_or([along[0], 0.0, along[2]], UP);
            let folds = if lod == Lod::Far { 1 } else { self.folds.max(1) };
            let step = self.length / folds as f32;
            let w = self.width * 0.5;
            let mut left = Vec::new();
            let mut right = Vec::new();
            for f in 0..=folds {
                let shift = if lod == Lod::Far || f % 2 == 0 { 0.0 } else { self.width * 0.6 };
                let c = on(top, along, shift, [0.0, 1.0, 0.0], -(f as f32) * step);
                left.push(on(c, along, -w, [0.0; 3], 0.0));
                right.push(on(c, along, w, [0.0; 3], 0.0));
            }
            for f in 0..folds as usize {
                let quad = [left[f], right[f], right[f + 1], left[f + 1]];
                sh.polygon(&quad, Some([0.0, 1.0, 0.0]));
                let back = [left[f + 1], right[f + 1], right[f], left[f]];
                sh.polygon(&back, Some([0.0, 1.0, 0.0]));
            }
        }
        mesh
    }
}
