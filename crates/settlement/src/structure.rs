//! The town's structure ([`crate::recipe::Structure`]): what it is laid out within and around,
//! planned before its streets, so that every part of it has a reason to be where it is. The way
//! a walled town grows, and the way the towns that read best in games are designed: an edge
//! first, the ways in through it, the streets that join those ways, then the blocks between.
//!
//! - **Its edge** ([`edge`]): a closed line round the core, one point on each of the edge's rays
//!   out from it, all chosen together as the cheapest closed path round (a shortest path over
//!   rays and distances, closed on itself): near where the recipe would rather have it, along the
//!   contours (as a wall or a terrace runs), turning gently, and onto the land's own edges where
//!   it may (a lake's shore, a cliff), which close the town there with no wall. Where the wall is
//!   to stand it keeps a band of ground ([`Claim::Wall`]) no lot stands on and no road crosses but
//!   through a gate; where the land closes the town it keeps nothing (piers go out over its water,
//!   paths up its slopes).
//! - **Its gates** ([`gates`]): every road out of the map crosses the edge once, where the wall is
//!   (the exits' search pays a toll to cross the band, more where the land closes it:
//!   [`open_crossings`]); a gate stands across the road there (a landmark `"at": "gates"`,
//!   [`crate::lots`]) and a court opens inside it.
//! - **Its rings** ([`rings`]): ring streets inside the edge, each from one road in to the next
//!   round the core, the cheapest way of their kind near their line (a toll for straying from it,
//!   none past `stray`), so the roads in are joined by streets that run round the town as well as
//!   into it, and the streets grown after them fill blocks between.
//! - **Its grid** ([`grid`]): streets on lines along the axes a block apart, laid stretch by stretch
//!   between the roads they cross inside the edge, their crossings set apart into pairs of
//!   T-junctions; with streets that run square inside the edge ([`crate::recipe::Square`], the
//!   planner's search and [`crate::compose`]'s jogs), the town inside its wall is laid out the way a
//!   planned town is.
//! - **Its wall** ([`wall`]): the recipe's wall along every stretch of the edge the land does not
//!   close and that closes something (within the structure's `reach` of a street, a yard, a landmark
//!   or a gate), stepped with the ground, open only where a road passes through a gate.
//!
//! Whether something is inside or outside the edge ([`crate::recipe::Side`]) is what districts,
//! growth and resources may ask; a resource may also be sought nearest a gate
//! ([`crate::recipe::Anchor::Gate`]): a guard post beside the way in, a training ground out past
//! it.

use integra_terrain::num::{lerp, max, min};

use crate::compose::round;
use crate::enclosure;
use crate::forms::{Builder, Frame};
use crate::planner::{Claim, Planner};
use crate::recipe::Ring;
use crate::{Boundary, Gate, What};

/// What entering a node of the edge's band costs a road out of the map, metres of road: enough
/// that it crosses once, squarely, where the wall is.
const WALL_TOLL: f32 = 25.0;
/// The same where the land closes the town (water, cliffs): a road goes through a wall's gate
/// rather than over the land's own edge wherever it can.
const NATURAL_TOLL: f32 = 120.0;
/// How far past the edge's band either side a road out of the map runs straight along an axis
/// through it, metres: room for a gate's depth and a straight way up to it (inside, at least on
/// through the gate's court).
const SQUARE_REACH: f32 = 5.0;
/// What a ring street pays for entering a node at its `stray` from its line, metres of road
/// (by the square of the share of `stray`).
const RING_TOLL: f32 = 5.0;
/// A wall shorter than this between the land's own edges is left out, metres: the land closes
/// the town there too.
const SHORTEST_WALL: f32 = 12.0;
/// A stretch of the land's own edge shorter than this between walls is walled, metres.
const SHORTEST_GAP: f32 = 8.0;
/// Rounds of corner cutting the edge's line is smoothed by.
const SMOOTH: usize = 2;
/// How far off the map's border the edge's band keeps, metres.
const EDGE_ROOM: f32 = 4.0;
/// How far past that the edge would rather keep off the border, metres (room outside its gates
/// for the ways out and what stands along them), and how many times its `pull` a metre nearer
/// costs.
const BORDER_ROOM: f32 = 18.0;
const BORDER_PULL: f32 = 4.0;
/// How many points of the edge's line either way the rise a wall would climb is judged over.
const CLIMB_SPAN: usize = 3;

// ---- the edge ------------------------------------------------------------------------------------

