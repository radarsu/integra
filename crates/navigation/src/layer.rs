//! A tile as one profile walks it ([`Layer`]): which floors it stands on with room round it
//! (clearance), how it gets from a floor to its neighbours' (walking, a drop, a climb, a jump), and
//! the tile's entrances and the costs between them (the abstract graph the hierarchical search
//! walks).
//!
//! **Clearance** (Harabor and Botea's annotated grids). A floor's clearance is how many columns
//! out, counted in rings (Chebyshev), the nearest column is that would stop a body standing on it:
//! one with no floor near its feet with the room over it for the profile's height (a wall, a low
//! ceiling). A void or a drop stops nothing, and neither does the land's own slope for whoever
//! climbs it; a wall stops everyone, those who climb it too: it is climbed from beside it
//! ([`Layer::beyond`]), and two of them too close together are passed by nobody. A box `radius`
//! either way stands where the clearance is at least `radius / cell`, rounded up. Clearance is
//! counted no further than `Config::reach` rings, and only from columns within the tile's window,
//! which reaches that far and two columns more past the core: so the clearance of a column of the
//! core, and of the columns just outside it, is the same whichever tile's window it is counted in.
//!
//! **Squeezes.** The rounding of a grid lets a body through a gap up to a column and a bit narrower
//! than it is, and a gap just as wide is a poor way to be led by. A profile with a berth wider than
//! its radius ([`Profile::berth`]) goes through what is narrower than the berth (a floor it stands
//! on with less room than that, and no more a step aside: between two walls, never beside one) only
//! where every other way is far longer ([`SQUEEZE`] a column), and no straight line it walks cuts
//! through one its way went round.
//!
//! **Moves found once.** Every move from each floor stood on in the core and the ring of columns
//! round it (where it gets to the eight ways, how, and what it costs) is found as the layer is made
//! and packed in a word ([`Row`]); what a search, a line walk or a refinement asks after that is a
//! lookup. The same moves the other way round ([`Layer::into`]) are laid out the first time anything
//! asks what leads to a floor.
//!
//! **Entrances** (Botea, Müller and Schaeffer's HPA*). Along each side of the core, the columns
//! where the profile crosses to the next tile come in runs (each continuous with the one before on
//! both sides); a short run has one entrance in its middle, a long one two, near its ends. Both
//! tiles beside a side find the same runs from the same columns, so an entrance's floor on one
//! side is an entrance of the tile on the other. Between every two entrances of a tile, the cost
//! of the cheapest way inside its core is found the first time a search asks (Dijkstra from the
//! one it expands: [`Layer::out`]) and kept.

use crate::field::Walk;
use crate::profile::{Link, Profile};
use crate::source::surface;
use crate::tile::{Floor, Jump, Tile};
use crate::{Config, NOWHERE};
use integra_math::grid::Coord;
use std::sync::{Arc, OnceLock};

/// What a column's width costs to walk straight across, and diagonally. No move costs less than the first.
pub(crate) const STRAIGHT: u32 = 100;
pub(crate) const DIAGONAL: u32 = 141;
/// What going through a squeeze (see the module docs) costs on top, per column: as much as twenty
/// metres of open ground.
const SQUEEZE: u32 = 8000;

/// The eight neighbours of a column: the four straight ones first, each beside its opposite.
const AROUND: [Coord; 8] = [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (-1, 1), (1, -1), (-1, -1)];
/// The two straight ways beside each diagonal one (from the fifth of [`AROUND`] on): along x, along z.
const BESIDE: [(usize, usize); 4] = [(0, 2), (1, 2), (0, 3), (1, 3)];

/// Which of [`AROUND`] `(du, dv)` is.
pub(crate) fn direction(du: i32, dv: i32) -> usize {
    match (du > 0, dv > 0) {
        _ if dv == 0 => usize::from(du <= 0),
        _ if du == 0 => 2 + usize::from(dv <= 0),
        (right, on) => 4 + usize::from(!right) + 2 * usize::from(!on),
    }
}

/// The octile distance across `(di, dk)` columns, in costs: never more than the cheapest way.
#[inline]
pub(crate) fn octile(di: i32, dk: i32) -> u32 {
    let (a, b) = (di.unsigned_abs(), dk.unsigned_abs());
    a.max(b) * STRAIGHT + a.min(b) * (DIAGONAL - STRAIGHT)
}

