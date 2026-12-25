//! Composition: the town planned for the eye as well as for the feet
//! ([`crate::recipe::Composition`]), with the planner's own math (basic float operations and
//! `sqrt`, no trigonometry):
//!
//! - **Protected views** ([`views`]): from round the plaza's edge and from points along every
//!   exit road, the sightline to the core landmark's crown; wherever it passes low over the
//!   ground, a corridor under it is kept free of lots (roads, walls and furnishings may still
//!   cross it), so the landmark keeps reappearing along the approach and is always seen from the
//!   plaza.
//! - **Bends at a cadence** ([`bend`]): a road of the listed kinds straighter than `run` metres
//!   is swayed aside at even joints, so no street runs straight for longer; inside the town's edge a
//!   road that runs square ([`crate::recipe::Square`]) jogs aside at right angles and back instead
//!   (kagi-no-te), and what is still too straight is broken last.
//! - **Salient ground** ([`Salience`]): how much of the town's viewpoints see a point over the
//!   land: what sites the landmarks that should call (hilltops, lookouts with a `seen` weight).
//! - **Wealth by centrality** ([`crate::planner::Planner::wealth_at`]): each lot records its
//!   tier ([`crate::Lot::wealth`]) for a style or its materials to read.

use integra_kernel::math::Vec3;
use integra_terrain::num::{lerp, max};
use integra_terrain::tops::Tops;

use crate::planner::{Claim, Planner};
use crate::recipe::Place;

/// The core landmark's crown, `[x, y, z]`, from its site (before it is built): over the ground at
/// its site by its archetype's full height (its storeys and its roof), less `drop` of it.
fn crown(p: &Planner, drop: f32) -> Option<[f32; 3]> {
    let &(l, at, _) = p.landmark_sites.iter().find(|s| p.recipe.landmarks[s.0].at == Place::Core)?;
    let a = &p.recipe.archetypes[p.recipe.archetype(&p.recipe.landmarks[l].archetype).expect("validated")];
    let height = a.floors[1] as f32 * a.floor_height + a.pitch * a.width[1].min(a.depth[1]) * 0.5;
    let ground = p.land.ground.height_at(at[0], at[1]);
    Some([at[0], ground + height * (1.0 - drop), at[1]])
}

/// The town's viewpoints, `[x, y, z]` at eye height: round the plaza's edge (`plaza` of them) and
/// every `every` metres along each exit road from where it leaves the map, within `reach` of
/// `target`.
fn viewpoints(p: &Planner, plaza: u32, every: Option<f32>, reach: f32, eye: f32, target: [f32; 3]) -> Vec<[f32; 3]> {
    let mut out = Vec::new();
    let [cx, cy, cz] = p.core;
    let r = p.recipe.core.plaza;
    for k in 0..plaza {
        let [dx, dz] = round(k as f32, plaza);
        out.push([cx + dx * r, cy + eye, cz + dz * r]);
    }
    let Some(every) = every else { return out };
    for road in &p.roads {
        let Some(end) = road.points.last() else { continue };
        if !p.exits.iter().any(|x| (x[0] - end[0]).abs() < 1.5 && (x[2] - end[2]).abs() < 1.5) {
            continue;
        }
        let mut next = 0.0f32;
        let mut along = 0.0f32;
        for w in road.points.windows(2).rev() {
            along += crate::horizontal_distance(w[0], w[1]);
            if along < next {
                continue;
            }
            next = along + every;
            let q = w[0];
            let (dx, dz) = (q[0] - target[0], q[2] - target[2]);
            if dx * dx + dz * dz <= reach * reach {
                out.push([q[0], q[1] + eye, q[2]]);
            }
        }
    }
    out
}