/// Plan the town's edge round its core ([`crate::recipe::Edge`]): its line, which of it the land
/// closes, its band claimed and every node told whether it is inside. Nothing where the recipe
/// has no structure, or where no closed line fits the land.
pub fn edge(p: &mut Planner) {
    let Some(s) = p.recipe.structure.clone() else { return };
    let e = &s.edge;
    let rays = e.rays as usize;
    let step = p.nodes.cell;
    let [r0, r1] = e.radius;
    let m = ((r1 - r0) / step).floor() as usize + 1;
    let prefer = lerp(r0, r1, e.prefer);
    let [cx, _, cz] = p.core;
    let frame = p.land.frame();
    let [bx0, bz0, bx1, bz1] = frame.bounds();
    // Off the map's border by its band and room outside for the way out and what stands along
    // it past a gate.
    let margin = e.band + EDGE_ROOM;
    let dirs: Vec<[f32; 2]> = (0..rays).map(|k| round(k as f32, e.rays)).collect();

    // Per ray and distance (`k * m + i`): what running there costs, the height there (the water's
    // over water) and whether the land is the town's edge there.
    let mut unary = vec![f32::INFINITY; rays * m];
    let mut height = vec![0.0f32; rays * m];
    let mut natural = vec![false; rays * m];
    // How far out each ray stays off the map's border: where that is nearer than the edge may
    // run, the border closes the town there (the land's own edge) at its nearest point.
    let border_reach: Vec<f32> = dirs
        .iter()
        .map(|d| {
            let along = |c: f32, d: f32, lo: f32, hi: f32| {
                if d > 0.0 {
                    (hi - margin - c) / d
                } else if d < 0.0 {
                    (lo + margin - c) / d
                } else {
                    f32::MAX
                }
            };
            min(along(cx, d[0], bx0, bx1), along(cz, d[1], bz0, bz1))
        })
        .collect();
    let mut on_border = vec![false; rays];
    for (k, dir) in dirs.iter().enumerate() {
        for i in 0..m {
            let r = r0 + i as f32 * step;
            let (x, z) = (cx + dir[0] * r, cz + dir[1] * r);
            if x < bx0 + margin || z < bz0 + margin || x > bx1 - margin || z > bz1 - margin {
                continue;
            }
            let (si, sj) = frame.nearest(x, z);
            let c = p.claim.get(si, sj);
            if c != Claim::Free as u8 && c != Claim::Road as u8 {
                continue;
            }
            let lake = p.land.hydrology.lake.get(si, sj);
            let at = k * m + i;
            natural[at] = lake != 0 || p.land.slope.get(si, sj) >= e.natural;
            height[at] = if lake != 0 {
                p.land.hydrology.lakes[lake as usize - 1].level
            } else {
                p.land.ground.heights.get(si, sj)
            };
            // Kept off the map's border where it may: room outside its gates for the ways out.
            let border = min(min(x - bx0, bx1 - x), min(z - bz0, bz1 - z)) - margin;
            let crowded = max(BORDER_ROOM - border, 0.0) * e.pull * BORDER_PULL;
            unary[at] = e.pull * (r - prefer).abs() + crowded - if natural[at] { e.lean } else { 0.0 };
        }
        // A ray with nowhere to run before the map's border (past what is held round the core)
        // has the border close the town there: the land's own edge at its nearest point.
        if (0..m).all(|i| !unary[k * m + i].is_finite())
            && border_reach[k] > p.recipe.core.plaza
            && border_reach[k] <= r1
        {
            let r = border_reach[k];
            let i = (((r - r0) / step).round().max(0.0) as usize).min(m - 1);
            let at = k * m + i;
            on_border[k] = true;
            natural[at] = true;
            height[at] = p.land.ground.height_at(cx + dir[0] * r, cz + dir[1] * r);
            unary[at] = e.pull * (r - prefer).abs() - e.lean;
        }
    }
    // How many steps of distance the line may move between neighbouring rays: about four fifths
    // of the way between them, so it never turns back on itself.
    let between = std::f32::consts::TAU * prefer / rays as f32;
    let reach = max((between * 0.8 / step).floor(), 1.0) as usize;
    let pair = |k0: usize, i0: usize, k1: usize, i1: usize| {
        let (a, b) = (k0 * m + i0, k1 * m + i1);
        let mut c = e.bend * (i0 as f32 - i1 as f32).abs() * step;
        if !natural[a] && !natural[b] {
            c += e.contour * (height[a] - height[b]).abs();
        }
        c
    };
    let solve = |start: usize, back: &mut Vec<u16>| -> (f32, usize) {
        back.clear();
        back.resize(rays * m, u16::MAX);
        let mut cost = vec![f32::INFINITY; m];
        cost[start] = unary[start];
        for k in 1..rays {
            let mut next = vec![f32::INFINITY; m];
            for i in 0..m {
                let u = unary[k * m + i];
                if !u.is_finite() {
                    continue;
                }
                let mut best = (f32::INFINITY, u16::MAX);
                let lo = i.saturating_sub(reach);
                for (j, &before) in cost.iter().enumerate().take(min_usize(i + reach, m - 1) + 1).skip(lo) {
                    if before.is_finite() {
                        let c = before + pair(k - 1, j, k, i);
                        if c < best.0 {
                            best = (c, j as u16);
                        }
                    }
                }
                if best.0.is_finite() {
                    next[i] = best.0 + u;
                    back[k * m + i] = best.1;
                }
            }
            cost = next;
        }
        let mut best = (f32::INFINITY, usize::MAX);
        let lo = start.saturating_sub(reach);
        for (j, &last) in cost.iter().enumerate().take(min_usize(start + reach, m - 1) + 1).skip(lo) {
            if last.is_finite() {
                let c = last + pair(rays - 1, j, 0, start);
                if c < best.0 {
                    best = (c, j);
                }
            }
        }
        best
    };
    let mut back = Vec::new();
    let mut best: Option<(f32, usize)> = None;
    for (start, first) in unary.iter().enumerate().take(m) {
        if !first.is_finite() {
            continue;
        }
        let (c, _) = solve(start, &mut back);
        if c.is_finite() && best.is_none_or(|(b, _)| c < b) {
            best = Some((c, start));
        }
    }
    let Some((_, start)) = best else { return };
    let (_, last) = solve(start, &mut back);
    let mut at = vec![0usize; rays];
    at[rays - 1] = last;
    for k in (1..rays).rev() {
        at[k - 1] = back[k * m + at[k]] as usize;
    }
    debug_assert_eq!(at[0], start, "the line closes where it began");

    let line: Vec<[f32; 2]> = (0..rays)
        .map(|k| {
            let r = if on_border[k] { border_reach[k] } else { r0 + at[k] as f32 * step };
            [cx + dirs[k][0] * r, cz + dirs[k][1] * r]
        })
        .collect();
    // Cut its corners, each new point keeping the flag of the old point nearer it (corner
    // cutting makes points `2k` and `2k + 1` on the stretch from point `k`).
    let mut flags: Vec<bool> = (0..rays).map(|k| natural[k * m + at[k]]).collect();
    for _ in 0..SMOOTH {
        flags = (0..flags.len()).flat_map(|k| [flags[k], flags[(k + 1) % flags.len()]]).collect();
    }
    let points = integra_math::polyline::chaikin(&line, true, SMOOTH);
    // Where a wall would climb steep ground along the line, the land closes the town too.
    if let Some(climb) = s.climb {
        let n = points.len();
        let ground = |q: [f32; 2]| p.land.ground.height_at(q[0], q[1]);
        for k in 0..n {
            // Over a few points either way: the ground's rise along the line there.
            let (a, c) = (points[(k + n - CLIMB_SPAN) % n], points[(k + 1 + CLIMB_SPAN) % n]);
            let run: f32 = (0..=2 * CLIMB_SPAN)
                .map(|j| {
                    integra_math::plane::distance(
                        points[(k + n - CLIMB_SPAN + j) % n],
                        points[(k + n - CLIMB_SPAN + j + 1) % n],
                    )
                })
                .sum();
            if (ground(c) - ground(a)).abs() > climb * run {
                flags[k] = true;
            }
        }
    }
    let mut boundary = Boundary { points, natural: flags, walled: Vec::new(), gates: Vec::new() };
    tidy(&mut boundary);
    boundary.walled = boundary.natural.iter().map(|&f| !f).collect();
    claim_band(p, &boundary, e.band);
    for n in 0..p.nodes.len() as u32 {
        let [x, z] = p.pos(n);
        p.inside[n as usize] = boundary.contains(x, z);
    }
    p.boundary = Some(boundary);
}

