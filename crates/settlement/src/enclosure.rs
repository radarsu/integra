//! Enclosure: what closes a town's frontage where no building does. A district with an
//! [`Enclosure`] closes the open frontage between its buildings with a wall, a fence or a hedge
//! along the road's edge ([`runs`]), broken by gates at a cadence, at junctions and before every
//! door; a courtyard
//! block closes its court's front with one, a gate before its main door ([`crate::lots`]). Each
//! is rules pieces where it blocks (a fence is a lattice, seen through and walked into, drawn by
//! its decor), its detail (a wall's coping, a fence's posts and rails) left to its presentation
//! as hooks; a hedge is its material.
//!
//! A run is a building of its own ([`What::Enclosure`]); a court's walls and a row's party walls
//! are its building's pieces ([`Role::Enclosure`]).

use integra_kernel::math::{Aabb, Vec3};
use integra_terrain::num::{lerp, max, min};

use crate::draw::APART;
use crate::forms::{self, Builder, Frame, Rounding};
use crate::planner::{Claim, Planner};
use crate::recipe::{Barrier, Enclosure};
use crate::{Hook, Hull, Piece, Plane, Role, Shape, Way, What};

/// Longest piece of a run, metres: a run steps with the ground piece by piece.
const CHUNK: f32 = 2.0;
/// How far below the ground a barrier's piece reaches, metres.
const FOOTING: f32 = 0.3;
/// Room kept between a run and the road's way (its claimed shoulder), metres.
const VERGE: f32 = 0.8;
/// The most points of frontage (a metre apart) that are not open a run is run on across
/// ([`runs`]).
const ACROSS: usize = 3;

/// An upright slab along `a`–`c` (world `x, z`), `thickness` across, from `y0` to `y1`, each end
/// cut square to its direction of `ends` (level, unit, along the line: the line's own direction
/// for a square end, a bend's bisector for a mitred joint, so two slabs meeting there share their
/// end's plane and neither overlaps nor gapes from the other).
pub fn strip(a: [f32; 2], c: [f32; 2], thickness: f32, y0: f32, y1: f32, ends: [[f32; 2]; 2]) -> Option<Hull> {
    let (dx, dz) = (c[0] - a[0], c[1] - a[1]);
    let len = (dx * dx + dz * dz).sqrt();
    if len < 0.05 || y1 - y0 < 0.05 {
        return None;
    }
    let u = [dx / len, dz / len];
    let half = thickness * 0.5;
    let n = [-u[1], u[0]];
    // An end's corners: on either side line, where its cut crosses it.
    let corner = |at: [f32; 2], end: [f32; 2], side: f32| {
        let along = mitre(u, end);
        [at[0] + side * half * (n[0] + along * u[0]), at[1] + side * half * (n[1] + along * u[1])]
    };
    let corners =
        [corner(a, ends[0], 1.0), corner(a, ends[0], -1.0), corner(c, ends[1], 1.0), corner(c, ends[1], -1.0)];
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    for q in corners {
        lo = [min(lo[0], q[0]), min(lo[1], q[1])];
        hi = [max(hi[0], q[0]), max(hi[1], q[1])];
    }
    let bounds = Aabb { min: Vec3::new(lo[0], y0, lo[1]), max: Vec3::new(hi[0], y1, hi[1]) };
    let (n, level) = (Vec3::new(n[0], 0.0, n[1]), |e: [f32; 2]| Vec3::new(e[0], 0.0, e[1]));
    let (a3, c3) = (Vec3::new(a[0], 0.0, a[1]), Vec3::new(c[0], 0.0, c[1]));
    let planes = [
        Plane::through(a3 + n * half, n),
        Plane::through(a3 - n * half, -n),
        Plane::through(a3, -level(ends[0])),
        Plane::through(c3, level(ends[1])),
    ];
    let axis = |p: &Plane| p.normal.x.abs() >= 1.0 - 1e-6 || p.normal.z.abs() >= 1.0 - 1e-6;
    let cuts: Vec<Plane> = planes.iter().filter(|p| !axis(p)).copied().collect();
    Hull::cut(bounds, &cuts)
}

/// How far along a line running `u` (level, unit) the cut of an end square to `end` runs per
/// metre across it towards the line's side `(-u.z, u.x)`: 0 for a square end. A beam's end
/// [`Shape::Beam`] `mitre` and a slab's ([`strip`]) alike.
pub fn mitre(u: [f32; 2], end: [f32; 2]) -> f32 {
    -(end[1] * u[0] - end[0] * u[1]) / (end[0] * u[0] + end[1] * u[1])
}

