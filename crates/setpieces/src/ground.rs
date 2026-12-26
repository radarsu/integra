//! What the land, the road and the growth offer whoever builds beside them, read once for a whole
//! road: a coarse grid ([`CELL`] metres, its samples on the land's own) that every search asks
//! first, and the road as points a metre apart. Features of the land ([`Near`]) are made when the
//! first piece asks for them.

use std::cell::OnceCell;
use std::cmp::Reverse;
use std::collections::BinaryHeap;

use integra_kernel::math::Vec3;
use integra_math::ease::smoothstep;
use integra_math::plane::{self, closest_on_segment};
use integra_terrain::ecology::band;
use integra_terrain::habitat::Habitat;
use integra_terrain::num::{clamp01, lerp, max, min, order_key, within};
use integra_terrain::recipe::{Niche, ScatterLayer};
use integra_terrain::scatter::Props;
use integra_terrain::{Clearing, Frame, Recipe};
use serde_json::json;

use crate::Scene;
use crate::book::Near;
use crate::sight::LOW;

/// Metres between two samples of the coarse grid (the nearest whole number of the land's own).
pub(crate) const CELL: f32 = 4.0;
/// Ground as steep as this (rise over run) is a face, nothing to stand on.
pub(crate) const FACE: f32 = 1.0;
/// Growth at least this tall is a tree: it closes a view and makes a wood.
const TREE: f32 = 4.0;
/// The share of a tree's height its crown begins at: under it one sees between the trunks.
const CROWN_FROM: f32 = 0.35;
/// How much of a view through a cell all under crowns they close.
const CROWN_CLOSES: f32 = 0.6;
/// Clear sight left (0..1) at which something behind the leaves is no longer seen.
const CLEAR: f32 = 0.4;
/// A walker's eyes over the road, metres.
pub(crate) const EYE: f32 = 1.6;
/// How far on along the road whoever walks it looks, metres: into a bend, not off its outer side.
const GAZE: f32 = 20.0;
/// Metres along the road either way a bend is measured over.
const BEND: f32 = 20.0;
/// How far either side of the road the steep ground that makes narrows is looked for, metres.
const NARROW_REACH: f32 = 60.0;

/// The eight ways out of a cell, in cells, and how long a step that way is.
const WAYS: [(isize, isize, f32); 8] = [
    (1, 0, 1.0),
    (1, 1, std::f32::consts::SQRT_2),
    (0, 1, 1.0),
    (-1, 1, std::f32::consts::SQRT_2),
    (-1, 0, 1.0),
    (-1, -1, std::f32::consts::SQRT_2),
    (0, -1, 1.0),
    (1, -1, std::f32::consts::SQRT_2),
];

/// The unit vector from `a` to `b`, if they are apart.
pub(crate) fn towards(a: [f32; 2], b: [f32; 2]) -> Option<[f32; 2]> {
    let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
    let len = (dx * dx + dz * dz).sqrt();
    (len > 1e-4).then(|| [dx / len, dz / len])
}

/// To the right of whoever goes `way` (Y up, X east, Z south).
pub(crate) fn right([x, z]: [f32; 2]) -> [f32; 2] {
    [-z, x]
}

pub(crate) fn dot2(a: [f32; 2], b: [f32; 2]) -> f32 {
    a[0] * b[0] + a[1] * b[1]
}

/// The road as points about a metre apart, from its first end to its second.
pub(crate) struct Road {
    pub points: Vec<[f32; 2]>,
    /// The way it goes at each point, smoothed over a few metres.
    pub heading: Vec<[f32; 2]>,
    /// Where whoever walks it looks from each point, a unit: some way on along it ([`GAZE`]), to its second
    /// end and to its first. Before a bend that is not the way it goes.
    pub gaze: [Vec<[f32; 2]>; 2],
    /// Its surface at each point, metres.
    pub height: Vec<f32>,
    /// Metres between two points.
    pub step: f32,
    /// Metres from its middle to its edge.
    pub half: f32,
}