fn min_usize(a: usize, b: usize) -> usize {
    if a < b { a } else { b }
}

/// Settle which stretches of the edge the land closes: a wall too short to stand alone between
/// two of the land's own edges is left out; a gap in a wall too short to be the land's is walled.
fn tidy(b: &mut Boundary) {
    let n = b.points.len();
    let seg = |k: usize| integra_math::plane::distance(b.points[k], b.points[(k + 1) % n]);
    for (flag, shortest) in [(true, SHORTEST_GAP), (false, SHORTEST_WALL)] {
        // Runs of `flag` (natural, or not) shorter than `shortest`, between runs of the other.
        let Some(begin) = (0..n).find(|&k| b.natural[k] != flag) else { continue };
        let mut k = 0;
        while k < n {
            let s = (begin + k) % n;
            if b.natural[s] != flag {
                k += 1;
                continue;
            }
            let mut run = Vec::new();
            let mut length = 0.0f32;
            while k < n && b.natural[(begin + k) % n] == flag {
                let q = (begin + k) % n;
                run.push(q);
                length += seg(q);
                k += 1;
            }
            if length < shortest {
                for q in run {
                    b.natural[q] = !flag;
                }
            }
        }
    }
}

/// Claim the band the edge keeps where its wall is to stand: the free ground within `band` of
/// its line.
fn claim_band(p: &mut Planner, b: &Boundary, band: f32) {
    let n = b.points.len();
    let frame = p.land.frame();
    for k in 0..n {
        if b.natural[k] {
            continue;
        }
        let (a, c) = (b.points[k], b.points[(k + 1) % n]);
        let claim = Claim::Wall;
        let rect = [min(a[0], c[0]) - band, min(a[1], c[1]) - band, max(a[0], c[0]) + band, max(a[1], c[1]) + band];
        let samples: Vec<(usize, usize)> = p.samples_in(rect).collect();
        for (i, j) in samples {
            let q = frame.position(i, j);
            if segment_distance(q, a, c) <= band && p.claim.get(i, j) == Claim::Free as u8 {
                p.claim.set(i, j, claim as u8);
            }
        }
    }
}

/// Distance from `q` to the segment `a`–`c`.
fn segment_distance(q: [f32; 2], a: [f32; 2], c: [f32; 2]) -> f32 {
    let (dx, dz) = (c[0] - a[0], c[1] - a[1]);
    let len2 = dx * dx + dz * dz;
    let t = if len2 > 1e-9 { (((q[0] - a[0]) * dx + (q[1] - a[1]) * dz) / len2).clamp(0.0, 1.0) } else { 0.0 };
    let (x, z) = (a[0] + dx * t - q[0], a[1] + dz * t - q[1]);
    (x * x + z * z).sqrt()
}

/// Distance from `q` to a polyline.
fn polyline_distance(q: [f32; 2], line: &[[f32; 2]]) -> f32 {
    if line.len() == 1 {
        return integra_math::plane::distance(q, line[0]);
    }
    line.windows(2).map(|w| segment_distance(q, w[0], w[1])).fold(f32::MAX, min)
}

// ---- crossing it -----------------------------------------------------------------------------------

/// Let roads out of the map cross the edge: a toll on its band, more where the land closes the
/// town, so each crosses once, where the wall is and a gate can stand. Whether there is an edge
/// to cross.
pub fn open_crossings(p: &mut Planner) -> bool {
    let Some(b) = p.boundary.as_ref() else { return false };
    let band = p.recipe.structure.as_ref().map_or(0.0, |s| s.edge.band);
    let n = p.nodes.len();
    let count = b.points.len();
    let natural: Vec<[[f32; 2]; 2]> =
        (0..count).filter(|&k| b.natural[k]).map(|k| [b.points[k], b.points[(k + 1) % count]]).collect();
    let mut toll = vec![0.0f32; n];
    for node in 0..n as u32 {
        if p.claim_of(node) == Claim::Wall as u8 {
            toll[node as usize] = WALL_TOLL;
        } else {
            let q = p.pos(node);
            if natural.iter().any(|s| segment_distance(q, s[0], s[1]) <= band) {
                toll[node as usize] = NATURAL_TOLL;
            }
        }
    }
    p.toll = toll;
    true
}