/// A move from one floor to another: which (a window floor), how, and what it costs, in a word.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Move(u32);

impl Move {
    const NONE: Move = Move(NOWHERE);
    /// The most a move's cost is kept as.
    pub const MOST: u32 = (1 << 14) - 1;

    fn new(to: usize, link: Link, cost: u32) -> Move {
        Move(to as u32 | (link as u32) << 16 | cost.min(Move::MOST) << 18)
    }
    /// The move as what it came to is kept with a cost ([`crate::field`]): from floor `f`, the dearer the less.
    #[inline]
    pub fn how(self, f: usize) -> u32 {
        (self.0 & !0x3_FFFF).wrapping_neg() | (f as u32) << 2 | self.0 >> 16 & 3
    }
    #[inline]
    pub fn floor(self) -> usize {
        (self.0 & 0xFFFF) as usize
    }
    #[inline]
    pub fn link(self) -> Link {
        Link::from_u8((self.0 >> 16 & 3) as u8)
    }
    #[inline]
    pub fn cost(self) -> u32 {
        self.0 >> 18
    }
    /// Whether it is a move, and a walk.
    #[inline]
    pub fn walks(self) -> bool {
        self != Move::NONE && self.0 >> 16 & 3 == Link::Walk as u32
    }
    /// The same move, but for the floor it names: where it leads from.
    fn out_of(self, floor: usize) -> Move {
        Move(self.0 & !0xFFFF | floor as u32)
    }
}

/// The moves from one floor.
#[derive(Clone)]
pub(crate) struct Row {
    /// Each way of [`AROUND`] ([`Move::NONE`]: none).
    pub to: [Move; 8],
    /// The ways there is a move whose next column is in the core, a bit each, and [`JUMPS`].
    pub inside: u32,
    /// Which entrance the floor is ([`NOWHERE`]: none).
    pub node: u32,
    floor: u32,
}
/// In [`Row::inside`]: gaps are jumped from it.
const JUMPS: u32 = 256;

/// A way across a side of the core from an entrance: to a floor of the next tile (which that is
/// anywhere: `Spot::key`), how, and what it costs.
pub(crate) struct Cross {
    pub node: u32,
    pub to: u64,
    pub link: Link,
    pub cost: u32,
}

/// What leads to every floor stood on: to the floor of row `r`, `moves[starts[r]..starts[r + 1]]`.
pub(crate) struct Into {
    starts: Vec<u32>,
    moves: Vec<MoveIn>,
}

/// A move into a floor: from which (a window floor, and [`Move::floor`] of it), and whether that is outside
/// the core.
#[derive(Clone, Copy)]
pub(crate) struct MoveIn {
    pub by: Move,
    pub outside: bool,
}

/// The cheapest cost between an entrance and every other of its tile, found once.
type Costs = OnceLock<Box<[u32]>>;

/// A tile as one profile walks it (see the module docs).
pub(crate) struct Layer {
    pub tile: Arc<Tile>,
    profile: Profile,
    /// The clearance a floor needs for the profile to stand on it.
    need: u8,
    /// Every floor of the window's clearance (0: no room to stand there at all).
    clear: Vec<u8>,
    /// For a profile with a berth, whether each floor of the window is a squeeze (see the module
    /// docs); empty for one without.
    squeeze: Vec<bool>,
    /// The core's first and one-past-last column along each axis, in the window.
    core: [i32; 2],
    /// Every window floor's place in `rows` ([`NOWHERE`]: not stood on, or outside the core and its
    /// ring: its moves are found when asked).
    row: Vec<u32>,
    rows: Vec<Row>,
    into: OnceLock<Into>,
    /// The entrances' floors in the core, ascending, and which each is anywhere (`Spot::key`).
    pub nodes: Vec<u32>,
    pub keys: Vec<u64>,
    /// The ways across the sides, by entrance.
    pub crosses: Vec<Cross>,
    /// Per entrance, the cost of the cheapest way inside the core from it to each of them, and into
    /// it from each ([`NOWHERE`]: there is none).
    out: Vec<Costs>,
    back: Vec<Costs>,
}