/// The direction the ends of two lines meeting at a bend (running `u` then `v`, level, unit) are
/// cut square to so they meet in one plane: the bend's bisector; `None` where they turn too
/// sharply for a mitre (over a right angle), and the two keep square ends.
pub fn bisector(u: [f32; 2], v: [f32; 2]) -> Option<[f32; 2]> {
    let (x, z) = (u[0] + v[0], u[1] + v[1]);
    let len = (x * x + z * z).sqrt();
    (u[0] * v[0] + u[1] * v[1] >= 0.0 && len > 1e-6).then(|| [x / len, z / len])
}

/// A stretch of a barrier's line, as long as one piece: from `q0` to `q1` (world `x, z`) along a
/// line running `u` (level, unit), its slab from `low` (below the ground, its footing) to `top`.
#[derive(Clone, Copy, Debug)]
struct Chunk {
    q0: [f32; 2],
    q1: [f32; 2],
    u: [f32; 2],
    low: f32,
    top: f32,
}

impl Chunk {
    /// Its slab with its ends cut square to `ends` ([`strip`]).
    fn slab(&self, thickness: f32, ends: [[f32; 2]; 2]) -> Option<Hull> {
        strip(self.q0, self.q1, thickness, self.low, self.top, ends)
    }

    /// Its slab with square ends.
    fn square(&self, thickness: f32) -> Option<Hull> {
        self.slab(thickness, [self.u; 2])
    }
}

/// The least part of a chunk kept where only part of it may stand ([`fit`]), metres.
const LEAST_PIECE: f32 = 0.3;

/// How a stretch of a barrier ends ([`Fitted`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    /// Where its line ends, or joined to the next stretch.
    Line,
    /// Against something it meets: a building's corner, a gate's side, a road's edge.
    Abuts,
    /// Short of where its line goes on: what came next could not stand.
    Cut,
}

/// A chunk as it stands: its slab and how each of its ends ends.
#[derive(Clone, Copy, Debug)]
struct Fitted {
    chunk: Chunk,
    hull: Hull,
    ends: [End; 2],
}

/// `chunk` as it may stand where `fits` lets its square slab: whole, or where only part of it
/// is clear (it meets a building's corner, a gate's post, a road's edge), the longest part from
/// either end that is (each at least [`LEAST_PIECE`], the two never overlapping), so a run reaches
/// up to what it meets instead of stopping a whole chunk short of it.
fn fit(chunk: Chunk, thickness: f32, fits: &dyn Fn(&Hull) -> bool) -> Vec<Fitted> {
    if let Some(hull) = chunk.square(thickness).filter(|h| fits(h)) {
        return vec![Fitted { chunk, hull, ends: [End::Line; 2] }];
    }
    let (dx, dz) = (chunk.q1[0] - chunk.q0[0], chunk.q1[1] - chunk.q0[1]);
    let len = (dx * dx + dz * dz).sqrt();
    if len < LEAST_PIECE * 2.0 {
        return Vec::new();
    }
    // The part from one end (`from_start`) a share `t` of the chunk long.
    let part = |from_start: bool, t: f32| -> Chunk {
        let at = |s: f32| [lerp(chunk.q0[0], chunk.q1[0], s), lerp(chunk.q0[1], chunk.q1[1], s)];
        if from_start { Chunk { q1: at(t), ..chunk } } else { Chunk { q0: at(1.0 - t), ..chunk } }
    };
    // The longest such part that fits, found by halving.
    let longest = |from_start: bool| -> Option<(f32, Chunk, Hull)> {
        let (mut lo, mut hi) = (0.0f32, 1.0f32);
        let mut best = None;
        for _ in 0..7 {
            let t = (lo + hi) * 0.5;
            let c = part(from_start, t);
            match c.square(thickness).filter(|h| fits(h)) {
                Some(h) => {
                    lo = t;
                    best = Some((t, c, h));
                }
                None => hi = t,
            }
        }
        best.filter(|(t, _, _)| t * len >= LEAST_PIECE)
    };
    let (head, tail) = (longest(true), longest(false));
    let both = match (&head, &tail) {
        (Some((a, ..)), Some((b, ..))) => a + b < 1.0,
        _ => true,
    };
    let mut out = Vec::new();
    match (head, tail) {
        (Some((a, ch, h)), Some((b, ct, t))) if !both => {
            if a >= b {
                out.push(Fitted { chunk: ch, hull: h, ends: [End::Line, End::Abuts] });
            } else {
                out.push(Fitted { chunk: ct, hull: t, ends: [End::Abuts, End::Line] });
            }
        }
        (head, tail) => {
            if let Some((_, c, h)) = head {
                out.push(Fitted { chunk: c, hull: h, ends: [End::Line, End::Abuts] });
            }
            if let Some((_, c, h)) = tail {
                out.push(Fitted { chunk: c, hull: h, ends: [End::Abuts, End::Line] });
            }
        }
    }
    out
}