/// A road out of the map's `path` (nodes, from inside the edge out) made to cross the edge
/// square to the axes, as the town's quarter-turned buildings stand (a gate across it): straight
/// along an axis from `SQUARE_REACH` inside the wall's band to as far outside it (along the axis
/// it crosses most along where it crossed, else beside there, else along the other), the ways to
/// and from that run searched again (of `kind`, off the band). The path as it was where it does
/// not cross, or where no such run and ways to it are open.
pub fn square_crossing(
    p: &Planner,
    kind: &crate::recipe::RoadKind,
    path: &[u32],
    passable: &dyn Fn(u32) -> bool,
) -> Vec<u32> {
    let Some(c) = path.iter().position(|&n| !p.inside[n as usize]) else { return path.to_vec() };
    if c == 0 {
        return path.to_vec();
    }
    let band = p.recipe.structure.as_ref().map_or(0.0, |s| s.edge.band);
    let (a, b) = (p.pos(path[c.saturating_sub(4)]), p.pos(path[(c + 4).min(path.len() - 1)]));
    let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
    let along_x: (isize, isize) = (if dx >= 0.0 { 1 } else { -1 }, 0);
    let along_z: (isize, isize) = (0, if dz >= 0.0 { 1 } else { -1 });
    let axes = if dx.abs() >= dz.abs() { [along_x, along_z] } else { [along_z, along_x] };
    let cell = p.nodes.cell;
    // Inside, on through the gate's court and a little past it, so the way in turns only once
    // clear of the gate (its corners off any road).
    let court = p.recipe.structure.as_ref().map_or(0.0, |s| s.court);
    let inner = max(SQUARE_REACH, court * 2.0 + 2.0);
    let (margin, most) =
        ((SQUARE_REACH / cell).ceil() as isize, ((band * 4.0 + SQUARE_REACH * 2.0) / cell).ceil() as isize);
    let margin_in = (inner / cell).ceil() as isize;
    let (ca, cb) = p.nodes.coords(path[c]);
    let off_band = |n: u32| passable(n) && !p.on_edge(n);
    let end = path[path.len() - 1];
    for axis in axes {
        for shift in [0isize, 1, -1, 2, -2, 3, -3] {
            // The run's nodes: through the crossing (shifted across the axis), `reach` either side.
            let (sa, sb) = (ca as isize + axis.1 * shift, cb as isize + axis.0 * shift);
            let at = |k: isize| -> Option<u32> {
                let (x, z) = (sa + axis.0 * k, sb + axis.1 * k);
                (x >= 0 && z >= 0 && (x as usize) < p.nodes.nx && (z as usize) < p.nodes.nz)
                    .then(|| p.nodes.node(x as usize, z as usize))
            };
            // From where it is inside and off the band, `margin` before that, to where it is outside
            // and off the band, `margin` past that: the band crossed whatever its slant.
            let reach = |sign: isize, inside: bool| {
                (0..=most)
                    .find(|&k| at(sign * k).is_some_and(|n| p.inside[n as usize] == inside && !p.on_edge(n)))
                    .map(|k| k + if inside { margin_in } else { margin })
            };
            let (Some(back), Some(ahead)) = (reach(-1, true), reach(1, false)) else { continue };
            let Some(run) = (-back..=ahead).map(at).collect::<Option<Vec<u32>>>() else { continue };
            let (first, last) = (run[0], run[run.len() - 1]);
            let open = run.iter().all(|&n| !p.wet(n) && (p.open_for_roads(n) || p.on_edge(n)));
            if !open || !p.inside[first as usize] || p.inside[last as usize] || p.on_edge(first) || p.on_edge(last) {
                continue;
            }
            // The ways to its inner end from the road's start, and from its outer end to the
            // road's end, off the band.
            let (to, found_in) = p.search(kind, &[path[0]], &|n| n == first, f32::MAX, &|n| off_band(n) || n == first);
            let (from, found_out) = p.search(kind, &[last], &|n| n == end, f32::MAX, &|n| off_band(n) || n == end);
            if found_in.is_none() || found_out.is_none() {
                continue;
            }
            let mut out = to.path(first);
            out.extend_from_slice(&run[1..]);
            out.extend_from_slice(&from.path(end)[1..]);
            return out;
        }
    }
    path.to_vec()
}

/// Undo [`open_crossings`]: the band is closed to roads again.
pub fn close_crossings(p: &mut Planner) {
    p.toll = Vec::new();
}

// ---- gates -------------------------------------------------------------------------------------------

