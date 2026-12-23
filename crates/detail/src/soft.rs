//! The soft things of a town's dressing: cloth ([`Cloth`]: a noren's panels, laundry on a line,
//! a banner, a shade cloth stretched level), tufts of blades and leaves ([`Tuft`]: grass, weeds
//! in a crack, reeds, ferns, a flower's leaves), leafy masses ([`Foliage`]: a shrub, a potted
//! pine's pads, a tree's crown, a cushion of moss) and litter scattered on the ground
//! ([`Litter`]: fallen leaves and petals, pebbles, rubble, shells). Thin and double-sided where
//! they are seen from both sides; what moves in the wind is a kit part's `sway`.

use integra_kernel::Random;
use integra_math::vec::{UP, add, cross, dot, normalize_or, perpendicular, scale, sub};
use serde::Deserialize;

use crate::{Generator, Lod, Mesh, round_vertex};

/// Two triangles a–b–c–d (round the quad), wound to face `n`, each vertex its own normal.
fn quad(m: &mut Mesh, p: [[f32; 3]; 4], n: [[f32; 3]; 4], material: u16) {
    let base = m.vertices.len() as u32;
    for k in 0..4 {
        m.vertices.push(round_vertex(p[k], n[k], material, p[k][0] + p[k][2], p[k][1], false));
    }
    let facing = dot(cross(sub(p[1], p[0]), sub(p[2], p[0])), add(add(n[0], n[1]), add(n[2], n[3])));
    if facing >= 0.0 {
        m.indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    } else {
        m.indices.extend([base, base + 2, base + 1, base, base + 3, base + 2]);
    }
}

/// One triangle, wound to face `n`.
fn tri(m: &mut Mesh, p: [[f32; 3]; 3], n: [[f32; 3]; 3], material: u16) {
    let base = m.vertices.len() as u32;
    for k in 0..3 {
        m.vertices.push(round_vertex(p[k], n[k], material, p[k][0] + p[k][2], p[k][1], false));
    }
    let facing = dot(cross(sub(p[1], p[0]), sub(p[2], p[0])), add(add(n[0], n[1]), n[2]));
    if facing >= 0.0 {
        m.indices.extend([base, base + 1, base + 2]);
    } else {
        m.indices.extend([base, base + 2, base + 1]);
    }
}

/// A sheet of grid points `p[j][i]` (rows down, columns across) drawn on both sides, the front
/// facing `+z`-ish (its own normals), the back a hair behind.
fn sheet(m: &mut Mesh, p: &[Vec<[f32; 3]>], material: u16) {
    let (rows, cols) = (p.len(), p[0].len());
    let normal = |j: usize, i: usize| {
        let (j0, j1) = (j.saturating_sub(1), (j + 1).min(rows - 1));
        let (i0, i1) = (i.saturating_sub(1), (i + 1).min(cols - 1));
        let n = cross(sub(p[j0][i], p[j1][i]), sub(p[j][i1], p[j][i0]));
        let n = normalize_or(n, UP);
        if dot(n, n) < 0.5 { [0.0, 0.0, 1.0] } else { n }
    };
    for side in [1.0f32, -1.0] {
        for j in 0..rows - 1 {
            for i in 0..cols - 1 {
                let corners = [(j, i), (j, i + 1), (j + 1, i + 1), (j + 1, i)];
                let ns = corners.map(|(a, b)| scale(normal(a, b), side));
                // Each corner off its own normal, so cells meet: off one normal a cell, a fold's would part
                // by a hair, and what is behind would sparkle through as the camera moves.
                let ps = [0, 1, 2, 3].map(|k| add(p[corners[k].0][corners[k].1], scale(ns[k], 0.002)));
                quad(m, ps, ns, material);
            }
        }
    }
}

/// Cloth hanging from its top edge (at y = 0, along x, `width` across, `height` down, facing
/// +z), split into `panels` with `gap` between (a noren), its top `sag`ging in the middle (on a
/// line), bellied `billow` metres out at mid-height, in `folds` of `fold` metres; or `level`: a
/// shade cloth stretched flat, `width` along x by `height` along z at its corners, sagging `sag`
/// in the middle. Near a grid of cells a hand across, mid a forearm's, far each panel in four.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cloth {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    pub width: f32,
    pub height: f32,
    #[serde(default = "one")]
    pub panels: u32,
    #[serde(default)]
    pub gap: f32,
    #[serde(default)]
    pub sag: f32,
    #[serde(default)]
    pub billow: f32,
    #[serde(default)]
    pub folds: u32,
    #[serde(default)]
    pub fold: f32,
    #[serde(default)]
    pub level: bool,
}

