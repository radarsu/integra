//! Asking the navigation about a world as one profile walks it ([`Query`]): a path
//! ([`Query::path`], or a [`Search`] advanced a slice at a time), whether a straight line is
//! walked ([`Query::raycast`]), the nearest floor it stands on ([`Query::nearest`]) and whether
//! there is floor under a point at all ([`Query::floor`]).

use crate::layer::{Field, Layer, octile};
use crate::profile::{Link, Profile};
use crate::source::Source;
use crate::tile::{column_of, middle};
use crate::{Map, Mesh, Spot};
use integra_kernel::math::Vec3;
use std::cell::RefCell;
use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::sync::Arc;

/// How far a path is searched and how much of it is worked out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    /// The most entrances the search expands before it settles for as near as it got.
    pub nodes: u32,
    /// How far along the way (metres, about) its columns are worked out and pulled into corners;
    /// past that the last column worked out is its last corner. `f32::INFINITY`: all of it.
    pub refine: f32,
    /// The most corners wanted.
    pub corners: usize,
    /// How far from where it starts, and from the goal, a floor it stands on is looked for when
    /// there is none right there (pressed against a wall, a goal in a corner), metres.
    pub snap: f32,
    /// How far round the box of the start and the goal the search looks, metres: a goal there is
    /// no way to is given up on within it, not looked for over the whole world.
    pub room: f32,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits { nodes: 4096, refine: f32::INFINITY, corners: usize::MAX, snap: 2.0, room: 48.0 }
    }
}

/// A corner of a path: where (on the floor), and how it is reached from the one before.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Corner {
    pub at: Vec3,
    pub link: Link,
}

/// A path's corners after where it starts, and whether it reaches the goal (else it leads as
/// near as the search got), with how many entrances the search expanded.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Path {
    pub corners: Vec<Corner>,
    pub whole: bool,
    pub expanded: u32,
}

/// How far a straight line is walked ([`Query::raycast`]): to its end (`clear`), or to `reached`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ray {
    pub clear: bool,
    pub reached: Vec3,
}

/// The navigation of one world (its [`Source`]) as one [`Profile`] walks it. Made per question
/// or per tick; what it finds it keeps in its [`Mesh`].
pub struct Query<'a> {
    pub(crate) mesh: &'a Mesh,
    pub(crate) source: &'a dyn Source,
    profile: Profile,
    cell: f32,
    tile: i32,
    layers: RefCell<Map<[i32; 2], Arc<Layer>>>,
}