impl Road {
    fn new(scene: &Scene) -> Road {
        let line = scene.road;
        let mut length = 0.0;
        for w in line.windows(2) {
            length += ((w[1][0] - w[0][0]) * (w[1][0] - w[0][0]) + (w[1][1] - w[0][1]) * (w[1][1] - w[0][1])).sqrt();
        }
        let n = max(length.floor(), 1.0) as usize;
        let step = max(length / n as f32, 1e-3);
        let mut points = Vec::with_capacity(n + 1);
        let mut along = 0.0f32;
        for w in line.windows(2) {
            let (dx, dz) = (w[1][0] - w[0][0], w[1][1] - w[0][1]);
            let span = (dx * dx + dz * dz).sqrt();
            while span > 0.0 && points.len() <= n && points.len() as f32 * step <= along + span {
                let t = (points.len() as f32 * step - along) / span;
                points.push([w[0][0] + dx * t, w[0][1] + dz * t]);
            }
            along += span;
        }
        if let Some(&last) = line.last() {
            while points.len() <= n {
                points.push(last);
            }
        }
        let reach = max((3.0 / step).round(), 1.0) as usize;
        let last = points.len() - 1;
        let heading: Vec<[f32; 2]> = (0..points.len())
            .map(|k| towards(points[k.saturating_sub(reach)], points[(k + reach).min(last)]).unwrap_or([0.0, 1.0]))
            .collect();
        let on = max((GAZE / step).round(), 1.0) as usize;
        let gaze = [false, true].map(|back| {
            let to = |k: usize| if back { k.saturating_sub(on) } else { (k + on).min(last) };
            let goes = |k: usize| heading[k].map(|v: f32| if back { -v } else { v });
            (0..points.len()).map(|k| towards(points[k], points[to(k)]).unwrap_or(goes(k))).collect()
        });
        let height = points.iter().map(|p| scene.land.surface_at(p[0], p[1]).height).collect();
        Road { points, heading, gaze, height, step, half: scene.width * 0.5 }
    }

    pub fn length(&self) -> f32 {
        (self.points.len() - 1) as f32 * self.step
    }

    /// How many points `metres` along it are.
    pub fn steps(&self, metres: f32) -> usize {
        (metres / self.step).round() as usize
    }

    /// The point `k + by` points along, held to its ends.
    fn from(&self, k: usize, by: isize) -> usize {
        (k as isize + by).clamp(0, self.points.len() as isize - 1) as usize
    }

    /// The nearest point of the road to `p`, found by going down from point `hint`: its index, how
    /// far it is, and on which side (positive to the right of who goes from its first end).
    pub fn nearest(&self, p: [f32; 2], hint: usize) -> (usize, f32) {
        let d2 = |k: usize| {
            let q = self.points[k];
            (q[0] - p[0]) * (q[0] - p[0]) + (q[1] - p[1]) * (q[1] - p[1])
        };
        let last = self.points.len() - 1;
        let mut k = hint.min(last);
        let mut best = d2(k);
        loop {
            let ahead = if k < last { d2(k + 1) } else { f32::MAX };
            let behind = if k > 0 { d2(k - 1) } else { f32::MAX };
            if ahead < best && ahead <= behind {
                (k, best) = (k + 1, ahead);
            } else if behind < best {
                (k, best) = (k - 1, behind);
            } else {
                break;
            }
        }
        for (a, b) in [(k.saturating_sub(1), k), (k, (k + 1).min(last))] {
            if a < b {
                let (q, _) = closest_on_segment(p, self.points[a], self.points[b]);
                best = min(best, (q[0] - p[0]) * (q[0] - p[0]) + (q[1] - p[1]) * (q[1] - p[1]));
            }
        }
        let side = [p[0] - self.points[k][0], p[1] - self.points[k][1]];
        let off = best.sqrt();
        (k, if dot2(side, right(self.heading[k])) < 0.0 { -off } else { off })
    }

    /// How sharply it bends at point `k`: the sine of the turn over [`BEND`] metres either way,
    /// positive to the right.
    fn bend(&self, k: usize) -> f32 {
        let by = self.steps(BEND) as isize;
        let (a, b) = (self.heading[self.from(k, -by)], self.heading[self.from(k, by)]);
        let sine = dot2(b, right(a));
        // Past a right angle the sine falls again: it is as sharp as can be.
        if dot2(a, b) >= 0.0 {
            sine
        } else if sine < 0.0 {
            -1.0
        } else {
            1.0
        }
    }
}

/// No road, no face near.
pub(crate) const NONE: u32 = u32::MAX;

