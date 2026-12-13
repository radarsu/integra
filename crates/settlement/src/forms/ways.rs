//! Bridges and stairways: a road's bridge stretches are a deck on posts, each metre of it a
//! slice of the deck drawn as itself (its top following the road, mitred to the next), with a
//! railing along each side (a lattice slice over the deck, its rail and posts decor in it), open
//! wherever another road comes onto the deck; an end standing out over the water is a jetty
//! head (a railing across it, a ladder down to the water, a mooring post at a corner). Its stair
//! stretches are steps drawn on the graded road, never above it. Rails and steps are the road's
//! presentation, left as hooks ([`Builder::dress`]).

use integra_kernel::math::{Aabb, Vec3};
use integra_math::plane::segment_distance;
use integra_terrain::num::{lerp, max, min};

use super::{Builder, Frame};
use crate::planner::Planner;
use crate::recipe::PavingKind;
use crate::{Hull, Plane, Role, Shape, Way, What};

/// A deck's thickness, a railing's height and depth across, metres.
const DECK: f32 = 0.3;
const RAIL: f32 = 1.0;
const RAIL_DEPTH: f32 = 0.2;
/// How near the ground a deck's top may come before it is the ground's way, metres: below it a
/// slab would only lie on the sand.
const ON_LAND: f32 = 0.12;
/// How far past a joining road's edges a railing opens for it, metres.
const MOUTH: f32 = 0.3;
/// How far past its end a road's centre line still comes onto a deck it stops short of, metres.
const REACH: f32 = 1.0;
/// How far a road crossing a railing's line may pass above or below the deck there and still
/// come onto it, metres.
const LEVEL: f32 = 1.5;
/// How high a deck stands over the dry ground beside it before it is railed, metres.
const RAIL_DROP: f32 = 0.5;
/// The shortest run of railing that stands, metres.
const RAIL_RUN: f32 = 1.0;
/// The least cosine of the bend between two decks running on from one into the other that are
/// mitred to each other (about 60°): at a sharper bend each ends square.
const BEND: f32 = 0.5;
/// Where all of a deck's slice would run into something built, the part of it from a clear end
/// that stands (what is cut off is on what it runs onto): the shortest, and the longer ones tried
/// first (shares of its length).
const CUT: f32 = 0.25;
const CUTS: [f32; 2] = [0.75, 0.5];
/// A jetty head's ladder: its width, its depth out from the deck's end, metres between rungs.
const LADDER: f32 = 0.6;
const LADDER_DEPTH: f32 = 0.12;
const RUNG: f32 = 0.3;
/// A mooring post's width and height over the deck, metres.
const MOORING: f32 = 0.28;
const MOORING_HEIGHT: f32 = 1.3;
/// Widest strip of a step across a stairway, metres: each strip keeps to the ground under it.
const STRIP: f32 = 0.75;
/// Metres between stepping stones.
const STONE: f32 = 1.6;

/// A structure per road with bridges or stairs: decks on posts over the water (pieces), steps
/// up the stairs (its presentation), and a kind's paving ([`road_pieces`] for each road).
pub fn bridges(p: &mut Planner) {
    for r in 0..p.roads.len() {
        road_pieces(p, r);
    }
}