impl<'a> Query<'a> {
    pub(crate) fn new(mesh: &'a Mesh, source: &'a dyn Source, profile: Profile) -> Query<'a> {
        Query {
            mesh,
            source,
            profile,
            cell: mesh.config.cell,
            tile: mesh.config.tile as i32,
            layers: RefCell::new(Map::default()),
        }
    }

    pub fn profile(&self) -> &Profile {
        &self.profile
    }

    /// A column's width, metres.
    pub fn cell(&self) -> f32 {
        self.cell
    }

    /// The layer of the tile whose core holds global column `(i, k)`.
    pub(crate) fn layer_at(&self, i: i32, k: i32) -> Arc<Layer> {
        let coord = [i.div_euclid(self.tile), k.div_euclid(self.tile)];
        if let Some(l) = self.layers.borrow().get(&coord) {
            return l.clone();
        }
        let l = self.mesh.layer(self.source, coord, &self.profile);
        self.layers.borrow_mut().insert(coord, l.clone());
        l
    }

    /// The layer of tile `coord`.
    pub(crate) fn layer_of(&self, coord: [i32; 2]) -> Arc<Layer> {
        self.layer_at(coord[0] * self.tile, coord[1] * self.tile)
    }

    /// Window floor of `layer` that `spot` is, if its column is in the window.
    pub(crate) fn floor_in(layer: &Layer, spot: Spot) -> Option<u32> {
        let c = layer.tile.local(spot.i, spot.k)?;
        let range = layer.tile.column(c);
        let f = range.start + u32::from(spot.n);
        (f < range.end).then_some(f)
    }

    /// The spot window floor `f` of `layer` is.
    pub(crate) fn spot_in(layer: &Layer, f: u32) -> Spot {
        let c = layer.tile.column_of(f);
        let (i, k) = layer.tile.global(c);
        Spot { i, k, n: (f - layer.tile.starts[c as usize]) as u8 }
    }

    /// Where `spot` is: its column's middle, on the floor.
    pub(crate) fn point(&self, spot: Spot) -> Vec3 {
        let layer = self.layer_at(spot.i, spot.k);
        let y = Self::floor_in(&layer, spot).map_or(0.0, |f| layer.tile.floors[f as usize].y);
        Vec3::new(middle(spot.i, self.cell), y, middle(spot.k, self.cell))
    }

    /// The floor the profile stands on nearest `at` (on or just over a floor: an agent's feet):
    /// in its column the highest floor it stands on no more than a step over `at` and no more
    /// than `snap` under it; else within `snap` across, the nearest column (rings outwards, then
    /// by distance, then by spot) with one within a metre and a half of `at`'s height.
    pub(crate) fn locate(&self, at: Vec3, snap: f32) -> Option<Spot> {
        let (i, k) = (column_of(at.x, self.cell), column_of(at.z, self.cell));
        let lift = self.profile.step.max(0.3);
        let layer = self.layer_at(i, k);
        let c = layer.tile.local(i, k)?;
        let here = layer.tile.column(c).rfind(|&f| {
            let y = layer.tile.floors[f as usize].y;
            layer.passable(f) && y <= at.y + lift && y >= at.y - snap.max(lift)
        });
        if let Some(f) = here {
            return Some(Self::spot_in(&layer, f));
        }
        let rings = (snap / self.cell).ceil() as i32;
        for r in 1..=rings {
            let mut best: Option<(i32, Spot)> = None;
            for dk in -r..=r {
                for di in -r..=r {
                    if di.abs() != r && dk.abs() != r {
                        continue;
                    }
                    let (ci, ck) = (i + di, k + dk);
                    let layer = self.layer_at(ci, ck);
                    let Some(c) = layer.tile.local(ci, ck) else { continue };
                    for f in layer.tile.column(c) {
                        let y = layer.tile.floors[f as usize].y;
                        if !layer.passable(f) || y > at.y + lift.max(1.5) || y < at.y - 1.5 {
                            continue;
                        }
                        let spot = Self::spot_in(&layer, f);
                        let d = di * di + dk * dk;
                        if best.is_none_or(|(bd, bs)| d < bd || (d == bd && spot < bs)) {
                            best = Some((d, spot));
                        }
                    }
                }
            }
            if let Some((_, spot)) = best {
                return Some(spot);
            }
        }
        None
    }

    /// Where the profile on `spot` gets to in the column `(du, dv)` from it, how, and what it
    /// costs.
    pub(crate) fn step(&self, spot: Spot, du: i32, dv: i32) -> Option<(Spot, Link, u32)> {
        let layer = self.layer_at(spot.i, spot.k);
        let f = Self::floor_in(&layer, spot)?;
        let (g, link, cost) = layer.step(f, du, dv, self.cell)?;
        Some((Self::spot_in(&layer, g), link, cost))
    }

    /// Walk the straight line from `a`'s column to `b`'s, column by column (an integer line: where
    /// it passes exactly through a corner it steps diagonally, and the step checks both columns
    /// beside), as long as each step is walked: the spot it ended on, and whether that was all the
    /// way.
    fn walk_line(&self, a: Spot, bi: i32, bk: i32) -> (Spot, bool) {
        let (dx, dz) = (bi - a.i, bk - a.k);
        let (nx, nz) = (i64::from(dx.unsigned_abs()), i64::from(dz.unsigned_abs()));
        let (sx, sz) = (dx.signum(), dz.signum());
        let (mut ix, mut iz) = (0i64, 0i64);
        let mut at = a;
        while ix < nx || iz < nz {
            let (lhs, rhs) = ((1 + 2 * ix) * nz, (1 + 2 * iz) * nx);
            let (du, dv) = if lhs == rhs && !integra_kernel::fault!("navigation.line_corner_steps_sideways") {
                ix += 1;
                iz += 1;
                (sx, sz)
            } else if lhs < rhs {
                ix += 1;
                (sx, 0)
            } else {
                iz += 1;
                (0, sz)
            };
            match self.step(at, du, dv) {
                Some((next, Link::Walk, _)) => at = next,
                _ => return (at, false),
            }
        }
        (at, true)
    }

    /// Whether the straight line from `a` to `b` is walked, ending on `b`'s floor.
    pub(crate) fn walkable(&self, a: Spot, b: Spot) -> bool {
        let (end, all) = self.walk_line(a, b.i, b.k);
        all && end == b
    }

    /// How far the profile walks in a straight line from `from` (an agent's feet) towards `to`:
    /// all the way (`clear`: onto a floor within `snap` of `to`'s height), or as far as `reached`
    /// (where the first step it does not walk begins: a wall, a ledge, a drop, too narrow). A
    /// start on no floor it stands on reaches nothing.
    pub fn raycast(&self, from: Vec3, to: Vec3) -> Ray {
        let Some(start) = self.locate(from, 0.0) else { return Ray { clear: false, reached: from } };
        let (bi, bk) = (column_of(to.x, self.cell), column_of(to.z, self.cell));
        let (end, all) = self.walk_line(start, bi, bk);
        let reached = self.point(end);
        let clear = all && (reached.y - to.y).abs() <= self.profile.step.max(1.0);
        Ray { clear, reached: if clear { Vec3::new(to.x, reached.y, to.z) } else { reached } }
    }

    /// The nearest point to `at` the profile stands on, within `radius` across.
    pub fn nearest(&self, at: Vec3, radius: f32) -> Option<Vec3> {
        self.locate(at, radius).map(|s| self.point(s))
    }

    /// The highest floor under `(at.x, at.z)` from `up` over `at` down to `down` under it, if any
    /// (any floor, whoever stands on it; a barrier's top is none).
    pub fn floor(&self, at: Vec3, up: f32, down: f32) -> Option<f32> {
        let (i, k) = (column_of(at.x, self.cell), column_of(at.z, self.cell));
        let tile = self.mesh.tile(self.source, [i.div_euclid(self.tile), k.div_euclid(self.tile)]);
        let c = tile.local(i, k)?;
        tile.column(c)
            .map(|f| &tile.floors[f as usize])
            .filter(|f| !crate::layer::barrier(f))
            .map(|f| f.y)
            .rfind(|&y| y <= at.y + up && y >= at.y - down)
    }

    /// A path from `from` to `to` (both an agent's feet), searched as far as `limits` say.
    pub fn path(&self, from: Vec3, to: Vec3, limits: Limits) -> Path {
        let mut search = Search::new(self, from, to, limits);
        search.advance(self, limits.nodes);
        search.finish(self)
    }

    /// `cells` (each spot after the first with how it is reached) pulled straight: a corner
    /// where the line bends round what is not walked straight, and at both ends of every link
    /// that is not a walk; at most `want` corners.
    pub(crate) fn pull(&self, cells: &[(Spot, Link)], want: usize) -> Vec<Corner> {
        /// The furthest a corner's line is tried ahead, in columns.
        const AHEAD: usize = 160;
        let corner = |s: Spot, link: Link| Corner { at: self.point(s), link };
        let mut corners = Vec::new();
        let n = cells.len();
        let (mut anchor, mut i) = (0, 1);
        while i < n && corners.len() < want {
            let link = cells[i].1;
            if link != Link::Walk {
                if i - 1 != anchor {
                    corners.push(corner(cells[i - 1].0, Link::Walk));
                }
                corners.push(corner(cells[i].0, link));
                anchor = i;
                i += 1;
                continue;
            }
            if i - anchor <= AHEAD && self.walkable(cells[anchor].0, cells[i].0) {
                // The furthest cell on from it still walked straight from the anchor, before the
                // next link that is not a walk and within the furthest tried: galloping out (one,
                // two, four... cells on) and halving back, not every cell's line walked in turn.
                let stop = (i + 1..n.min(anchor + AHEAD + 1))
                    .find(|&j| cells[j].1 != Link::Walk)
                    .unwrap_or(n.min(anchor + AHEAD + 1));
                let (mut ok, mut bad, mut step) = (i, stop, 1);
                while ok + step < stop {
                    if self.walkable(cells[anchor].0, cells[ok + step].0) {
                        ok += step;
                        step *= 2;
                    } else {
                        bad = ok + step;
                        break;
                    }
                }
                while bad - ok > 1 {
                    let mid = (ok + bad) / 2;
                    if self.walkable(cells[anchor].0, cells[mid].0) {
                        ok = mid;
                    } else {
                        bad = mid;
                    }
                }
                i = ok + 1;
                continue;
            }
            if anchor == i - 1 {
                corners.push(corner(cells[i].0, Link::Walk));
                anchor = i;
                i += 1;
            } else {
                corners.push(corner(cells[i - 1].0, Link::Walk));
                anchor = i - 1;
            }
        }
        if corners.len() < want && anchor != n - 1 && n > 1 {
            corners.push(corner(cells[n - 1].0, Link::Walk));
        }
        corners.truncate(want);
        corners
    }

    /// The octile cost from `spot` to `goal`.
    fn estimate(spot: Spot, goal: Spot) -> u32 {
        octile(spot.i - goal.i, spot.k - goal.k)
    }
}

