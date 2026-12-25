//! Flow fields: from every floor within a reach of one goal, which way to go to get there the
//! cheapest way, worked out once for everyone bound for it instead of a path each ([`Flow`]: fine,
//! for a goal near; a whole map's is a [`Beacon`](crate::Beacon)'s).

use crate::query::Query;
use crate::tile::Tile;
use crate::{Desk, NOWHERE, Spot};
use integra_kernel::math::Vec3;
use integra_math::grid::{Coord, Grid};
use std::cmp::Reverse;
use std::collections::BinaryHeap;

/// Which way to go from each floor reached, towards one goal ([`Query::flow`]). Kept by whoever asks
/// for it, and used again for the next.
#[derive(Clone, Debug, Default)]
pub struct Flow {
    goal: Option<Spot>,
    reached: usize,
    /// The tiles it reaches into, by coordinates and in the order they came.
    there: Grid,
    sheets: Vec<Sheet>,
    /// Every sheet's columns' first floors (`Tile::starts`), one sheet after another, and its floors' ways.
    starts: Vec<u32>,
    ways: Vec<Onward>,
    /// Floors to look at by what is left from them, then by key, each with its place in `ways`.
    open: BinaryHeap<Reverse<(u32, u64, u32)>>,
}

/// A tile's floors in a flow: where its columns' and its floors' places begin, and where its window does.
#[derive(Clone, Debug)]
struct Sheet {
    starts: usize,
    ways: usize,
    origin: Coord,
    width: i32,
}

/// The column a floor moves to next, and what is left to pay ([`NOWHERE`]: not reached).
#[derive(Clone, Copy, Debug)]
struct Onward {
    left: u32,
    du: i8,
    dv: i8,
}

impl Flow {
    /// Whether it reaches anything at all.
    pub fn is_empty(&self) -> bool {
        self.reached == 0
    }

    /// How many floors it reaches.
    pub fn len(&self) -> usize {
        self.reached
    }

    fn clear(&mut self) {
        self.goal = None;
        self.reached = 0;
        self.there.clear();
        self.sheets.clear();
        self.starts.clear();
        self.ways.clear();
        self.open.clear();
    }

    /// Where the ways of `tile`'s floors begin, which is given a sheet for them if it has none.
    #[inline]
    fn sheet(&mut self, tile: &Tile) -> usize {
        if let Some(s) = self.there.get(tile.coord) {
            return self.sheets[s as usize].ways;
        }
        let ways = self.ways.len();
        self.there.insert(tile.coord, self.sheets.len() as u32);
        self.sheets.push(Sheet { starts: self.starts.len(), ways, origin: tile.origin, width: tile.width });
        self.starts.extend_from_slice(&tile.starts);
        self.ways.resize(ways + tile.floors.len(), Onward { left: NOWHERE, du: 0, dv: 0 });
        ways
    }

    /// Which way (flat, unit) to go from `at` (an agent's feet) as `query`, which made it, walks, and what
    /// is left to pay to the goal: `None` where it reaches no floor `at` stands on, or `at` is on
    /// the goal.
    pub fn way(&self, query: &Query, at: Vec3) -> Option<(Vec3, u32)> {
        let (asked, mut desk) = query.work();
        let spot = desk.land.locate(asked, at, 0.0)?;
        if Some(spot) == self.goal {
            return None;
        }
        let sheet = &self.sheets[self.there.get(asked.mesh.config.tile_of(spot.i, spot.k))? as usize];
        let c = sheet.starts + ((spot.k - sheet.origin.1) * sheet.width + spot.i - sheet.origin.0) as usize;
        let f = self.starts[c] + u32::from(spot.n);
        let on = (f < self.starts[c + 1]).then(|| self.ways[sheet.ways + f as usize])?;
        (on.left != NOWHERE).then(|| (Vec3::new(f32::from(on.du), 0.0, f32::from(on.dv)).normalize_or_zero(), on.left))
    }
}

impl Query<'_> {
    /// The flow towards `goal` (a floor's point) from every floor within `reach` metres of it
    /// across (in rings of columns), at most `most` floors, into `flow`: Dijkstra outwards from the goal
    /// over the moves into each floor, ties by cost then floor.
    pub fn flow(&self, goal: Vec3, reach: f32, most: usize, flow: &mut Flow) {
        flow.clear();
        let (asked, mut desk) = self.work();
        let Desk { land, .. } = &mut *desk;
        let Some(g) = land.locate(asked, goal, 1.0) else { return };
        flow.goal = Some(g);
        let rings = (reach / self.cell()).ceil() as i32;
        let home = land.at(asked, g.i, g.k);
        let tile = &land.layers[home].tile;
        let first = flow.sheet(tile) + tile.floor_of(g).expect("located");
        flow.ways[first].left = 0;
        flow.open.push(Reverse((0, g.key(), first as u32)));
        while let Some(Reverse((d, key, place))) = flow.open.pop() {
            if flow.ways[place as usize].left < d {
                continue;
            }
            if flow.reached >= most {
                break;
            }
            let here = Spot::of_key(key);
            let at = land.at(asked, here.i, here.k);
            let sheet = flow.sheet(&land.layers[at].tile);
            let count = land.layers[at].each_in(place as usize - sheet).len();
            for n in 0..count {
                let layer = &land.layers[at];
                let m = layer.each_in(place as usize - sheet)[n];
                let left = d.saturating_add(m.by.cost());
                let mut from = sheet + m.by.floor();
                // A floor of the core is in this tile's own sheet; another's is looked up in its own.
                if !m.outside && flow.ways[from].left <= left {
                    continue;
                }
                let s = layer.tile.spot(m.by.floor());
                if (s.i - g.i).abs() > rings || (s.k - g.k).abs() > rings {
                    continue;
                }
                if m.outside {
                    let beside = land.at(asked, s.i, s.k);
                    let tile = &land.layers[beside].tile;
                    let Some(f) = tile.floor_of(s) else { continue };
                    from = flow.sheet(tile) + f;
                    if flow.ways[from].left <= left {
                        continue;
                    }
                }
                flow.reached += usize::from(flow.ways[from].left == NOWHERE);
                let (du, dv) = ((here.i - s.i).signum() as i8, (here.k - s.k).signum() as i8);
                flow.ways[from] = Onward { left, du, dv };
                flow.open.push(Reverse((left, s.key(), from as u32)));
            }
        }
    }
}