/// Whether the land (whose tops `tops` are) lets `from` see `to` (sampled every two metres; the last
/// metres before `to` are its own).
fn sees(p: &Planner, tops: &Tops, from: [f32; 3], to: [f32; 3]) -> bool {
    let (dx, dz) = (to[0] - from[0], to[2] - from[2]);
    let len = (dx * dx + dz * dz).sqrt();
    let steps = (len / 2.0).floor() as usize;
    let share = |k: usize| k as f32 * 2.0 / len;
    let at = |t: f32| Vec3::new(from[0] + dx * t, lerp(from[1], to[1], t), from[2] + dz * t);
    (1..steps).step_by(SIGHT_RUN).all(|k| {
        // A run whose ends are over the tops of the blocks it crosses is over the land.
        let end = (k + SIGHT_RUN).min(steps);
        tops.clears(at(share(k)), at(share(end - 1)))
            || (k..end).map(share).all(|t| {
                let on = at(t);
                len * (1.0 - t) < 3.0 || p.land.ground.height_at(on.x, on.z) < on.y
            })
    })
}

/// How many samples of a line of sight are asked of the tops at once.
const SIGHT_RUN: usize = 8;

/// Keep the views of the core landmark open ([`crate::recipe::Views`]): every corridor under a
/// sightline that passes lower over the ground than `clear` is claimed as a view, where the
/// land is free or only kept (round the plaza).
pub fn views(p: &mut Planner) {
    let Some(spec) = p.recipe.composition.views.clone() else { return };
    let Some(target) = crown(p, spec.drop) else { return };
    let half = spec.width * 0.5;
    for from in viewpoints(p, spec.plaza, spec.every, spec.reach, spec.eye, target) {
        let (dx, dz) = (target[0] - from[0], target[2] - from[2]);
        let len = (dx * dx + dz * dz).sqrt();
        if len < 1.0 {
            continue;
        }
        // From a little behind the viewpoint (what stands at a walker's shoulder blocks as
        // much as what stands ahead).
        let behind = half.floor() as usize;
        let steps = len.floor() as usize + behind;
        let mut rects = Vec::new();
        for k in 0..steps {
            let t = (k as f32 - behind as f32) / len;
            let (x, z) = (from[0] + dx * t, from[2] + dz * t);
            if lerp(from[1], target[1], t) - p.land.ground.height_at(x, z) < spec.clear {
                rects.push([x - half, z - half, x + half, z + half]);
            }
        }
        for r in rects {
            let samples: Vec<(usize, usize)> = p.samples_in(r).collect();
            for (i, j) in samples {
                let c = p.claim.get(i, j);
                if c == Claim::Free as u8 || c == Claim::Keep as u8 {
                    p.claim.set(i, j, Claim::View as u8);
                }
            }
        }
    }
}

/// The point `t` of the way round the edge of the square `[-1, 1]²` (0..1, wrapping), `[x, z]`:
/// from the middle of its +X side towards +Z, evenly along its edge.
pub fn square(t: f32) -> [f32; 2] {
    let s = (t * 4.0 + 0.5).rem_euclid(4.0);
    let side = s.floor();
    let u = (s - side) * 2.0 - 1.0;
    match side as u32 {
        0 => [1.0, u],
        1 => [-u, 1.0],
        2 => [-1.0, -u],
        _ => [u, -1.0],
    }
}

/// The way out from a point to point `k` of `n` evenly round a circle about it (`k` may be
/// fractional), a unit (x, z): without trigonometry, a point on a square's edge pushed out onto
/// the circle, so that planning stays the same everywhere.
pub fn round(k: f32, n: u32) -> [f32; 2] {
    let t = (k / n as f32 * 4.0).rem_euclid(4.0);
    let side = t.floor();
    let u = (t - side) * 2.0 - 1.0;
    let (dx, dz) = match side as u32 {
        0 => (1.0, u),
        1 => (-u, 1.0),
        2 => (-1.0, -u),
        _ => (u, -1.0),
    };
    let l = (dx * dx + dz * dz).sqrt();
    [dx / l, dz / l]
}

/// How many points round the plaza's edge [`hides_crown`] looks from.
const EDGE_EYES: u32 = 96;