/// The search's own nodes: where it starts and the goal.
pub(crate) const START: u64 = u64::MAX - 1;
pub(crate) const GOAL: u64 = u64::MAX;

/// How a node of the search was reached from the one before.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Via {
    Start,
    /// Inside one tile.
    Inside,
    /// Across a side, by a link.
    Across(Link),
    Goal,
}

#[derive(Clone, Copy, Debug)]
struct Rec {
    cost: u32,
    parent: u64,
    via: Via,
    closed: bool,
}

/// The hierarchical part of a search: over the entrances, from the start's tile to the goal's.
struct Abstract {
    start_layer: Arc<Layer>,
    start_field: Field,
    goal_layer: Arc<Layer>,
    goal_field: Field,
    open: BinaryHeap<Reverse<(u32, u64)>>,
    recs: Map<u64, Rec>,
    /// The entrance nearest the goal expanded so far, by estimate then key.
    best: Option<(u32, u64)>,
    finished: bool,
    /// The columns it looks in: `[i0, k0, i1, k1]`, inclusive.
    bounds: [i32; 4],
}

/// A path search that can be advanced a slice at a time ([`Search::advance`]) and finished when
/// it is done or out of time ([`Search::finish`]); [`Query::path`] does all three at once.
pub struct Search {
    to: Vec3,
    limits: Limits,
    start: Option<Spot>,
    goal: Option<Spot>,
    expanded: u32,
    done: Option<Path>,
    hier: Option<Box<Abstract>>,
}