/// Where every road laid so far crosses the edge, its gate: the ground its way takes through the
/// band given back to it, and a court opened inside it.
pub fn gates(p: &mut Planner) {
    let Some(s) = p.recipe.structure.clone() else { return };
    let Some(mut boundary) = p.boundary.take() else { return };
    let band = s.edge.band;
    let mut gates = Vec::new();
    for (r, road) in p.roads.iter().enumerate() {
        for w in road.points.windows(2) {
            let (a, c) = (w[0], w[1]);
            let (ia, ic) = (boundary.contains(a[0], a[2]), boundary.contains(c[0], c[2]));
            if ia == ic {
                continue;
            }
            let (from, to) = if ia { (a, c) } else { (c, a) };
            let (dx, dz) = (to[0] - from[0], to[2] - from[2]);
            let len = max((dx * dx + dz * dz).sqrt(), 1e-6);
            let at = [(a[0] + c[0]) * 0.5, (a[1] + c[1]) * 0.5, (a[2] + c[2]) * 0.5];
            gates.push(Gate { road: r as u32, at, out: [dx / len, dz / len] });
        }
    }
    let frame = p.land.frame();
    let plaza = p.zone(&p.recipe.paint.plaza);
    for g in &gates {
        // The road's way through the band is the road's.
        let road = p.roads[g.road as usize].clone();
        let half = road.width * 0.5 + 0.75;
        let near = band + half + 2.0;
        for w in road.points.windows(2) {
            let (a, c) = ([w[0][0], w[0][2]], [w[1][0], w[1][2]]);
            if segment_distance([g.at[0], g.at[2]], a, c) > near {
                continue;
            }
            let rect = [min(a[0], c[0]) - half, min(a[1], c[1]) - half, max(a[0], c[0]) + half, max(a[1], c[1]) + half];
            let samples: Vec<(usize, usize)> = p.samples_in(rect).collect();
            for (i, j) in samples {
                if segment_distance(frame.position(i, j), a, c) <= half && crate::planner::on_edge(p.claim.get(i, j)) {
                    p.claim.set(i, j, Claim::Road as u8);
                    // A way through the wall is its road's: no other road runs out through it.
                    let s = p.nodes.stride;
                    if i % s == 0 && j % s == 0 {
                        let n = p.nodes.node(i / s, j / s);
                        p.gateway[n as usize] = true;
                    }
                }
            }
        }
        // The court inside it: open ground the way in widens into, paved as the plaza is.
        if s.court > 0.0 {
            let off = band + s.court + 1.0;
            let centre = [g.at[0] - g.out[0] * off, g.at[2] - g.out[1] * off];
            p.claim_disc(centre, s.court, Claim::Keep);
            let r = s.court;
            let samples: Vec<(usize, usize)> =
                p.samples_in([centre[0] - r, centre[1] - r, centre[0] + r, centre[1] + r]).collect();
            for (i, j) in samples {
                let [x, z] = frame.position(i, j);
                let c = p.claim.get(i, j);
                let inside = (x - centre[0]) * (x - centre[0]) + (z - centre[1]) * (z - centre[1]) <= r * r;
                if inside && (c == Claim::Keep as u8 || c == Claim::Road as u8) {
                    p.paint_sample(i, j, plaza);
                }
            }
        }
    }
    boundary.gates = gates;
    p.boundary = Some(boundary);
}

/// The gates' crossings, `[x, z]`.
pub fn gate_points(p: &Planner) -> Vec<[f32; 2]> {
    p.boundary.as_ref().map_or_else(Vec::new, |b| b.gates.iter().map(|g| [g.at[0], g.at[2]]).collect())
}

// ---- rings ---------------------------------------------------------------------------------------------

/// How far from `from` along the unit direction `d` the edge's line is first met (the edge's
/// farthest reach if never).
fn ray_hit(b: &Boundary, from: [f32; 2], d: [f32; 2]) -> f32 {
    let n = b.points.len();
    let mut best = f32::MAX;
    for k in 0..n {
        let (a, c) = (b.points[k], b.points[(k + 1) % n]);
        let (ex, ez) = (c[0] - a[0], c[1] - a[1]);
        let denom = d[0] * ez - d[1] * ex;
        if denom.abs() < 1e-9 {
            continue;
        }
        let (wx, wz) = (a[0] - from[0], a[1] - from[1]);
        let t = (wx * ez - wz * ex) / denom;
        let u = (wx * d[1] - wz * d[0]) / denom;
        if t > 0.0 && (0.0..=1.0).contains(&u) && t < best {
            best = t;
        }
    }
    best
}

/// The ray whose direction is nearest the unit `d`.
fn ray_of(dirs: &[[f32; 2]], d: [f32; 2]) -> usize {
    let mut best = (f32::MIN, 0usize);
    for (k, r) in dirs.iter().enumerate() {
        let dot = r[0] * d[0] + r[1] * d[1];
        if dot > best.0 {
            best = (dot, k);
        }
    }
    best.1
}

/// The ring streets ([`Ring`]): for each, from road in to road in round the core (and through
/// points of its own line where two roads in are far apart round it), each stretch the cheapest
/// way of its kind within `stray` of its line, drawn to the line by a toll.
pub fn rings(p: &mut Planner) {
    let Some(s) = p.recipe.structure.clone() else { return };
    let Some(boundary) = p.boundary.clone() else { return };
    let rays = s.edge.rays as usize;
    let [cx, _, cz] = p.core;
    let dirs: Vec<[f32; 2]> = (0..rays).map(|k| round(k as f32, s.edge.rays)).collect();
    let reach: Vec<f32> = dirs.iter().map(|&d| ray_hit(&boundary, [cx, cz], d)).collect();
    let nearest = p.recipe.core.keep + 4.0;
    for ring in &s.rings {
        let line_at = |k: usize| -> f32 {
            let r = match (ring.inset, ring.share) {
                (Some(inset), _) => reach[k] - inset,
                (_, Some(share)) => reach[k] * share,
                _ => unreachable!("validated"),
            };
            max(r, nearest)
        };
        let point_at = |k: usize| [cx + dirs[k][0] * line_at(k), cz + dirs[k][1] * line_at(k)];
        // Where each road through a gate passes the ring's line: (ray, node, road).
        let mut anchors: Vec<(usize, u32, Option<u32>)> = Vec::new();
        for g in &boundary.gates {
            let road = &p.roads[g.road as usize];
            let mut best: Option<(f32, usize, [f32; 2])> = None;
            for q in &road.points {
                let (dx, dz) = (q[0] - cx, q[2] - cz);
                let d = (dx * dx + dz * dz).sqrt();
                if d < 1.0 || !boundary.contains(q[0], q[2]) {
                    continue;
                }
                let k = ray_of(&dirs, [dx / d, dz / d]);
                let off = (d - line_at(k)).abs();
                if best.is_none_or(|(b, ..)| off < b) {
                    best = Some((off, k, [q[0], q[2]]));
                }
            }
            if let Some((off, k, q)) = best
                && off <= ring.stray
                && !anchors.iter().any(|a| a.0 == k)
            {
                anchors.push((k, p.node_at(q[0], q[1]), Some(g.road)));
            }
        }
        anchors.sort_unstable_by_key(|a| a.0);
        let points = with_waypoints(p, &anchors, rays, &point_at);
        if points.len() < 2 {
            continue;
        }
        let kind_index = p.recipe.road(&ring.road).expect("validated");
        let count = points.len();
        let arcs = if count == 2 { 1 } else { count };
        for w in 0..arcs {
            let (from, to) = (points[w], points[(w + 1) % count]);
            ring_arc(p, ring, kind_index, from, to, rays, &point_at);
        }
    }
}