/// Whether something `up` metres high on the land, `radius` round, at `at` (x, z) would hide the
/// core landmark's crown from an eye anywhere round the plaza's edge (as the views see it:
/// [`crate::recipe::Views`]'s `eye` and `drop`): what a style places on the plaza, where the views
/// claim nothing, keeps out of its sightlines by this.
pub fn hides_crown(p: &Planner, at: [f32; 2], radius: f32, up: f32) -> bool {
    let Some(spec) = p.recipe.composition.views.as_ref() else { return false };
    let Some(target) = crown(p, spec.drop) else { return false };
    let top = p.land.ground.height_at(at[0], at[1]) + up;
    let [cx, cy, cz] = p.core;
    let r = p.recipe.core.plaza;
    (0..EDGE_EYES).any(|k| {
        let [ux, uz] = round(k as f32, EDGE_EYES);
        let from = [cx + ux * r, cy + spec.eye, cz + uz * r];
        let (dx, dz) = (target[0] - from[0], target[2] - from[2]);
        let len2 = dx * dx + dz * dz;
        if len2 < 1.0 {
            return false;
        }
        let t = (((at[0] - from[0]) * dx + (at[1] - from[2]) * dz) / len2).clamp(0.0, 1.0);
        let (x, z) = (from[0] + dx * t, from[2] + dz * t);
        let near = radius + 0.75;
        (at[0] - x) * (at[0] - x) + (at[1] - z) * (at[1] - z) < near * near && lerp(from[1], target[1], t) < top + 0.3
    })
}

/// What judges how salient ground is: the town's viewpoints and the tops of its land.
pub struct Salience {
    points: Vec<[f32; 3]>,
    tops: Tops,
}

impl Salience {
    /// Of the land as it is now.
    pub fn of(p: &Planner) -> Salience {
        Salience { points: salience_points(p), tops: Tops::of(&p.land) }
    }

    /// The share of the town's viewpoints (round the plaza, along the exits) that see `at` over the
    /// land.
    pub fn seen_from(&self, p: &Planner, at: [f32; 3]) -> f32 {
        if self.points.is_empty() {
            return 0.0;
        }
        self.points.iter().filter(|&&v| sees(p, &self.tops, v, at)).count() as f32 / self.points.len() as f32
    }
}

/// The viewpoints salience is judged from: round the plaza and along the exits (every 24 m).
fn salience_points(p: &Planner) -> Vec<[f32; 3]> {
    let core = p.core;
    viewpoints(p, 8, Some(24.0), 1e6, 1.7, core)
}

