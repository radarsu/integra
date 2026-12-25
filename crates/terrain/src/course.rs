//! The course: a bending line from the map's +Z edge to its -Z edge that the land runs along
//! (`shape.course`), and the lines that follow it (a path, a river).
//!
//! A [`Line`] has one point per row of the map's grid, so it is a function of z: `x = f(z)`.
//! The course's line runs through control points at evenly spaced z, swaying to alternate sides
//! (a Catmull-Rom curve in x), and its floor is a width that varies along it. Every sample of the
//! map learns from it, once, three things ([`Course`]):
//!
//! - **along**: how far along the line its nearest point is, 0 at the +Z end to 1 at the -Z end
//!   (by arc length);
//! - **across**: its signed distance from the line, positive on the +X side;
//! - **beyond**: how far it lies outside the floor (negative inside it), the floor being the
//!   line's own width and any side pockets'.
//!
//! Off a bending line the nearest point of it leaps from one leg to the next. Out from the floor how
//! far along and how wide the floor is give way to the sample's own row's, which never leap, so
//! nothing that follows them (a height, a look) breaks along a hard line across the walls.
//!
//! The nearest point of a line is found by descent from a neighbour's answer (the sample before
//! it in its row, and the one before it in its column), so the whole map costs a few segment
//! tests per sample, not a search of the line.

use integra_kernel::Random;
use integra_math::ease::smoothstep;
use integra_math::plane;
use serde::{Deserialize, Serialize};

use crate::grid::{Frame, Grid, Heightfield};
use crate::noise::Fractal;
use crate::num::{clamp, clamp01, derive, lerp, max, min, salt};
use crate::pace::{Climb, Pace};
use crate::recipe::{CourseSpec, NoiseAmount, Shape};
use crate::view::View;

/// A line through the map with one point per grid row, in row order (z ascending, so from the
/// -Z end to the +Z end), and the arc length to each point from the first.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub points: Vec<[f32; 2]>,
    pub s: Vec<f32>,
}

/// Where a point is against a line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Nearest {
    /// The segment the nearest point is on (points `index` and `index + 1`) and how far along it,
    /// 0..1.
    pub index: usize,
    pub t: f32,
    /// 0 at the line's +Z end, 1 at its -Z end.
    pub along: f32,
    /// Signed distance, positive on the +X side, metres.
    pub across: f32,
    /// Unsigned distance, metres.
    pub distance: f32,
}

impl Line {
    /// The line `x = xs[j]` at every row of `frame`.
    pub fn from_rows(frame: Frame, xs: Vec<f32>) -> Line {
        let points: Vec<[f32; 2]> = xs.iter().enumerate().map(|(j, &x)| [x, frame.position(0, j)[1]]).collect();
        let mut s = Vec::with_capacity(points.len());
        let mut total = 0.0f32;
        for (k, p) in points.iter().enumerate() {
            if k > 0 {
                let q = points[k - 1];
                let (dx, dz) = (p[0] - q[0], p[1] - q[1]);
                total += (dx * dx + dz * dz).sqrt();
            }
            s.push(total);
        }
        Line { points, s }
    }

    /// Length, metres.
    pub fn length(&self) -> f32 {
        self.s[self.s.len() - 1]
    }

    /// The share of the way from the +Z end at arc length `s` from the -Z end.
    fn along_of(&self, s: f32) -> f32 {
        let len = self.length();
        if len <= 0.0 { 0.0 } else { clamp01(1.0 - s / len) }
    }

    /// The point `along` of the way from the +Z end (0) to the -Z end (1), and the index of the
    /// segment it is on.
    pub fn at(&self, along: f32) -> ([f32; 2], usize) {
        let target = (1.0 - clamp01(along)) * self.length();
        let k = self.s.partition_point(|&s| s < target).clamp(1, self.points.len() - 1);
        let (a, b) = (self.points[k - 1], self.points[k]);
        let span = self.s[k] - self.s[k - 1];
        let t = if span > 0.0 { clamp01((target - self.s[k - 1]) / span) } else { 0.0 };
        ([lerp(a[0], b[0], t), lerp(a[1], b[1], t)], k - 1)
    }

