//! Finding a way ([`Query::path`](crate::Query::path)), at once or a slice at a time ([`Search`]): the straight
//! line, a way inside one tile, else over the entrances from tile to tile (HPA*), worked out into
//! columns and pulled into corners.

use crate::board::{Board, GOAL, Via};
use crate::field::{Field, Walk};
use crate::layer::{Layer, octile};
use crate::line::Ask;
use crate::profile::Link;
use crate::query::{Corner, Path, Query};
use crate::{Asked, Desk, Land, NOWHERE, Spot};
use integra_kernel::math::Vec3;
use std::cmp::Reverse;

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

/// What a search works in, used again for the next.
#[derive(Default)]
pub(crate) struct Work {
    board: Board,
    /// The ways inside the tiles at the two ends, from the start and to the goal.
    start: Field,
    goal: Field,
    /// The marks of a way found, the goal's first.
    chain: Vec<u32>,
}

/// A path search that can be advanced a slice at a time ([`Search::advance`]) and finished when
/// it is done or out of time ([`Search::finish`]); [`Query::path`] does all three at once. Should the
/// world change between slices where it has looked, it sets out afresh (with what it has expanded already
/// spent).
pub struct Search {
    from: Vec3,
    to: Vec3,
    limits: Limits,
    /// The world it looks at.
    epoch: u64,
    start: Spot,
    goal: Spot,
    expanded: u32,
    /// The answer, where it was found at once.
    ready: Option<Path>,
    /// Whether there is nothing left to look at, and whether that is as the goal was found.
    finished: bool,
    found: bool,
    /// The entrance nearest the goal expanded so far, by estimate then key: its mark.
    best: Option<(u32, u64, u32)>,
    pub(crate) work: Work,
}

impl Search {
    /// A search from `from` to `to` (an agent's feet and its goal). The straight line and a way
    /// inside one tile are tried at once; anything further is left to [`Search::advance`].
    pub fn new(query: &Query, from: Vec3, to: Vec3, limits: Limits) -> Search {
        let (asked, mut desk) = query.work();
        let Desk { land, walk, cells, .. } = &mut *desk;
        Search::set_off(asked, land, walk, cells, Work::default(), from, to, limits)
    }

    /// Whether it is done (found, or nothing left to look at).
    pub fn done(&self) -> bool {
        self.ready.is_some() || self.finished
    }

    /// How many entrances it has expanded.
    pub fn expanded(&self) -> u32 {
        self.expanded
    }

    /// Expand up to `budget` more entrances (nothing past [`Limits::nodes`] in all).
    pub fn advance(&mut self, query: &Query, budget: u32) {
        let (asked, mut desk) = query.work();
        self.keep_footing(asked, &mut desk);
        let Desk { land, walk, .. } = &mut *desk;
        self.go_on(asked, land, walk, budget);
    }

    /// The path as far as it got: to the goal if it was found, else to the entrance nearest it
    /// (or, with none reached, the floor of the start's tile nearest it), refined and pulled.
    pub fn finish(mut self, query: &Query) -> Path {
        let (asked, mut desk) = query.work();
        self.keep_footing(asked, &mut desk);
        let Desk { land, walk, cells, .. } = &mut *desk;
        self.wrap_up(asked, land, walk, cells)
    }

    /// Set out afresh if any tile it has looked in is not the one it was.
    fn keep_footing(&mut self, asked: Asked, desk: &mut Desk) {
        let Desk { land, walk, cells, .. } = desk;
        if self.ready.is_some() || self.epoch == land.epoch {
            return;
        }
        self.epoch = land.epoch;
        if !self.work.board.stands(asked, land) {
            let work = std::mem::take(&mut self.work);
            let again = Search::set_off(asked, land, walk, cells, work, self.from, self.to, self.limits);
            *self = Search { expanded: self.expanded, ..again };
        }
    }

