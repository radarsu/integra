//! A trail from the road to a piece: the cheapest way a walker takes within its grade, winding a
//! little as a trodden way does, found on a grid of its own about the piece.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use integra_math::plane;
use integra_terrain::num::{derive, hash2, lerp, max, min, order_key};

use crate::book::Way;
use crate::ground::{FACE, Ground};

/// Metres between two places a trail may pass.
const CELL: f32 = 2.0;
/// How far round the straight way to the road it may go about, metres.
const ABOUT: f32 = 24.0;
/// The most places a search opens before it gives up: a trail that is there is found within a
/// tenth of them, and one that is not would ask every place about.
const MOST: usize = 500;
/// Steps from a place: to its neighbours and a knight's move on, so a trail turns gently.
const STEPS: [(i32, i32); 16] = [
    (1, 0),
    (0, 1),
    (-1, 0),
    (0, -1),
    (1, 1),
    (-1, 1),
    (-1, -1),
    (1, -1),
    (2, 1),
    (1, 2),
    (-1, 2),
    (-2, 1),
    (-2, -1),
    (-1, -2),
    (1, -2),
    (2, -1),
];

/// The way to `end` from the middle of the road, or of whichever of the trails `laid` (their
/// corners) it comes to first, `[x, z]` points in order, over ground `open` says is free; none
/// within `way`'s grade. `far`: how far each coarse sample is from the road for such
/// a way ([`Ground::ways`]), which draws the search along.
pub(crate) fn lead(
    ground: &Ground,
    end: [f32; 2],
    way: &Way,
    far: &[f32],
    open: &dyn Fn([f32; 2]) -> bool,
    laid: &[&[[f32; 2]]],
    seed: u64,
) -> Option<Vec<[f32; 2]>> {
    let (_, off) = ground.road_at(end);
    let reach = ((max(off, -off) + ABOUT) / CELL).ceil() as i32;
    let side = (2 * reach + 1) as usize;
    let index = |i: i32, j: i32| ((j + reach) as usize) * side + (i + reach) as usize;
    let at = |i: i32, j: i32| [end[0] + i as f32 * CELL, end[1] + j as f32 * CELL];
    let land = ground.scene.land;
    // The height of each place, not a number where no trail goes; read when first come to.
    let mut heights: Vec<Option<f32>> = vec![None; side * side];
    let mut height = |i: i32, j: i32| {
        *heights[index(i, j)].get_or_insert_with(|| {
            let p = at(i, j);
            let (a, b) = land.ground.frame.nearest(p[0], p[1]);
            if land.slope.get(a, b) < FACE && open(p) { land.ground.height_at(p[0], p[1]) } else { f32::NAN }
        })
    };
    let shore = |p: [f32; 2]| {
        let (a, b) = land.ground.frame.nearest(p[0], p[1]);
        land.hydrology.shore.get(a, b)
    };
    // What is left to go, near enough: the search keeps to what the coarse grid found, and leaves
    // it only for good reason.
    let to_road = |p: [f32; 2]| 1.6 * min(far[ground.cell(p)], 400.0);
    // Hard and soft going, by patches a few steps wide: what makes it wind.
    let grain = derive(seed, 1) as u32;
    let going = |p: [f32; 2]| {
        let (x, z) = (p[0] / 9.0, p[1] / 9.0);
        let (i, j) = (x.floor(), z.floor());
        let v = |a: i32, b: i32| (hash2(grain, i as i32 + a, j as i32 + b) >> 16) as f32 / 65_536.0;
        let (s, t) = (x - i, z - j);
        1.0 + 1.1 * lerp(lerp(v(0, 0), v(1, 0), s), lerp(v(0, 1), v(1, 1), s), t)
    };
    let mut cost = vec![f32::MAX; side * side];
    let mut from: Vec<(i32, i32)> = vec![(0, 0); side * side];
    let mut open_list = BinaryHeap::new();
    if height(0, 0).is_nan() {
        return None;
    }
    cost[index(0, 0)] = 0.0;
    open_list.push(Reverse((order_key(to_road(end)), 0i32, 0i32, 0u32)));
    let (mut arrived, mut opened) = (None, 0);
    while let Some(Reverse((_, i, j, known))) = open_list.pop() {
        let k = index(i, j);
        if f32::from_bits(known) != cost[k] {
            continue;
        }
        opened += 1;
        if opened > MOST {
            return None;
        }
        let p = at(i, j);
        if ground.on_road(p) {
            arrived = Some((ground.road.points[ground.road_at(p).0], i, j));
            break;
        }
        let mut forks = laid.iter().flat_map(|l| l.windows(2)).map(|w| plane::closest_on_segment(p, w[0], w[1]).0);
        if let Some(fork) = forks.find(|&q| plane::distance(p, q) < 0.75 * CELL) {
            arrived = Some((fork, i, j));
            break;
        }
        let here = height(i, j);
        for (di, dj) in STEPS {
            let (a, b) = (i + di, j + dj);
            if a < -reach || b < -reach || a > reach || b > reach {
                continue;
            }
            let there = height(a, b);
            if there.is_nan() {
                continue;
            }
            let run = CELL * ((di * di + dj * dj) as f32).sqrt();
            let grade = (there - here) / run / way.grade;
            if !(-1.0..=1.0).contains(&grade) {
                continue;
            }
            let (p, m) = (at(a, b), index(a, b));
            let climb = run * (1.0 + 2.0 * grade * grade);
            // However soft the going, no better than the way there known.
            if cost[k] + climb >= cost[m] {
                continue;
            }
            let next = cost[k] + climb * going(p);
            // Dry on the way across too: asked only where the nearest water is near enough to lie there.
            let dry = || {
                let q = at(i, j);
                shore(p) + shore(q) > run + way.width
                    || (1..run as i32 + 1).all(|n| {
                        let t = n as f32 / (run + 1.0);
                        open([lerp(q[0], p[0], t), lerp(q[1], p[1], t)])
                    })
            };
            if next < cost[m] && dry() {
                cost[m] = next;
                from[m] = (i, j);
                open_list.push(Reverse((order_key(next + to_road(p)), a, b, next.to_bits())));
            }
        }
    }
    let (start, mut i, mut j) = arrived?;
    let mut line = vec![start, at(i, j)];
    while (i, j) != (0, 0) {
        (i, j) = from[index(i, j)];
        line.push(at(i, j));
    }
    Some(simplified(&smoothed(ground, &line, way, open), 0.25))
}