/// Road `r`'s structure, if it has bridges, stairs or paving: what [`bridges`] builds for every
/// road the town has, and the planner for each road it lays after them.
pub fn road_pieces(p: &mut Planner, r: usize) {
    let road = p.roads[r].clone();
    let kind = &p.recipe.roads[road.kind as usize];
    if !road.ways.iter().any(|w| *w != Way::Ground) && kind.paving.is_none() {
        return;
    }
    let paving = kind.paving.as_ref().map(|pv| (pv.kind, p.recipe.material(&pv.material).expect("validated") as u16));
    let deck = kind.deck.as_deref().and_then(|d| p.recipe.material(d)).unwrap_or(0) as u16;
    let rail = kind.rail.as_deref().and_then(|d| p.recipe.material(d)).unwrap_or(deck as usize) as u16;
    let pier = kind.pier;
    let joins = joins(p, r);
    let mid = road.points[road.points.len() / 2];
    let frame = Frame { origin: mid, facing: 0 };
    let mut b = Builder::new(p, What::Bridge(r as u32), u32::MAX, frame);
    let half = road.width * 0.5;
    let mut posts_since = 3.0f32;
    let mut last_post: Option<u16> = None;
    let n = road.points.len();
    let dir = |i: usize| -> Vec3 {
        let (a, c) = (road.points[i], road.points[i + 1]);
        Vec3::new(c[0] - a[0], 0.0, c[2] - a[2]).normalize_or_zero()
    };
    // The deck slices at the road's two ends, where it built them, and the railings along each
    // side, built once the decks stand.
    let mut end_decks: [Option<u16>; 2] = [None; 2];
    let mut railings: [Vec<Railing>; 2] = [Vec::new(), Vec::new()];
    // Whether the slice before stood (none: no deck before it).
    let mut stood: Option<bool> = None;
    let mut along = 0.0f32;
    for (s, w) in road.points.windows(2).enumerate() {
        let (a, c) = (w[0], w[1]);
        let (dx, dz) = (c[0] - a[0], c[2] - a[2]);
        let len = max((dx * dx + dz * dz).sqrt(), 1e-4);
        let (nx, nz) = (-dz / len * half, dx / len * half);
        let from = along;
        along += (dx * dx + dz * dz).sqrt();
        match road.ways[s] {
            Way::Bridge => {
                // Where the deck has come down onto dry land (its top on the ground at every
                // corner, and no water under its middle: a stream narrower than the road runs
                // between its corners), the way is the ground's: no slab of planks lies on the sand.
                let on_land = |q: [f32; 3]| {
                    let under = b.p.land.surface_at(q[0], q[2]);
                    !under.on_water() && q[1] - under.ground <= ON_LAND
                };
                let middle = [a, [(a[0] + c[0]) * 0.5, (a[1] + c[1]) * 0.5, (a[2] + c[2]) * 0.5], c];
                if [-1.0f32, 1.0].iter().all(|&e| {
                    on_land([a[0] + nx * e, a[1], a[2] + nz * e]) && on_land([c[0] + nx * e, c[1], c[2] + nz * e])
                }) && middle.iter().all(|&q| on_land(q))
                {
                    stood = None;
                    posts_since = 3.0;
                    continue;
                }
                // Mitred to the stretches either side.
                let here = dir(s);
                let back = match (s > 0, joins.on[0]) {
                    (true, _) => -(dir(s - 1) + here).normalize_or_zero(),
                    (false, Some(away)) => (away - here).normalize_or_zero(),
                    (false, None) => -here,
                };
                let ahead = match (s + 2 < n, joins.on[1]) {
                    (true, _) => (here + dir(s + 1)).normalize_or_zero(),
                    (false, Some(away)) => (here + away).normalize_or_zero(),
                    (false, None) => here,
                };
                // Where another road's bridge is already here (or a landing), it is the deck: a
                // slice running onto it is cut short square at it, the most of it that is clear.
                let (a3, c3) = (Vec3::from_array(a), Vec3::from_array(c));
                let part = |k0: f32, k1: f32| {
                    let (p0, p1) = (a3 + (c3 - a3) * k0, a3 + (c3 - a3) * k1);
                    let (m0, m1) = (if k0 > 0.0 { -here } else { back }, if k1 < 1.0 { here } else { ahead });
                    let whole = slice(p0, p1, m0, m1, [-half, half], [-DECK, RAIL])?;
                    let landing = |q: &crate::Piece| landing_on(b.p, r as u32, q);
                    (!b.p.hull_hits_built_but(&whole, landing)).then_some((k0, k1, p0, p1, m0, m1))
                };
                // The whole slice, else (where an end of it is clear) the longest part from that end:
                // its near end running onto something from a slice that stands, its far end coming
                // off something its slice before could not stand on.
                let clear = part(0.0, 1.0).or_else(|| {
                    let near = || part(0.0, CUT).map(|q| CUTS.iter().find_map(|&k| part(0.0, k)).unwrap_or(q));
                    let far =
                        || part(1.0 - CUT, 1.0).map(|q| CUTS.iter().find_map(|&k| part(1.0 - k, 1.0)).unwrap_or(q));
                    match stood {
                        Some(true) => near(),
                        Some(false) => far(),
                        None => near().or_else(far),
                    }
                });
                stood = Some(clear.is_some());
                let Some((k0, k1, a3, c3, back, ahead)) = clear else {
                    posts_since += len;
                    continue;
                };
                let (a, c, from, span) = (a3.into_array(), c3.into_array(), from + k0 * len, len * (k1 - k0));
                // Posts under it every three metres or so (none where nothing of it stands).
                if posts_since >= 3.0 {
                    let ground = b.p.land.ground.height_at(a[0], a[2]);
                    let mut pair = Vec::new();
                    for side in [-1.0f32, 1.0] {
                        let (px, pz) = (a[0] + nx * side * 0.9, a[2] + nz * side * 0.9);
                        if a[1] - DECK - 0.05 < ground + 0.2 {
                            continue; // the deck is on the ground here
                        }
                        let post = b.piece_world(
                            Aabb { min: Vec3::new(px - 0.15, ground - 0.3, pz - 0.15), max: Vec3::new(px + 0.15, a[1] - DECK - 0.05, pz + 0.15) },
                            rail,
                            Role::Post,
                            &[],
                            false,
                        );
                        pair.push(post);
                    }
                    if let Some(&post) = pair.first() {
                        last_post = Some(post);
                    }
                    posts_since = 0.0;
                }
                let supports: Vec<u16> = last_post.into_iter().collect();
                posts_since += len;
                if let Some(hull) = slice(a3, c3, back, ahead, [-half, half], [-DECK, 0.0]) {
                    let piece = b.solid(hull, deck, Role::Deck, &supports);
                    if s == 0 && k0 == 0.0 {
                        end_decks[0] = Some(piece);
                    }
                    if s + 2 == n && k1 == 1.0 {
                        end_decks[1] = Some(piece);
                    }
                    for side in [-1.0f32, 1.0] {
                        // The rail along the middle of the railing, from mitre to mitre.
                        let lc = side * (half - RAIL_DEPTH * 0.5);
                        let n3 = Vec3::new(nx / half, 0.0, nz / half);
                        let d = c3 - a3;
                        let t0 = -lc * back.dot(n3) / back.dot(d);
                        let t1 = 1.0 - lc * ahead.dot(n3) / ahead.dot(d);
                        if t1 - t0 < 0.1 {
                            continue;
                        }
                        // Open where another road comes onto the deck.
                        let (lo, hi) = (from + t0 * span, from + t1 * span);
                        if joins.open.iter().any(|&(at, o0, o1)| at == side && o0 < hi && o1 > lo) {
                            continue;
                        }
                        // Railed only over the water, or where the deck stands high enough over
                        // the ground beside it for a fall to matter.
                        let edge = |q: [f32; 3]| b.p.land.surface_at(q[0] + nx * side, q[2] + nz * side);
                        let (ea, ec) = (edge(a), edge(c));
                        if !ea.on_water() && !ec.on_water() && max(a[1] - ea.height, c[1] - ec.height) < RAIL_DROP {
                            continue;
                        }
                        let l = if side > 0.0 { [half - RAIL_DEPTH, half] } else { [-half, -half + RAIL_DEPTH] };
                        let Some(hull) = slice(a3, c3, back, ahead, l, [0.0, RAIL]) else { continue };
                        // A railing opens where a landing comes to it, at it from the deck's
                        // underside up: a pier's where anything else is built there, any other
                        // road's where a building's way in comes onto it (its deck, its steps).
                        let reach = Vec3::new(0.3, 0.0, 0.3);
                        let near = Aabb { min: hull.bounds.min - reach - Vec3::new(0.0, DECK, 0.0), max: hull.bounds.max + reach };
                        let opens = if pier {
                            b.p.hits_other(&near, b.building)
                        } else {
                            b.p.hits_built_of(&near, |q| landing_on(b.p, r as u32, q))
                        };
                        if opens {
                            continue;
                        }
                        let up = Vec3::new(0.0, RAIL, 0.0);
                        let (ra, rb) = (a3 + d * (t0 + 0.06) + n3 * lc + up, a3 + d * (t1 - 0.02) + n3 * lc + up);
                        railings[usize::from(side > 0.0)].push(Railing { lo, hi, hull, deck: piece, a: ra, b: rb });
                    }
                }
            }
            Way::Stairs => {
                // Three steps to the metre, each in strips across the way. A tread's front
                // (downhill) edge is on the road and its top level from there, so all of it
                // is at or under the road a walker stands on; where the graded ground beside
                // the line lies lower (a stair turning, another road's grade), a strip sinks
                // to within PROUD of it. Neighbouring strips at one top are one tread.
                let (lo, hi) = if c[1] >= a[1] { (a, c) } else { (c, a) };
                let width = road.width - 0.2;
                let (ux, uz) = (hi[0] - lo[0], hi[2] - lo[2]);
                let ul = max((ux * ux + uz * uz).sqrt(), 1e-4);
                let (sx, sz) = (-uz / ul, ux / ul);
                let strips = max((width / STRIP).ceil(), 1.0) as usize;
                let ws = width / strips as f32;
                let mut treads = Vec::new();
                for k in 0..3 {
                    let (t0, t1) = (k as f32 / 3.0, (k + 1) as f32 / 3.0);
                    let y = lerp(lo[1], hi[1], t0);
                    let rise = (hi[1] - lo[1]) / 3.0 + 0.2;
                    // Each strip's top; neighbouring strips at the same top are one tread.
                    let tops: Vec<f32> = (0..strips)
                        .map(|m| {
                            let (e0, e1) = (-width * 0.5 + ws * m as f32, -width * 0.5 + ws * (m + 1) as f32);
                            let mut ground = f32::MAX;
                            for (t, e) in [(t0, e0), (t0, e1), (t1, e0), (t1, e1)] {
                                let (x, z) = (lerp(lo[0], hi[0], t) + sx * e, lerp(lo[2], hi[2], t) + sz * e);
                                ground = ground.min(b.p.land.ground.height_at(x, z));
                            }
                            y.min(ground + crate::PROUD * 0.5)
                        })
                        .collect();
                    let mut m = 0;
                    while m < strips {
                        let top = tops[m];
                        let run = tops[m..].iter().take_while(|&&t| t == top).count();
                        let (e0, e1) = (-width * 0.5 + ws * m as f32, -width * 0.5 + ws * (m + run) as f32);
                        let mid = (e0 + e1) * 0.5;
                        let p0 = [lerp(lo[0], hi[0], t0) + sx * mid, top, lerp(lo[2], hi[2], t0) + sz * mid];
                        let p1 = [lerp(lo[0], hi[0], t1) + sx * mid, top, lerp(lo[2], hi[2], t1) + sz * mid];
                        treads.push((p0, p1, rise, e1 - e0));
                        m += run;
                    }
                }
                b.dress(move |d| {
                    for &(p0, p1, rise, across) in &treads {
                        d.decor(Shape::Beam { a: p0, b: p1, width: across, height: rise, mitre: [0.0; 2] }, deck, u16::MAX);
                    }
                });
                posts_since = 3.0;
                stood = None;
            }
            Way::Ground => {
                posts_since = 3.0;
                stood = None;
            }
        }
    }
    // The railings, in runs along each side: a run shorter than [`RAIL_RUN`] guards nothing.
    for side in railings {
        let mut start = 0;
        for k in 1..=side.len() {
            if k < side.len() && side[k].lo - side[k - 1].hi < 0.3 {
                continue;
            }
            if side[k - 1].hi - side[start].lo >= RAIL_RUN {
                for r in &side[start..k] {
                    let railing = b.solid_world(r.hull, rail, rail, None, Role::Rail, &[r.deck], true);
                    let (ra, rb, foot) =
                        (r.a.into_array(), r.b.into_array(), (r.a - Vec3::new(0.0, RAIL, 0.0)).into_array());
                    b.dress(move |d| {
                        d.decor(Shape::Beam { a: ra, b: rb, width: 0.1, height: 0.12, mitre: [0.0; 2] }, rail, railing);
                        d.decor(
                            Shape::Beam { a: ra, b: foot, width: 0.1, height: 0.1, mitre: [0.0; 2] },
                            rail,
                            railing,
                        );
                    });
                }
            }
            start = k;
        }
    }
    // An end out over the water that joins no other road: a jetty head.
    for (e, at, inward) in [(0, 0, 1), (1, n - 1, n - 2)] {
        let Some(piece) = end_decks[e] else { continue };
        let end = road.points[at];
        if joins.ends[e] || !b.p.land.surface_at(end[0], end[2]).on_water() {
            continue;
        }
        jetty_head(&mut b, end, road.points[inward], half, rail, piece, r.is_multiple_of(2), &joins.near[e]);
    }
    if let Some((kind, material)) = paving {
        pave(&mut b, &road, kind, material);
    }
    b.finish();
}