impl Layer {
    pub fn new(config: &Config, tile: Arc<Tile>, profile: Profile) -> Layer {
        let rings = |width: f32| ((width / config.cell).ceil() as i32).clamp(1, config.reach as i32) as u8;
        let (need, wide) = (rings(profile.radius), rings(profile.berth));
        let (t, m) = (config.tile as i32, config.margin() as i32);
        let clear = clearance(&profile, &tile, config.reach as u8);
        let squeeze = if wide > need { squeezes(&profile, &tile, &clear, need, wide) } else { Vec::new() };
        let mut layer = Layer {
            tile,
            profile,
            need,
            clear,
            squeeze,
            core: [m, m + t],
            row: Vec::new(),
            rows: Vec::new(),
            into: OnceLock::new(),
            nodes: Vec::new(),
            keys: Vec::new(),
            crosses: Vec::new(),
            out: Vec::new(),
            back: Vec::new(),
        };
        layer.find_rows();
        layer.find_entrances();
        layer
    }

    /// Whether the profile stands on window floor `f`.
    #[inline]
    pub fn passable(&self, f: usize) -> bool {
        self.clear[f] >= self.need
    }

    /// Whether window floor `f` is a squeeze (see the module docs).
    #[inline]
    pub fn squeezes(&self, f: usize) -> bool {
        self.squeeze.get(f).is_some_and(|&s| s)
    }

    /// Whether window column `(u, v)` is in the core.
    #[inline]
    pub fn in_core(&self, u: i32, v: i32) -> bool {
        let [lo, hi] = self.core;
        u >= lo && u < hi && v >= lo && v < hi
    }

    /// Whether window floor `f` is on a column of the core.
    pub fn on_core(&self, f: usize) -> bool {
        let at = &self.tile.floors[f];
        self.in_core(i32::from(at.u), i32::from(at.v))
    }

    /// The moves from window floor `f`, one stood on in the core or its ring.
    #[inline]
    pub fn moves(&self, f: usize) -> &Row {
        &self.rows[self.row[f] as usize]
    }

    /// Which entrance window floor `f` is, if it is one.
    pub fn node(&self, f: usize) -> Option<usize> {
        let node = self.rows.get(self.row[f] as usize)?.node;
        (node != NOWHERE).then_some(node as usize)
    }

    /// The ways across from entrance `e`.
    pub fn across(&self, e: usize) -> impl Iterator<Item = &Cross> {
        let e = e as u32;
        self.crosses[self.crosses.partition_point(|c| c.node < e)..].iter().take_while(move |c| c.node == e)
    }

    /// From entrance `e`, the cost of the cheapest way inside the core to every one ([`NOWHERE`]: none).
    pub fn out(&self, e: usize, walk: &mut Walk) -> &[u32] {
        self.out[e].get_or_init(|| {
            walk.begin(self.tile.floors.len());
            walk.set_out(self, self.nodes[e] as usize, 0);
            walk.forth(self);
            self.nodes.iter().map(|&n| walk.field.cost(n as usize)).collect()
        })
    }

    /// Into entrance `e`, the cost of the cheapest way inside the core from every one ([`NOWHERE`]: none).
    pub fn back(&self, e: usize, walk: &mut Walk) -> &[u32] {
        self.back[e].get_or_init(|| {
            walk.begin(self.tile.floors.len());
            walk.set_out(self, self.nodes[e] as usize, 0);
            walk.back(self, false);
            self.nodes.iter().map(|&n| walk.field.cost(n as usize)).collect()
        })
    }

    /// Every move from window floor `f` inside the core: `each` told where, how and for what.
    #[inline]
    pub fn each_out(&self, f: usize, mut each: impl FnMut(Move)) {
        let r = self.row[f];
        if r == NOWHERE {
            // Outside the core and its ring (a drop landed there): its moves back into it, found now.
            let at = &self.tile.floors[f];
            for (d, (du, dv)) in AROUND.into_iter().enumerate() {
                if self.in_core(i32::from(at.u) + du, i32::from(at.v) + dv) {
                    self.find_move(f, d).into_iter().for_each(&mut each);
                }
            }
            return;
        }
        let row = &self.rows[r as usize];
        let mut ways = row.inside & 0xFF;
        while ways != 0 {
            each(row.to[ways.trailing_zeros() as usize]);
            ways &= ways - 1;
        }
        if row.inside & JUMPS != 0 {
            self.jumps(f).filter(|j| self.on_core(j.to as usize)).for_each(|j| each(leap(j)));
        }
    }