/// The land read for building on (see the module docs).
pub(crate) struct Ground<'a> {
    pub scene: &'a Scene<'a>,
    /// The coarse grid.
    pub frame: Frame,
    /// Mean, least and most ground height of the block round each sample, metres.
    mean: Vec<f32>,
    low: Vec<f32>,
    high: Vec<f32>,
    /// The steepest of each block (rise over run).
    steep: Vec<f32>,
    pub road: Road,
    /// The farthest off the road any piece may be, metres.
    reach: f32,
    /// Each sample's nearest point of the road, and how far off it lies (see [`Road::nearest`]).
    pub on: Vec<u32>,
    pub off: Vec<f32>,
    /// How far each sample is from the nearest ground reserved, metres (under 0: on it).
    pub kept: Vec<f32>,
    /// The share of each block under crowns, and where they begin and end over the sea, metres.
    cover: Vec<f32>,
    crown: Vec<[f32; 2]>,
    /// What of the growth is tall enough to hide anything ([`LOW`]): the few of it a line of sight asks.
    pub tall: Props,
    /// The nearest face to each sample (its sample, or [`NONE`]), and how high each face's top is.
    faces: OnceCell<(Vec<u32>, Vec<f32>)>,
    /// Features that are the same for every piece, by [`Near`]; empty until asked for.
    fields: [OnceCell<Vec<f32>>; Near::ALL.len()],
    /// [`Ground::cover`] evened over a few metres: how much of a wood each sample stands in.
    wood: OnceCell<Vec<f32>>,
    habitat: OnceCell<Habitat>,
}