fn one() -> u32 {
    1
}

impl Generator for Cloth {
    fn mesh(&self, lod: Lod, material: u16) -> Mesh {
        let mut m = Mesh::default();
        let panels = self.panels.max(1);
        let pw = (self.width - self.gap * (panels - 1) as f32) / panels as f32;
        // Cells about a hand across near, a forearm at mid, and the panel in four far.
        let cells = |size: f32, cell: f32, most: usize| ((size / cell).ceil() as usize).clamp(2, most);
        let (cols, rows) = match lod {
            Lod::Near => (cells(pw, 0.12, 10), cells(self.height, 0.15, 6)),
            Lod::Mid => (cells(pw, 0.3, 5), cells(self.height, 0.4, 3)),
            Lod::Far => (2, 2),
        };
        for k in 0..panels {
            let x0 = -self.width * 0.5 + k as f32 * (pw + self.gap);
            let cols = cols.max(self.folds as usize * lod.pick([4, 2, 0]));
            let grid: Vec<Vec<[f32; 3]>> = (0..=rows)
                .map(|j| {
                    let v = j as f32 / rows as f32;
                    (0..=cols)
                        .map(|i| {
                            let u = i as f32 / cols as f32;
                            let x = x0 + pw * u;
                            let across = (x / (self.width * 0.5)).clamp(-1.0, 1.0);
                            let droop = self.sag * (1.0 - across * across);
                            let wave = if self.folds > 0 {
                                (u * self.folds as f32 * std::f32::consts::TAU).sin() * self.fold * v.sqrt()
                            } else {
                                0.0
                            };
                            if self.level {
                                let z = -self.height * 0.5 + self.height * v;
                                let along = (z / (self.height * 0.5)).clamp(-1.0, 1.0);
                                [x, -self.sag * (1.0 - across * across) * (1.0 - along * along) + wave, z]
                            } else {
                                let belly = self.billow * (std::f32::consts::PI * v).sin();
                                [x, -droop - self.height * v, belly + wave]
                            }
                        })
                        .collect()
                })
                .collect();
            sheet(&mut m, &grid, material);
        }
        m
    }
}

/// A tuft of `blades` from a base `spread` metres round: each `height` tall (at random between
/// the two), `width` across at its widest, leaning out `lean` (run over rise) and bending over
/// `bend` towards its tip; `leaf` blades are widest in their middle (ferns, a lily's leaves),
/// else at their foot (grass, reeds). Both sides drawn. Near in three segments, mid two, far one.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tuft {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    pub blades: u32,
    pub height: [f32; 2],
    pub width: f32,
    #[serde(default)]
    pub spread: f32,
    #[serde(default)]
    pub lean: f32,
    #[serde(default)]
    pub bend: f32,
    #[serde(default)]
    pub leaf: bool,
    #[serde(default)]
    pub seed: u64,
}