/// A road's centre line (before smoothing) with bends at the composition's cadence: every
/// straight stretch longer than `run` of a road of a listed kind is cut into equal parts no
/// longer than it, the joints swayed aside by `offset`, alternately, where the land there is
/// dry and open to roads; a joint where the road crosses water, over the water too (its bridge
/// bends as the street does, rather than running straight from bank to bank).
pub fn bend(p: &Planner, kind: usize, points: &[[f32; 2]]) -> Vec<[f32; 2]> {
    let name = &p.recipe.roads[kind].name;
    let sway = p.recipe.composition.bends.as_ref().filter(|b| b.roads.iter().any(|r| r == name));
    // Inside the edge a road that runs square jogs at right angles instead (kagi-no-te).
    let square = p.squared(&p.recipe.roads[kind]).and(p.recipe.structure.as_ref().and_then(|s| s.square.as_ref()));
    if (sway.is_none() && square.is_none()) || points.len() < 2 {
        return points.to_vec();
    }
    let inside = |q: [f32; 2]| square.is_some() && p.side_at(q[0], q[1]) == crate::recipe::Side::Inside;
    // Nearly straight chains of the line (no vertex further than `tolerance` from the chord
    // between its ends), each bent as one stretch.
    let strays = |a: usize, c: usize, tolerance: f32| {
        let (pa, pc) = (points[a], points[c]);
        let (dx, dz) = (pc[0] - pa[0], pc[1] - pa[1]);
        let len = max((dx * dx + dz * dz).sqrt(), 1e-6);
        points[a + 1..c].iter().any(|q| ((q[0] - pa[0]) * dz - (q[1] - pa[1]) * dx).abs() / len > tolerance)
    };
    let mut out = vec![points[0]];
    let mut flip = 1.0f32;
    let mut a = 0;
    while a + 1 < points.len() {
        let squared = inside(points[a]) && inside(points[a + 1]);
        let tolerance = match (squared, sway) {
            (true, _) => p.nodes.cell,
            (false, Some(s)) => s.offset,
            (false, None) => {
                out.push(points[a + 1]);
                a += 1;
                continue;
            }
        };
        let mut c = a + 1;
        while c + 1 < points.len() && !strays(a, c + 1, tolerance) && (!squared || inside(points[c + 1])) {
            c += 1;
        }
        let chain = &points[a..=c];
        // How far the line laid so far already runs straight on into this chain (a squared run
        // up to the edge, going on outside through its gate).
        let carry = straight_into(&out, chain);
        if squared {
            // A run along an axis jogs; one off them (where the ground had it slant) sways, if
            // the road's kind does.
            // And how far it goes on straight past this chain's end (out through a gate).
            let tail =
                if c + 1 < points.len() && !inside(points[c + 1]) { straight_ahead(chain, &points[c..]) } else { 0.0 };
            match (jogs(p, square.expect("squared"), chain, tail, &mut flip), sway) {
                (Some(jogged), _) => out.extend(jogged),
                (None, Some(spec)) => out.extend(sway_chain(p, spec, chain, carry, &mut flip)),
                (None, None) => out.extend_from_slice(&chain[1..]),
            }
        } else {
            out.extend(sway_chain(p, sway.expect("swayed"), chain, carry, &mut flip));
        }
        a = c;
    }
    out
}

/// How far `ahead` (from `chain`'s end on) runs straight on along `chain`'s line (within a metre
/// of it), metres.
fn straight_ahead(chain: &[[f32; 2]], ahead: &[[f32; 2]]) -> f32 {
    let (start, end) = (chain[0], chain[chain.len() - 1]);
    let (dx, dz) = (end[0] - start[0], end[1] - start[1]);
    let len = (dx * dx + dz * dz).sqrt();
    if len < 1e-3 {
        return 0.0;
    }
    let (ux, uz) = (dx / len, dz / len);
    let mut on = 0.0f32;
    for &q in ahead.iter().skip(1) {
        let (qx, qz) = (q[0] - end[0], q[1] - end[1]);
        let forward = qx * ux + qz * uz;
        if forward <= on || (qx * uz - qz * ux).abs() > 1.0 {
            break;
        }
        on = forward;
    }
    on
}

/// How far the end of `laid` runs straight (within a metre of one line) on into `chain`, which
/// starts where it ends, metres: 0 where the chain turns off it.
fn straight_into(laid: &[[f32; 2]], chain: &[[f32; 2]]) -> f32 {
    let (Some(&end), Some(&next)) = (laid.last(), chain.last()) else { return 0.0 };
    let (dx, dz) = (next[0] - end[0], next[1] - end[1]);
    let len = (dx * dx + dz * dz).sqrt();
    if len < 1e-3 {
        return 0.0;
    }
    let (ux, uz) = (dx / len, dz / len);
    let mut back = 0.0f32;
    for &q in laid.iter().rev().skip(1) {
        let (qx, qz) = (q[0] - end[0], q[1] - end[1]);
        let behind = -(qx * ux + qz * uz);
        if behind <= back || (qx * uz - qz * ux).abs() > 1.0 {
            break;
        }
        back = behind;
    }
    back
}