    /// The unit direction of segment `k`, from the -Z end towards the +Z end.
    pub fn tangent(&self, k: usize) -> [f32; 2] {
        let k = k.min(self.points.len() - 2);
        let (a, b) = (self.points[k], self.points[k + 1]);
        let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
        let len = max((dx * dx + dz * dz).sqrt(), 1e-6);
        [dx / len, dz / len]
    }

    /// Squared distance from `(x, z)` to segment `k`, and where on it.
    fn segment(&self, k: usize, x: f32, z: f32) -> (f32, f32) {
        let (q, t) = plane::closest_on_segment([x, z], self.points[k], self.points[k + 1]);
        let (px, pz) = (q[0] - x, q[1] - z);
        (px * px + pz * pz, t)
    }

    /// The nearest point found by descent along the line from segment `hint`.
    pub fn nearest(&self, x: f32, z: f32, hint: usize) -> Nearest {
        let last = self.points.len() - 2;
        let mut k = hint.min(last);
        let (mut d2, mut t) = self.segment(k, x, z);
        loop {
            let mut moved = false;
            for next in [k.wrapping_sub(1), k + 1] {
                if next > last {
                    continue;
                }
                let (e2, u) = self.segment(next, x, z);
                if e2 < d2 {
                    (k, d2, t, moved) = (next, e2, u, true);
                    break;
                }
            }
            if !moved {
                break;
            }
        }
        self.describe(k, t, d2, x, z)
    }

    fn describe(&self, k: usize, t: f32, d2: f32, x: f32, z: f32) -> Nearest {
        let (a, b) = (self.points[k], self.points[k + 1]);
        let (tx, tz) = (b[0] - a[0], b[1] - a[1]);
        let (px, pz) = (lerp(a[0], b[0], t), lerp(a[1], b[1], t));
        let distance = d2.sqrt();
        let side = tz * (x - px) - tx * (z - pz);
        let across = if side < 0.0 { -distance } else { distance };
        let s = lerp(self.s[k], self.s[k + 1], t);
        Nearest { index: k, t, along: self.along_of(s), across, distance }
    }

    /// The nearest point for every sample of `frame`, in sample order: each found by descent
    /// from its row neighbour's and its column neighbour's answers, the nearer kept.
    pub fn field(&self, frame: Frame) -> Vec<Nearest> {
        let (nx, nz) = (frame.nx, frame.nz);
        let mut out: Vec<Nearest> = Vec::with_capacity(nx * nz);
        for j in 0..nz {
            for i in 0..nx {
                let [x, z] = frame.position(i, j);
                let from_row = if i > 0 { out[j * nx + i - 1].index } else { j.min(self.points.len() - 2) };
                let mut best = self.nearest(x, z, from_row);
                if j > 0 {
                    let above = out[(j - 1) * nx + i].index;
                    if above != from_row {
                        let other = self.nearest(x, z, above);
                        if other.distance < best.distance {
                            best = other;
                        }
                    }
                }
                out.push(best);
            }
        }
        out
    }

    /// A line following this one at every row, `offsets` metres to its +X side there plus
    /// `meander` (an fBm of arc length), kept `inset` metres inside the map.
    pub fn beside(&self, frame: Frame, offsets: &[f32], meander: Option<&NoiseAmount>, seed: u64, inset: f32) -> Line {
        let noise = Fractal::fbm(derive(seed, salt("meander")) as u32, 3);
        let [x0, _, x1, _] = frame.bounds();
        let xs = self
            .points
            .iter()
            .zip(&self.s)
            .zip(offsets)
            .map(|((p, &s), offset)| {
                let wander = meander.map_or(0.0, |m| m.amount * noise.sample(s / m.scale, 0.37));
                clamp(p[0] + offset + wander, x0 + inset, x1 - inset)
            })
            .collect();
        Line::from_rows(frame, xs)
    }

    /// The value of `values` (one per point) at a nearest point, between its segment's ends.
    pub fn interpolate(&self, values: &[f32], n: &Nearest) -> f32 {
        lerp(values[n.index], values[n.index + 1], n.t)
    }
}

/// A side pocket: a short bending line out from the floor's edge, its half width at each point.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pocket {
    pub points: Vec<[f32; 2]>,
    pub half: Vec<f32>,
}