impl Search {
    /// A search from `from` to `to` (an agent's feet and its goal). The straight line and a way
    /// inside one tile are tried at once; anything further is left to [`Search::advance`].
    pub fn new(query: &Query, from: Vec3, to: Vec3, limits: Limits) -> Search {
        let mut search = Search { to, limits, start: None, goal: None, expanded: 0, done: None, hier: None };
        let Some(start) = query.locate(from, limits.snap) else {
            search.done = Some(Path::default());
            return search;
        };
        search.start = Some(start);
        let Some(goal) = query.locate(to, limits.snap) else {
            search.done = Some(Path::default());
            return search;
        };
        search.goal = Some(goal);
        if start == goal || query.walkable(start, goal) {
            let corners = vec![Corner { at: search.end(query, goal), link: Link::Walk }];
            search.done = Some(Path { corners, whole: true, expanded: 0 });
            return search;
        }
        let start_layer = query.layer_at(start.i, start.k);
        let goal_layer = query.layer_at(goal.i, goal.k);
        let (sf, gf) = (
            Query::floor_in(&start_layer, start).expect("located"),
            Query::floor_in(&goal_layer, goal).expect("located"),
        );
        if start_layer.tile.coord == goal_layer.tile.coord
            && let Some(way) = start_layer.route(sf, gf, query.cell)
        {
            let mut cells = vec![(start, Link::Walk)];
            cells.extend(way.into_iter().map(|(f, l)| (Query::spot_in(&start_layer, f), l)));
            search.done = Some(search.pulled(query, &cells, true, true));
            return search;
        }
        let start_field = start_layer.field(sf, query.cell, true, false, Some(&start_layer.nodes));
        let goal_field = goal_layer.field(gf, query.cell, true, true, Some(&goal_layer.nodes));
        let mut hier = Abstract {
            start_layer,
            start_field,
            goal_layer,
            goal_field,
            open: BinaryHeap::new(),
            recs: Map::default(),
            best: None,
            finished: false,
            bounds: {
                let r = (limits.room / query.cell).ceil() as i32;
                [start.i.min(goal.i) - r, start.k.min(goal.k) - r, start.i.max(goal.i) + r, start.k.max(goal.k) + r]
            },
        };
        hier.recs.insert(START, Rec { cost: 0, parent: START, via: Via::Start, closed: true });
        let first: Vec<(u64, u32)> = hier
            .start_layer
            .nodes
            .iter()
            .map(|&f| (Query::spot_in(&hier.start_layer, f).key(), hier.start_field.dist[f as usize]))
            .filter(|&(_, d)| d != u32::MAX)
            .collect();
        for (key, d) in first {
            relax(&mut hier, key, d, START, Via::Inside, goal);
        }
        search.hier = Some(Box::new(hier));
        search
    }

