//! A walk over entrances ([`Board`]): what a search or a beacon knows of each entrance it has reached,
//! laid out tile by tile, and which it looks at next.

use crate::layer::{Layer, octile};
use crate::profile::Link;
use crate::{NOWHERE, Spot};
use integra_math::grid::{Coord, Grid};
use std::cmp::Reverse;
use std::collections::BinaryHeap;

/// What is known of an entrance (or, at 0, the goal) and what is still to be looked at. Emptied and
/// filled again without allocating.
#[derive(Default)]
pub(crate) struct Board {
    /// The tiles whose entrances have a place, by coordinates and in the order they came.
    there: Grid,
    pub patches: Vec<Patch>,
    pub marks: Vec<Mark>,
    /// The marks of floors ways lead across to that are no entrance of their own tile (its side was
    /// divided otherwise from the other): nothing leads on from them.
    strays: Vec<u32>,
    /// By score, then by key, each with its mark.
    pub open: BinaryHeap<Reverse<(u32, u64, u32)>>,
    /// The columns looked in, inclusive.
    low: Coord,
    high: Coord,
    /// Where the walk is bound for, if the entrances nearer it are to be looked at first.
    aim: Option<Spot>,
}

/// A tile on the board: which tile it was (`Tile::id`), and the first of its entrances' marks.
pub(crate) struct Patch {
    pub coord: Coord,
    pub id: u64,
    first: u32,
    count: u32,
}

/// An entrance: which it is (`Spot::key`), what it costs to get to ([`NOWHERE`]: not reached), from which
/// other mark ([`NOWHERE`]: from where the walk set out) and how, and whether that is the
/// cheapest way.
#[derive(Clone, Copy)]
pub(crate) struct Mark {
    pub key: u64,
    pub cost: u32,
    pub from: u32,
    pub via: Via,
    pub closed: bool,
}

/// How a mark is reached from the one before: inside one tile, across a side, or, the goal,
/// inside its tile.
#[derive(Clone, Copy)]
pub(crate) enum Via {
    Inside,
    Across(Link),
    Goal,
}

/// The goal's key, and its mark.
const GOAL_KEY: u64 = u64::MAX;
pub(crate) const GOAL: u32 = 0;

fn unreached(key: u64) -> Mark {
    Mark { key, cost: NOWHERE, from: NOWHERE, via: Via::Inside, closed: false }
}

impl Board {
    /// Start afresh, looking within `room` columns of the box round `a` and `b`, at the entrances nearer
    /// `aim` first, if there is one.
    pub fn wipe(&mut self, a: Spot, b: Spot, room: i32, aim: Option<Spot>) {
        self.there.clear();
        self.patches.clear();
        self.marks.clear();
        self.strays.clear();
        self.open.clear();
        self.low = (a.i.min(b.i).saturating_sub(room), a.k.min(b.k).saturating_sub(room));
        self.high = (a.i.max(b.i).saturating_add(room), a.k.max(b.k).saturating_add(room));
        self.aim = aim;
        self.marks.push(unreached(GOAL_KEY));
    }

    /// The mark of the first entrance of `layer`, which is given its place on the board if it has none.
    #[inline]
    pub fn first(&mut self, layer: &Layer) -> u32 {
        if let Some(p) = self.there.get(layer.tile.coord) {
            return self.patches[p as usize].first;
        }
        let (first, coord) = (self.marks.len() as u32, layer.tile.coord);
        self.there.insert(coord, self.patches.len() as u32);
        self.patches.push(Patch { coord, id: layer.tile.id, first, count: layer.keys.len() as u32 });
        self.marks.extend(layer.keys.iter().map(|&key| unreached(key)));
        first
    }

    /// The mark of the entrance `key` of the tile at `coord`, if it was reached the cheapest way.
    pub fn settled(&self, coord: Coord, key: u64) -> Option<&Mark> {
        let patch = &self.patches[self.there.get(coord)? as usize];
        let marks = &self.marks[patch.first as usize..(patch.first + patch.count) as usize];
        marks.iter().find(|m| m.key == key && m.closed)
    }

    /// The mark of `key`, a floor that is no entrance.
    pub fn stray(&mut self, key: u64) -> u32 {
        if let Some(&i) = self.strays.iter().find(|&&i| self.marks[i as usize].key == key) {
            return i;
        }
        let i = self.marks.len() as u32;
        self.strays.push(i);
        self.marks.push(unreached(key));
        i
    }

    /// Whether mark `i` is of a floor that is no entrance.
    pub fn is_stray(&self, i: u32) -> bool {
        self.strays.contains(&i)
    }

    /// Whether `spot` is within what is looked in.
    #[inline]
    pub fn looks_at(&self, spot: Spot) -> bool {
        spot.i >= self.low.0 && spot.i <= self.high.0 && spot.k >= self.low.1 && spot.k <= self.high.1
    }

    /// Look at mark `i` in its turn, reached for `cost` from mark `from` by `via`, unless it was reached as
    /// cheaply already or is outside what is looked in.
    #[inline]
    pub fn relax(&mut self, i: u32, cost: u32, from: u32, via: Via) {
        let mark = self.marks[i as usize];
        if mark.closed || mark.cost <= cost {
            return;
        }
        let mut ahead = 0;
        if i != GOAL {
            let at = Spot::of_key(mark.key);
            if !self.looks_at(at) {
                return;
            }
            ahead = self.aim.map_or(0, |aim| octile(at.i - aim.i, at.k - aim.k));
        }
        self.marks[i as usize] = Mark { key: mark.key, cost, from, via, closed: false };
        self.open.push(Reverse((cost.saturating_add(ahead), mark.key, i)));
    }
}