/// The chunks of one line (in order along it, consecutive ones meeting end to end) as they may
/// stand ([`fit`]), each end marked [`End::Cut`] where the line goes on past it but nothing of it
/// stands there.
fn fit_line(chunks: Vec<Chunk>, thickness: f32, fits: &dyn Fn(&Hull) -> bool) -> Vec<Fitted> {
    let Some(ends) = chunks.first().map(|c| c.q0).zip(chunks.last().map(|c| c.q1)) else { return Vec::new() };
    let mut out: Vec<Fitted> = Vec::new();
    for chunk in chunks {
        out.extend(fit(chunk, thickness, fits));
    }
    mark_cuts(&mut out, &[ends.0, ends.1], &[]);
    out
}

/// Mark the ends of `kept` (in order along a line) that are not joined to the next: at one of the
/// line's `ends` they stay [`End::Line`]; at one of its `gates` (a gate's side) they abut it
/// ([`End::Abuts`]: a stretch between a gate and a building's corner closes the gap between them);
/// anywhere else they end short of their line ([`End::Cut`]).
fn mark_cuts(kept: &mut [Fitted], ends: &[[f32; 2]], gates: &[[f32; 2]]) {
    let mark = |end: End, at: [f32; 2]| match end {
        End::Line if gates.contains(&at) => End::Abuts,
        End::Line if !ends.contains(&at) => End::Cut,
        end => end,
    };
    for k in 0..kept.len() {
        let joined_before = k > 0 && kept[k - 1].chunk.q1 == kept[k].chunk.q0;
        let joined_after = k + 1 < kept.len() && kept[k].chunk.q1 == kept[k + 1].chunk.q0;
        if !joined_before {
            kept[k].ends[0] = mark(kept[k].ends[0], kept[k].chunk.q0);
        }
        if !joined_after {
            kept[k].ends[1] = mark(kept[k].ends[1], kept[k].chunk.q1);
        }
    }
}

/// `kept` (in order along its line) without its fragments: of each run of stretches meeting end
/// to end, keep it if it is a whole line (it ends where its line does at both ends), if it fills
/// the gap between two things it meets (a building's corner, a gate's side), or if it is at
/// least `least` long; else (a stub left where most of its line could not stand: a slab before a
/// door, a box of hedge) give it up.
fn without_fragments(kept: Vec<Fitted>, least: f32) -> Vec<Fitted> {
    let mut out = Vec::with_capacity(kept.len());
    let mut k = 0;
    while k < kept.len() {
        let mut j = k;
        while j + 1 < kept.len() && kept[j].chunk.q1 == kept[j + 1].chunk.q0 {
            j += 1;
        }
        let run = &kept[k..=j];
        let length: f32 = run
            .iter()
            .map(|f| {
                let (dx, dz) = (f.chunk.q1[0] - f.chunk.q0[0], f.chunk.q1[1] - f.chunk.q0[1]);
                (dx * dx + dz * dz).sqrt()
            })
            .sum();
        let ends = [run[0].ends[0], run[run.len() - 1].ends[1]];
        let whole = ends == [End::Line; 2];
        let between = ends == [End::Abuts; 2];
        if whole || between || length >= least {
            out.extend_from_slice(run);
        }
        k = j + 1;
    }
    out
}

/// A barrier's line `a`–`c` (world `x, z`) in stretches no longer than [`CHUNK`], each stepped with
/// the ground under it.
fn chunks(p: &Planner, spec: &Enclosure, a: [f32; 2], c: [f32; 2]) -> Vec<Chunk> {
    let (dx, dz) = (c[0] - a[0], c[1] - a[1]);
    let len = (dx * dx + dz * dz).sqrt();
    if len < 1e-6 {
        return Vec::new();
    }
    let u = [dx / len, dz / len];
    let count = forms::divide(len, CHUNK, Rounding::Up).max(1);
    // Exactly `a` and `c` at the ends: a stretch meets the next line's first at the very point.
    let at = |k: usize| match k {
        0 => a,
        k if k == count => c,
        k => {
            let t = k as f32 / count as f32;
            [lerp(a[0], c[0], t), lerp(a[1], c[1], t)]
        }
    };
    (0..count)
        .map(|k| {
            let (q0, q1) = (at(k), at(k + 1));
            let (g0, g1) = (p.land.ground.height_at(q0[0], q0[1]), p.land.ground.height_at(q1[0], q1[1]));
            let gm = p.land.ground.height_at((q0[0] + q1[0]) * 0.5, (q0[1] + q1[1]) * 0.5);
            let (low, high) = (min(min(g0, g1), gm), max(max(g0, g1), gm));
            Chunk { q0, q1, u, low: low - FOOTING, top: high + spec.height }
        })
        .collect()
}