/// A nearly straight chain of a road (`chain`, its first point already laid, `carry` metres of
/// straight road laid before it on its line) swayed at the composition's cadence: longer than
/// `run` with what it carries on, cut into equal parts no longer than it, the joints swayed aside
/// by `offset` alternately where the land there is dry and open to roads (over the water too
/// where the road crosses it there). The chain's points after its first.
fn sway_chain(
    p: &Planner,
    spec: &crate::recipe::Bends,
    chain: &[[f32; 2]],
    carry: f32,
    flip: &mut f32,
) -> Vec<[f32; 2]> {
    let (pa, pc) = (chain[0], chain[chain.len() - 1]);
    let (dx, dz) = (pc[0] - pa[0], pc[1] - pa[1]);
    let len = (dx * dx + dz * dz).sqrt();
    let total = len + carry;
    let parts = max((total / spec.run).ceil(), 1.0) as usize;
    if parts == 1 {
        return chain[1..].to_vec();
    }
    // Where the joints fall along the chain (shares of it): evenly over the whole straight, those
    // before the chain's start (or at it) left out.
    let joints: Vec<f32> = (1..parts)
        .map(|k| (total * k as f32 / parts as f32 - carry) / len)
        .filter(|&t| t * len >= p.nodes.cell * 2.0)
        .collect();
    let mut out = Vec::new();
    let (nx, nz) = (-dz / len, dx / len);
    // Each joint where it may sway (dry and open to roads, over the water where the road crosses
    // it there), each set aside from the joint before it by a whole `offset` (either way, or
    // back to the line where only one side is open): at its place, else slid a node or two along
    // the stretch.
    let slide = (p.nodes.cell / len).min(0.08 / parts as f32);
    let mut last = 0.0f32;
    for &joint in &joints {
        let mut chosen = None;
        let o = spec.offset;
        'joint: for strict in [true, false] {
            for shift in [0.0f32, 1.0, -1.0, 2.0, -2.0, 3.0, -3.0, 4.0, -4.0, 6.0, -6.0] {
                let t = joint + shift * slide;
                let base = [pa[0] + dx * t, pa[1] + dz * t];
                let bridged = p.wet(p.node_at(base[0], base[1]));
                for aside in [*flip * o, -*flip * o, *flip * o * 0.5, -*flip * o * 0.5, 0.0] {
                    if strict && (aside - last).abs() < o * 0.9 {
                        continue;
                    }
                    let q = [base[0] + nx * aside, base[1] + nz * aside];
                    let n = p.node_at(q[0], q[1]);
                    if p.inside(n, 1.5) && (bridged || !p.wet(n)) && p.open_for_roads(n) {
                        chosen = Some((q, aside));
                        break 'joint;
                    }
                }
            }
        }
        match chosen {
            Some((q, aside)) => {
                out.push(q);
                if aside != 0.0 {
                    *flip = -aside.signum();
                }
                last = aside;
            }
            None => {
                out.push([pa[0] + dx * joint, pa[1] + dz * joint]);
                last = 0.0;
            }
        }
    }
    out.push(pc);
    out
}