/// Whether piece `q` is of a building's way in onto road `road` (the deck out to it, the steps
/// down onto it, the posts under them): a landing on the road, which its deck runs on under,
/// not something in its way. A frontage squared to the road would otherwise cut its deck away
/// all along it.
fn landing_on(p: &Planner, road: u32, q: &crate::Piece) -> bool {
    let Some(b) = p.buildings.get(q.building as usize) else { return false };
    matches!(b.what, What::Archetype(_))
        && matches!(q.role, Role::Deck | Role::Floor | Role::Post)
        && p.lots.get(b.lot as usize).is_some_and(|l| l.road == road)
}

/// A railing slice along a side of a deck slice (`deck`), from `lo` to `hi` metres along its
/// road: its lattice and its rail's top line, from `a` to `b`.
struct Railing {
    lo: f32,
    hi: f32,
    hull: Hull,
    deck: u16,
    a: Vec3,
    b: Vec3,
}

/// Where the other roads come onto road `r`'s decks, from the roads' lines whichever was built
/// first: where a road's centre line crosses the line of one of its railings (carried on
/// [`REACH`] past its ends), within [`LEVEL`] of the deck there, the railing opens for that
/// road's width and [`MOUTH`] either side (`open`: the side, and from and to, metres along `r`);
/// whether each of `r`'s ends lies on another road's way (`ends`), and the other roads' ways
/// round each end (`near`: each stretch of a centre line, carried on [`REACH`] past its road's
/// ends, and that road's half width), which a jetty head there keeps out of; and where another
/// road's deck runs on from one of `r`'s ends (its own end there, bending by less than
/// [`BEND`]), the way it leaves that end (`on`): the two decks are mitred to each other there.
struct Joins {
    open: Vec<(f32, f32, f32)>,
    ends: [bool; 2],
    near: [Vec<Way2>; 2],
    on: [Option<Vec3>; 2],
}