/// A wall's coping: how far its top stands over its slab's, how tall it is (sunk into the slab's
/// top below that) and how far it stands proud of the slab's faces, metres.
const COPING_RISE: f32 = 0.05;
const COPING_HEIGHT: f32 = 0.14;
const COPING_PROUD: f32 = 0.04;
/// The least a mitred chunk keeps along its line where its ends' cuts come nearest, metres.
const MITRE_ROOM: f32 = 0.05;

/// The pieces of a barrier over `kept` (chunks in order along it, each with the square-ended slab
/// it was fitted as) as `spec` builds them, for building `building`, numbered from `first` (their
/// index within the building); and the hooks that dress them.
///
/// Where one chunk ends at the next's start, both are mitred to the bend there ([`bisector`]),
/// their copings and rails too (unless either is too short for it), so their slabs meet in one plane instead of crossing in a wedge
/// on its inside and parting in a notch on its outside (seams a depth buffer and the screen's
/// occlusion show flickering). A coping's end lies in its slab's end's plane where the next
/// chunk's slab or coping hides it; where nothing does (no next chunk, or one lower by more than
/// the coping's rise) the coping stops [`APART`] short of it, so the two are not one surface
/// there, which dressing would settle by setting the slab's whole end back (`draw::fights`) and
/// open a slot between it and the next slab.
fn build(spec: &Enclosure, material: u16, kept: &[Fitted], building: u32, first: u16) -> (Vec<Piece>, Vec<Hook>) {
    // Each chunk's joint with the next: the bend's bisector, unless a chunk either side of it is
    // too short for its mitres (its ends' cuts would cross within its coping's width).
    let width = spec.thickness + 2.0 * COPING_PROUD;
    let mut joints: Vec<Option<[f32; 2]>> = kept
        .windows(2)
        .map(|w| (w[0].chunk.q1 == w[1].chunk.q0).then(|| bisector(w[0].chunk.u, w[1].chunk.u)).flatten())
        .collect();
    let mut changed = true;
    while changed {
        changed = false;
        for (k, Fitted { chunk, .. }) in kept.iter().enumerate() {
            let at = [k.checked_sub(1), (k + 1 < kept.len()).then_some(k)];
            let [m0, m1] = at.map(|j| j.and_then(|j| joints[j]).map_or(0.0, |e| mitre(chunk.u, e)));
            let (dx, dz) = (chunk.q1[0] - chunk.q0[0], chunk.q1[1] - chunk.q0[1]);
            if (dx * dx + dz * dz).sqrt() <= width * 0.5 * (m1 - m0).abs() + MITRE_ROOM {
                for j in at.into_iter().flatten() {
                    changed |= joints[j].take().is_some();
                }
            }
        }
    }
    let (mut pieces, mut hooks) = (Vec::new(), Vec::new());
    for (k, &Fitted { chunk, hull: square, .. }) in kept.iter().enumerate() {
        let prev = k.checked_sub(1).map(|j| &kept[j].chunk).filter(|x| x.q1 == chunk.q0);
        let next = kept.get(k + 1).map(|y| &y.chunk).filter(|y| chunk.q1 == y.q0);
        let start = k.checked_sub(1).and_then(|j| joints[j]);
        let end = joints.get(k).copied().flatten();
        let ends = [start.unwrap_or(chunk.u), end.unwrap_or(chunk.u)];
        let mitred = (start.is_some() || end.is_some()).then(|| chunk.slab(spec.thickness, ends)).flatten();
        let (hull, ends) = mitred.map_or((square, [chunk.u; 2]), |hull| (hull, ends));
        let exposed = [prev, next].map(|n| n.is_none_or(|n| n.top < chunk.top - COPING_RISE));
        let index = first + pieces.len() as u16;
        let hidden = spec.kind == Barrier::Fence;
        pieces.push(Piece {
            hull,
            material,
            trim: material,
            round: None,
            building,
            rests_on: Vec::new(),
            role: Role::Enclosure,
            hidden,
            joined: false,
        });
        hooks.extend(hook(spec, material, &chunk, ends, exposed, index));
    }
    (pieces, hooks)
}