/// The ring's points to run through, in ray order: its anchors on the roads in, and between two
/// of them more than a third of the way round apart, points of its own line on free, dry ground
/// inside the edge, so no stretch runs more than a third of the way round.
fn with_waypoints(
    p: &Planner,
    anchors: &[(usize, u32, Option<u32>)],
    rays: usize,
    point_at: &dyn Fn(usize) -> [f32; 2],
) -> Vec<(usize, u32, Option<u32>)> {
    let most = (rays / 3).max(1);
    let usable = |k: usize| {
        let [x, z] = point_at(k);
        let n = p.node_at(x, z);
        (p.inside[n as usize] && !p.wet(n) && p.open_for_roads(n) && p.claim_of(n) == Claim::Free as u8).then_some(n)
    };
    // Waypoints at evenly spaced rays from ray `a` (exclusive) round to ray `b` (exclusive),
    // `span` rays apart: each at its ray, or the nearest usable ray to it within a few.
    let between = |a: usize, span: usize, out: &mut Vec<(usize, u32, Option<u32>)>| {
        let parts = span.div_ceil(most);
        for q in 1..parts {
            let k = (a + span * q / parts) % rays;
            let found = (0..=rays / 24)
                .flat_map(|d| [k + d, k + rays - d])
                .map(|k| k % rays)
                .find_map(|k| usable(k).map(|n| (k, n)));
            if let Some((k, n)) = found {
                out.push((k, n, None));
            }
        }
    };
    let mut out = Vec::new();
    match anchors.len() {
        0 => {
            for q in 0..3 {
                between(rays * q / 3 + rays - 1, 2, &mut out);
            }
            out.sort_unstable_by_key(|a| a.0);
            out.dedup_by_key(|a| a.0);
        }
        len => {
            for w in 0..len {
                out.push(anchors[w]);
                let (a, b) = (anchors[w].0, anchors[(w + 1) % len].0);
                let span = if len == 1 { rays } else { (b + rays - a) % rays };
                between(a, span, &mut out);
            }
        }
    }
    out
}

/// One stretch of a ring street: from `from` to `to` (its anchors: ray, node and the road it is
/// on), the cheapest way of its kind within `stray` of its line between them, its toll rising
/// with how far it strays.
fn ring_arc(
    p: &mut Planner,
    ring: &Ring,
    kind_index: usize,
    from: (usize, u32, Option<u32>),
    to: (usize, u32, Option<u32>),
    rays: usize,
    point_at: &dyn Fn(usize) -> [f32; 2],
) {
    let mut line = vec![p.pos(from.1)];
    let mut k = (from.0 + 1) % rays;
    while k != to.0 {
        line.push(point_at(k));
        k = (k + 1) % rays;
    }
    line.push(p.pos(to.1));
    let stray = ring.stray;
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    for q in &line {
        lo = [min(lo[0], q[0]), min(lo[1], q[1])];
        hi = [max(hi[0], q[0]), max(hi[1], q[1])];
    }
    let n = p.nodes.len();
    let mut corridor = vec![false; n];
    let mut toll = vec![0.0f32; n];
    let (a0, b0) = p.nodes.coords(p.node_at(lo[0] - stray, lo[1] - stray));
    let (a1, b1) = p.nodes.coords(p.node_at(hi[0] + stray, hi[1] + stray));
    // Its whole way and a shoulder keep off ground claimed for a building or a yard (sites
    // claimed before the streets: the core's landmarks, the hilltops', the plots kept), not only
    // its centre line: a ring runs round them rather than grading into their ground.
    let clearance = p.recipe.roads[kind_index].width * 0.5 + p.recipe.grading.blend;
    let clear = |p: &Planner, q: [f32; 2]| {
        p.samples_in([q[0] - clearance, q[1] - clearance, q[0] + clearance, q[1] + clearance]).all(|(i, j)| {
            let c = p.claim.get(i, j);
            c != Claim::Building as u8 && c != Claim::Yard as u8 && c != Claim::Garden as u8 && c != Claim::Front as u8
        })
    };
    for b in b0..=b1 {
        for a in a0..=a1 {
            let node = p.nodes.node(a, b);
            let d = polyline_distance(p.pos(node), &line);
            if d <= stray && p.inside[node as usize] && (node == to.1 || node == from.1 || clear(p, p.pos(node))) {
                corridor[node as usize] = true;
                let share = d / stray;
                toll[node as usize] = RING_TOLL * share * share;
            }
        }
    }
    let length: f32 = line.windows(2).map(|w| integra_math::plane::distance(w[0], w[1])).sum();
    p.toll = toll;
    let kind = p.recipe.roads[kind_index].clone();
    let goal_road = to.2.map(|r| r + 1);
    let target = to.1;
    let (search, found) = {
        let planner: &Planner = p;
        let goal = |m: u32| {
            m == target
                || goal_road.is_some_and(|r| planner.on_road[m as usize] == r && planner.distance(m, target) <= 8.0)
        };
        let passable = |m: u32| corridor[m as usize] && (planner.open_for_roads(m) || m == target);
        planner.search(&kind, &[from.1], &goal, length * 4.0 + 60.0, &passable)
    };
    p.toll = Vec::new();
    if let Some(end) = found {
        let path = search.path(end);
        crate::network::add_road(p, kind_index, &path);
    }
}

// ---- the grid --------------------------------------------------------------------------------------------