    /// Whether it is done (found, or nothing left to look at).
    pub fn done(&self) -> bool {
        self.done.is_some() || self.hier.as_ref().is_none_or(|h| h.finished)
    }

    /// How many entrances it has expanded.
    pub fn expanded(&self) -> u32 {
        self.expanded
    }

    /// Expand up to `budget` more entrances (nothing past [`Limits::nodes`] in all).
    pub fn advance(&mut self, query: &Query, budget: u32) {
        let Some(goal) = self.goal else { return };
        let Some(hier) = self.hier.as_deref_mut() else { return };
        let mut spent = 0;
        while !hier.finished && spent < budget && self.expanded < self.limits.nodes {
            let Some(Reverse((score, key))) = hier.open.pop() else {
                hier.finished = true;
                break;
            };
            let rec = hier.recs[&key];
            if rec.closed {
                continue;
            }
            if key == GOAL {
                hier.recs.get_mut(&key).expect("listed").closed = true;
                hier.finished = true;
                break;
            }
            let spot = Spot::of_key(key);
            if score > rec.cost.saturating_add(Query::estimate(spot, goal)) {
                continue;
            }
            hier.recs.get_mut(&key).expect("listed").closed = true;
            spent += 1;
            self.expanded += 1;
            let h = Query::estimate(spot, goal);
            if hier.best.is_none_or(|(bh, bk)| h < bh || (h == bh && key < bk)) {
                hier.best = Some((h, key));
            }
            let layer = query.layer_at(spot.i, spot.k);
            let Some(f) = Query::floor_in(&layer, spot) else { continue };
            let Some(e) = layer.node(f) else { continue };
            for &(e2, c) in layer.intra(e, query.cell) {
                let next = Query::spot_in(&layer, layer.nodes[e2 as usize]).key();
                relax(hier, next, rec.cost.saturating_add(c), key, Via::Inside, goal);
            }
            let first = layer.inter.partition_point(|x| x.0 < e);
            for &(_, fo, link, c) in layer.inter[first..].iter().take_while(|x| x.0 == e) {
                let next = Query::spot_in(&layer, fo).key();
                relax(hier, next, rec.cost.saturating_add(c), key, Via::Across(link), goal);
            }
            if layer.tile.coord == hier.goal_layer.tile.coord
                && let Some(gf) = Query::floor_in(&hier.goal_layer, spot)
            {
                let d = hier.goal_field.dist[gf as usize];
                if d != u32::MAX {
                    relax(hier, GOAL, rec.cost.saturating_add(d), key, Via::Goal, goal);
                }
            }
        }
        if self.expanded >= self.limits.nodes {
            hier.finished = true;
        }
    }

