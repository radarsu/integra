//! The cheapest ways inside one tile ([`Field`]): from a floor or to one, over the moves of a layer.
//!
//! **Buckets, not a heap.** No move costs less than [`STRAIGHT`], so floors whose costs lie closer together
//! than that cannot better one another: taken a bucket of [`WIDTH`] at a time, in any order within it,
//! every floor's cost is its last when its turn comes (Denardo and Fox 1979, after Dial 1969). And no move
//! costs more than [`Move::MOST`], so a ring of buckets holds all that is ever waiting: putting a floor in
//! and taking the next one out are a few steps each, however many wait.

use crate::layer::{Layer, Move, STRAIGHT, octile};
use crate::profile::Link;
use crate::{NOWHERE, Spot};
use std::cmp::Reverse;
use std::collections::BinaryHeap;

/// Every window floor's cost from where a walk set out (or to where it leads), over how it was reached (or
/// goes on): what the move from the floor before (to the one after) cost, the dearer the less, then that floor,
/// then which link it was ([`Move::how`]; 0: it set out from here). Of the ways that cost the same the least number is kept, so
/// it is the same way whatever order they were found in: the one through the floor nearest the start, the
/// lowest of those. All ones: not reached.
#[derive(Default)]
pub(crate) struct Field(Vec<u64>);

impl Field {
    /// What `f` costs, [`NOWHERE`] if it is not reached.
    #[inline]
    pub fn cost(&self, f: usize) -> u32 {
        (self.0[f] >> 32) as u32
    }

    /// The floor before (or after) `f`, and how it is got from (or to) there; none where it set out.
    #[inline]
    pub fn beside(&self, f: usize) -> Option<(usize, Link)> {
        onward(self.0[f] as u32)
    }

    /// The floors of `layer` from where the walk set out to window floor `f`, each after the first with how it
    /// is reached, onto `cells`.
    pub fn trace(&self, layer: &Layer, f: usize, cells: &mut Vec<(Spot, Link)>) {
        let first = cells.len();
        let mut at = f;
        while let Some((before, link)) = self.beside(at) {
            cells.push((layer.tile.spot(at), link));
            at = before;
        }
        cells[first..].reverse();
    }

    /// From window floor `f` on to where this field leads, each floor with how it is reached, onto `cells`:
    /// the floor it ends on.
    pub fn follow(&self, layer: &Layer, f: usize, cells: &mut Vec<(Spot, Link)>) -> usize {
        let mut at = f;
        while let Some((next, link)) = self.beside(at) {
            cells.push((layer.tile.spot(next), link));
            at = next;
        }
        at
    }

    /// How every floor goes on ([`onward`]), without what it costs.
    pub fn ways(&self) -> Box<[u32]> {
        self.0.iter().map(|&at| if at == u64::MAX { 0 } else { at as u32 }).collect()
    }
}

/// The floor and the link in a way kept with a cost ([`Field`]).
#[inline]
pub(crate) fn onward(how: u32) -> Option<(usize, Link)> {
    (how != 0 && how != u32::MAX).then_some(((how >> 2 & 0xFFFF) as usize, Link::from_u8((how & 3) as u8)))
}

/// How wide a bucket is, as a shift, and how many there are.
const WIDTH: u32 = 6;
const RING: usize = 512;
const _: () = assert!(1 << WIDTH <= STRAIGHT && (Move::MOST >> WIDTH) + 2 <= RING as u32);

/// Floors waiting their turn, by cost.
struct Ring {
    /// The first of each bucket's, in `waiting`, where its bit in `full` is set.
    heads: [u32; RING],
    full: [u64; RING / 64],
    /// Each its cost, the floor, and the next of its bucket ([`NOWHERE`]: none).
    waiting: Vec<(u32, u32, u32)>,
    /// The bucket being emptied, and what is left of it.
    now: u32,
    next: u32,
    /// Floors set out from, the dearest first: they may lie further apart than the ring reaches.
    seeds: Vec<(u32, u32)>,
}

impl Default for Ring {
    fn default() -> Ring {
        let (heads, full) = ([NOWHERE; RING], [0; RING / 64]);
        Ring { heads, full, waiting: Vec::new(), now: 0, next: NOWHERE, seeds: Vec::new() }
    }
}

impl Ring {
    fn clear(&mut self) {
        self.full = [0; RING / 64];
        self.waiting.clear();
        self.next = NOWHERE;
        self.now = 0;
        self.seeds.clear();
    }

    #[inline]
    fn push(&mut self, cost: u32, floor: u32) {
        let b = (cost >> WIDTH) as usize % RING;
        let (word, bit) = (&mut self.full[b / 64], 1u64 << (b % 64));
        let next = if *word & bit == 0 { NOWHERE } else { self.heads[b] };
        *word |= bit;
        self.heads[b] = self.waiting.len() as u32;
        self.waiting.push((cost, floor, next));
    }

    #[inline]
    fn pop(&mut self) -> Option<(u32, u32)> {
        if self.next == NOWHERE {
            self.turn()?;
        }
        let (cost, floor, next) = self.waiting[self.next as usize];
        self.next = next;
        Some((cost, floor))
    }