/// A nearly straight chain of a squared road inside the edge (`chain`, its first point already
/// laid) made of runs along an axis: one slanting off it (where the ground had its search drift
/// across) steps across in equal right-angle jogs, one run per part; and a run longer than `run`
/// is cut into an odd number of parts, every other one set `jog` further aside at right angles
/// (alternately either way, where the ground it moves onto is dry and open to roads, slid along
/// to where it is, else straight on), so the street leaves and rejoins its line by right-angle
/// turns (kagi-no-te) and its buildings front it squarely. The chain's points after its first;
/// none for a chain too far off the axes to step (it is swayed instead), or whose steps would
/// stand on ground no road may take.
fn jogs(
    p: &Planner,
    square: &crate::recipe::Square,
    chain: &[[f32; 2]],
    tail: f32,
    flip: &mut f32,
) -> Option<Vec<[f32; 2]>> {
    let (pa, pc) = (chain[0], chain[chain.len() - 1]);
    let (dx, dz) = (pc[0] - pa[0], pc[1] - pa[1]);
    let cell = p.nodes.cell;
    // Along its nearer axis `main` metres, across it `d`.
    let along_x = dx.abs() >= dz.abs();
    let (main, d) = if along_x { (dx.abs(), dz) } else { (dz.abs(), dx) };
    let u = if along_x { [dx.signum(), 0.0] } else { [0.0, dz.signum()] };
    let n = if along_x { [0.0, 1.0] } else { [1.0, 0.0] };
    let at = |t: f32, o: f32| [pa[0] + u[0] * main * t + n[0] * o, pa[1] + u[1] * main * t + n[1] * o];
    let chord = |t: f32| [pa[0] + dx * t, pa[1] + dz * t];
    let stairs = d.abs() > cell;
    // Long with what runs on straight past its end (`tail`: out through a gate, which keeps its
    // way straight): its last part, carrying on into that, is the shorter.
    let long = main + tail > square.run;
    if long && (tail + SHORTEST_PART > square.run || main < SHORTEST_PART * 3.0) {
        return if stairs { None } else { Some(chain[1..].to_vec()) };
    }
    if !stairs && !long {
        return Some(chain[1..].to_vec());
    }
    if d.abs() > main * STEEPEST_STAIR {
        return None;
    }
    // Parts a little shorter than the longest run (each has room to slide), an odd number where
    // they jog; two at least where it steps across.
    let mut parts = if long { max(((main + tail) / (square.run * 0.75)).ceil(), 3.0) as usize } else { 1 };
    if long && parts % 2 == 0 {
        parts += 1;
    }
    if stairs {
        parts = parts.max(2);
    }
    let stair = |k: usize| if parts == 1 { 0.0 } else { d * k as f32 / (parts - 1) as f32 };
    // Open where a run or a jog moves to, dry unless the chain itself crosses water there (a
    // bridge jogs as its street does); its own ends are where its search took it (the plaza's
    // mouth, the edge's band at a gate).
    let near = |q: [f32; 2], e: [f32; 2]| (q[0] - e[0]).abs().max((q[1] - e[1]).abs()) <= cell * 1.5;
    let on = |t: f32, o: f32| {
        let q = at(t, o);
        if near(q, pa) || near(q, pc) {
            return true;
        }
        let m = p.node_at(q[0], q[1]);
        let base = chord(t);
        p.inside(m, 4.0)
            && p.inside[m as usize]
            && (!p.wet(m) || p.wet(p.node_at(base[0], base[1])))
            && (p.open_for_roads(m) || p.on_road[m as usize] != 0)
    };
    let run_open = |t0: f32, t1: f32, o: f32| {
        let steps = max((main * (t1 - t0) / cell).ceil(), 1.0) as usize;
        (0..=steps).all(|k| on(lerp(t0, t1, k as f32 / steps as f32), o))
    };
    let jog_open = |t: f32, o0: f32, o1: f32| {
        let steps = max(((o1 - o0).abs() / cell).ceil(), 1.0) as usize;
        (0..=steps).all(|k| on(t, lerp(o0, o1, k as f32 / steps as f32)))
    };
    // The last part, carrying on into the tail, no longer with it than a run; the rest evenly.
    let last = (main + tail) / parts as f32;
    let last = if tail > 0.0 { last.max(tail + SHORTEST_PART).min(square.run) - tail } else { last };
    let mut cuts: Vec<f32> = (0..parts).map(|k| (main - last) * k as f32 / (parts - 1).max(1) as f32).collect();
    cuts.push(main);
    if parts == 1 {
        cuts = vec![0.0, main];
    }
    let mut offsets: Vec<f32> = (0..parts).map(stair).collect();
    if stairs
        && !((0..parts).all(|k| run_open(cuts[k] / main, cuts[k + 1] / main, offsets[k]))
            && (1..parts).all(|k| jog_open(cuts[k] / main, offsets[k - 1], offsets[k])))
    {
        return None;
    }
    if long {
        // Each odd part set aside, slid along a node at a time (its ends either way, every part
        // still between `SHORTEST_PART` and `run` long) until it and the parts either side
        // stand on open ground, the nearest such first: off a stream it would bridge, a yard, a
        // building's ground.
        let fits = |piece: f32| (SHORTEST_PART..=square.run).contains(&piece);
        let fits_last = |piece: f32| piece >= SHORTEST_PART && piece + tail <= square.run;
        let most = (square.run * 0.5 / cell).floor() as i32;
        for k in (1..parts).step_by(2) {
            let (before, after) = (cuts[k - 1], cuts[k + 2]);
            let (o0, o1) = (offsets[k - 1], offsets[k + 1]);
            let mut found = None;
            'slide: for reach in 0..=most * 2 {
                for da in -reach.min(most)..=reach.min(most) {
                    let rest = reach - da.abs();
                    if rest > most {
                        continue;
                    }
                    for db in if rest == 0 { vec![0] } else { vec![rest, -rest] } {
                        let (a, b) = (cuts[k] + da as f32 * cell, cuts[k + 1] + db as f32 * cell);
                        let ends = k + 2 == parts;
                        if !(fits(a - before)
                            && fits(b - a)
                            && if ends { fits_last(after - b) } else { fits(after - b) })
                        {
                            continue;
                        }
                        // Its whole jog either way, else a little less where only that fits.
                        for (sign, size) in [(*flip, 1.0f32), (-*flip, 1.0), (*flip, 0.6), (-*flip, 0.6)] {
                            let o = offsets[k] + square.jog * size * sign;
                            let (ta, tb) = (a / main, b / main);
                            if run_open(ta, tb, o) && jog_open(ta, o0, o) && jog_open(tb, o, o1) {
                                found = Some((a, b, sign, o));
                                break 'slide;
                            }
                        }
                    }
                }
            }
            if let Some((a, b, sign, o)) = found {
                (cuts[k], cuts[k + 1], offsets[k]) = (a, b, o);
                *flip = -sign;
            }
        }
    }
    // Each jog crosses over a little way along (a crank, eased as the street is), so its frontage
    // either side meets it as a bend, not a blind corner.
    let mut out = Vec::new();
    for k in 1..parts {
        let t = cuts[k] / main;
        let (before, after) = (offsets[k - 1], offsets[k]);
        if after != before {
            let ease = (after - before).abs() * JOG_EASE * 0.5 / main;
            out.push(at(t - ease, before));
            out.push(at(t + ease, after));
        } else {
            out.push(at(t, before));
        }
    }
    out.push(pc);
    Some(out)
}