    /// Every move into window floor `f` of the core: `each` told from where, how and for what.
    #[inline]
    pub fn each_in(&self, f: usize) -> &[MoveIn] {
        let into = self.into.get_or_init(|| self.turned_round());
        let r = self.row[f] as usize;
        &into.moves[into.starts[r] as usize..into.starts[r + 1] as usize]
    }

    /// The gaps the profile jumps from window floor `f`.
    fn jumps(&self, f: usize) -> impl Iterator<Item = &Jump> {
        let jumps = &self.tile.jumps;
        let first = jumps.partition_point(|j| (j.from as usize) < f);
        jumps[first..].iter().take_while(move |j| j.from as usize == f).filter(|j| self.leaps(j))
    }

    /// Whether the profile jumps gap `j`.
    fn leaps(&self, j: &Jump) -> bool {
        (j.cells as f32 - 1.0) * self.tile.cell <= self.profile.jump
            && self.passable(j.to as usize)
            && self.passable(j.from as usize)
    }

    /// The move from window floor `f` to a floor of window column `(u, v)` beside it, whatever stands
    /// beside both. Of the floors there it stands on, the one it walks to with the least rise or
    /// fall; else the highest it drops to; else the lowest it climbs to.
    fn best(&self, f: usize, u: i32, v: i32, straight: bool) -> Option<Move> {
        let tile = &*self.tile;
        let a = &tile.floors[f];
        let dist = across(straight, tile.cell);
        let mut best: Option<(usize, Link, f32)> = None;
        for g in tile.column(tile.column_of(u, v)) {
            if !self.passable(g) {
                continue;
            }
            let b = &tile.floors[g];
            let Some(link) = classify(&self.profile, a, b, dist) else { continue };
            let dy = b.y - a.y;
            let better = match best {
                None => true,
                Some((_, than, _)) if link != than => link < than,
                Some((_, Link::Drop, by)) => dy > by,
                Some((_, _, by)) => dy.abs() < by.abs(),
            };
            if better {
                best = Some((g, link, dy));
            }
        }
        best.map(|(g, link, _)| {
            Move::new(g, link, price(a, &tile.floors[g], link, straight, tile.cell) + self.squeezing(g))
        })
    }

    /// What going onto window floor `g` costs on top for its being a squeeze.
    fn squeezing(&self, g: usize) -> u32 {
        if self.squeezes(g) { SQUEEZE } else { 0 }
    }

    /// Where the profile on window floor `f` gets to the way `d` of [`AROUND`], if it does, found now. A
    /// diagonal step is taken only where both columns beside it are walked to as well (no corner is
    /// cut).
    fn find_move(&self, f: usize, d: usize) -> Option<Move> {
        let at = &self.tile.floors[f];
        let (u, v) = (i32::from(at.u) + AROUND[d].0, i32::from(at.v) + AROUND[d].1);
        if !self.tile.in_window(u, v) {
            return None;
        }
        if d < 4 {
            return self.best(f, u, v, true).or_else(|| self.beyond(f, AROUND[d]));
        }
        let (x, z) = BESIDE[d - 4];
        let walks = |d: usize| self.find_move(f, d).is_some_and(Move::walks);
        if walks(x) && walks(z) { self.best(f, u, v, false) } else { None }
    }

