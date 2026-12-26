//! Flow over the entrances ([`Beacon`]): from every entrance that reaches one goal, however far (a camp,
//! a shrine across a whole battlefield), what is left to pay to get there the cheapest way and the next
//! entrance on it, worked out once for everyone bound for it, where a fine [`Flow`](crate::Flow) over
//! every floor would be hundreds of thousands of them. The floors between are worked out a tile at a
//! time, the first time an agent in that tile asks ([`Query::lead`]), and kept with it.

use crate::board::{Board, GOAL, Mark, Via};
use crate::field::{Walk, onward};
use crate::layer::Layer;
use crate::line::Ask;
use crate::profile::{Link, Profile};
use crate::query::{Corner, Path, Query};
use crate::search::Limits;
use crate::{Asked, Desk, Land, Map, NOWHERE, Spot};
use integra_kernel::math::Vec3;
use integra_math::grid::{Coord, FOUR};
use std::cmp::Reverse;
use std::sync::{Arc, Mutex};

/// The way to one goal from everywhere round it ([`Query::beacon`]).
pub struct Beacon {
    /// The goal asked for, and who walks to it.
    to: Vec3,
    profile: Profile,
    /// The goal's floor, if it has one.
    goal: Option<Spot>,
    /// Every tile it read, and what is left to pay from each of their entrances and the next one on the
    /// way (the goal: [`GOAL`]).
    board: Board,
    /// How many entrances it leads from: those closed. The others were still being found when it had
    /// enough, and lead nowhere.
    settled: usize,
    /// Each tile's floors' way on, found when first asked ([`Beacon::within`]).
    tiles: Mutex<Map<Coord, Arc<Within>>>,
}

/// A beacon's way on from every floor of one tile's core: the tile it was found in (`Tile::id`), and
/// per window floor the next one on the cheapest way out of it towards the goal (or to the goal, if it
/// is there), as [`onward`] reads it.
struct Within {
    id: u64,
    ways: Box<[u32]>,
}

impl Beacon {
    /// The goal it leads to, as asked for.
    pub fn goal(&self) -> Vec3 {
        self.to
    }

    /// Who it leads.
    pub fn profile(&self) -> &Profile {
        &self.profile
    }

    /// Whether it leads from anywhere at all.
    pub fn is_empty(&self) -> bool {
        self.settled == 0
    }

    /// How many entrances it leads from.
    pub fn len(&self) -> usize {
        self.settled
    }

    /// The way on from every floor of the core of `layer`: the cheapest way into the tile's entrances that
    /// leave it at once (each costing what is left from it) and into `goal`, if it is there
    /// (Dijkstra into them all), found the first time it is asked and kept for as long as the tile is
    /// the same.
    fn within(&self, layer: &Layer, walk: &mut Walk, goal: Spot) -> Arc<Within> {
        let tile = &*layer.tile;
        let kept = self.tiles.lock().expect("no panic holds it").get(&tile.coord).filter(|w| w.id == tile.id).cloned();
        kept.unwrap_or_else(|| {
            walk.begin(tile.floors.len());
            for (&f, &key) in layer.nodes.iter().zip(&layer.keys) {
                if let Some(Mark { via: Via::Across(_), cost, .. }) = self.board.settled(tile.coord, key) {
                    walk.set_out(layer, f as usize, *cost);
                }
            }
            if let Some(f) = tile.floor_of(goal).filter(|&f| layer.on_core(f)) {
                walk.set_out(layer, f, 0);
            }
            walk.back(layer, true);
            let within = Arc::new(Within { id: tile.id, ways: walk.field.ways() });
            self.tiles.lock().expect("no panic holds it").insert(tile.coord, within.clone());
            within
        })
    }
}