/// Points of a pocket's line.
const POCKET_POINTS: usize = 12;

/// The course as every sample sees it (see the module docs).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Course {
    pub line: Line,
    /// The floor's full width at each point of the line, metres.
    pub width: Vec<f32>,
    pub pockets: Vec<Pocket>,
    pub along: Grid<f32>,
    pub across: Grid<f32>,
    pub beyond: Grid<f32>,
    /// Height the course adds before weathering (its `profile`) and after it (its `steps`), per
    /// sample, metres.
    pub profile: Grid<f32>,
    pub steps: Grid<f32>,
    /// What it is like at every row of the map, and the stretches that make it so.
    pub pace: Pace,
    /// Its stretches that are looked along, and every sample's distance out of the nearest one's ground,
    /// negative on it, where there are any ([`crate::view`]).
    pub views: Vec<View>,
    pub view: Option<Grid<f32>>,
    /// The path's line and every sample's distance to it, once the path is laid.
    pub path: Option<Line>,
    pub path_distance: Option<Grid<f32>>,
    /// The river's line, its pools and their levels, once it is carved.
    pub river: Option<River>,
    /// The pond's middle and radius (`[x, z, radius]`), once it is carved (`shape.pond`).
    pub pond: Option<[f32; 3]>,
}

/// A river's line and its water: per sample, 0 or the pool it lies in plus one; each pool's level;
/// the level along its line.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct River {
    pub line: Line,
    pub pools: Grid<u16>,
    pub levels: Vec<f32>,
    /// The water's level at each point of the line, metres.
    pub surface: Vec<f32>,
}

/// A way along a course (its path, its river) as laid out with it: its line, how far its own
/// ground reaches either side of that at every point of it, and every sample's nearest point of it.
/// [`crate::path`] and [`crate::river`] lay the ground to it.
pub struct Way {
    pub line: Line,
    /// The path's half width, or the river's (its island within it), metres.
    pub half: Vec<f32>,
    pub near: Vec<Nearest>,
}

/// The ways along a course, until the ground is laid to them.
#[derive(Default)]
pub struct Ways {
    pub path: Option<Way>,
    pub river: Option<Way>,
}

/// How far beyond the path's edges and the river's banks ground is floor whatever the course's own
/// width there, metres.
const PATH_FLOOR: f32 = 4.0;
const RIVER_FLOOR: f32 = 1.5;
/// How far out from the floor what the nearest point of the line says has given way to the row's own,
/// metres.
const ROWS: f32 = 26.0;
/// The least metres between the path's edge and the river's, but where they cross.
const APART: f32 = 3.0;