/// A stretch of a road's centre line on the map and the road's half width.
type Way2 = ([f32; 2], [f32; 2], f32);

/// Whether `at` is within `pad` of the way of one of `ways`.
fn in_way(ways: &[Way2], at: [f32; 2], pad: f32) -> bool {
    ways.iter().any(|&(a, c, h)| segment_distance(at, a, c) <= h + pad)
}

/// Road `r`'s [`Joins`].
fn joins(p: &Planner, r: usize) -> Joins {
    let road = &p.roads[r];
    let mut joins = Joins { open: Vec::new(), ends: [false; 2], near: [Vec::new(), Vec::new()], on: [None, None] };
    let n = road.points.len();
    let bridged: Vec<usize> = (0..n - 1).filter(|&s| road.ways[s] == Way::Bridge).collect();
    if bridged.is_empty() {
        return joins;
    }
    let xz = |q: [f32; 3]| [q[0], q[2]];
    let half = road.width * 0.5;
    let lc = half - RAIL_DEPTH * 0.5;
    let mut arc = vec![0.0f32; n];
    for k in 1..n {
        arc[k] = arc[k - 1] + crate::horizontal_distance(road.points[k - 1], road.points[k]);
    }
    let ends = [xz(road.points[0]), xz(road.points[n - 1])];
    let mut bounds = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    for &s in &bridged {
        for q in [road.points[s], road.points[s + 1]] {
            bounds = [
                min(bounds[0], q[0] - half),
                min(bounds[1], q[2] - half),
                max(bounds[2], q[0] + half),
                max(bounds[3], q[2] + half),
            ];
        }
    }
    // The way out of each of `r`'s ends, and how straight on the best deck running on from it goes.
    let flat = |a: [f32; 3], c: [f32; 3]| Vec3::new(c[0] - a[0], 0.0, c[2] - a[2]).normalize_or_zero();
    let outs = [flat(road.points[1], road.points[0]), flat(road.points[n - 2], road.points[n - 1])];
    let mut straight = [BEND; 2];
    for (o, other) in p.roads.iter().enumerate() {
        if o == r {
            continue;
        }
        let oh = other.width * 0.5;
        let m = other.points.len();
        // A deck of its own starting or ending where one of `r`'s ends: the way it leaves there.
        for (at, next, way) in [(0, 1, 0), (m - 1, m - 2, m - 2)] {
            if other.ways[way] != Way::Bridge {
                continue;
            }
            let away = flat(other.points[at], other.points[next]);
            for e in 0..2 {
                let dot = outs[e].dot(away);
                let meets = crate::horizontal_distance(other.points[at], road.points[[0, n - 1][e]]) <= 0.5;
                if meets && dot > straight[e] {
                    straight[e] = dot;
                    joins.on[e] = Some(away);
                }
            }
        }
        for t in 0..m - 1 {
            let (q0, q1) = (other.points[t], other.points[t + 1]);
            let (dx, dz) = (q1[0] - q0[0], q1[2] - q0[2]);
            let ql = (dx * dx + dz * dz).sqrt();
            if ql < 1e-4 {
                continue;
            }
            let (ux, uz) = (dx / ql, dz / ql);
            let back = if t == 0 { REACH } else { 0.0 };
            let on = if t + 2 == m { REACH } else { 0.0 };
            let (a2, c2) = ([q0[0] - ux * back, q0[2] - uz * back], [q1[0] + ux * on, q1[2] + uz * on]);
            let (lo, hi) = ([min(a2[0], c2[0]), min(a2[1], c2[1])], [max(a2[0], c2[0]), max(a2[1], c2[1])]);
            for (e, at) in ends.iter().enumerate() {
                let reach = half + oh + 1.0;
                if at[0] + reach > lo[0] && at[0] - reach < hi[0] && at[1] + reach > lo[1] && at[1] - reach < hi[1] {
                    joins.near[e].push((a2, c2, oh));
                    if segment_distance(*at, xz(q0), xz(q1)) <= oh {
                        joins.ends[e] = true;
                    }
                }
            }
            if hi[0] < bounds[0] || lo[0] > bounds[2] || hi[1] < bounds[1] || lo[1] > bounds[3] {
                continue;
            }
            // Its height along the stretch carried on past its ends.
            let y = |u: f32| lerp(q0[1], q1[1], ((u * (ql + back + on)) - back) / ql);
            for &s in &bridged {
                let (a, c) = (road.points[s], road.points[s + 1]);
                if max(a[0], c[0]) + half < lo[0]
                    || min(a[0], c[0]) - half > hi[0]
                    || max(a[2], c[2]) + half < lo[1]
                    || min(a[2], c[2]) - half > hi[1]
                {
                    continue;
                }
                let (sx, sz) = (c[0] - a[0], c[2] - a[2]);
                let sl = (sx * sx + sz * sz).sqrt();
                if sl < 1e-4 {
                    continue;
                }
                let (vx, vz) = (sx / sl, sz / sl);
                // A little past the stretch's ends, so a crossing at a bend is not missed.
                let pad = 0.05;
                for side in [-1.0f32, 1.0] {
                    let (ox, oz) = (-vz * side * lc, vx * side * lc);
                    let ra = [a[0] + ox - vx * pad, a[2] + oz - vz * pad];
                    let rc = [c[0] + ox + vx * pad, c[2] + oz + vz * pad];
                    let Some((ts, tq)) = crossing(ra, rc, a2, c2) else { continue };
                    let ts = (ts * (sl + 2.0 * pad) - pad) / sl;
                    if (lerp(a[1], c[1], ts.clamp(0.0, 1.0)) - y(tq)).abs() > LEVEL {
                        continue; // passing over or under it
                    }
                    let sin = (vx * uz - vz * ux).abs();
                    let w = (oh + MOUTH) / max(sin, 0.4);
                    let at = arc[s] + ts * sl;
                    joins.open.push((side, at - w, at + w));
                }
            }
        }
    }
    joins
}