impl Query<'_> {
    /// The beacon towards `goal` (a floor's point) from every entrance within `reach` metres of
    /// it across (in rings of columns) that reaches it, at most `most` entrances: Dijkstra
    /// outwards from the goal over the ways into each entrance (inside its tile; across a side, from
    /// the entrances of the tiles beside it), ties by cost then entrance. It builds every tile it
    /// reaches, once.
    pub fn beacon(&self, goal: Vec3, reach: f32, most: usize) -> Beacon {
        let mut beacon = Beacon {
            to: goal,
            profile: *self.profile(),
            goal: None,
            board: Board::default(),
            settled: 0,
            tiles: Mutex::default(),
        };
        let (asked, mut desk) = self.work();
        let Desk { land, walk, .. } = &mut *desk;
        let Some(g) = land.locate(asked, goal, 1.0) else { return beacon };
        beacon.goal = Some(g);
        let board = &mut beacon.board;
        board.wipe(g, g, (reach / self.cell()).ceil() as i32, None);
        let place = land.at(asked, g.i, g.k);
        let home = &*land.layers[place];
        walk.begin(home.tile.floors.len());
        walk.set_out(home, home.tile.floor_of(g).expect("located"), 0);
        walk.back(home, false);
        for (e, &f) in (board.first(home)..).zip(&home.nodes) {
            let d = walk.field.cost(f as usize);
            if d != NOWHERE {
                board.relax(e, d, GOAL, Via::Goal);
            }
        }
        while let Some(Reverse((left, key, i))) = board.open.pop() {
            let mark = &mut board.marks[i as usize];
            if mark.closed || mark.cost < left {
                continue;
            }
            if beacon.settled >= most {
                break;
            }
            mark.closed = true;
            beacon.settled += 1;
            lead_in(asked, land, walk, Spot::of_key(key), i, left, board);
        }
        beacon
    }

    /// Find the ways out of every entrance `beacon` leads from (kept with its tile), which a search over
    /// the same ground asks for: all at once, ahead (as the ground loads), rather than an entrance at a
    /// time in the middle of the searches after it.
    pub fn ready(&self, beacon: &Beacon) {
        let (asked, mut desk) = self.work();
        let Desk { land, walk, .. } = &mut *desk;
        for mark in beacon.board.marks.iter().filter(|m| m.closed) {
            let spot = Spot::of_key(mark.key);
            let place = land.at(asked, spot.i, spot.k);
            let layer = &land.layers[place];
            if let Some(e) = layer.tile.floor_of(spot).and_then(|f| layer.node(f)) {
                layer.out(e, walk);
            }
        }
    }

    /// Whether `beacon` holds here as it was made: every tile it read is the same tile now, so
    /// making it again would make the same (a world whose navigation changed elsewhere).
    pub fn holds(&self, beacon: &Beacon) -> bool {
        let (asked, mut desk) = self.work();
        *self.profile() == beacon.profile && beacon.board.stands(asked, &mut desk.land)
    }

    /// The way from `from` (an agent's feet) along `beacon` (to its goal): straight where that
    /// is walked; else from floor to floor of each tile it crosses (the tile's way on, worked out
    /// once: [`Beacon::within`]) and across into the next, as far as `limits` refine, pulled into
    /// corners (`refine`, `corners`, `snap`; it searches nothing, so `nodes` and `room` are not
    /// asked). None where the beacon leads from nowhere it stands.
    pub fn lead(&self, beacon: &Beacon, from: Vec3, limits: Limits) -> Path {
        let (asked, mut desk) = self.work();
        let Desk { land, walk, cells, .. } = &mut *desk;
        let Some(goal) = beacon.goal else { return Path::default() };
        let Some(start) = land.locate(asked, from, limits.snap) else { return Path::default() };
        if start == goal || land.walkable(asked, start, goal, 0) {
            let corners = vec![Corner { at: land.end(asked, goal, beacon.to), link: Link::Walk }];
            return Path { corners, whole: true, expanded: 0 };
        }
        let most = limits.corners;
        let mut ask = Ask::new(limits.refine, self.cell(), most);
        cells.clear();
        cells.push((start, Link::Walk));
        let mut at = start;
        // However it goes, no further than every tile it read once.
        for _ in 0..beacon.board.patches.len() {
            let place = land.at(asked, at.i, at.k);
            let layer = land.layers[place].clone();
            let within = beacon.within(&layer, walk, goal);
            let Some(mut f) = layer.tile.floor_of(at) else { return Path::default() };
            while let Some((to, link)) = onward(within.ways[f]) {
                f = to;
                cells.push((layer.tile.spot(f), link));
                if let Some(corners) = ask.enough(land, asked, cells) {
                    return Path { corners, whole: true, expanded: 0 };
                }
            }
            let here = layer.tile.spot(f);
            if here == goal {
                return land.pulled(asked, cells, most, goal, beacon.to, true, true);
            }
            // Across into the next tile, or nowhere it leads from.
            let on = beacon.board.settled(layer.tile.coord, here.key());
            let Some(&Mark { via: Via::Across(link), from, .. }) = on else { break };
            at = Spot::of_key(beacon.board.marks[from as usize].key);
            cells.push((at, link));
            if let Some(corners) = ask.enough(land, asked, cells) {
                return Path { corners, whole: true, expanded: 0 };
            }
        }
        if cells.len() < 2 {
            return Path::default();
        }
        land.pulled(asked, cells, most, goal, beacon.to, false, false)
    }
}

/// Every way into mark `i` of `board`, the entrance `spot`, from which `left` is left to pay: from the others of
/// its tile, and across a side from the entrances of the four tiles beside it.
fn lead_in(asked: Asked, land: &mut Land, walk: &mut Walk, spot: Spot, i: u32, left: u32, board: &mut Board) {
    let place = land.at(asked, spot.i, spot.k);
    let layer = &*land.layers[place];
    let (coord, first) = (layer.tile.coord, board.first(layer));
    for (j, &c) in (first..).zip(layer.back((i - first) as usize, walk)) {
        if c != NOWHERE {
            board.relax(j, left.saturating_add(c), i, Via::Inside);
        }
    }
    for (di, dk) in FOUR {
        let side = land.over(asked, (coord.0 + di, coord.1 + dk));
        let side = &*land.layers[side];
        let first = board.first(side);
        for cross in side.crosses.iter().filter(|c| c.to == spot.key()) {
            board.relax(first + cross.node, left.saturating_add(cross.cost), i, Via::Across(cross.link));
        }
    }
}