impl Course {
    /// The course of `shape` (its `course`) on `frame`: its line and floor, and where its path and its
    /// river run ([`Ways`]: the ground is laid to them later).
    pub fn new(spec: &CourseSpec, shape: &Shape, frame: Frame, seed: u64) -> (Course, Ways) {
        let mut rng = Random::seeded(derive(seed, salt("course")));
        let [x0, z0, x1, z1] = frame.bounds();
        let (pace, xs, width) = if spec.stretches.is_empty() {
            let xs = bends(spec, frame, &mut rng);
            (Pace::even(frame.nz), xs, None)
        } else {
            let (pace, xs, width) = Pace::new(spec, shape.path.as_ref(), frame, seed);
            (pace, xs, Some(width))
        };
        let line = Line::from_rows(frame, xs);
        let width = width.unwrap_or_else(|| {
            let noise = Fractal::fbm(derive(seed, salt("course width")) as u32, 3);
            let wide = |&s: &f32| clamp01(0.5 + 0.6 * noise.sample(s / spec.width_scale, 0.5));
            line.s.iter().map(|s| lerp(spec.width[0], spec.width[1], wide(s))).collect()
        });

        let mut pockets = Vec::new();
        if let Some(p) = &spec.pockets {
            let count = p.count[0] + rng.below(p.count[1] - p.count[0] + 1);
            for k in 0..count {
                let along = lerp(0.15, 0.85, (k as f32 + 0.2 + 0.6 * rng.next_f32()) / count as f32);
                let (root, seg) = line.at(along);
                let [tx, tz] = line.tangent(seg);
                let side = if rng.next_f32() < 0.5 { -1.0 } else { 1.0 };
                let lean = rng.range(-0.5, 0.5);
                let (mut dx, mut dz) = (side * tz + lean * tx, -side * tx + lean * tz);
                let norm = max((dx * dx + dz * dz).sqrt(), 1e-6);
                (dx, dz) = (dx / norm, dz / norm);
                let length = rng.range(p.length[0], p.length[1]);
                let half = rng.range(p.width[0], p.width[1]) * 0.5;
                let floor = lerp(width[seg], width[seg + 1], 0.5) * 0.5;
                let start = [root[0] + dx * floor * 0.6, root[1] + dz * floor * 0.6];
                let keep = spec.margin + half;
                let tip = [
                    clamp(start[0] + dx * length, x0 + keep, x1 - keep),
                    clamp(start[1] + dz * length, z0 + keep, z1 - keep),
                ];
                let bend = rng.range(-0.25, 0.25) * length;
                let mid = [(start[0] + tip[0]) * 0.5 + tx * bend, (start[1] + tip[1]) * 0.5 + tz * bend];
                let mut points = Vec::with_capacity(POCKET_POINTS);
                let mut halves = Vec::with_capacity(POCKET_POINTS);
                for q in 0..POCKET_POINTS {
                    let t = q as f32 / (POCKET_POINTS - 1) as f32;
                    let (a, b, c) = ((1.0 - t) * (1.0 - t), 2.0 * t * (1.0 - t), t * t);
                    points.push([a * start[0] + b * mid[0] + c * tip[0], a * start[1] + b * mid[1] + c * tip[1]]);
                    halves.push(half * (1.0 - 0.45 * t * t));
                }
                pockets.push(Pocket { points, half: halves });
            }
        }

        // Every sample against the line, then against the pockets.
        let (nx, nz) = (frame.nx, frame.nz);
        let nearest = line.field(frame);
        let mut along = Grid::new(nx, nz, 0.0f32);
        let mut across = Grid::new(nx, nz, 0.0f32);
        let mut beyond = Grid::new(nx, nz, 0.0f32);
        for (k, n) in nearest.iter().enumerate() {
            along.data[k] = n.along;
            across.data[k] = n.across;
            let out = n.distance - line.interpolate(&width, n) * 0.5;
            let own = n.distance - width[k / nx] * 0.5;
            beyond.data[k] = lerp(out, own, smoothstep(0.0, ROWS, out));
        }
        let reach = spec.width[1] + spec.margin;
        for pocket in &pockets {
            let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
            for p in &pocket.points {
                for a in 0..2 {
                    lo[a] = min(lo[a], p[a]);
                    hi[a] = max(hi[a], p[a]);
                }
            }
            let pad = pocket.half[0] + reach;
            let (i0, j0) = frame.nearest(lo[0] - pad, lo[1] - pad);
            let (i1, j1) = frame.nearest(hi[0] + pad, hi[1] + pad);
            for j in j0..=j1 {
                for i in i0..=i1 {
                    let [x, z] = frame.position(i, j);
                    let out = pocket_beyond(pocket, x, z);
                    let k = beyond.index(i, j);
                    beyond.data[k] = min(beyond.data[k], out);
                }
            }
        }

        // Its path and its river, each on its own side, and the floor going round with them wherever
        // they leave it: neither is ever cut through a wall.
        let ways = Ways::new(shape, &line, &pace, frame, seed);
        let banks = shape.river.as_ref().map_or(0.0, |r| r.bank) + RIVER_FLOOR;
        for (way, verge) in [(&ways.path, PATH_FLOOR), (&ways.river, banks)] {
            let Some(way) = way else { continue };
            for (b, n) in beyond.data.iter_mut().zip(&way.near) {
                *b = min(*b, n.distance - way.line.interpolate(&way.half, n) - verge);
            }
        }

        for k in 0..along.len() {
            let own = line.along_of(line.s[k / nx]);
            along.data[k] = lerp(along.data[k], own, smoothstep(0.0, ROWS, beyond.data[k]));
        }

        // Heights along it: the profile's points drawn from their ranges, the steps' places,
        // heights and meandering edges.
        let profile_points: Vec<[f32; 2]> = spec.profile.iter().map(|p| [p[0], rng.range(p[1], p[2])]).collect();
        let mut profile = Grid::new(nx, nz, 0.0f32);
        let length = line.length();
        let climb = Climb::new(spec, &pace, &line, frame);
        for k in 0..profile.len() {
            let a = along.data[k];
            let climbed = climb.as_ref().map_or(a, |c| c.at(a));
            let mut h = if profile_points.is_empty() { 0.0 } else { eased(&profile_points, climbed) };
            if let Some([rise, reach]) = spec.ends {
                let to_end = min(a, 1.0 - a) * length;
                h += rise * (1.0 - smoothstep(0.0, reach, to_end));
            }
            profile.data[k] = h;
        }
        let mut steps = Grid::new(nx, nz, 0.0f32);
        if let Some(st) = &spec.steps {
            let count = st.count[0] + rng.below(st.count[1] - st.count[0] + 1);
            let skew = Fractal::fbm(derive(seed, salt("course steps")) as u32, 3);
            let placed: Vec<(f32, f32)> = (0..count)
                .map(|k| {
                    let at = lerp(0.12, 0.88, (k as f32 + 0.25 + 0.5 * rng.next_f32()) / count as f32);
                    (climb.as_ref().map_or(at, |c| c.along(at)), rng.range(st.height[0], st.height[1]))
                })
                .collect();
            for k in 0..steps.len() {
                let (a, c) = (along.data[k], across.data[k]);
                let mut h = 0.0;
                for (m, &(at, height)) in placed.iter().enumerate() {
                    let edge = st.skew * skew.sample(c / 25.0, m as f32 * 7.31);
                    let d = (a - at) * length + edge;
                    h += height * smoothstep(-st.sharp * 0.5, st.sharp * 0.5, d);
                }
                steps.data[k] = h;
            }
        }

        let views = match (&ways.path, spec.stretches.is_empty()) {
            (Some(path), false) => View::along(spec, &pace, &path.line, frame),
            _ => Vec::new(),
        };
        let view = (!views.is_empty()).then(|| crate::view::field(&views, frame));
        let course = Course {
            views,
            view,
            line,
            width,
            pockets,
            along,
            across,
            beyond,
            profile,
            steps,
            path: None,
            path_distance: None,
            pace,
            river: None,
            pond: None,
        };
        (course, ways)
    }
}