    /// Where the profile on window floor `f` gets to up or down a wall the straight way `way`, when
    /// the column beside is too near the wall to stand in: the first floor it stands on further out,
    /// within its clearance's need and a column, more than a step lower or higher than `f`.
    /// - **Down** off a ledge (dropping, or climbing down what is too deep to drop), landing clear of
    ///   the wall under it.
    /// - **Up** a wall that rises from about its feet, for whoever climbs it, from as near it as its
    ///   body stands.
    ///
    /// Nothing between the two may be in the way: rising over the lower of them by more than a step,
    /// but high enough over the upper.
    fn beyond(&self, f: usize, way: Coord) -> Option<Move> {
        let (tile, p) = (&*self.tile, &self.profile);
        if !(p.drop > p.step || p.climbs(p.step)) {
            return None;
        }
        let a = &tile.floors[f];
        let beside = |k: i32| {
            let (u, v) = (i32::from(a.u) + way.0 * k, i32::from(a.v) + way.1 * k);
            tile.in_window(u, v).then(|| &tile.floors[tile.column(tile.column_of(u, v))])
        };
        // Over a ledge: the column beside has nothing from a step under its feet up to its head (an eave
        // over it is no ground).
        let ledge = beside(1)?.iter().all(|h| h.y < a.y - p.step || h.base >= a.y + p.height);
        let open = |k: i32, foot: f32, head: f32| {
            (1..k).all(|j| beside(j).is_some_and(|fs| fs.iter().all(|h| h.y <= foot + p.step || h.base >= head)))
        };
        for k in 2..=i32::from(self.need) + 1 {
            let (u, v) = (i32::from(a.u) + way.0 * k, i32::from(a.v) + way.1 * k);
            if !tile.in_window(u, v) {
                return None;
            }
            for g in tile.column(tile.column_of(u, v)).filter(|&g| self.passable(g)) {
                let b = &tile.floors[g];
                let (up, down) = (b.y - a.y, a.y - b.y);
                let link = if down > p.step {
                    let head = a.y + p.height;
                    let clear = ledge && b.y + b.room >= head && open(k, b.y, head);
                    let by = if down <= p.drop { Some(Link::Drop) } else { p.climbs(down).then_some(Link::Climb) };
                    by.filter(|_| clear)
                } else {
                    let head = b.y + p.height * 0.5;
                    let clear = up > p.step && b.base <= a.y + p.step && a.y + a.room >= head && open(k, a.y, head);
                    (clear && p.climbs(up)).then_some(Link::Climb)
                };
                if let Some(link) = link {
                    let cost = price(a, b, link, true, tile.cell) + (k as u32 - 1) * STRAIGHT;
                    return Some(Move::new(g, link, cost + self.squeezing(g)));
                }
            }
        }
        None
    }

    /// Every move from each floor stood on in the core and the ring round it: the straight ones first,
    /// then the diagonal ones (which ask the straight ones beside them).
    fn find_rows(&mut self) {
        let [lo, hi] = self.core;
        let tile = self.tile.clone();
        self.row = vec![NOWHERE; tile.floors.len()];
        self.rows.reserve(tile.floors.len());
        for v in lo - 1..hi + 1 {
            for u in lo - 1..hi + 1 {
                for f in tile.column(tile.column_of(u, v)) {
                    if self.passable(f) {
                        self.row[f] = self.rows.len() as u32;
                        let row = self.found_row(f, u, v);
                        self.rows.push(row);
                    }
                }
            }
        }
        self.rows.shrink_to_fit();
        if self.profile.jump > 0.0 {
            for j in &tile.jumps {
                if self.leaps(j) {
                    self.rows[self.row[j.from as usize] as usize].inside |= JUMPS;
                }
            }
        }
    }

    /// The moves from window floor `f`, in column `(u, v)`.
    fn found_row(&self, f: usize, u: i32, v: i32) -> Row {
        let mut row = Row { to: [Move::NONE; 8], inside: 0, node: NOWHERE, floor: f as u32 };
        for (d, (du, dv)) in AROUND.into_iter().enumerate() {
            let found = if d < 4 {
                self.find_move(f, d)
            } else {
                let (x, z) = BESIDE[d - 4];
                let beside = row.to[x].walks()
                    && (row.to[z].walks() || integra_kernel::fault!("navigation.diagonal_cuts_corner"));
                if beside { self.best(f, u + du, v + dv, false) } else { None }
            };
            if let Some(by) = found {
                row.to[d] = by;
                row.inside |= u32::from(self.in_core(u + du, v + dv)) << d;
            }
        }
        row
    }