    /// The path as far as it got: to the goal if it was found, else to the entrance nearest it
    /// (or, with none reached, the floor of the start's tile nearest it), refined and pulled.
    pub fn finish(mut self, query: &Query) -> Path {
        if let Some(mut path) = self.done.take() {
            path.expanded = self.expanded;
            return path;
        }
        let (Some(start), Some(goal), Some(hier)) = (self.start, self.goal, self.hier.take()) else {
            return Path::default();
        };
        let found = hier.recs.get(&GOAL).is_some_and(|r| r.closed);
        let end = if found { Some(GOAL) } else { hier.best.map(|(_, k)| k) };
        let mut cells: Vec<(Spot, Link)> = vec![(start, Link::Walk)];
        let mut all = true;
        match end {
            None => {
                // Nothing beyond the start's tile reached: its floor nearest the goal.
                let layer = &hier.start_layer;
                let near = (0..layer.tile.floors.len() as u32)
                    .filter(|&f| hier.start_field.dist[f as usize] != u32::MAX)
                    .min_by_key(|&f| (Query::estimate(Query::spot_in(layer, f), goal), f));
                if let Some(f) = near {
                    cells.extend(back_from(layer, &hier.start_field, f));
                }
            }
            Some(end) => {
                let mut chain = vec![end];
                while let Some(&last) = chain.last() {
                    let parent = hier.recs[&last].parent;
                    if parent == START || last == START {
                        break;
                    }
                    chain.push(parent);
                }
                chain.reverse();
                let ends = Ends {
                    start_layer: &hier.start_layer,
                    start_field: &hier.start_field,
                    goal_layer: &hier.goal_layer,
                    goal_field: &hier.goal_field,
                };
                let chain = chain.into_iter().map(|key| (key, hier.recs[&key].via));
                all = refine(query, goal, &ends, chain, self.limits, &mut cells);
            }
        }
        let mut path = pulled(query, &cells, self.limits, goal, self.to, found && all, found);
        path.expanded = self.expanded;
        path
    }

    /// `cells` pulled into corners; the last one at the goal itself where `to_goal` (its floor's
    /// height), and whole if `whole`.
    fn pulled(&self, query: &Query, cells: &[(Spot, Link)], to_goal: bool, whole: bool) -> Path {
        match self.goal {
            Some(goal) => pulled(query, cells, self.limits, goal, self.to, to_goal, whole),
            None => Path { corners: query.pull(cells, self.limits.corners), whole, expanded: self.expanded },
        }
    }

    /// Where a path to `goal` ends ([`end`]).
    fn end(&self, query: &Query, goal: Spot) -> Vec3 {
        end(query, goal, self.to)
    }
}

/// The two ends of a way over the entrances: the start's tile and the cheapest ways inside it
/// from the start, the goal's and the cheapest ways inside it to the goal.
pub(crate) struct Ends<'a> {
    pub start_layer: &'a Layer,
    pub start_field: &'a Field,
    pub goal_layer: &'a Layer,
    pub goal_field: &'a Field,
}