/// The grid's streets ([`crate::recipe::StreetGrid`]): lines along the axes, the first `centre`
/// either side of the core and then out to the edge's farthest reach, those along the plaza's
/// axis (its head's) a `block` apart and those across it a `long` apart; nearest the core first,
/// each laid stretch by stretch between the roads it crosses (by `grid_line`).
pub fn grid(p: &mut Planner) {
    let Some(s) = p.recipe.structure.clone() else { return };
    let Some(g) = s.grid.clone() else { return };
    if p.boundary.is_none() {
        return;
    }
    let kind_index = p.recipe.road(&g.road).expect("validated");
    // Lines running along the plaza's axis (along z where its head is to ±z) are a block apart.
    let along = if p.head.is_some_and(|h| h & 1 == 1) { Axis::X } else { Axis::Z };
    let across = if along == Axis::Z { Axis::X } else { Axis::Z };
    let mut lines: Vec<(f32, Axis)> = Vec::new();
    for (axis, spacing) in [(along, g.block), (across, g.long)] {
        let mut offset = g.centre;
        while offset <= s.edge.radius[1] {
            lines.push((offset, axis));
            offset += spacing;
        }
    }
    lines.sort_by(|a, b| a.0.total_cmp(&b.0).then((a.1 == Axis::X).cmp(&(b.1 == Axis::X))));
    for (offset, axis) in lines {
        for line in [offset, -offset] {
            grid_line(p, &g, kind_index, axis, line);
        }
    }
}

/// Which way a grid line runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Axis {
    /// Along x (at a fixed z).
    X,
    /// Along z (at a fixed x).
    Z,
}

impl Axis {
    /// The world point `along` metres along a line of this axis `across` from the core's line.
    fn at(self, core: [f32; 3], across: f32, along: f32) -> [f32; 2] {
        match self {
            Axis::X => [along, core[2] + across],
            Axis::Z => [core[0] + across, along],
        }
    }

    /// A world point's coordinates along a line of this axis and across it (from the core).
    fn coords(self, core: [f32; 3], q: [f32; 2]) -> (f32, f32) {
        match self {
            Axis::X => (q[0], q[1] - core[2]),
            Axis::Z => (q[1], q[0] - core[0]),
        }
    }
}

/// How near another road may run beside a grid stretch, as a share of the block, for the stretch
/// to be laid: nearer, there is no room to build between them.
const BESIDE: f32 = 0.35;
/// The shortest grid stretch laid, as a share of the block.
const SHORTEST_STRETCH: f32 = 0.25;

/// One grid line `line` metres across from the core: walked along its nodes over the map, the
/// roads crossing it found, and between each two of them inside the edge a stretch of street laid
/// ([`grid_stretch`]), set `jog / 2` either way of the line alternately (kagi-no-te), unless the
/// ground there is too steep on average, it leaves the edge, it is shorter than a quarter block or
/// another road runs beside it too near to build between.
fn grid_line(p: &mut Planner, g: &crate::recipe::StreetGrid, kind_index: usize, axis: Axis, line: f32) {
    let cell = p.nodes.cell;
    let [bx0, bz0, bx1, bz1] = p.land.frame().bounds();
    let (lo, hi) = match axis {
        Axis::X => (bx0, bx1),
        Axis::Z => (bz0, bz1),
    };
    let steps = ((hi - lo) / cell).floor() as usize;
    let along: Vec<f32> = (0..=steps).map(|k| lo + k as f32 * cell).collect();
    let nodes: Vec<u32> = along
        .iter()
        .map(|&t| {
            let [x, z] = axis.at(p.core, line, t);
            p.node_at(x, z)
        })
        .collect();
    // The runs of road nodes along it: `(first, last)` indices.
    let mut crossings: Vec<(usize, usize)> = Vec::new();
    for (k, &n) in nodes.iter().enumerate() {
        if p.on_road[n as usize] == 0 {
            continue;
        }
        match crossings.last_mut() {
            Some(c) if c.1 + 1 == k => c.1 = k,
            _ => crossings.push((k, k)),
        }
    }
    let near = ((g.block * BESIDE) / cell).ceil() as isize;
    let mut flip = 1.0f32;
    for w in crossings.windows(2) {
        let (a, b) = (w[0].1, w[1].0);
        let offset = flip * g.jog * 0.5;
        flip = -flip;
        if (b - a) as f32 * cell < g.block * SHORTEST_STRETCH {
            continue;
        }
        let span = &nodes[a..=b];
        if !span.iter().all(|&n| p.inside[n as usize]) {
            continue;
        }
        let slope = span.iter().map(|&n| p.slope(n)).sum::<f32>() / span.len() as f32;
        let wet = span.iter().filter(|&&n| p.wet(n)).count() as f32 / span.len() as f32;
        if slope > g.max_slope || wet > 0.3 {
            continue;
        }
        // Its middle half, looked across both ways for a road too near beside it.
        let quarter = (b - a) / 4;
        let middle = &nodes[a + quarter..=b - quarter];
        let beside = middle
            .iter()
            .filter(|&&n| {
                let (i, j) = p.nodes.coords(n);
                (1..=near).any(|d| {
                    [-d, d].iter().any(|&d| {
                        let (i, j) = match axis {
                            Axis::X => (i as isize, j as isize + d),
                            Axis::Z => (i as isize + d, j as isize),
                        };
                        i >= 0
                            && j >= 0
                            && (i as usize) < p.nodes.nx
                            && (j as usize) < p.nodes.nz
                            && p.on_road[p.nodes.node(i as usize, j as usize) as usize] != 0
                    })
                })
            })
            .count();
        if beside as f32 > middle.len() as f32 * 0.4 {
            continue;
        }
        grid_stretch(p, g, kind_index, axis, line + offset, along[a], along[b]);
    }
}