impl<'a> Ground<'a> {
    pub fn read(scene: &'a Scene<'a>, reach: f32) -> Ground<'a> {
        let land = scene.land;
        let fine = land.ground.frame;
        let step = (max((CELL / fine.cell).round(), 1.0)) as usize;
        let frame = Frame {
            origin: fine.origin,
            cell: fine.cell * step as f32,
            nx: (fine.nx - 1) / step + 1,
            nz: (fine.nz - 1) / step + 1,
        };
        let n = frame.nx * frame.nz;
        let (mut mean, mut low, mut high, mut steep) = (vec![0.0f32; n], vec![0.0; n], vec![0.0; n], vec![0.0; n]);
        let (heights, slopes) = (&land.ground.heights.data, &land.slope.data);
        let half = step / 2;
        for cj in 0..frame.nz {
            let (j0, j1) = ((cj * step).saturating_sub(half), (cj * step + step - half).min(fine.nz));
            for ci in 0..frame.nx {
                let (i0, i1) = ((ci * step).saturating_sub(half), (ci * step + step - half).min(fine.nx));
                let (mut sum, mut lo, mut hi, mut most) = (0.0f32, f32::MAX, f32::MIN, 0.0f32);
                for j in j0..j1 {
                    let row = j * fine.nx;
                    for (&h, &s) in heights[row + i0..row + i1].iter().zip(&slopes[row + i0..row + i1]) {
                        sum += h;
                        lo = min(lo, h);
                        hi = max(hi, h);
                        most = max(most, s);
                    }
                }
                let c = cj * frame.nx + ci;
                mean[c] = sum / ((j1 - j0) * (i1 - i0)) as f32;
                (low[c], high[c], steep[c]) = (lo, hi, most);
            }
        }
        let road = Road::new(scene);
        // The nearest of the road spread over the grid from the samples it passes, then found
        // exactly from there.
        let mut on = vec![NONE; n];
        for (k, p) in road.points.iter().enumerate() {
            let (i, j) = frame.nearest(p[0], p[1]);
            let c = j * frame.nx + i;
            let at = frame.position(i, j);
            let d = |q: [f32; 2]| (q[0] - at[0]) * (q[0] - at[0]) + (q[1] - at[1]) * (q[1] - at[1]);
            if on[c] == NONE || d(*p) < d(road.points[on[c] as usize]) {
                on[c] = k as u32;
            }
        }
        spread(&frame, &mut on, |k| road.points[k as usize]);
        let mut off = vec![0.0f32; n];
        for (c, on) in on.iter_mut().enumerate() {
            let (k, d) = road.nearest(frame.position(c % frame.nx, c / frame.nx), *on as usize);
            (*on, off[c]) = (k as u32, d);
        }
        let kept = (0..n)
            .map(|c| {
                let at = frame.position(c % frame.nx, c / frame.nx);
                scene.reserved.iter().fold(f32::MAX, |m, c| min(m, plane::distance([c.x, c.z], at) - c.radius))
            })
            .collect();
        let mut tall = scene.growth.clone();
        tall.fell(&scene.growth.items.iter().map(|p| scene.growth.height(p) <= LOW).collect::<Vec<_>>());
        let mut ground = Ground {
            scene,
            frame,
            mean,
            low,
            high,
            steep,
            road,
            reach: reach + CELL,
            on,
            off,
            kept,
            cover: vec![0.0; n],
            crown: vec![[f32::MAX, f32::MIN]; n],
            tall,
            faces: OnceCell::new(),
            fields: [const { OnceCell::new() }; Near::ALL.len()],
            wood: OnceCell::new(),
            habitat: OnceCell::new(),
        };
        ground.grow();
        ground
    }

    /// The crowns of what grows there.
    fn grow(&mut self) {
        let growth = self.scene.growth;
        let area = self.frame.cell * self.frame.cell;
        for p in &growth.items {
            let layer = &growth.layers[p.layer as usize];
            let tall = layer.height * p.scale;
            if tall < TREE {
                continue;
            }
            let r = max(layer.canopy, layer.radius) * p.scale;
            let (i, j) = self.frame.nearest(p.x, p.z);
            let c = j * self.frame.nx + i;
            self.cover[c] = min(self.cover[c] + std::f32::consts::PI * r * r / area, 1.0);
            let [from, to] = &mut self.crown[c];
            *from = min(*from, p.y + tall * CROWN_FROM);
            *to = max(*to, p.y + tall);
        }
    }

    pub fn cells(&self) -> usize {
        self.off.len()
    }

    /// The coarse sample nearest a point.
    pub fn cell(&self, at: [f32; 2]) -> usize {
        let (i, j) = self.frame.nearest(at[0], at[1]);
        j * self.frame.nx + i
    }

    pub fn position(&self, c: usize) -> [f32; 2] {
        self.frame.position(c % self.frame.nx, c / self.frame.nx)
    }

    /// The nearest point of the road to `at` and how far off it that is.
    pub fn road_at(&self, at: [f32; 2]) -> (usize, f32) {
        self.road.nearest(at, self.on[self.cell(at)] as usize)
    }

    /// The sample `(di, dj)` cells from `c`, if the grid has it.
    fn step(&self, c: usize, di: isize, dj: isize) -> Option<usize> {
        self.about([(c % self.frame.nx) as isize, (c / self.frame.nx) as isize], di, dj)
    }

    /// The sample `(di, dj)` cells from column and row `at`, if the grid has it.
    #[inline]
    fn about(&self, at: [isize; 2], di: isize, dj: isize) -> Option<usize> {
        let (i, j) = (at[0] + di, at[1] + dj);
        (i >= 0 && j >= 0 && i < self.frame.nx as isize && j < self.frame.nz as isize)
            .then(|| j as usize * self.frame.nx + i as usize)
    }

    /// `f` of every sample (its index, its column and row) near enough the road for any piece, 0
    /// for the rest.
    fn each(&self, mut f: impl FnMut(usize, [isize; 2]) -> f32) -> Vec<f32> {
        let mut out = vec![0.0; self.cells()];
        for j in 0..self.frame.nz {
            for i in 0..self.frame.nx {
                let c = j * self.frame.nx + i;
                if max(self.off[c], -self.off[c]) <= self.reach {
                    out[c] = f(c, [i as isize, j as isize]);
                }
            }
        }
        out
    }

    /// How well the sample `c` meets a niche, 0..1, as the scatter reads it.
    pub fn niche(&self, niche: &Niche, c: usize) -> f32 {
        let land = self.scene.land;
        let [x, z] = self.position(c);
        let (i, j) = land.ground.frame.nearest(x, z);
        let k = land.zones.index(i, j);
        let mut s = 1.0f32;
        if let Some(b) = niche.moisture {
            s *= band(b, land.moisture.data[k]);
        }
        if let Some(b) = niche.slope {
            s *= band(b, land.slope.data[k]);
        }
        if let Some(b) = niche.shore {
            s *= band(b, land.hydrology.shore.data[k]);
        }
        if s > 0.0 && (niche.height.is_some() || niche.above.is_some() || niche.drained.is_some()) {
            let habitat = self.habitat.get_or_init(|| habitat(self.scene.land));
            if let Some(b) = niche.height {
                s *= band(b, habitat.height_share(land.ground.heights.data[k]));
            }
            if let Some(b) = niche.above {
                s *= band(b, habitat.above(x, z));
            }
            if let Some(b) = niche.drained {
                s *= band(b, habitat.drained(x, z));
            }
        }
        s
    }

    /// How much the sample `c` is at `near`, 0..1, for a piece of `radius`.
    pub fn near(&self, near: Near, c: usize, radius: f32) -> f32 {
        match near {
            // The foot is where the piece ends: its back to the face, no more than a few steps out.
            Near::CliffFoot => {
                let Some((f, top)) = self.face(c) else { return 0.0 };
                let (at, face) = (self.position(c), self.position(f));
                let away = ((face[0] - at[0]) * (face[0] - at[0]) + (face[1] - at[1]) * (face[1] - at[1])).sqrt();
                smoothstep(3.0, 7.0, top - self.mean[c]) * band([0.0, radius * 0.7, radius + 5.0, radius + 12.0], away)
            }
            Near::Shore => {
                let land = self.scene.land;
                let [x, z] = self.position(c);
                let (i, j) = land.ground.frame.nearest(x, z);
                let shore = land.hydrology.shore.get(i, j);
                band([0.0, 1.0, radius + 1.0, radius + 7.0], shore)
            }
            _ => self.fields[near as usize].get_or_init(|| self.field(near))[c],
        }
    }

    /// The face nearest sample `c`: its sample and the height of its top.
    fn face(&self, c: usize) -> Option<(usize, f32)> {
        let (faces, tops) = self.faces.get_or_init(|| {
            let mut tops = vec![0.0; self.cells()];
            let mut faces: Vec<u32> = (0..self.cells())
                .map(|c| {
                    if self.steep[c] < FACE {
                        return NONE;
                    }
                    let (mut lo, mut hi) = (self.low[c], self.high[c]);
                    for (di, dj, _) in WAYS {
                        if let Some(m) = self.step(c, di, dj) {
                            lo = min(lo, self.low[m]);
                            hi = max(hi, self.high[m]);
                        }
                    }
                    tops[c] = hi;
                    if hi - lo >= 5.0 { c as u32 } else { NONE }
                })
                .collect();
            spread(&self.frame, &mut faces, |c| self.position(c as usize));
            (faces, tops)
        });
        let f = faces[c];
        (f != NONE).then(|| (f as usize, tops[f as usize]))
    }

    /// A feature over the whole grid.
    fn field(&self, near: Near) -> Vec<f32> {
        // Steps of about `metres` each way out.
        let ways = |metres: f32| {
            WAYS.map(|(di, dj, length)| {
                let by = (metres / (self.frame.cell * length)).round() as isize;
                (di * by, dj * by)
            })
        };
        match near {
            Near::CliffFoot | Near::Shore => unreachable!("measured for each piece"),
            Near::Bend => {
                let mut looked = self.looked_at();
                for (c, v) in looked.iter_mut().enumerate() {
                    if *v > 0.0 {
                        let turn = self.road.bend(self.on[c] as usize);
                        let outside = if self.off[c] < 0.0 { turn } else { -turn };
                        *v = smoothstep(6.0, 20.0, *v) * smoothstep(0.2, 0.55, outside);
                    }
                }
                looked
            }
            Near::Crest => {
                let out = ways(24.0);
                self.each(|c, at| {
                    let (mut lower, mut drop) = (0.0f32, 0.0f32);
                    for (di, dj) in out {
                        // A map's edge is no lower: nothing stands over what is not there.
                        let fall = self.about(at, di, dj).map_or(0.0, |m| self.mean[c] - self.mean[m]);
                        lower += if fall > 1.5 { 0.125 } else { 0.0 };
                        drop += fall * 0.125;
                    }
                    smoothstep(0.5, 0.8, lower) * smoothstep(1.0, 4.0, drop)
                })
            }
            Near::Hollow => {
                let out = [ways(12.0), ways(20.0), ways(28.0)];
                self.each(|c, at| {
                    let mut closed = 0.0f32;
                    for w in 0..WAYS.len() {
                        if out.iter().any(|ring| {
                            self.about(at, ring[w].0, ring[w].1).is_none_or(|m| self.mean[m] - self.mean[c] > 4.0)
                        }) {
                            closed += 0.125;
                        }
                    }
                    smoothstep(0.55, 0.85, closed)
                })
            }
            Near::Narrows => self.beside_the_road(self.narrows()),
            Near::Pass => self.beside_the_road(self.passes()),
            Near::WoodEdge => {
                let wood = self.wood();
                self.each(|c, at| {
                    let (mut thick, mut thin) = (0.0f32, 1.0f32);
                    for (di, dj, _) in WAYS {
                        let w = self.about(at, di * 3, dj * 3).map_or(wood[c], |m| wood[m]);
                        thick = max(thick, w);
                        thin = min(thin, w);
                    }
                    smoothstep(0.15, 0.4, thick - thin)
                })
            }
            Near::Clearing => {
                let wood = self.wood();
                let out = ways(16.0);
                self.each(|c, at| {
                    let mut round = 0.0f32;
                    for (di, dj) in out {
                        round += self.about(at, di, dj).map_or(0.0, |m| min(wood[m], 0.5)) * 0.125;
                    }
                    smoothstep(0.15, 0.3, round) * clamp01(1.5 - 2.0 * wood[c] / max(round, 0.01))
                })
            }
        }
    }

    /// How much of a wood each sample stands in: the crowns over it and its neighbours.
    fn wood(&self) -> &[f32] {
        self.wood.get_or_init(|| {
            let mut wood = vec![0.0; self.cells()];
            for j in 0..self.frame.nz as isize {
                for i in 0..self.frame.nx as isize {
                    let c = j as usize * self.frame.nx + i as usize;
                    let (mut sum, mut n) = (self.cover[c], 1.0f32);
                    for (di, dj, _) in WAYS {
                        if let Some(m) = self.about([i, j], di, dj) {
                            sum += self.cover[m];
                            n += 1.0;
                        }
                    }
                    wood[c] = sum / n;
                }
            }
            wood
        })
    }

    /// Metres of the road, walked either way, from which each sample lies straight ahead, 20 to 76
    /// metres off, the ground between not hiding it.
    fn looked_at(&self) -> Vec<f32> {
        let mut looked = vec![0.0f32; self.cells()];
        let road = &self.road;
        let every = road.steps(4.0).max(1);
        for k in (0..road.points.len()).step_by(every) {
            for way in [1.0f32, -1.0] {
                let (p, h) = (road.points[k], road.heading[k]);
                let ahead = [h[0] * way, h[1] * way];
                let across = right(ahead);
                for out in 0..15 {
                    let t = 20.0 + out as f32 * 4.0;
                    let at =
                        |aside: f32| [p[0] + ahead[0] * t + across[0] * aside, p[1] + ahead[1] * t + across[1] * aside];
                    let middle = at(0.0);
                    if !self.frame.contains(middle[0], middle[1])
                        || self.mean[self.cell(middle)] > road.height[k] + EYE + 0.15 * t
                    {
                        break;
                    }
                    for (aside, share) in [(-4.0, 0.5), (0.0, 1.0), (4.0, 0.5)] {
                        looked[self.cell(at(aside))] += 4.0 * share;
                    }
                }
            }
        }
        looked
    }

    /// What holds along the road (one value a point), held by every sample beside it.
    fn beside_the_road(&self, along: Vec<f32>) -> Vec<f32> {
        self.on.iter().map(|&k| along[k as usize]).collect()
    }

    /// How much of the narrows each point of the road is: the steep ground either side much closer
    /// than it is along the road round about.
    fn narrows(&self) -> Vec<f32> {
        let road = &self.road;
        let ends = NARROW_REACH / 4.0;
        let across: Vec<f32> = (0..road.points.len())
            .map(|k| {
                let r = right(road.heading[k]);
                let mut wide = 0.0;
                for side in [1.0f32, -1.0] {
                    let mut out = ends;
                    for step in 1..=ends as usize {
                        let t = step as f32 * 4.0;
                        let p = [road.points[k][0] + r[0] * side * t, road.points[k][1] + r[1] * side * t];
                        if !self.frame.contains(p[0], p[1]) || self.mean[self.cell(p)] > road.height[k] + 4.0 {
                            out = step as f32;
                            break;
                        }
                    }
                    wide += out * 4.0;
                }
                wide
            })
            .collect();
        let mean = windowed(&across, road.steps(80.0), |w| w.iter().sum::<f32>() / w.len() as f32);
        let least = windowed(&across, road.steps(16.0), |w| w.iter().fold(f32::MAX, |a, &b| min(a, b)));
        (0..across.len())
            .map(|k| {
                smoothstep(0.1, 0.35, 1.0 - across[k] / max(mean[k], 1.0))
                    * if across[k] <= least[k] + 4.0 { 1.0 } else { 0.0 }
            })
            .collect()
    }

    /// How much each point of the road is the top of a climb, come to either way.
    fn passes(&self) -> Vec<f32> {
        let road = &self.road;
        let h = &road.height;
        let (far, near) = (road.steps(90.0), road.steps(15.0));
        let last = h.len() - 1;
        let least = |a: usize, b: usize| h[a..=b].iter().fold(f32::MAX, |m, &v| min(m, v));
        (0..h.len())
            .map(|k| {
                let top = h[k.saturating_sub(near)..=(k + near).min(last)].iter().fold(f32::MIN, |m, &v| max(m, v));
                if h[k] < top - 0.5 {
                    return 0.0;
                }
                let climb = min(h[k] - least(k.saturating_sub(far), k), h[k] - least(k, (k + far).min(last)));
                smoothstep(2.0, 5.0, climb)
            })
            .collect()
    }

    /// Whether `from` sees `to` over the land, whatever grows on it.
    pub fn over(&self, from: Vec3, to: Vec3) -> bool {
        self.looks(from, to, false)
    }

    /// Whether `from` sees `to`, both over the land: no ground between them, and not too many
    /// leaves. The last few metres are `to`'s own. From past the map's edge nothing is seen.
    pub fn sees(&self, from: Vec3, to: Vec3) -> bool {
        self.looks(from, to, true)
    }

    fn looks(&self, from: Vec3, to: Vec3, leaves: bool) -> bool {
        let ground = &self.scene.land.ground;
        if !ground.frame.contains(from.x, from.z) {
            return false;
        }
        let (fine, nx) = (ground.frame, self.frame.nx);
        let (dx, dz) = (to.x - from.x, to.z - from.z);
        let steps = ((dx * dx + dz * dz).sqrt() / CELL).floor();
        // In samples of the land's grid, a step at a time: the nearest sample to each is read.
        let (gx, gz) = fine.to_grid(from.x, from.z);
        let (hx, hz) = fine.to_grid(to.x, to.z);
        let by = [(hx - gx) / max(steps, 1.0), (hz - gz) / max(steps, 1.0), (to.y - from.y) / max(steps, 1.0)];
        let coarse = fine.cell / self.frame.cell;
        let mut clear = 1.0f32;
        for k in 1..steps as usize {
            let t = k as f32;
            let (x, z, y) = (gx + by[0] * t, gz + by[1] * t, from.y + by[2] * t);
            if ground.heights.get((x + 0.5) as usize, (z + 0.5) as usize) > y {
                return false;
            }
            if !leaves {
                continue;
            }
            let c = (z * coarse + 0.5) as usize * nx + (x * coarse + 0.5) as usize;
            let Some(&cover) = self.cover.get(c) else { continue };
            if cover > 0.0 && y > self.crown[c][0] && y < self.crown[c][1] {
                clear *= 1.0 - CROWN_CLOSES * cover;
                if clear < CLEAR {
                    return false;
                }
            }
        }
        true
    }
}