/// What dresses a barrier's piece `index` over `chunk` as `spec` builds it ([`build`]): its
/// detail's ends cut square to `ends`, a wall's coping short of each end `exposed`.
fn hook(
    spec: &Enclosure,
    material: u16,
    chunk: &Chunk,
    ends: [[f32; 2]; 2],
    exposed: [bool; 2],
    index: u16,
) -> Option<Hook> {
    let (q0, q1, u, low, top, t) = (chunk.q0, chunk.q1, chunk.u, chunk.low, chunk.top, spec.thickness);
    let mitres = ends.map(|e| mitre(u, e));
    match spec.kind {
        Barrier::Wall => {
            // How far along the line each end of the coping moves its cut by `APART`.
            let short = [0, 1].map(|k| if exposed[k] { APART / (u[0] * ends[k][0] + u[1] * ends[k][1]) } else { 0.0 });
            Some(Hook::new(move |d: &mut crate::dress::Dresser| {
                // A coping along the top, just proud of the wall's faces.
                let y = top + COPING_RISE;
                let ra = [q0[0] + u[0] * short[0], y, q0[1] + u[1] * short[0]];
                let rb = [q1[0] - u[0] * short[1], y, q1[1] - u[1] * short[1]];
                let width = t + 2.0 * COPING_PROUD;
                d.decor(Shape::Beam { a: ra, b: rb, width, height: COPING_HEIGHT, mitre: mitres }, material, index);
            }))
        }
        Barrier::Fence => Some(Hook::new(move |d: &mut crate::dress::Dresser| {
            // Posts at its ends and middle (beams along the fence, so they keep inside its
            // slab whichever way it runs), two rails between them.
            let (dx, dz) = (q1[0] - q0[0], q1[1] - q0[1]);
            let chunk = (dx * dx + dz * dz).sqrt();
            let post = t * 0.35;
            if chunk > post * 2.0 {
                for s in [post, chunk * 0.5, chunk - post] {
                    let (x, z) = (q0[0] + u[0] * (s - post), q0[1] + u[1] * (s - post));
                    let a = [x, top, z];
                    let b = [x + u[0] * post * 2.0, top, z + u[1] * post * 2.0];
                    d.decor(
                        Shape::Beam { a, b, width: post * 2.0, height: top - low, mitre: [0.0; 2] },
                        material,
                        index,
                    );
                }
            }
            for h in [top - 0.08, lerp(low + FOOTING, top, 0.45)] {
                let (a, b) = ([q0[0], h, q0[1]], [q1[0], h, q1[1]]);
                d.decor(Shape::Beam { a, b, width: t * 0.5, height: 0.1, mitre: mitres }, material, index);
            }
        })),
        Barrier::Hedge => None,
    }
}

/// The least run of a barrier left standing where most of its line could not stand
/// ([`without_fragments`]): a gate's width; the town's own wall keeps every stretch it can (a
/// hole in it is worse than a stub).
fn least(p: &Planner, spec: &Enclosure) -> f32 {
    let town_wall = p.recipe.structure.as_ref().and_then(|s| s.wall.as_ref()) == Some(spec);
    if town_wall { 0.0 } else { spec.gate }
}

/// The pieces of a barrier along `a`–`c` (world `x, z`) as `spec` builds it, stepped with the
/// ground a chunk at a time, for building `building`; each chunk where `fits` lets it, cut back to
/// what it meets where only part of it may stand ([`fit`]), no fragment left ([`without_fragments`]).
/// Returns the pieces and the hooks that dress them, the pieces numbered from `first` (their
/// index within the building).
pub fn barrier(
    p: &Planner,
    spec: &Enclosure,
    a: [f32; 2],
    c: [f32; 2],
    building: u32,
    first: u16,
    fits: &dyn Fn(&Hull) -> bool,
) -> (Vec<Piece>, Vec<Hook>) {
    let material = p.recipe.material(&spec.material).expect("validated") as u16;
    let kept = without_fragments(fit_line(chunks(p, spec, a, c), spec.thickness, fits), least(p, spec));
    build(spec, material, &kept, building, first)
}

/// [`barrier`] along a line through `points` in order (world `x, z`), its corners mitred: a
/// garden's edge round three sides, the town's wall.
pub fn barrier_along(
    p: &Planner,
    spec: &Enclosure,
    points: &[[f32; 2]],
    building: u32,
    first: u16,
    fits: &dyn Fn(&Hull) -> bool,
) -> (Vec<Piece>, Vec<Hook>) {
    let material = p.recipe.material(&spec.material).expect("validated") as u16;
    let line: Vec<Chunk> = points.windows(2).flat_map(|w| chunks(p, spec, w[0], w[1])).collect();
    let kept = without_fragments(fit_line(line, spec.thickness, fits), least(p, spec));
    build(spec, material, &kept, building, first)
}

/// Append `pieces` and `hooks` to building `building`, the last one built
/// ([`Planner::append`]), claiming the ground under them.
pub fn append(p: &mut Planner, building: u32, pieces: Vec<Piece>, hooks: Vec<Hook>) {
    for piece in &pieces {
        let r = piece.hull.bounds;
        p.claim_rect([r.min.x, r.min.z, r.max.x, r.max.z], Claim::Building);
    }
    p.append(building, pieces, hooks);
}

/// Whether a barrier's piece may stand: clear of every building's pieces and doorways, off the
/// roads, the plaza and the water.
pub fn clear(p: &Planner, hull: &Hull) -> bool {
    let r = hull.bounds;
    let rect = [r.min.x, r.min.z, r.max.x, r.max.z];
    !p.hull_hits_built(hull)
        && !p.in_doorway(&r, u32::MAX)
        && p.samples_in(rect).all(|(i, j)| {
            let c = p.claim.get(i, j);
            c != Claim::Road as u8 && c != Claim::Plaza as u8 && p.land.hydrology.lake.get(i, j) == 0
        })
}