/// Where the segments `a`–`b` and `c`–`d` cross, if they do: how far along each (0..1).
fn crossing(a: [f32; 2], b: [f32; 2], c: [f32; 2], d: [f32; 2]) -> Option<(f32, f32)> {
    let (r, s) = ([b[0] - a[0], b[1] - a[1]], [d[0] - c[0], d[1] - c[1]]);
    let den = r[0] * s[1] - r[1] * s[0];
    if den.abs() < 1e-9 {
        return None;
    }
    let (qx, qz) = (c[0] - a[0], c[1] - a[1]);
    let t = (qx * s[1] - qz * s[0]) / den;
    let u = (qx * r[1] - qz * r[0]) / den;
    ((0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u)).then_some((t, u))
}

/// A jetty head at a road's `end` (its last point, `from` the one before it), its deck piece
/// `deck`: a railing across the end (open in the middle where a ladder goes down to the water,
/// when the way is wide enough and the ladder has room), and a mooring post standing past one
/// corner (`left` first, else the other), a pile taller than the railing. Each keeps out of the
/// ways of the other roads round it (`ways`, [`Joins::near`]): the railing opens for a road
/// coming onto the deck across its end, whichever is built first.
#[allow(clippy::too_many_arguments)]
fn jetty_head(
    b: &mut Builder,
    end: [f32; 3],
    from: [f32; 3],
    half: f32,
    material: u16,
    deck: u16,
    left: bool,
    ways: &[Way2],
) {
    let (e3, f3) = (Vec3::from_array(end), Vec3::from_array(from));
    let out = Vec3::new(end[0] - from[0], 0.0, end[2] - from[2]);
    let flat = out.length();
    if flat < 1e-3 {
        return;
    }
    let out = out * (1.0 / flat);
    let across = Vec3::new(-out.z, 0.0, out.x);
    let up = Vec3::new(0.0, 1.0, 0.0);
    let clear = |at: Vec3, pad: f32| !in_way(ways, [at.x, at.z], pad);
    let surface = b.p.land.surface_at(end[0], end[2]);
    let Some(water) = surface.water else { return };
    let inside = half - RAIL_DEPTH;
    // The ladder: hung off the deck's end down into the water.
    let mut gap = 0.0;
    if inside - LADDER * 0.5 - 0.1 >= 0.5 && clear(e3 + out * (LADDER_DEPTH * 0.5), LADDER * 0.5) {
        let bottom = max(water - 0.5, surface.ground + 0.1);
        let w = LADDER * 0.5;
        let hull = slice(e3, e3 + out * LADDER_DEPTH, -out, out, [-w, w], [bottom - end[1], 0.0]);
        if let Some(hull) = hull.filter(|h| !b.p.hits_built(&h.bounds)) {
            let ladder = b.solid_world(hull, material, material, None, Role::Rail, &[deck], true);
            gap = w + 0.1;
            let face = e3 + out * (LADDER_DEPTH * 0.5);
            let stiles = [face - across * (w - 0.04), face + across * (w - 0.04)];
            let foot = bottom - end[1];
            let rungs: Vec<f32> = (1..).map(|k| -RUNG * k as f32 + 0.05).take_while(|&y| y > foot + 0.1).collect();
            b.dress(move |d| {
                for s in stiles {
                    let (top, low) = (s.into_array(), (s + up * foot).into_array());
                    d.decor(
                        Shape::Beam { a: top, b: low, width: 0.07, height: 0.07, mitre: [0.0; 2] },
                        material,
                        ladder,
                    );
                }
                for &y in &rungs {
                    let (ra, rb) = ((stiles[0] + up * y).into_array(), (stiles[1] + up * y).into_array());
                    d.decor(Shape::Beam { a: ra, b: rb, width: 0.06, height: 0.05, mitre: [0.0; 2] }, material, ladder);
                }
            });
        }
    }
    // The railing across, either side of the ladder, a metre at most to a piece, each standing
    // only where no other road's way crosses the end.
    let back = e3 + (f3 - e3) * (RAIL_DEPTH / flat);
    let mid = (back + e3) * 0.5;
    let spans: &[[f32; 2]] = if gap > 0.0 { &[[-inside, -gap], [gap, inside]] } else { &[[-inside, inside]] };
    for &[s0, s1] in spans {
        let pieces = max(((s1 - s0) / 1.0).ceil(), 1.0) as usize;
        let step = (s1 - s0) / pieces as f32;
        for k in 0..pieces {
            let l = [s0 + step * k as f32, s0 + step * (k + 1) as f32];
            if !clear(mid + across * ((l[0] + l[1]) * 0.5), MOUTH) {
                continue;
            }
            let Some(hull) = slice(back, e3, -out, out, l, [0.0, RAIL]) else { continue };
            let reach = Vec3::new(0.3, 0.0, 0.3);
            if b.p.hits_built(&Aabb { min: hull.bounds.min - reach, max: hull.bounds.max + reach }) {
                continue; // something comes to it here (a landing)
            }
            let railing = b.solid_world(hull, material, material, None, Role::Rail, &[deck], true);
            let (ra, rb) = (mid + across * (l[0] + 0.05) + up * RAIL, mid + across * (l[1] - 0.05) + up * RAIL);
            let (fa, fb) = ((ra - up * RAIL).into_array(), (rb - up * RAIL).into_array());
            let (ra, rb) = (ra.into_array(), rb.into_array());
            b.dress(move |d| {
                d.decor(Shape::Beam { a: ra, b: rb, width: 0.1, height: 0.12, mitre: [0.0; 2] }, material, railing);
                d.decor(Shape::Beam { a: ra, b: fa, width: 0.1, height: 0.1, mitre: [0.0; 2] }, material, railing);
                d.decor(Shape::Beam { a: rb, b: fb, width: 0.1, height: 0.1, mitre: [0.0; 2] }, material, railing);
            });
        }
    }
    // The mooring post past a corner.
    let sides = if left { [1.0f32, -1.0] } else { [-1.0, 1.0] };
    let r = MOORING * 0.5;
    for side in sides {
        let at = e3 + out * (r * std::f32::consts::SQRT_2 + 0.06) + across * (side * (half - r));
        let ground = b.p.land.ground.height_at(at.x, at.z);
        let bounds = Aabb {
            min: Vec3::new(at.x - r, ground - 0.3, at.z - r),
            max: Vec3::new(at.x + r, end[1] + MOORING_HEIGHT, at.z + r),
        };
        if clear(at, r * std::f32::consts::SQRT_2) && !b.p.hits_built(&bounds) {
            b.piece_world(bounds, material, Role::Post, &[], false);
            break;
        }
    }
}