/// A stretch of grid street along `line` (across from the core) from the road at `t0` to the
/// road at `t1` (along it): the cheapest way of its kind within `stray` of the line, drawn to it
/// by a toll, from any road node near its start to any near its end.
#[allow(clippy::too_many_arguments)]
fn grid_stretch(
    p: &mut Planner,
    g: &crate::recipe::StreetGrid,
    kind_index: usize,
    axis: Axis,
    line: f32,
    t0: f32,
    t1: f32,
) {
    let cell = p.nodes.cell;
    let slack = g.jog * 0.5 + cell * 2.0;
    let (q0, q1) = (axis.at(p.core, line - g.stray, t0 - slack), axis.at(p.core, line + g.stray, t1 + slack));
    let (a0, b0) = p.nodes.coords(p.node_at(min(q0[0], q1[0]), min(q0[1], q1[1])));
    let (a1, b1) = p.nodes.coords(p.node_at(max(q0[0], q1[0]), max(q0[1], q1[1])));
    let n = p.nodes.len();
    let mut corridor = vec![false; n];
    let mut toll = vec![0.0f32; n];
    let (mut sources, mut ends) = (Vec::new(), vec![false; n]);
    for b in b0..=b1 {
        for a in a0..=a1 {
            let node = p.nodes.node(a, b);
            let (along, across) = axis.coords(p.core, p.pos(node));
            let off = (across - line).abs();
            if off > g.stray || !p.inside[node as usize] {
                continue;
            }
            corridor[node as usize] = true;
            let share = off / g.stray;
            toll[node as usize] = RING_TOLL * share * share;
            if p.on_road[node as usize] != 0 {
                if (along - t0).abs() <= slack {
                    sources.push(node);
                } else if (along - t1).abs() <= slack {
                    ends[node as usize] = true;
                }
            }
        }
    }
    if sources.is_empty() || !ends.iter().any(|&e| e) {
        return;
    }
    p.toll = toll;
    let kind = p.recipe.roads[kind_index].clone();
    let (search, found) = {
        let planner: &Planner = p;
        let goal = |m: u32| ends[m as usize];
        let passable = |m: u32| corridor[m as usize] && (planner.open_for_roads(m) || ends[m as usize]);
        planner.search(&kind, &sources, &goal, (t1 - t0).abs() * 4.0 + 60.0, &passable)
    };
    p.toll = Vec::new();
    if let Some(end) = found {
        let path = search.path(end);
        crate::network::add_road(p, kind_index, &path);
    }
}

// ---- the wall ------------------------------------------------------------------------------------------

/// Build the town's wall ([`crate::recipe::Structure::wall`]) along every stretch of its edge the
/// land does not close: a building of its own for each run (between the land's own edges), stepped
/// with the ground, each piece only where it stands clear of what is built (the gates' pillars
/// end it), off the roads (so it opens where they pass through a gate), the plaza and the water.
pub fn wall(p: &mut Planner) {
    let Some(spec) = p.recipe.structure.as_ref().and_then(|s| s.wall.clone()) else { return };
    let Some(mut boundary) = p.boundary.clone() else { return };
    let n = boundary.points.len();
    // Only where it closes something built: within `reach` of a street (what the town's lots
    // stand along), a yard, a landmark or a gate.
    if let Some(reach) = p.recipe.structure.as_ref().and_then(|s| s.reach) {
        let mut near: Vec<[f32; 4]> = p.lots.iter().map(|l| l.footprint).collect();
        near.extend(p.sites.iter().map(|s| [s.x - s.radius, s.z - s.radius, s.x + s.radius, s.z + s.radius]));
        near.extend(boundary.gates.iter().map(|g| [g.at[0], g.at[2], g.at[0], g.at[2]]));
        let apart = |q: [f32; 2], r: &[f32; 4]| {
            let dx = max(max(r[0] - q[0], q[0] - r[2]), 0.0);
            let dz = max(max(r[1] - q[1], q[1] - r[3]), 0.0);
            dx * dx + dz * dz
        };
        for k in 0..n {
            let q = boundary.points[k];
            let streets = p.road_distance[p.node_at(q[0], q[1]) as usize];
            if boundary.walled[k] && streets > reach && !near.iter().any(|r| apart(q, r) <= reach * reach) {
                boundary.walled[k] = false;
            }
        }
        // A wall too short to stand alone is left out; a gap too short to be open is walled.
        let natural = std::mem::replace(&mut boundary.natural, boundary.walled.iter().map(|&w| !w).collect());
        tidy(&mut boundary);
        boundary.walled = boundary.natural.iter().zip(&natural).map(|(&open, &land)| !open && !land).collect();
        boundary.natural = natural;
        p.boundary = Some(boundary.clone());
    }
    let mut runs: Vec<Vec<[f32; 2]>> = Vec::new();
    match (0..n).find(|&k| !boundary.walled[k]) {
        None => {
            let mut all = boundary.points.clone();
            all.push(boundary.points[0]);
            runs.push(all);
        }
        Some(begin) => {
            let mut run: Vec<[f32; 2]> = Vec::new();
            for q in 0..n {
                let k = (begin + q) % n;
                if !boundary.walled[k] {
                    if run.len() >= 2 {
                        runs.push(std::mem::take(&mut run));
                    }
                    run.clear();
                    continue;
                }
                if run.is_empty() {
                    run.push(boundary.points[k]);
                }
                run.push(boundary.points[(k + 1) % n]);
            }
            if run.len() >= 2 {
                runs.push(run);
            }
        }
    }
    for (index, run) in runs.into_iter().enumerate() {
        let mid = run[run.len() / 2];
        let origin = [mid[0], p.land.ground.height_at(mid[0], mid[1]), mid[1]];
        let b = Builder::new(p, What::Wall(index as u32), u32::MAX, Frame { origin, facing: 0 });
        let building = b.building;
        let planner: &Planner = b.p;
        let (pieces, hooks) =
            enclosure::barrier_along(planner, &spec, &run, building, 0, &|h| enclosure::clear(planner, h));
        b.p.pieces.extend(pieces);
        b.p.hooks.extend(hooks);
        b.finish();
    }
}