/// Close the plots of every enclosing district to the street: along both sides of every road (on
/// the ground), where the district at the frontage has an enclosure and the frontage is that of a
/// group of buildings fronting the road on that side (each no more than `between` from the next:
/// their front yards and the alleys between them), with nothing in the way, a run of its barrier
/// along the road's edge; a gap at every junction and before every door, and a gate every `every`
/// metres. Runs shorter than a gate are left open (the mouths of alleys). Frontage nothing is
/// built on, and past the last building of a group, is left open: a barrier encloses something.
pub fn runs(p: &mut Planner) {
    if p.recipe.districts.iter().all(|d| d.enclosure.is_none()) {
        return;
    }
    let mut order: Vec<(u16, usize)> = p.roads.iter().enumerate().map(|(i, r)| (r.kind, i)).collect();
    order.sort_unstable();
    for (_, r) in order {
        let road = p.roads[r].clone();
        let half = road.width * 0.5;
        let mut arc = vec![0.0f32];
        for w in road.points.windows(2) {
            arc.push(arc[arc.len() - 1] + crate::horizontal_distance(w[0], w[1]));
        }
        for side in [1.0f32, -1.0] {
            let fronts = fronts(p, &road, &arc, r as u32, side);
            let doors = doors(p, &road, &arc, r as u32);
            // Points along the edge, a metre apart: (point, its district) where open. A stretch
            // of frontage only a few points long that is not open (a building's corner within a
            // metre behind it, a front yard's edge) is run on across where the run goes on past
            // it, so a run is not broken into fragments; a junction, a door's gate or the end of
            // the frontage always ends it.
            let mut run: Vec<([f32; 2], usize)> = Vec::new();
            let mut across: Vec<([f32; 2], usize)> = Vec::new();
            for (k, w) in road.points.windows(2).enumerate() {
                let (a, c) = (w[0], w[1]);
                let seg = crate::horizontal_distance(a, c);
                let point = (road.ways[k] == Way::Ground && seg > 1e-3)
                    .then(|| {
                        let (tx, tz) = ((c[0] - a[0]) / seg, (c[2] - a[2]) / seg);
                        let (nx, nz) = (-tz * side, tx * side);
                        let district =
                            crate::lots::district_at(p, c[0] + nx * (half + 5.0), c[2] + nz * (half + 5.0), road.kind)?;
                        let spec = p.recipe.districts[district].enclosure.as_ref()?;
                        // Only before the buildings of this frontage: what it closes is theirs.
                        let s = arc[k + 1];
                        if !grouped(&fronts, spec.between).iter().any(|&(lo, hi)| s >= lo && s <= hi) {
                            return None;
                        }
                        // A gate before every door it closes: the way in from the street.
                        if doors.iter().any(|&d| (s - d).abs() <= spec.gate * 0.5) {
                            return None;
                        }
                        let off = half + 0.75 + VERGE + spec.thickness * 0.5;
                        let q = [c[0] + nx * off, c[2] + nz * off];
                        Some(((q, district), open_frontage(p, q, [nx, nz], spec)))
                    })
                    .flatten();
                let same = |q: &([f32; 2], usize), run: &[([f32; 2], usize)]| run.last().is_some_and(|l| l.1 == q.1);
                match point {
                    Some((q, true)) if run.is_empty() || same(&q, &run) => {
                        run.append(&mut across);
                        run.push(q);
                    }
                    Some((q, false)) if same(&q, &run) && across.len() < ACROSS => across.push(q),
                    _ => {
                        build_run(p, r as u32, &run);
                        run.clear();
                        across.clear();
                        if let Some((q, true)) = point {
                            run.push(q);
                        }
                    }
                }
            }
            build_run(p, r as u32, &run);
        }
    }
}

/// The frontage of each building fronting road `r` (whose arc length at each point is `arc`) on
/// its `side`, as metres along it, in order along the road.
fn fronts(p: &Planner, road: &crate::Road, arc: &[f32], r: u32, side: f32) -> Vec<(f32, f32)> {
    let last = road.points.len() - 1;
    let mut spans: Vec<(f32, f32)> = Vec::new();
    for lot in p.lots.iter().filter(|l| l.road == r) {
        let [a, b] = lot.frontage();
        let (ka, kb) = road.along(a, b);
        let k = (ka + kb) / 2;
        let (u, v) = (road.points[k.saturating_sub(1)], road.points[(k + 1).min(last)]);
        let len = crate::horizontal_distance(u, v).max(1e-4);
        let (tx, tz) = ((v[0] - u[0]) / len, (v[2] - u[2]) / len);
        let c = road.points[k];
        // On this side: its frontage off the road the way the side's normal points (a gate across
        // the road is on neither).
        let mid = [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5];
        let off = (mid[0] - c[0]) * (-tz * side) + (mid[1] - c[2]) * (tx * side);
        if off <= road.width * 0.5 {
            continue;
        }
        spans.push((arc[ka], arc[kb]));
    }
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    spans
}