    /// Find the two ends, and the whole path if that is a straight line or inside one tile; else the
    /// ways inside the tiles at its ends, and the start's entrances to look at first.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn set_off(
        asked: Asked,
        land: &mut Land,
        walk: &mut Walk,
        cells: &mut Vec<(Spot, Link)>,
        work: Work,
        from: Vec3,
        to: Vec3,
        limits: Limits,
    ) -> Search {
        let nowhere = Spot { i: 0, k: 0, n: 0 };
        let mut search = Search {
            from,
            to,
            limits,
            epoch: land.epoch,
            start: nowhere,
            goal: nowhere,
            expanded: 0,
            ready: Some(Path::default()),
            finished: false,
            found: false,
            best: None,
            work,
        };
        let Some(start) = land.locate(asked, from, limits.snap) else { return search };
        let Some(goal) = land.locate(asked, to, limits.snap) else { return search };
        (search.start, search.goal) = (start, goal);
        if start == goal || land.walkable(asked, start, goal, 0) {
            let corners = vec![Corner { at: land.end(asked, goal, to), link: Link::Walk }];
            search.ready = Some(Path { corners, whole: true, expanded: 0 });
            return search;
        }
        let (a, b) = (land.at(asked, start.i, start.k), land.at(asked, goal.i, goal.k));
        let (home, away) = (land.layers[a].clone(), land.layers[b].clone());
        let (sf, gf) = (home.tile.floor_of(start).expect("located"), away.tile.floor_of(goal).expect("located"));
        if a == b && walk.route(&home, sf, gf) {
            cells.clear();
            cells.push((start, Link::Walk));
            walk.field.trace(&home, gf, cells);
            search.ready = Some(land.pulled(asked, cells, limits.corners, goal, to, true, true));
            return search;
        }
        search.ready = None;
        let Work { board, start: start_field, goal: goal_field, .. } = &mut search.work;
        walk.begin(home.tile.floors.len());
        walk.set_out(&home, sf, 0);
        walk.forth(&home);
        std::mem::swap(&mut walk.field, start_field);
        walk.begin(away.tile.floors.len());
        walk.set_out(&away, gf, 0);
        walk.back(&away, false);
        std::mem::swap(&mut walk.field, goal_field);
        board.wipe(start, goal, (limits.room / asked.mesh.config.cell).ceil() as i32, Some(goal));
        // The goal's tile is looked in as well: the ways to the goal are of it.
        board.first(&away);
        let first = board.first(&home);
        for (e, &f) in (first..).zip(&home.nodes) {
            let d = start_field.cost(f as usize);
            if d != NOWHERE {
                board.relax(e, d, NOWHERE, Via::Inside);
            }
        }
        search
    }

    /// Expand up to `budget` more entrances.
    pub(crate) fn go_on(&mut self, asked: Asked, land: &mut Land, walk: &mut Walk, budget: u32) {
        if self.ready.is_some() {
            return;
        }
        let until = self.expanded.saturating_add(budget).min(self.limits.nodes);
        while !self.finished && self.expanded < until {
            let Some(Reverse((score, key, i))) = self.work.board.open.pop() else {
                self.finished = true;
                break;
            };
            let mark = &mut self.work.board.marks[i as usize];
            if mark.closed {
                continue;
            }
            if i == GOAL {
                mark.closed = true;
                (self.found, self.finished) = (true, true);
                break;
            }
            let spot = Spot::of_key(key);
            let estimate = octile(spot.i - self.goal.i, spot.k - self.goal.k);
            let cost = mark.cost;
            if score > cost.saturating_add(estimate) {
                continue;
            }
            mark.closed = true;
            self.expanded += 1;
            if self.best.is_none_or(|(h, k, _)| (estimate, key) < (h, k)) {
                self.best = Some((estimate, key, i));
            }
            if !self.work.board.is_stray(i) {
                self.expand(asked, land, walk, spot, i, cost);
            }
        }
        if self.expanded >= self.limits.nodes {
            self.finished = true;
        }
    }

    /// Every way on from mark `i` (reached for `cost`), the entrance `spot`: to the others of its tile,
    /// across its side, and to the goal, if that is in it.
    fn expand(&mut self, asked: Asked, land: &mut Land, walk: &mut Walk, spot: Spot, i: u32, cost: u32) {
        let Work { board, goal: goal_field, .. } = &mut self.work;
        let place = land.at(asked, spot.i, spot.k);
        let layer = land.layers[place].clone();
        let first = board.first(&layer);
        let e = (i - first) as usize;
        for (j, &c) in (first..).zip(layer.out(e, walk)) {
            if c != NOWHERE {
                board.relax(j, cost.saturating_add(c), i, Via::Inside);
            }
        }
        for cross in layer.across(e) {
            let floor = Spot::of_key(cross.to);
            if !board.looks_at(floor) {
                continue;
            }
            let beside = land.at(asked, floor.i, floor.k);
            let beside = &land.layers[beside];
            let entrance = beside.tile.floor_of(floor).and_then(|f| beside.node(f));
            let to = match entrance {
                Some(e) => board.first(beside) + e as u32,
                None => board.stray(cross.to),
            };
            board.relax(to, cost.saturating_add(cross.cost), i, Via::Across(cross.link));
        }
        if layer.tile.coord == asked.mesh.config.tile_of(self.goal.i, self.goal.k) {
            let d = goal_field.cost(layer.nodes[e] as usize);
            if d != NOWHERE {
                board.relax(GOAL, cost.saturating_add(d), i, Via::Goal);
            }
        }
    }

    /// What it found, as a path.
    pub(crate) fn wrap_up(
        &mut self,
        asked: Asked,
        land: &mut Land,
        walk: &mut Walk,
        cells: &mut Vec<(Spot, Link)>,
    ) -> Path {
        let expanded = self.expanded;
        if let Some(path) = self.ready.take() {
            return Path { expanded, ..path };
        }
        cells.clear();
        cells.push((self.start, Link::Walk));
        let mut chain = std::mem::take(&mut self.work.chain);
        chain.clear();
        let mut at = if self.found { GOAL } else { self.best.map_or(NOWHERE, |b| b.2) };
        if at == NOWHERE {
            self.towards(asked, land, cells);
        }
        while at != NOWHERE {
            chain.push(at);
            at = self.work.board.marks[at as usize].from;
        }
        let mut ask = Ask::new(self.limits.refine, asked.mesh.config.cell, self.limits.corners);
        let (mut prev, mut all) = (None, true);
        let mut enough = None;
        for &next in chain.iter().rev() {
            enough = ask.enough(land, asked, cells);
            all = enough.is_none() && self.work_out(asked, land, walk, prev, next, cells);
            if !all {
                break;
            }
            prev = Some(next);
        }
        self.work.chain = chain;
        let path = match enough {
            Some(corners) => Path { corners, whole: self.found, expanded: 0 },
            None => {
                let to_goal = self.found && all;
                land.pulled(asked, cells, self.limits.corners, self.goal, self.to, to_goal, self.found)
            }
        };
        Path { expanded, ..path }
    }

    /// Nothing beyond the start's tile reached: the way to its floor nearest the goal, onto `cells`.
    fn towards(&self, asked: Asked, land: &mut Land, cells: &mut Vec<(Spot, Link)>) {
        let place = land.at(asked, self.start.i, self.start.k);
        let (layer, field) = (&*land.layers[place], &self.work.start);
        let near = (0..layer.tile.floors.len()).filter(|&f| field.cost(f) != NOWHERE).min_by_key(|&f| {
            let at = layer.tile.spot(f);
            octile(at.i - self.goal.i, at.k - self.goal.k)
        });
        if let Some(f) = near {
            field.trace(layer, f, cells);
        }
    }

    /// Work out the columns from mark `prev` (none: the start) to `next`, onto `cells`: whether they were
    /// all found.
    fn work_out(
        &self,
        asked: Asked,
        land: &mut Land,
        walk: &mut Walk,
        prev: Option<u32>,
        next: u32,
        cells: &mut Vec<(Spot, Link)>,
    ) -> bool {
        let marks = &self.work.board.marks;
        let mark = marks[next as usize];
        let a = prev.map_or(self.start, |prev| Spot::of_key(marks[prev as usize].key));
        match mark.via {
            Via::Across(link) => cells.push((Spot::of_key(mark.key), link)),
            Via::Inside => {
                let place = land.at(asked, a.i, a.k);
                let layer: &Layer = &land.layers[place];
                let ends = layer.tile.floor_of(a).zip(layer.tile.floor_of(Spot::of_key(mark.key)));
                let Some((from, to)) = ends else { return false };
                match prev {
                    None => self.work.start.trace(layer, to, cells),
                    Some(_) if walk.route(layer, from, to) => walk.field.trace(layer, to, cells),
                    Some(_) => return false,
                }
            }
            Via::Goal => {
                let place = land.at(asked, self.goal.i, self.goal.k);
                let layer: &Layer = &land.layers[place];
                let Some(from) = layer.tile.floor_of(a) else { return false };
                let end = self.work.goal.follow(layer, from, cells);
                return Some(end) == layer.tile.floor_of(self.goal);
            }
        }
        true
    }
}

impl Board {
    /// Whether every tile on it is the same tile now.
    pub fn stands(&self, asked: Asked, land: &mut Land) -> bool {
        self.patches.iter().all(|p| land.tile(asked, p.coord).id == p.id)
    }
}