/// `line` as a foot would round it: its points a step apart, each drawn time and again to its
/// neighbours' middle, where that is free ground and no steeper than `way` allows or it is already.
fn smoothed(ground: &Ground, line: &[[f32; 2]], way: &Way, open: &dyn Fn([f32; 2]) -> bool) -> Vec<[f32; 2]> {
    let height = |p: [f32; 2]| ground.scene.land.ground.height_at(p[0], p[1]);
    let steep =
        |a: ([f32; 2], f32), b: ([f32; 2], f32)| max(a.1 - b.1, b.1 - a.1) / max(plane::distance(a.0, b.0), 0.1);
    let mut p: Vec<([f32; 2], f32)> = paced(line, CELL).into_iter().map(|p| (p, height(p))).collect();
    for _ in 0..6 {
        for k in 1..p.len().saturating_sub(1) {
            let (before, at, after) = (p[k - 1], p[k], p[k + 1]);
            let to = [0, 1].map(|a| at.0[a] * 0.4 + (before.0[a] + after.0[a]) * 0.3);
            let to = (to, height(to));
            let is = max(steep(before, at), steep(at, after));
            if max(steep(before, to), steep(to, after)) <= max(way.grade, is) && (open(to.0) || ground.on_road(to.0)) {
                p[k] = to;
            }
        }
    }
    p.into_iter().map(|(p, _)| p).collect()
}

/// Points about `step` metres apart along `line`, both its ends among them.
pub(crate) fn paced(line: &[[f32; 2]], step: f32) -> Vec<[f32; 2]> {
    let mut out = Vec::new();
    for w in line.windows(2) {
        let n = max((plane::distance(w[0], w[1]) / step).round(), 1.0) as usize;
        for k in 0..n {
            let t = k as f32 / n as f32;
            out.push([lerp(w[0][0], w[1][0], t), lerp(w[0][1], w[1][1], t)]);
        }
    }
    out.extend(line.last());
    out
}

/// `line` without the points it is within `off` metres of anyway (Douglas and Peucker).
fn simplified(line: &[[f32; 2]], off: f32) -> Vec<[f32; 2]> {
    let mut keep = vec![false; line.len()];
    keep[0] = true;
    keep[line.len() - 1] = true;
    let mut spans = vec![(0, line.len() - 1)];
    while let Some((a, b)) = spans.pop() {
        let mut worst = (off, None);
        for k in a + 1..b {
            let d = plane::segment_distance(line[k], line[a], line[b]);
            if d > worst.0 {
                worst = (d, Some(k));
            }
        }
        if let Some(k) = worst.1 {
            keep[k] = true;
            spans.extend([(a, k), (k, b)]);
        }
    }
    line.iter().zip(keep).filter_map(|(&p, keep)| keep.then_some(p)).collect()
}

/// How steep `line` climbs at most over the ground, rise over run, a step at a time.
#[cfg(test)]
pub(crate) fn steepest(ground: &integra_terrain::Heightfield, line: &[[f32; 2]]) -> f32 {
    let p = paced(line, CELL);
    p.windows(2).fold(0.0, |m, w| {
        let climb = ground.height_at(w[1][0], w[1][1]) - ground.height_at(w[0][0], w[0][1]);
        max(m, max(climb, -climb) / max(plane::distance(w[0], w[1]), 0.1))
    })
}

/// The distance from `p` to `line`, metres.
pub(crate) fn distance(line: &[[f32; 2]], p: [f32; 2]) -> f32 {
    line.windows(2).fold(f32::MAX, |m, w| min(m, plane::segment_distance(p, w[0], w[1])))
}