    /// What leads to each floor stood on in the core and its ring: every move of its rows turned round, the
    /// jumps, and the ways up and down walls ([`Layer::beyond`]) from further out than the ring into the core.
    fn turned_round(&self) -> Into {
        let tile = &*self.tile;
        // The place in `rows` a move leads to, and the move.
        let mut found: Vec<(u32, MoveIn)> = Vec::with_capacity(self.rows.len() * 8);
        let mut lead = |from: usize, m: Move, outside: bool| {
            let to = self.row[m.floor()];
            if to != NOWHERE {
                found.push((to, MoveIn { by: m.out_of(from), outside }));
            }
        };
        for row in &self.rows {
            let from = row.floor as usize;
            let outside = !self.on_core(from);
            row.to.into_iter().filter(|&m| m != Move::NONE).for_each(|m| lead(from, m, outside));
            if row.inside & JUMPS != 0 {
                self.jumps(from).for_each(|j| lead(from, leap(j), outside));
            }
        }
        if self.profile.drop > self.profile.step || self.profile.climbs(self.profile.step) {
            let [lo, hi] = self.core;
            for (d, (du, dv)) in AROUND.into_iter().enumerate().take(4) {
                for out in 2..=i32::from(self.need) + 1 {
                    let fixed = if du + dv > 0 { lo - out } else { hi - 1 + out };
                    for p in lo..hi {
                        let c = if du != 0 { tile.column_of(fixed, p) } else { tile.column_of(p, fixed) };
                        for g in tile.column(c).filter(|&g| self.passable(g)) {
                            if let Some(m) = self.find_move(g, d) {
                                lead(g, m, true);
                            }
                        }
                    }
                }
            }
        }
        let mut starts = vec![0u32; self.rows.len() + 1];
        for (to, _) in &found {
            starts[*to as usize] += 1;
        }
        let mut end = 0;
        for start in &mut starts {
            end += *start;
            *start = end;
        }
        let mut moves = vec![MoveIn { by: Move::NONE, outside: false }; found.len()];
        for &(to, m) in found.iter().rev() {
            starts[to as usize] -= 1;
            moves[starts[to as usize] as usize] = m;
        }
        Into { starts, moves }
    }

    /// The tile's entrances along the four sides of its core (see the module docs).
    fn find_entrances(&mut self) {
        let [lo, hi] = self.core;
        // Each entrance: its floor inside, the floor across, and the move across (if any).
        let mut gates: Vec<(u32, u32, Option<Move>)> = Vec::new();
        for (d, (du, dv)) in AROUND.into_iter().enumerate().take(4) {
            let edge = if du + dv > 0 { hi - 1 } else { lo };
            // Runs of columns crossed at: at each place, the floor inside and the floor across.
            let mut runs: Vec<Vec<(u32, u32)>> = Vec::new();
            let mut open: Vec<usize> = Vec::new();
            for p in lo..hi {
                let (u, v) = if du != 0 { (edge, p) } else { (p, edge) };
                let mut still = Vec::new();
                for pair in self.pairs_across(u, v, d) {
                    let run = open.iter().copied().find(|&r| {
                        let last = runs[r].last().expect("runs begin with a place");
                        !still.contains(&r) && self.level(last.0, pair.0) && self.level(last.1, pair.1)
                    });
                    let run = run.unwrap_or_else(|| {
                        runs.push(Vec::new());
                        runs.len() - 1
                    });
                    runs[run].push(pair);
                    still.push(run);
                }
                open = still;
            }
            let mut gate = |(inside, out): (u32, u32)| {
                let m = self.moves(inside as usize).to[d];
                gates.push((inside, out, (m != Move::NONE && m.floor() == out as usize).then_some(m)));
            };
            for places in &runs {
                match places.len() {
                    n @ 0..10 => gate(places[n / 2]),
                    n => {
                        gate(places[1]);
                        gate(places[n - 2]);
                    }
                }
            }
        }
        gates.sort_by_key(|&(inside, out, _)| (inside, out));
        for (inside, out, way) in gates {
            if self.nodes.last() != Some(&inside) {
                self.rows[self.row[inside as usize] as usize].node = self.nodes.len() as u32;
                self.nodes.push(inside);
                self.keys.push(self.tile.spot(inside as usize).key());
            }
            let node = self.nodes.len() as u32 - 1;
            let to = self.tile.spot(out as usize).key();
            let known = self.crosses.last().is_some_and(|c| c.node == node && c.to == to);
            if let Some(way) = way.filter(|_| !known) {
                self.crosses.push(Cross { node, to, link: way.link(), cost: way.cost() });
            }
        }
        self.out = self.nodes.iter().map(|_| OnceLock::new()).collect();
        self.back = self.nodes.iter().map(|_| OnceLock::new()).collect();
    }