/// Where along road `r` (whose arc length at each point is `arc`) the doors of the buildings
/// fronting it open towards it, metres along it.
fn doors(p: &Planner, road: &crate::Road, arc: &[f32], r: u32) -> Vec<f32> {
    let mut out = Vec::new();
    for lot in p.lots.iter().filter(|l| l.road == r) {
        let Some(building) = p.buildings.get(lot.building as usize) else { continue };
        for d in &p.doors[building.doors.start as usize..building.doors.end as usize] {
            let c = (d.opening.min + d.opening.max) * 0.5;
            let k = (0..road.points.len())
                .min_by(|&i, &j| {
                    let e = |q: [f32; 3]| (q[0] - c.x).powi(2) + (q[2] - c.z).powi(2);
                    e(road.points[i]).total_cmp(&e(road.points[j]))
                })
                .expect("a road has points");
            let q = road.points[k];
            let toward = Vec3::new(q[0] - c.x, 0.0, q[2] - c.z).normalize_or_zero();
            if d.out.dot(toward) > 0.3 {
                out.push(arc[k]);
            }
        }
    }
    out
}

/// Frontages (in order along the road) joined into groups wherever the gap between neighbours is
/// no wider than `between`.
fn grouped(fronts: &[(f32, f32)], between: f32) -> Vec<(f32, f32)> {
    let mut groups: Vec<(f32, f32)> = Vec::new();
    for &(lo, hi) in fronts {
        match groups.last_mut() {
            Some(g) if lo - g.1 <= between => g.1 = g.1.max(hi),
            _ => groups.push((lo, hi)),
        }
    }
    groups
}

/// Whether the frontage at `q` (on the line of a run, `n` pointing away from the road) is open:
/// free (or a yard, a front yard, a view or the land kept round the plaza), dry ground for the
/// barrier, off any plot kept for a building to come, and neither a building's ground nor
/// anything built within the enclosure's `depth` behind it (a run closes a yard, a garden or the
/// gap between two buildings; it never stands before a building's face, closing a slot between
/// the two).
fn open_frontage(p: &Planner, q: [f32; 2], n: [f32; 2], spec: &Enclosure) -> bool {
    let h = spec.thickness * 0.5 + 0.1;
    // A plot kept for a building to come (a resource's levelled yard) stays open to its edge.
    let kept = p.sites.iter().any(|site| {
        let (dx, dz) = (site.x - q[0], site.z - q[1]);
        let r = site.radius + h + 0.5;
        p.recipe.resources[site.resource as usize].grade && dx * dx + dz * dz <= r * r
    });
    if kept
        || !p.rect_free(
            [q[0] - h, q[1] - h, q[0] + h, q[1] + h],
            &[Claim::Yard, Claim::Front, Claim::Keep, Claim::View],
            false,
        )
    {
        return false;
    }
    let (near, far) = (spec.thickness * 0.5, spec.thickness * 0.5 + spec.depth);
    let steps = forms::divide(far, 0.5, Rounding::Up);
    let plots_clear = (1..=steps).all(|k| {
        let d = k as f32 * 0.5;
        let (x, z) = (q[0] + n[0] * d, q[1] + n[1] * d);
        let (i, j) = p.land.frame().nearest(x, z);
        p.claim.get(i, j) != Claim::Building as u8
    });
    // What reaches past a plot's footprint (a terrace's retaining walls, a deck, posts, a
    // fixture, another barrier) is in the way too: the band behind the line, a metre wide, up to
    // the barrier's height, clear of every piece built.
    let (a, b) = ([q[0] + n[0] * near, q[1] + n[1] * near], [q[0] + n[0] * far, q[1] + n[1] * far]);
    let side = [-n[1] * 0.5, n[0] * 0.5];
    let xs = [a[0] + side[0], a[0] - side[0], b[0] + side[0], b[0] - side[0]];
    let zs = [a[1] + side[1], a[1] - side[1], b[1] + side[1], b[1] - side[1]];
    let ground = p.land.ground.height_at(q[0], q[1]);
    let band = Aabb {
        min: Vec3::new(xs.into_iter().fold(f32::MAX, min), ground, zs.into_iter().fold(f32::MAX, min)),
        max: Vec3::new(xs.into_iter().fold(f32::MIN, max), ground + spec.height, zs.into_iter().fold(f32::MIN, max)),
    };
    plots_clear && !p.hits_built(&band)
}