impl Ways {
    /// The path and the river of `shape` along `line`, keeping to the sides `pace` has them on, the
    /// river clear of the path and of its landings but where they cross.
    fn new(shape: &Shape, line: &Line, pace: &Pace, frame: Frame, seed: u64) -> Ways {
        let way = |line: Line, half: Vec<f32>| Way { near: line.field(frame), line, half };
        let path = shape.path.as_ref().map(|p| {
            let offsets: Vec<f32> = pace.side.iter().map(|side| side * p.offset).collect();
            let seed = derive(seed, salt("path"));
            let line = line.beside(frame, &offsets, p.meander.as_ref(), seed, p.width * 0.5 + p.shoulder);
            way(line, vec![p.width * 0.5; frame.nz])
        });
        let river = shape.river.as_ref().map(|r| {
            let seed = derive(seed, salt("river"));
            let offsets: Vec<f32> =
                pace.side.iter().zip(&pace.away).map(|(side, away)| side * away * r.offset).collect();
            let along = line.beside(frame, &offsets, r.meander.as_ref(), seed, r.width[1]);
            let half = crate::river::half_widths(r, pace, &along, seed);
            let along = match (&path, &shape.path) {
                (Some(path), Some(spec)) => {
                    let side = if r.offset < 0.0 { -1.0 } else { 1.0 };
                    let landings: Vec<[f32; 2]> =
                        spec.landings.iter().map(|&[at, radius]| [path.line.at(at).0[1], radius]).collect();
                    let xs = along.points.iter().enumerate().map(|(k, &[x, z])| {
                        let mut clear = path.half[k] + APART;
                        for &[at, radius] in &landings {
                            let d = if z < at { at - z } else { z - at };
                            clear = max(clear, 1.3 * radius * (1.0 - smoothstep(radius, 2.2 * radius, d)));
                        }
                        // Out to its own side, as far as it is on it: not at all where they cross.
                        let side = side * pace.side[k];
                        let out = side * side * (clear + half[k]);
                        let beside = path.line.points[k][0];
                        if side < 0.0 { min(x, beside - out) } else { max(x, beside + out) }
                    });
                    let [x0, _, x1, _] = frame.bounds();
                    Line::from_rows(frame, xs.map(|x| clamp(x, x0 + r.width[1], x1 - r.width[1])).collect())
                }
                _ => along,
            };
            way(along, half)
        });
        Ways { path, river }
    }
}