/// Work out the columns of a way over the entrances onto `cells` (which hold the start): `chain`
/// is its entrances in order, each with how it is reached from the one before (the first from
/// the start, inside its tile; [`GOAL`] last, inside the goal's), worked out only as far as
/// `limits` refine: past that, as soon as the columns worked out pull into the corners wanted and
/// one more (asked again each time they are twice as many), those are the whole way's first
/// ones. Whether every column of it was worked out.
pub(crate) fn refine(
    query: &Query,
    goal: Spot,
    ends: &Ends,
    chain: impl IntoIterator<Item = (u64, Via)>,
    limits: Limits,
    cells: &mut Vec<(Spot, Link)>,
) -> bool {
    let refine = (limits.refine / query.cell).ceil();
    let refine = if refine.is_finite() && refine < u32::MAX as f32 { refine as usize } else { usize::MAX };
    let mut prev = START;
    let mut ask = refine;
    for (key, via) in chain {
        if cells.len() > ask && limits.corners != usize::MAX {
            if query.pull(cells, limits.corners + 1).len() > limits.corners {
                return false;
            }
            ask = ask.saturating_mul(2);
        }
        match via {
            Via::Start => {}
            Via::Inside if prev == START => {
                let layer = ends.start_layer;
                let Some(f) = Query::floor_in(layer, Spot::of_key(key)) else { return false };
                cells.extend(back_from(layer, ends.start_field, f));
            }
            Via::Inside => {
                let (a, b) = (Spot::of_key(prev), Spot::of_key(key));
                let layer = query.layer_at(a.i, a.k);
                let way = Query::floor_in(&layer, a)
                    .zip(Query::floor_in(&layer, b))
                    .and_then(|(fa, fb)| layer.route(fa, fb, query.cell));
                let Some(way) = way else { return false };
                cells.extend(way.into_iter().map(|(f, l)| (Query::spot_in(&layer, f), l)));
            }
            Via::Across(link) => cells.push((Spot::of_key(key), link)),
            Via::Goal => {
                let layer = ends.goal_layer;
                let Some(mut f) = Query::floor_in(layer, Spot::of_key(prev)) else { return false };
                let gf = Query::floor_in(layer, goal).expect("located");
                while f != gf {
                    let next = ends.goal_field.from[f as usize];
                    if next == u32::MAX {
                        return false;
                    }
                    cells.push((Query::spot_in(layer, next), ends.goal_field.link[f as usize]));
                    f = next;
                }
            }
        }
        prev = key;
    }
    true
}

/// `cells` pulled into corners (at most `limits.corners`); the last one at the goal itself where
/// `to_goal` (`to` on `goal`'s floor: [`end`]), and whole if `whole`.
pub(crate) fn pulled(
    query: &Query,
    cells: &[(Spot, Link)],
    limits: Limits,
    goal: Spot,
    to: Vec3,
    to_goal: bool,
    whole: bool,
) -> Path {
    let mut corners = query.pull(cells, limits.corners);
    if to_goal
        && let Some(last) = cells.last()
        && last.0 == goal
        && corners.len() < limits.corners.max(1)
        && let Some(c) = corners.last_mut()
    {
        c.at = end(query, goal, to);
    }
    Path { corners, whole, expanded: 0 }
}

/// Where a way to `goal` (asked for as `to`) ends: `to` itself, on the goal's floor, if it is
/// over the goal's column; else the middle of that column.
pub(crate) fn end(query: &Query, goal: Spot, to: Vec3) -> Vec3 {
    let p = query.point(goal);
    let (i, k) = (column_of(to.x, query.cell), column_of(to.z, query.cell));
    if (i, k) == (goal.i, goal.k) { crate::at_height(to, p.y) } else { p }
}

/// Relax `key` (reached for `cost` from `parent`, by `via`) in a search towards `goal`.
fn relax(hier: &mut Abstract, key: u64, cost: u32, parent: u64, via: Via, goal: Spot) {
    if key != GOAL {
        let s = Spot::of_key(key);
        let [i0, k0, i1, k1] = hier.bounds;
        if s.i < i0 || s.i > i1 || s.k < k0 || s.k > k1 {
            return;
        }
    }
    let known = hier.recs.get(&key);
    if known.is_some_and(|r| r.closed || r.cost <= cost) {
        return;
    }
    hier.recs.insert(key, Rec { cost, parent, via, closed: false });
    let h = if key == GOAL { 0 } else { Query::estimate(Spot::of_key(key), goal) };
    hier.open.push(Reverse((cost.saturating_add(h), key)));
}

/// The floors from a field's start to window floor `f` (each after the first with how it is
/// reached), following the field back.
pub(crate) fn back_from(layer: &Layer, field: &Field, f: u32) -> Vec<(Spot, Link)> {
    let mut way = Vec::new();
    let mut at = f;
    while field.dist[at as usize] != 0 && field.from[at as usize] != u32::MAX {
        way.push((Query::spot_in(layer, at), field.link[at as usize]));
        at = field.from[at as usize];
    }
    way.reverse();
    way
}