/// `f` of the values within `r` of each place of `line`.
fn windowed(line: &[f32], r: usize, f: impl Fn(&[f32]) -> f32) -> Vec<f32> {
    (0..line.len()).map(|k| f(&line[k.saturating_sub(r)..(k + r + 1).min(line.len())])).collect()
}

/// The habitat a niche asks of the land itself, whatever its recipe's own layers do.
fn habitat(land: &integra_terrain::Land) -> Habitat {
    let any = [0.0, 0.0, 1.0, 1.0];
    let asks: ScatterLayer = serde_json::from_value(json!({
        "name": "set pieces", "density": {}, "spacing": 1, "radius": 1, "height": 1,
        "niche": { "height": any, "above": any, "drained": any },
    }))
    .expect("a scatter layer");
    Habitat::new(land, &Recipe { scatter: vec![asks], ..land.recipe.clone() }, None)
}

/// Give every sample the nearest of the seeds some samples hold (`at`: where a seed is, [`NONE`]:
/// no seed), by two passes over the grid, each sample learning from the neighbours before it.
fn spread(frame: &Frame, seeds: &mut [u32], at: impl Fn(u32) -> [f32; 2]) {
    let (nx, nz) = (frame.nx as isize, frame.nz as isize);
    let far = |seed: u32, i: isize, j: isize| {
        if seed == NONE {
            return f32::MAX;
        }
        let (p, q) = (frame.position(i as usize, j as usize), at(seed));
        (p[0] - q[0]) * (p[0] - q[0]) + (p[1] - q[1]) * (p[1] - q[1])
    };
    let mut learn = |i: isize, j: isize, from: &[(isize, isize)]| {
        let k = (j * nx + i) as usize;
        let mut best = far(seeds[k], i, j);
        for (di, dj) in from {
            let (a, b) = (i + di, j + dj);
            if a >= 0 && b >= 0 && a < nx && b < nz {
                let seed = seeds[(b * nx + a) as usize];
                let d = far(seed, i, j);
                if d < best {
                    best = d;
                    seeds[k] = seed;
                }
            }
        }
    };
    for j in 0..nz {
        for i in 0..nx {
            learn(i, j, &[(-1, 0), (-1, -1), (0, -1), (1, -1)]);
        }
        for i in (0..nx).rev() {
            learn(i, j, &[(1, 0)]);
        }
    }
    for j in (0..nz).rev() {
        for i in (0..nx).rev() {
            learn(i, j, &[(1, 0), (1, 1), (0, 1), (-1, 1)]);
        }
        for i in 0..nx {
            learn(i, j, &[(-1, 0)]);
        }
    }
}