    /// On to the next bucket with anything in it.
    fn turn(&mut self) -> Option<()> {
        // The first full one after the one just emptied, all the way round.
        let from = (self.now as usize + 1) % RING;
        let ahead = (0..=self.full.len()).find_map(|k| {
            let w = (from / 64 + k) % self.full.len();
            let part = match k {
                0 => self.full[w] & (!0 << (from % 64)),
                _ => self.full[w],
            };
            let b = w * 64 + part.trailing_zeros() as usize;
            (part != 0).then(|| self.now + 1 + ((b + RING - from) % RING) as u32)
        });
        let seed = self.seeds.last().map(|&(cost, _)| cost >> WIDTH);
        let now = match (ahead, seed) {
            (Some(a), Some(b)) => a.min(b),
            (a, b) => a.or(b)?,
        };
        while let Some((cost, floor)) = self.seeds.pop_if(|s| s.0 >> WIDTH == now) {
            self.push(cost, floor);
        }
        let b = now as usize % RING;
        self.now = now;
        self.next = self.heads[b];
        self.full[b / 64] &= !(1 << (b % 64));
        Some(())
    }
}

/// A walk over floors: what it has found, and the floors still to look at. Emptied and filled again
/// without allocating.
#[derive(Default)]
pub(crate) struct Walk {
    pub field: Field,
    ring: Ring,
    /// For a walk aimed at one floor: by what the whole way costs at least, then the lowest.
    open: BinaryHeap<Reverse<(u32, u32)>>,
}

impl Walk {
    /// Set out afresh over `n` floors.
    pub fn begin(&mut self, n: usize) {
        self.field.0.clear();
        self.field.0.resize(n, u64::MAX);
        self.ring.clear();
        self.open.clear();
    }

    /// Set out from window floor `f` too, `cost` already paid, if the profile stands there and it was not
    /// cheaper.
    pub fn set_out(&mut self, layer: &Layer, f: usize, cost: u32) {
        if layer.passable(f) && cost < self.field.cost(f) {
            self.field.0[f] = u64::from(cost) << 32;
            let at = self.ring.seeds.partition_point(|s| s.0 >= cost);
            self.ring.seeds.insert(at, (cost, f as u32));
        }
    }

    /// Reach `to` by `m` from `f`, `cost` paid in all, if there was no better way to it.
    #[inline]
    fn reach(&mut self, to: usize, m: Move, f: usize, cost: u32) {
        let known = &mut self.field.0[to];
        let way = u64::from(cost) << 32 | u64::from(m.how(f));
        if way < *known {
            let cheaper = cost < (*known >> 32) as u32;
            *known = way;
            if cheaper {
                self.ring.push(cost, to as u32);
            }
        }
    }

    /// Go on from every floor set out from, over the core, until every entrance is found.
    pub fn forth(&mut self, layer: &Layer) {
        let mut left = layer.nodes.len();
        while let Some((d, f)) = self.ring.pop() {
            let f = f as usize;
            if d > self.field.cost(f) {
                continue;
            }
            if layer.node(f).is_some() {
                left -= 1;
                if left == 0 {
                    return;
                }
            }
            layer.each_out(f, |m| self.reach(m.floor(), m, f, d.saturating_add(m.cost())));
        }
    }

    /// Go back from every floor set out from, over the core, by the moves that lead into each: until every
    /// entrance is found (or, for `all`, every floor).
    pub fn back(&mut self, layer: &Layer, all: bool) {
        let mut left = layer.nodes.len();
        while let Some((d, f)) = self.ring.pop() {
            let f = f as usize;
            if d > self.field.cost(f) {
                continue;
            }
            if !all && layer.node(f).is_some() {
                left -= 1;
                if left == 0 {
                    return;
                }
            }
            for m in layer.each_in(f).iter().filter(|m| !m.outside) {
                self.reach(m.by.floor(), m.by, f, d.saturating_add(m.by.cost()));
            }
        }
    }

    /// Find the cheapest way inside the core from window floor `from` to `to` (A*, octile distance in
    /// columns, ties by floor): whether there is one.
    pub fn route(&mut self, layer: &Layer, from: usize, to: usize) -> bool {
        if !layer.passable(from) || !layer.passable(to) {
            return false;
        }
        let floors = &layer.tile.floors;
        let goal = &floors[to];
        let ahead = |f: usize| {
            let at = &floors[f];
            octile(i32::from(at.u) - i32::from(goal.u), i32::from(at.v) - i32::from(goal.v))
        };
        self.begin(floors.len());
        self.field.0[from] = 0;
        self.open.push(Reverse((ahead(from), from as u32)));
        while let Some(Reverse((score, f))) = self.open.pop() {
            let f = f as usize;
            let d = self.field.cost(f);
            if score > d.saturating_add(ahead(f)) {
                continue;
            }
            if f == to {
                return true;
            }
            layer.each_out(f, |m| {
                let (g, cost) = (m.floor(), d.saturating_add(m.cost()));
                if cost < self.field.cost(g) {
                    self.field.0[g] = u64::from(cost) << 32 | u64::from(m.how(f));
                    self.open.push(Reverse((cost.saturating_add(ahead(g)), g as u32)));
                }
            });
        }
        false
    }
}