/// A road's paving ([`crate::recipe::Paving`]), as its presentation: on the ground stretches,
/// each piece's top no higher than [`crate::PROUD`] over the lowest graded ground under its
/// corners, so nothing stands proud of what is walked on.
fn pave(b: &mut Builder, road: &crate::Road, kind: PavingKind, material: u16) {
    let half = road.width * 0.5;
    let land = &b.p.land.ground;
    let top_over = |corners: &[[f32; 2]]| corners.iter().map(|q| land.height_at(q[0], q[1])).fold(f32::MAX, f32::min) + crate::PROUD * 0.5;
    // (a, b, width, height): beams whose tops run a to b.
    let mut beams: Vec<([f32; 3], [f32; 3], f32, f32)> = Vec::new();
    let mut along = 0.0f32;
    for (s, w) in road.points.windows(2).enumerate() {
        let (a, c) = (w[0], w[1]);
        let (dx, dz) = (c[0] - a[0], c[2] - a[2]);
        let len = (dx * dx + dz * dz).sqrt();
        along += len;
        if road.ways[s] != Way::Ground || len < 1e-3 {
            continue;
        }
        let (ux, uz) = (dx / len, dz / len);
        let (nx, nz) = (-uz, ux);
        let at = |t: f32, e: f32| [lerp(a[0], c[0], t) + nx * e, lerp(a[2], c[2], t) + nz * e];
        match kind {
            PavingKind::Flagstones => {
                // A kerb along each edge.
                for side in [-1.0f32, 1.0] {
                    let (e0, e1) = (side * (half - 0.3), side * half);
                    let q = [at(0.0, e0), at(0.0, e1), at(1.0, e0), at(1.0, e1)];
                    let top = top_over(&q);
                    let e = (e0 + e1) * 0.5;
                    let (p0, p1) = (at(0.0, e), at(1.0, e));
                    beams.push(([p0[0], top, p0[1]], [p1[0], top, p1[1]], 0.3, 0.35));
                }
            }
            PavingKind::Stepping => {
                // A stone every so often along the middle.
                if (along / STONE).floor() != ((along - len) / STONE).floor() {
                    let q = [at(0.2, -0.45), at(0.2, 0.45), at(0.8, -0.45), at(0.8, 0.45)];
                    let top = top_over(&q);
                    let (p0, p1) = (at(0.2, 0.0), at(0.8, 0.0));
                    beams.push(([p0[0], top, p0[1]], [p1[0], top, p1[1]], 0.9, 0.25));
                }
            }
            PavingKind::Boardwalk => {
                // A plank across the way every stretch.
                let q = [at(0.1, -half), at(0.1, half), at(0.9, -half), at(0.9, half)];
                let top = top_over(&q);
                let (p0, p1) = (at(0.5, -half + 0.1), at(0.5, half - 0.1));
                beams.push(([p0[0], top, p0[1]], [p1[0], top, p1[1]], 0.8 * len, 0.12));
            }
            PavingKind::Earth => {}
        }
    }
    if beams.is_empty() {
        return;
    }
    b.dress(move |d| {
        for &(a, c, width, height) in &beams {
            d.decor(Shape::Beam { a, b: c, width, height, mitre: [0.0; 2] }, material, u16::MAX);
        }
    });
}