impl Generator for Tuft {
    fn mesh(&self, lod: Lod, material: u16) -> Mesh {
        let mut m = Mesh::default();
        let mut rng = Random::seeded(self.seed ^ 0x7475_6674);
        let segments = lod.pick([3usize, 2, 1]);
        for k in 0..self.blades.max(1) {
            let a = (k as f32 + rng.next_f32() * 0.8) / self.blades.max(1) as f32 * std::f32::consts::TAU;
            let (s, c) = a.sin_cos();
            let r = self.spread * rng.next_f32().sqrt();
            let foot = [s * r, 0.0, c * r];
            let h = rng.range(self.height[0], self.height[1]);
            let out = [s, 0.0, c];
            let side = [c, 0.0, -s];
            let lean = self.lean * rng.range(0.6, 1.2);
            let bend = self.bend * rng.range(0.6, 1.2);
            let point = |t: f32| add(foot, add(scale(out, (lean * t + bend * t * t) * h), [0.0, h * t * (1.0 - 0.3 * bend * t), 0.0]));
            let half = |t: f32| {
                let w = if self.leaf { (std::f32::consts::PI * t).sin().max(0.15) } else { 1.0 - t * 0.92 };
                self.width * 0.5 * w
            };
            let mut prev = [add(point(0.0), scale(side, -half(0.0))), add(point(0.0), scale(side, half(0.0)))];
            for seg in 1..=segments {
                let t = seg as f32 / segments as f32;
                let p = point(t);
                let next = [add(p, scale(side, -half(t))), add(p, scale(side, half(t)))];
                let face = normalize_or(cross(side, sub(p, point((t - 1.0 / segments as f32).max(0.0)))), UP);
                for f in [1.0f32, -1.0] {
                    let n = scale(face, f);
                    if seg == segments && !self.leaf {
                        tri(&mut m, [prev[0], prev[1], p], [n; 3], material);
                    } else {
                        quad(&mut m, [prev[0], prev[1], next[1], next[0]], [n; 4], material);
                    }
                }
                prev = next;
            }
        }
        m
    }
}

/// A leafy mass: an ellipsoid of `radius` (x, y, z) standing on y = 0, lumpy by `lumps` (a
/// share of its radius), seeded by `seed`, with `leaves` cards of `leaf` metres over it near
/// (a third of them, larger, at mid). Near a fine ellipsoid, mid a coarse one, far a few faces.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Foliage {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    pub radius: [f32; 3],
    #[serde(default)]
    pub lumps: f32,
    #[serde(default)]
    pub leaves: u32,
    #[serde(default = "Foliage::default_leaf")]
    pub leaf: f32,
    #[serde(default)]
    pub seed: u64,
}

impl Foliage {
    fn default_leaf() -> f32 {
        0.1
    }

    /// The surface's point and normal at polar `t` (0 bottom, 1 top) and round `a` (radians).
    fn at(&self, t: f32, a: f32, phase: [f32; 4]) -> ([f32; 3], [f32; 3]) {
        let polar = std::f32::consts::PI * (1.0 - t);
        let (sp, cp) = polar.sin_cos();
        let (sa, ca) = a.sin_cos();
        let bump = 1.0
            + self.lumps
                * (0.55 * (3.0 * a + phase[0]).sin() * (2.0 * polar + phase[1]).sin()
                    + 0.45 * (5.0 * a + phase[2]).cos() * (3.0 * polar + phase[3]).sin());
        let unit = [sp * sa, cp, sp * ca];
        let [rx, ry, rz] = self.radius;
        let p = [unit[0] * rx * bump, ry + unit[1] * ry * bump, unit[2] * rz * bump];
        let n = normalize_or([unit[0] / rx, unit[1] / ry, unit[2] / rz], UP);
        (p, n)
    }
}