/// How far along a jog crosses over, as a share of how far it moves aside.
const JOG_EASE: f32 = 1.2;

/// The most a squared road's straight chain may slant off its axis and still be stepped across
/// at right angles (across over along): past it, it is swayed as it runs.
const STEEPEST_STAIR: f32 = 0.3;

/// The shortest part of a squared road's run a jog leaves, metres.
const SHORTEST_PART: f32 = 8.0;

/// The longest straight run [`break_straights`] leaves, metres: under what the eye reads as one
/// sightline, with room for the smoothing a road is laid with.
const LONGEST: f32 = 54.0;

/// The longest straight stretch of `line` (no point further than a metre from the chord between
/// its ends): its first and last points, and its length.
fn longest_straight(line: &[[f32; 2]]) -> Option<(usize, usize, f32)> {
    let mut s = 0;
    let mut best: Option<(usize, usize, f32)> = None;
    for j in 1..line.len() {
        let (a, b) = (line[s], line[j]);
        let (cx, cz) = (b[0] - a[0], b[1] - a[1]);
        let cl = (cx * cx + cz * cz).sqrt();
        if cl > 0.0 && line[s + 1..j].iter().any(|q| ((q[0] - a[0]) * cz - (q[1] - a[1]) * cx).abs() / cl > 1.0) {
            s = j - 1;
        }
        let d = integra_math::plane::distance(line[s], line[j]);
        if best.is_none_or(|(.., l)| d > l) {
            best = Some((s, j, d));
        }
    }
    best
}