    /// The floors the profile crosses between, either way, at column `(u, v)` of a side whose way out is
    /// `d`, ascending: from the columns beside the side, and up and down a wall ([`Layer::beyond`]) from as
    /// far behind them as that reaches over it.
    fn pairs_across(&self, u: i32, v: i32, d: usize) -> Vec<(u32, u32)> {
        let tile = &*self.tile;
        let (du, dv) = AROUND[d];
        let floors = |k: i32| tile.column(tile.column_of(u + du * k, v + dv * k)).filter(|&f| self.passable(f));
        let mut pairs = Vec::new();
        for back in 0..=i32::from(self.need) {
            for f in floors(-back) {
                let m = self.moves(f).to[d];
                if m != Move::NONE && !self.on_core(m.floor()) {
                    pairs.push((f as u32, m.floor() as u32));
                }
            }
            for f in floors(1 + back) {
                // The way back: the ways come in pairs, each beside its opposite. (Past the ring, found now.)
                let m =
                    if back == 0 { self.moves(f).to[d ^ 1] } else { self.find_move(f, d ^ 1).unwrap_or(Move::NONE) };
                if m == Move::NONE || !self.on_core(m.floor()) {
                    continue;
                }
                let pair = (m.floor() as u32, f as u32);
                if !pairs.contains(&pair) {
                    pairs.push(pair);
                }
            }
        }
        pairs.sort_unstable();
        pairs
    }

    /// Whether floors `x` and `y`, of columns side by side, are walked between both ways.
    fn level(&self, x: u32, y: u32) -> bool {
        let (a, b) = (&self.tile.floors[x as usize], &self.tile.floors[y as usize]);
        let walks = |a, b| classify(&self.profile, a, b, self.tile.cell) == Some(Link::Walk);
        walks(a, b) && walks(b, a)
    }
}

/// Whether floor `f` is the top of a barrier ([`surface::BARRIER`]): no floor at all to anyone.
pub(crate) fn barrier(f: &Floor) -> bool {
    f.surface & surface::BARRIER != 0
}

/// How far a column `straight` beside another is, or diagonally, metres.
fn across(straight: bool, cell: f32) -> f32 {
    if straight { cell } else { cell * std::f32::consts::SQRT_2 }
}

/// How `p` gets from floor `a` to floor `b` of a column `dist` metres across, if it does: both with the
/// room for it (and neither a barrier's top), and between them a walk (no higher than a step, or up
/// the land no steeper than its slope), a drop, or a climb (up a wall that rises from about `a`'s
/// level, or down one).
fn classify(p: &Profile, a: &Floor, b: &Floor, dist: f32) -> Option<Link> {
    if a.room < p.height || b.room < p.height || barrier(a) || barrier(b) {
        return None;
    }
    let dy = b.y - a.y;
    let land = a.surface & b.surface & surface::LAND != 0;
    if dy > 0.0 {
        if (dy <= p.step || (land && dy <= p.slope * dist)) && a.y + a.room >= b.y + p.height {
            return Some(Link::Walk);
        }
        // A wall rising from about its feet, with room beside it to go up.
        let wall = b.base <= a.y + p.step && a.y + a.room >= b.y + p.height * 0.5;
        return (p.climbs(dy) && wall).then_some(Link::Climb);
    }
    let down = -dy;
    // Down through the other column's room from its own head's height.
    if b.y + b.room < a.y + p.height {
        return None;
    }
    if down <= p.step || (land && down <= p.slope * dist) {
        Some(Link::Walk)
    } else if down <= p.drop {
        Some(Link::Drop)
    } else if p.climbs(down) {
        Some(Link::Climb)
    } else {
        None
    }
}