impl Generator for Foliage {
    fn mesh(&self, lod: Lod, material: u16) -> Mesh {
        let mut m = Mesh::default();
        let mut rng = Random::seeded(self.seed ^ 0x666f_6c69);
        let phase = [rng.range(0.0, 6.3), rng.range(0.0, 6.3), rng.range(0.0, 6.3), rng.range(0.0, 6.3)];
        let (rings, around) = lod.pick([(8usize, 14usize), (6, 10), (4, 8)]);
        let grid: Vec<Vec<([f32; 3], [f32; 3])>> = (0..=rings)
            .map(|j| {
                // The last column is the first again, and a pole one point, so the mass is closed.
                let column = |i: usize| if j == 0 || j == rings { 0 } else { i % around };
                let turn = |i: usize| column(i) as f32 / around as f32 * std::f32::consts::TAU;
                (0..=around).map(|i| self.at(j as f32 / rings as f32, turn(i), phase)).collect()
            })
            .collect();
        for j in 0..rings {
            for i in 0..around {
                let c = [(j, i), (j, i + 1), (j + 1, i + 1), (j + 1, i)];
                let (p, n) = (c.map(|(a, b)| grid[a][b].0), c.map(|(a, b)| grid[a][b].1));
                if j == 0 || j == rings - 1 {
                    // The poles' triangles (one corner of each quad is the pole twice).
                    let keep = if j == 0 { [0, 2, 3] } else { [0, 1, 2] };
                    tri(&mut m, keep.map(|k| p[k]), keep.map(|k| n[k]), material);
                } else {
                    quad(&mut m, p, n, material);
                }
            }
        }
        let (count, size) = match lod {
            Lod::Near => (self.leaves, self.leaf),
            Lod::Mid => (self.leaves / 3, self.leaf * 1.5),
            Lod::Far => (0, 0.0),
        };
        for _ in 0..count {
            let (t, a) = (rng.range(0.25, 1.0), rng.range(0.0, std::f32::consts::TAU));
            let (p, n) = self.at(t, a, phase);
            let tangent = perpendicular(n);
            let spin = rng.range(0.0, std::f32::consts::TAU);
            let (ss, cs) = spin.sin_cos();
            let other = cross(n, tangent);
            let tip = add(scale(tangent, cs), scale(other, ss));
            let side = cross(n, tip);
            let lift = add(p, scale(n, size * 0.15));
            let ps = [
                add(lift, scale(tip, -size * 0.5)),
                add(lift, scale(side, size * 0.32)),
                add(add(lift, scale(tip, size * 0.5)), scale(n, size * 0.2)),
                add(lift, scale(side, -size * 0.32)),
            ];
            quad(&mut m, ps, [n; 4], material);
        }
        m
    }
}

/// Litter on the ground: `count` pieces scattered over a disc `radius` metres round, each `size`
/// across (at random between the two), `height` its thickness as a share of its size (0: flat
/// chips, leaves and petals, curling `curl` at their ends; above 0: pebbles, rubble, shells),
/// seeded by `seed`. Near each pebble faceted, mid fewer facets, far every piece a single face.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Litter {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    pub count: u32,
    pub radius: f32,
    pub size: [f32; 2],
    #[serde(default)]
    pub height: f32,
    #[serde(default)]
    pub curl: f32,
    #[serde(default)]
    pub seed: u64,
}

impl Generator for Litter {
    fn mesh(&self, lod: Lod, material: u16) -> Mesh {
        let mut m = Mesh::default();
        let mut rng = Random::seeded(self.seed ^ 0x6c69_7474);
        let sides = lod.pick([6usize, 4, 3]);
        for _ in 0..self.count.max(1) {
            let (a, r) = (rng.range(0.0, std::f32::consts::TAU), self.radius * rng.next_f32().sqrt());
            let c = [a.sin() * r, 0.0, a.cos() * r];
            let size = rng.range(self.size[0], self.size[1]);
            let spin = rng.range(0.0, std::f32::consts::TAU);
            let squash = rng.range(0.6, 1.0);
            let rim: Vec<[f32; 3]> = (0..sides)
                .map(|k| {
                    let t = spin + k as f32 / sides as f32 * std::f32::consts::TAU;
                    let w = size * 0.5 * if k % 2 == 0 { 1.0 } else { squash };
                    [c[0] + t.sin() * w, 0.004, c[2] + t.cos() * w]
                })
                .collect();
            if self.height > 0.0 {
                // A pebble: a faceted dome.
                let top = [c[0], size * self.height, c[2]];
                for k in 0..sides {
                    let (p, q) = (rim[k], rim[(k + 1) % sides]);
                    let n = normalize_or(cross(sub(q, p), sub(top, p)), UP);
                    let n = if n[1] < 0.0 { scale(n, -1.0) } else { n };
                    tri(&mut m, [p, q, top], [n; 3], material);
                }
            } else {
                // A chip, its ends curling up.
                let lift = |p: [f32; 3]| {
                    let d = ((p[0] - c[0]).powi(2) + (p[2] - c[2]).powi(2)).sqrt() / (size * 0.5).max(1e-4);
                    [p[0], p[1] + self.curl * size * d * d, p[2]]
                };
                let centre = [c[0], 0.006, c[2]];
                for k in 0..sides {
                    let (p, q) = (lift(rim[k]), lift(rim[(k + 1) % sides]));
                    tri(&mut m, [centre, p, q], [[0.0, 1.0, 0.0]; 3], material);
                }
            }
        }
        m
    }
}