/// Build one run of a district's barrier through `points` (consecutive, a metre or so apart), as
/// a building of its own: gates every `every` metres, nothing where it would stand in a way.
fn build_run(p: &mut Planner, road: u32, points: &[([f32; 2], usize)]) {
    let Some(&(_, district)) = points.first() else { return };
    let spec = p.recipe.districts[district].enclosure.clone().expect("an enclosing district");
    let mut length = 0.0f32;
    for w in points.windows(2) {
        let (dx, dz) = (w[1].0[0] - w[0].0[0], w[1].0[1] - w[0].0[1]);
        length += (dx * dx + dz * dz).sqrt();
    }
    if length < spec.gate {
        return;
    }
    // Gates: as many as `every` asks, evenly along the run, none at its ends.
    let gates = forms::divide(length, spec.every, Rounding::Down);
    let gate_at: Vec<f32> = (1..=gates).map(|g| length * g as f32 / (gates + 1) as f32).collect();
    let mid = points[points.len() / 2].0;
    let origin = [mid[0], p.land.ground.height_at(mid[0], mid[1]), mid[1]];
    let b = Builder::new(p, What::Enclosure(road), u32::MAX, Frame { origin, facing: 0 });
    let building = b.building;
    let material = b.p.recipe.material(&spec.material).expect("validated") as u16;
    // First where it stands: each chunk fitted as a square-ended slab, as clear of the pieces
    // before it as the run asks, cut back to what it meets where only part of it may stand.
    let mut s = 0.0f32;
    let mut kept: Vec<Fitted> = Vec::new();
    // Where the run's stretches end: its ends (and either side of a step too short to build), and
    // either side of every gate.
    let mut ends: Vec<[f32; 2]> = vec![points[0].0, points[points.len() - 1].0];
    let mut gates: Vec<[f32; 2]> = Vec::new();
    for w in points.windows(2) {
        let (a, c) = (w[0].0, w[1].0);
        let (dx, dz) = (c[0] - a[0], c[1] - a[1]);
        let l = (dx * dx + dz * dz).sqrt();
        let in_gate = gate_at.iter().any(|g| s + l > g - spec.gate * 0.5 && s < g + spec.gate * 0.5);
        s += l;
        if in_gate || l < 0.05 {
            if in_gate {
                gates.extend([a, c])
            } else {
                ends.extend([a, c])
            }
            continue;
        }
        let planner: &Planner = b.p;
        // A joined run's last piece shares this one's end (along a bend their boxes overlap
        // though the slabs only meet), so it is not in the way; any earlier one is.
        let before = kept.len();
        let earlier = &kept[..if spec.joined { before.saturating_sub(1) } else { before }];
        let slack = spec.thickness * 0.5 + 0.02;
        let fits = |h: &Hull| {
            clear(planner, h)
                && !earlier.iter().any(|q| q.hull.bounds.overlaps(&shrunk(h.bounds)) && !apart(&q.hull, h, slack))
        };
        let fitted: Vec<Fitted> =
            chunks(planner, &spec, a, c).into_iter().flat_map(|chunk| fit(chunk, spec.thickness, &fits)).collect();
        kept.extend(fitted);
    }
    mark_cuts(&mut kept, &ends, &gates);
    let kept = without_fragments(kept, spec.gate);
    let (pieces, hooks) = build(&spec, material, &kept, building, 0);
    let index = b.p.pieces.len();
    b.p.pieces.extend(pieces);
    b.p.hooks.extend(hooks);
    let built: Vec<[f32; 4]> = b.p.pieces[index..]
        .iter()
        .map(|q| [q.hull.bounds.min.x, q.hull.bounds.min.z, q.hull.bounds.max.x, q.hull.bounds.max.z])
        .collect();
    if b.finish().is_some() {
        for r in built {
            p.claim_rect(r, Claim::Building);
        }
    }
}

/// Whether two upright slabs of a run stand apart, or cross by no more than `slack` (where a run
/// bends, its slabs meet in a wedge): some face of one has every corner of the other outside it,
/// or within `slack` of it. Their bounds alone are no test: a slab along a diagonal road fills
/// only a sliver of its box.
fn apart(a: &Hull, b: &Hull, slack: f32) -> bool {
    let outside = |h: &Hull, of: &Hull| {
        let corners = of.corners();
        h.planes().any(|p| corners.iter().all(|&q| p.distance(q) >= -slack))
    };
    outside(a, b) || outside(b, a)
}

/// A box shrunk by a sliver: what touching boxes do not overlap by.
fn shrunk(b: Aabb) -> Aabb {
    let e = Vec3::new(0.02, 0.02, 0.02);
    Aabb { min: b.min + e, max: b.max - e }
}