/// The line's `x` at every row through `bends` control points at evenly spaced z, swaying to
/// alternate sides (a course without stretches).
fn bends(spec: &CourseSpec, frame: Frame, rng: &mut Random) -> Vec<f32> {
    let [x0, z0, x1, z1] = frame.bounds();
    let half_map = (x1 - x0) * 0.5;
    let centre = (x0 + x1) * 0.5;
    let room = max(0.0, half_map - spec.width[1] * 0.5 - spec.margin);
    // Control points from the +Z end (k = 0) to the -Z end, x swaying to alternate sides.
    let bends = spec.bends[0] + rng.below(spec.bends[1] - spec.bends[0] + 1);
    let n = bends as usize + 2;
    let mut side = if rng.next_f32() < 0.5 { -1.0 } else { 1.0 };
    let mut control = vec![centre; n];
    for c in control.iter_mut().take(n - 1).skip(1) {
        *c = centre + side * room * spec.sway * rng.range(0.55, 1.0);
        side = -side;
    }
    (0..frame.nz)
        .map(|j| {
            let z = frame.position(0, j)[1];
            let u = clamp((z1 - z) / max(z1 - z0, 1e-6), 0.0, 1.0) * (n - 1) as f32;
            let k = min(u.floor(), (n - 2) as f32) as usize;
            let t = u - k as f32;
            let p = |m: isize| control[m.clamp(0, n as isize - 1) as usize];
            let k = k as isize;
            let x = catmull_rom(p(k - 1), p(k), p(k + 1), p(k + 2), t);
            clamp(x, centre - room, centre + room)
        })
        .collect()
}

/// How far `(x, z)` lies outside a pocket (negative inside).
fn pocket_beyond(pocket: &Pocket, x: f32, z: f32) -> f32 {
    let mut best = f32::MAX;
    for k in 0..pocket.points.len() - 1 {
        let (a, b) = (pocket.points[k], pocket.points[k + 1]);
        let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
        let len2 = dx * dx + dz * dz;
        let t = if len2 > 0.0 { clamp01(((x - a[0]) * dx + (z - a[1]) * dz) / len2) } else { 0.0 };
        let (px, pz) = (a[0] + dx * t - x, a[1] + dz * t - z);
        let out = (px * px + pz * pz).sqrt() - lerp(pocket.half[k], pocket.half[k + 1], t);
        best = min(best, out);
    }
    best
}

/// A uniform Catmull-Rom curve through `b` and `c` at `t` (0..1).
fn catmull_rom(a: f32, b: f32, c: f32, d: f32, t: f32) -> f32 {
    let (t2, t3) = (t * t, t * t * t);
    0.5 * ((2.0 * b) + (c - a) * t + (2.0 * a - 5.0 * b + 4.0 * c - d) * t2 + (3.0 * b - a - 3.0 * c + d) * t3)
}

/// `[along, height]` points eased into each other (smoothstep), held past the ends.
fn eased(points: &[[f32; 2]], along: f32) -> f32 {
    let k = points.partition_point(|p| p[0] <= along);
    if k == 0 {
        return points[0][1];
    }
    if k == points.len() {
        return points[k - 1][1];
    }
    let (a, b) = (points[k - 1], points[k]);
    lerp(a[1], b[1], smoothstep(a[0], b[0], along))
}

/// The ground's height along `line` at each of its points, averaged over `window` points either
/// side (twice, a triangle filter).
pub fn profile(ground: &Heightfield, line: &Line, window: usize) -> Vec<f32> {
    let raw: Vec<f32> = line.points.iter().map(|p| ground.height_at(p[0], p[1])).collect();
    averaged(&raw, window)
}