impl Ground<'_> {
    /// Mean height of the block round sample `c`, metres.
    pub fn height(&self, c: usize) -> f32 {
        self.mean[c]
    }

    /// How far a walker who climbs no steeper than `grade` goes from the road to each sample,
    /// metres, a climb counted for more than it is long; unbounded where none leads. Other pieces are
    /// not asked: it says where a trail may be looked for and which way.
    pub fn ways(&self, grade: f32) -> Vec<f32> {
        let land = self.scene.land;
        let (heights, fine) = (&land.ground.heights.data, land.ground.frame);
        let step = (self.frame.cell / fine.cell).round() as usize;
        // The height of the land's own sample there, not a number where no foot may stand.
        let foot = |i: usize, j: usize| {
            let k = j * fine.nx + i;
            let [x, z] = fine.position(i, j);
            let held =
                |c: &Clearing| (c.x - x) * (c.x - x) + (c.z - z) * (c.z - z) < (c.radius + 1.0) * (c.radius + 1.0);
            let firm = land.slope.data[k] < FACE && land.hydrology.shore.data[k] > 1.0;
            if firm && !self.scene.reserved.iter().any(held) { heights[k] } else { f32::NAN }
        };
        let feet = |c: usize| (c % self.frame.nx * step, c / self.frame.nx * step);
        let mut far = vec![f32::MAX; self.cells()];
        // Asked when a sample is first come to.
        let mut known: Vec<Option<f32>> = vec![None; self.cells()];
        let mut next = BinaryHeap::new();
        for (c, far) in far.iter_mut().enumerate() {
            if max(self.off[c], -self.off[c]) <= self.frame.cell * 0.75 {
                *far = 0.0;
                next.push(Reverse((order_key(0.0), c as u32)));
            }
        }
        while let Some(Reverse((key, c))) = next.pop() {
            let c = c as usize;
            if key != order_key(far[c]) {
                continue;
            }
            let at = [(c % self.frame.nx) as isize, (c / self.frame.nx) as isize];
            let (i, j) = feet(c);
            // A road is walked whatever it lies over.
            let here = if far[c] == 0.0 { heights[j * fine.nx + i] } else { known[c].expect("come to over it") };
            for (di, dj, length) in WAYS {
                let Some(m) = self.about(at, di, dj) else { continue };
                if max(self.off[m], -self.off[m]) > self.reach || far[m] <= far[c] {
                    continue;
                }
                let run = self.frame.cell * length;
                let (a, b) = feet(m);
                let there = *known[m].get_or_insert_with(|| foot(a, b));
                let climb = (there - here) / run / grade;
                if !(-1.1..=1.1).contains(&climb) {
                    continue;
                }
                let d = far[c] + run * (1.0 + climb * climb);
                if d >= far[m] {
                    continue;
                }
                // Neither water nor a step on the way across.
                let mid = foot((i + a) / 2, (j + b) / 2);
                let most = 0.65 * grade * run;
                if within(mid - here, [-most, most]) && within(there - mid, [-most, most]) {
                    far[m] = d;
                    next.push(Reverse((order_key(d), m as u32)));
                }
            }
        }
        far
    }

    /// Whether water lies between the road and whatever stands `radius` metres round sample `c`.
    pub fn over_water(&self, c: usize, radius: f32) -> bool {
        let land = self.scene.land;
        let (a, b) = (self.road.points[self.on[c] as usize], self.position(c));
        let far = plane::distance(a, b);
        let (mut t, end) = (self.road.half, far - radius);
        while t < end {
            let (i, j) = land.ground.frame.nearest(lerp(a[0], b[0], t / far), lerp(a[1], b[1], t / far));
            if land.hydrology.lake.get(i, j) != 0 {
                return true;
            }
            t += 1.5;
        }
        false
    }

    /// Whether `p` is on the road.
    pub fn on_road(&self, p: [f32; 2]) -> bool {
        let (_, off) = self.road_at(p);
        max(off, -off) <= self.road.half
    }

    /// Whether sample `c` lies past an end of the road rather than beside it.
    pub fn beyond(&self, c: usize) -> bool {
        let k = self.on[c] as usize;
        let last = self.road.points.len() - 1;
        if k != 0 && k != last {
            return false;
        }
        let (p, at, h) = (self.position(c), self.road.points[k], self.road.heading[k]);
        let ahead = dot2([p[0] - at[0], p[1] - at[1]], h);
        if k == 0 { ahead < -2.0 } else { ahead > 2.0 }
    }
}
