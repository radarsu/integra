//! A section swept along a path: mouldings, bargeboards, curved rafters, railings, a ridge's
//! stacked tiles, a hanging rope's core.

use integra_math::polyline::simplify;
use integra_math::vec::*;
use serde::Deserialize;

use crate::shape::{Loft, Shaper, corners};
use crate::{Generator, Lod, Mesh};

/// Where a sweep goes.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Path {
    /// Straight runs between points, mitred at every corner.
    Points(Vec<[f32; 3]>),
    /// A smooth curve through the points (Catmull–Rom).
    Curve(Vec<[f32; 3]>),
    /// Part of a circle round `centre` in the plane square to `axis` (`"x"`, `"y"` or `"z"`),
    /// from `from` to `to` degrees (0 along the plane's first axis: y for x, z for y, x for z;
    /// counter-clockwise seen from the axis's end).
    Arc { centre: [f32; 3], radius: f32, from: f32, to: f32, axis: Axis },
    /// A line hanging between two points, `sag` metres below the straight line at its middle.
    Hang { from: [f32; 3], to: [f32; 3], sag: f32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Axis {
    X,
    Y,
    Z,
}

/// Segments of a smooth curve's span, and of a full turn, at each level.
const SPAN: [u32; 3] = [8, 4, 2];
const TURN: [u32; 3] = [48, 24, 12];
const HANG: [u32; 3] = [16, 8, 4];

impl Path {
    /// Its points at `lod`, each with whether the path turns sharply there (a mitre).
    pub fn points(&self, lod: Lod) -> (Vec<[f32; 3]>, Vec<bool>) {
        match self {
            Path::Points(p) => {
                let sharp = (0..p.len()).map(|k| k > 0 && k + 1 < p.len()).collect();
                (p.clone(), sharp)
            }
            Path::Curve(p) => {
                if p.len() < 3 {
                    return (p.clone(), vec![false; p.len()]);
                }
                let n = lod.pick(SPAN);
                let at = |k: isize| p[k.clamp(0, p.len() as isize - 1) as usize];
                let mut out = Vec::new();
                for k in 0..p.len() - 1 {
                    let (p0, p1, p2, p3) = (at(k as isize - 1), at(k as isize), at(k as isize + 1), at(k as isize + 2));
                    for s in 0..n {
                        let t = s as f32 / n as f32;
                        let (t2, t3) = (t * t, t * t * t);
                        let c = |i: usize| {
                            0.5 * (2.0 * p1[i]
                                + (-p0[i] + p2[i]) * t
                                + (2.0 * p0[i] - 5.0 * p1[i] + 4.0 * p2[i] - p3[i]) * t2
                                + (-p0[i] + 3.0 * p1[i] - 3.0 * p2[i] + p3[i]) * t3)
                        };
                        out.push([c(0), c(1), c(2)]);
                    }
                }
                out.push(p[p.len() - 1]);
                let sharp = vec![false; out.len()];
                (out, sharp)
            }
            Path::Arc { centre, radius, from, to, axis } => {
                let span = (to - from).abs();
                let n = ((span / 360.0 * lod.pick(TURN) as f32).ceil() as u32).max(2);
                let (a, b) = match axis {
                    Axis::X => ([0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
                    Axis::Y => ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
                    Axis::Z => ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
                };
                let out: Vec<[f32; 3]> = (0..=n)
                    .map(|k| {
                        let t = (from + (to - from) * k as f32 / n as f32).to_radians();
                        on(*centre, a, radius * t.cos(), b, radius * t.sin())
                    })
                    .collect();
                let sharp = vec![false; out.len()];
                (out, sharp)
            }
            Path::Hang { from, to, sag } => {
                let n = lod.pick(HANG);
                let out: Vec<[f32; 3]> = (0..=n)
                    .map(|k| {
                        let t = k as f32 / n as f32;
                        let mut p = lerp(*from, *to, t);
                        p[1] -= sag * 4.0 * t * (1.0 - t);
                        p
                    })
                    .collect();
                let sharp = vec![false; out.len()];
                (out, sharp)
            }
        }
    }
}

/// A frame along a path: the section's x (to the left, looking along the path with
/// its `up` up) and y, and how much to stretch the section along the bend there (a mitre):
/// `bend` the direction, `factor` how much.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Frame {
    pub x: [f32; 3],
    pub y: [f32; 3],
    pub bend: [f32; 3],
    pub factor: f32,
}

/// Frames along a path, one per point, carried along without twisting.
pub(crate) fn frames(points: &[[f32; 3]], up: [f32; 3]) -> Vec<Frame> {
    let n = points.len();
    let seg = |k: usize| normalize_or(sub(points[k + 1], points[k]), UP);
    let mut out = Vec::with_capacity(n);
    let mut x_prev: Option<[f32; 3]> = None;
    for k in 0..n {
        let (t_in, t_out) = (if k > 0 { seg(k - 1) } else { seg(0) }, if k + 1 < n { seg(k) } else { seg(n - 2) });
        let t = normalize_or(add(t_in, t_out), UP);
        let x = match x_prev {
            None => {
                let x = cross(up, t);
                if length(x) < 1e-4 { perpendicular(t) } else { normalize_or(x, UP) }
            }
            Some(x) => {
                let x = sub(x, scale(t, dot(x, t)));
                if length(x) < 1e-6 { perpendicular(t) } else { normalize_or(x, UP) }
            }
        };
        let y = cross(t, x);
        let bend = sub(t_out, t_in);
        let (bend, factor) =
            if length(bend) > 1e-5 { (normalize_or(bend, UP), 1.0 / dot(t_in, t).max(0.2)) } else { ([0.0; 3], 1.0) };
        out.push(Frame { x, y, bend, factor });
        x_prev = Some(x);
    }
    out
}

/// A point of the section `(px, py)` at a frame: stretched along the bend by the mitre.
pub(crate) fn at_frame(origin: [f32; 3], f: &Frame, p: [f32; 2]) -> [f32; 3] {
    let o = on([0.0; 3], f.x, p[0], f.y, p[1]);
    let along = dot(o, f.bend);
    add(origin, add(o, scale(f.bend, along * (f.factor - 1.0))))
}

/// A section swept along a path. The section is `(x, y)` points, counter-clockwise, x to the
/// path's left and y up (`up` decides which way is up; square to the path at its start, then
/// carried along without twisting). Creased at section corners sharper than `crease` degrees,
/// and at the path's corners (mitred).
///
/// Levels: arcs and curves in fewer segments, the section's small steps dropped (within
/// millimetres mid, a centimetre or so far); its outline stays.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sweep {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    pub section: Vec<[f32; 2]>,
    pub path: Path,
    /// The section is a closed outline (capped at both ends); else an open strip (a face).
    #[serde(default = "yes")]
    pub closed: bool,
    #[serde(default = "Sweep::default_up")]
    pub up: [f32; 3],
    #[serde(default = "Sweep::default_crease")]
    pub crease: f32,
}

fn yes() -> bool {
    true
}

impl Sweep {
    fn default_up() -> [f32; 3] {
        [0.0, 1.0, 0.0]
    }

    fn default_crease() -> f32 {
        40.0
    }

    /// A closed `section` along `path`, with every default.
    pub fn of(section: Vec<[f32; 2]>, path: Path) -> Sweep {
        Sweep { note: None, section, path, closed: true, up: Sweep::default_up(), crease: Sweep::default_crease() }
    }
}

const TOLERANCE: [f32; 3] = [0.0, 0.003, 0.012];

impl Generator for Sweep {
    fn mesh(&self, lod: Lod, material: u16) -> Mesh {
        let mut mesh = Mesh::default();
        let (points, sharp_along) = self.path.points(lod);
        if points.len() < 2 || self.section.len() < 2 {
            return mesh;
        }
        let section = if self.closed && self.section.len() > 3 {
            let mut open = self.section.clone();
            open.push(self.section[0]);
            let mut s = simplify(&open, lod.pick(TOLERANCE));
            s.pop();
            if s.len() >= 3 { s } else { self.section.clone() }
        } else {
            simplify(&self.section, lod.pick(TOLERANCE))
        };
        let frames = frames(&points, self.up);
        let rings: Vec<Vec<[f32; 3]>> =
            points.iter().zip(&frames).map(|(&p, f)| section.iter().map(|&q| at_frame(p, f, q)).collect()).collect();
        let mut s = Shaper { mesh: &mut mesh, material };
        s.loft(
            &rings,
            &Loft {
                closed: self.closed,
                sharp_around: corners(&section, self.closed, self.crease),
                sharp_along,
                around_is_u: false,
                along_level: true,
                flip: false,
            },
        );
        if self.closed && section.len() >= 3 {
            let mut start = rings[0].clone();
            start.reverse();
            s.polygon(&start, None);
            s.polygon(&rings[rings.len() - 1], None);
        }
        mesh
    }
}