/// `values` averaged over `window` either side, twice (a triangle filter).
pub fn averaged(values: &[f32], window: usize) -> Vec<f32> {
    box_filter(&box_filter(values, window), window)
}

fn box_filter(values: &[f32], window: usize) -> Vec<f32> {
    let n = values.len();
    (0..n)
        .map(|k| {
            let (a, b) = (k.saturating_sub(window), (k + window).min(n - 1));
            let mut sum = 0.0f32;
            for v in &values[a..=b] {
                sum += v;
            }
            sum / (b - a + 1) as f32
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A course of `bends` alone on `frame`: no path, no river.
    fn laid(bends: u32, frame: Frame, seed: u64) -> Course {
        let spec = spec(bends);
        let mut shape: Shape = serde_json::from_value(serde_json::json!({ "layers": [] })).expect("a shape");
        shape.course = Some(spec.clone());
        Course::new(&spec, &shape, frame, seed).0
    }

    fn spec(bends: u32) -> CourseSpec {
        CourseSpec {
            note: None,
            bends: [bends, bends],
            sway: 0.8,
            margin: 10.0,
            width: [20.0, 30.0],
            width_scale: 60.0,
            profile: vec![[0.0, 0.0, 0.0], [1.0, -10.0, -10.0]],
            steps: None,
            ends: None,
            pockets: Some(crate::recipe::Pockets {
                note: None,
                count: [2, 2],
                length: [20.0, 30.0],
                width: [10.0, 14.0],
            }),
            stretches: Vec::new(),
            mouths: None,
        }
    }

    #[test]
    fn the_line_runs_end_to_end_bending_and_every_sample_knows_where_it_is_on_it() {
        let frame = Frame::centred([160.0, 400.0], 1.0);
        let c = laid(3, frame, 7);
        let [x0, _, x1, _] = frame.bounds();
        let xs: Vec<f32> = c.line.points.iter().map(|p| p[0]).collect();
        let (lo, hi) = xs.iter().fold((f32::MAX, f32::MIN), |(a, b), &x| (a.min(x), b.max(x)));
        assert!(hi - lo > 40.0, "it bends: x from {lo} to {hi}");
        assert!(lo > x0 + 10.0 && hi < x1 - 10.0, "inside the map");
        assert!(c.line.length() > 400.0, "a bending line is longer than the map: {}", c.line.length());
        // along: 0 at the +Z end, 1 at the -Z end, growing towards -Z on the line.
        let (i, _) = frame.nearest(c.line.points[0][0], 0.0);
        assert!(c.along.get(i, frame.nz - 1) < 0.02 && c.along.get(i, 0) > 0.98);
        // across and beyond agree with a brute-force search of the line.
        for &(x, z) in &[(-60.0, 100.0), (30.0, -150.0), (0.0, 0.0), (75.0, 190.0)] {
            let (i, j) = frame.nearest(x, z);
            let brute = (0..c.line.points.len() - 1).map(|k| c.line.segment(k, x, z).0).fold(f32::MAX, f32::min).sqrt();
            assert!((c.across.get(i, j).abs() - brute).abs() < 0.05, "at {x},{z}: {} vs {brute}", c.across.get(i, j));
        }
        // The floor: inside on the line, outside far from it (bar a pocket).
        let mid = c.line.points[200];
        let (i, j) = frame.nearest(mid[0], mid[1]);
        assert!(c.beyond.get(i, j) < -9.0);
        assert_eq!(c.pockets.len(), 2);
        let tip = *c.pockets[0].points.last().unwrap();
        let (i, j) = frame.nearest(tip[0], tip[1]);
        assert!(c.beyond.get(i, j) < 0.0, "a pocket's end is floor too");
        // The profile eases from one end's height to the other's.
        assert!(c.profile.get(i, frame.nz - 1).abs() < 0.01 && (c.profile.get(i, 0) + 10.0).abs() < 0.01);
    }

    #[test]
    fn the_same_seed_lays_the_same_course_and_another_a_different_one() {
        let frame = Frame::centred([120.0, 300.0], 1.0);
        assert_eq!(laid(2, frame, 3), laid(2, frame, 3));
        assert_ne!(laid(2, frame, 3).line, laid(2, frame, 4).line);
    }
}