/// What it costs to get from `a` to `b`, a column's width away (`straight`, else diagonally), by `link`.
fn price(a: &Floor, b: &Floor, link: Link, straight: bool, cell: f32) -> u32 {
    let across = if straight || integra_kernel::fault!("navigation.diagonal_cheap") { STRAIGHT } else { DIAGONAL };
    let rise = (b.y - a.y).abs() / cell;
    across
        + match link {
            Link::Walk => (rise * 20.0) as u32,
            Link::Drop => 100 + (rise * 25.0) as u32,
            Link::Climb => 100 + (rise * 120.0) as u32,
            Link::Jump => 300,
        }
}

/// The move that jumps gap `j`.
fn leap(j: &Jump) -> Move {
    Move::new(j.to as usize, Link::Jump, j.cells * STRAIGHT + 300)
}

/// Whether a body of `p` on `a` is not stopped by column `c` beside it, `dist` metres off: the column is
/// empty, or some floor of it is no higher than it steps (or drops away), or is the land's own slope and
/// one it walks or climbs, with the room over it. A barrier stops a body beside it as a wall does,
/// whatever its height, unless it lies lower than a step.
fn unstopped(p: &Profile, tile: &Tile, a: &Floor, c: usize, dist: f32) -> bool {
    let floors = &tile.floors[tile.column(c)];
    floors.is_empty()
        || floors.iter().any(|b| {
            if barrier(b) {
                return b.y < a.y - p.step;
            }
            let land = a.surface & b.surface & surface::LAND != 0;
            let rise = b.y - a.y;
            (rise <= p.step || (land && (rise <= p.slope * dist || p.climbs(rise))))
                && b.y + b.room >= a.y.max(b.y) + p.height
        })
}

/// Every floor's clearance (see the module docs): what stops a body is a column it could not stand
/// beside. Counted out from every stopped floor at once.
fn clearance(p: &Profile, tile: &Tile, reach: u8) -> Vec<u8> {
    let mut clear = vec![0u8; tile.floors.len()];
    let mut queue: Vec<u32> = Vec::new();
    for (f, a) in tile.floors.iter().enumerate() {
        if a.room < p.height || barrier(a) {
            continue;
        }
        let stopped =
            (0..8).any(|d| beside(tile, a, d).is_some_and(|c| !unstopped(p, tile, a, c, across(d < 4, tile.cell))));
        clear[f] = if stopped { 1 } else { reach };
        if stopped {
            queue.push(f as u32);
        }
    }
    let mut head = 0;
    while let Some(&f) = queue.get(head) {
        head += 1;
        let next = clear[f as usize] + 1;
        // They come out nearest first: past the last ring counted there is nothing nearer.
        if next >= reach {
            break;
        }
        let a = &tile.floors[f as usize];
        for d in 0..8 {
            let Some(c) = beside(tile, a, d) else { continue };
            for g in tile.column(c) {
                if clear[g] > next && classify(p, a, &tile.floors[g], across(d < 4, tile.cell)) == Some(Link::Walk) {
                    clear[g] = next;
                    queue.push(g as u32);
                }
            }
        }
    }
    clear
}

/// The window column the way `d` of [`AROUND`] from floor `a`, if there is one.
fn beside(tile: &Tile, a: &Floor, d: usize) -> Option<usize> {
    let (u, v) = (i32::from(a.u) + AROUND[d].0, i32::from(a.v) + AROUND[d].1);
    tile.in_window(u, v).then(|| tile.column_of(u, v))
}

/// Which floors are squeezes (see the module docs), of clearances `clear`: stood on (`need`), with less
/// room than the berth (`wide`), and none with as much a step away.
fn squeezes(p: &Profile, tile: &Tile, clear: &[u8], need: u8, wide: u8) -> Vec<bool> {
    let roomy = |a: &Floor, d: usize| {
        beside(tile, a, d).is_some_and(|c| {
            tile.column(c).any(|g| {
                clear[g] >= wide && classify(p, a, &tile.floors[g], across(d < 4, tile.cell)) == Some(Link::Walk)
            })
        })
    };
    let close = |(a, &c): (&Floor, &u8)| (need..wide).contains(&c) && !(0..8).any(|d| roomy(a, d));
    tile.floors.iter().zip(clear).map(close).collect()
}