/// `line` (a road's centre line, bent: [`bend`]) with every straight stretch still longer than
/// [`LONGEST`] broken where the ground lets it, nearest its middle first: inside the edge, for a
/// road that runs square, a third of it jogged aside at right angles and back; elsewhere, for a
/// road of a kind that bends, a joint swayed aside. What bending leaves straight where its
/// cadence fell on ground no road may take (a stream, a yard, the edge's band).
pub(crate) fn break_straights(p: &Planner, kind: usize, mut line: Vec<[f32; 2]>) -> Vec<[f32; 2]> {
    let name = &p.recipe.roads[kind].name;
    let sway = p.recipe.composition.bends.as_ref().filter(|b| b.roads.iter().any(|r| r == name));
    let square = p.squared(&p.recipe.roads[kind]).and(p.recipe.structure.as_ref().and_then(|s| s.square.as_ref()));
    if sway.is_none() && square.is_none() {
        return line;
    }
    let inside = |q: [f32; 2]| p.side_at(q[0], q[1]) == crate::recipe::Side::Inside;
    let open = |q: [f32; 2], base: [f32; 2], squared: bool| {
        let n = p.node_at(q[0], q[1]);
        p.inside(n, 1.5)
            && (!p.wet(n) || p.wet(p.node_at(base[0], base[1])))
            && (p.open_for_roads(n) || p.on_road[n as usize] != 0)
            && (!squared || p.inside[n as usize])
    };
    for _ in 0..12 {
        let Some((s, j, len)) = longest_straight(&line) else { break };
        if len <= LONGEST {
            break;
        }
        let (a, b) = (line[s], line[j]);
        let (ux, uz) = ((b[0] - a[0]) / len, (b[1] - a[1]) / len);
        let (nx, nz) = (-uz, ux);
        let at = |t: f32, o: f32| [a[0] + ux * len * t + nx * o, a[1] + uz * len * t + nz * o];
        let mut fixed: Option<Vec<[f32; 2]>> = None;
        'attempt: for mid in [0.5f32, 0.42, 0.58, 0.35, 0.65] {
            let squared = square.is_some() && inside(at(mid, 0.0));
            for (sign, size) in [(1.0f32, 1.0f32), (-1.0, 1.0), (1.0, 0.6), (-1.0, 0.6)] {
                match (squared, square, sway) {
                    (true, Some(q), _) => {
                        let o = q.jog * size * sign;
                        let (t0, t1) = (mid - 0.17, mid + 0.17);
                        let steps = (len * 0.34 / p.nodes.cell).ceil() as usize;
                        let across = (o.abs() / p.nodes.cell).ceil() as usize;
                        let ok = (0..=steps).all(|k| {
                            let t = t0 + (t1 - t0) * k as f32 / steps as f32;
                            open(at(t, o), at(t, 0.0), true)
                        }) && (0..=across).all(|k| {
                            let s = o * k as f32 / across as f32;
                            open(at(t0, s), at(t0, 0.0), true) && open(at(t1, s), at(t1, 0.0), true)
                        });
                        if ok {
                            let ease = o.abs() * JOG_EASE * 0.5 / len;
                            fixed =
                                Some(vec![at(t0 - ease, 0.0), at(t0 + ease, o), at(t1 - ease, o), at(t1 + ease, 0.0)]);
                            break 'attempt;
                        }
                    }
                    (_, _, Some(spec)) => {
                        let q = at(mid, spec.offset * size * sign);
                        if open(q, at(mid, 0.0), false) {
                            fixed = Some(vec![q]);
                            break 'attempt;
                        }
                    }
                    _ => {}
                }
            }
        }
        let Some(fixed) = fixed else { break };
        let mut next = line[..=s].to_vec();
        next.extend(fixed);
        next.extend_from_slice(&line[j..]);
        line = next;
    }
    line
}