/// A slice of something laid along a road stretch from `a` to `c` (its centre line): across it
/// from `l[0]` to `l[1]` (metres to the left of the line), from `v[0]` to `v[1]` over the line
/// (measured upright, the slice sloping with the stretch), its ends upright planes through `a`
/// and `c` facing `back` and `ahead` (horizontal units, out of the slice: mitres). Its box is
/// its eight corners'; each face not along an axis is a cut.
fn slice(a: Vec3, c: Vec3, back: Vec3, ahead: Vec3, l: [f32; 2], v: [f32; 2]) -> Option<Hull> {
    let d = c - a;
    let flat = Vec3::new(d.x, 0.0, d.z);
    if flat.length_squared() < 1e-8 {
        return None;
    }
    let n = Vec3::new(-flat.z, 0.0, flat.x).normalize_or_zero();
    let up = Vec3::new(0.0, 1.0, 0.0);
    let mut top = d.cross(n);
    if top.y < 0.0 {
        top = -top;
    }
    let (mut lo, mut hi) = (Vec3::new(f32::MAX, f32::MAX, f32::MAX), Vec3::new(f32::MIN, f32::MIN, f32::MIN));
    for (end, m) in [(0.0f32, back), (1.0, ahead)] {
        for side in l {
            let t = end - side * m.dot(n) / m.dot(d);
            for h in v {
                let p = a + d * t + n * side + up * h;
                lo = lo.min(p);
                hi = hi.max(p);
            }
        }
    }
    let planes = [
        Plane::through(a + up * v[1], top),
        Plane::through(a + up * v[0], -top),
        Plane::through(a + n * l[1], n),
        Plane::through(a + n * l[0], -n),
        Plane::through(a, back),
        Plane::through(c, ahead),
    ];
    let axis = |p: &Plane| p.normal.x.abs() >= 1.0 - 1e-6 || p.normal.y.abs() >= 1.0 - 1e-6 || p.normal.z.abs() >= 1.0 - 1e-6;
    let cuts: Vec<Plane> = planes.iter().filter(|p| !axis(p)).copied().collect();
    Hull::cut(Aabb { min: lo, max: hi }, &cuts)
}

#[cfg(test)]
mod tests;
