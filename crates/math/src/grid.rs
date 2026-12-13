//! Sparse square grids: a few cells of an unbounded grid, named by integer coordinates, found by
//! their coordinates in constant time and walked by their neighbourhoods.
//!
//! [`Grid`] keeps, for each cell it holds, the caller's slot for it (its place in the caller's own
//! list), in blocks of [`BLOCK`]×[`BLOCK`] cells: one hash lookup finds a block, and a cell's
//! neighbours nearly always share its block ([`Grid::around`]). It keeps its storage when cleared,
//! so a grid laid again every so often allocates nothing once warm. [`depths`] counts how many
//! steps each cell of a set lies in from its edge, by a walk from every edge cell at once.
//! [`FOUR`] and [`EIGHT`] are the usual neighbourhoods.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

use crate::random::mix;

/// Cell coordinates: (column, row).
pub type Coord = (i32, i32);

/// The four cells sharing a side with one, as offsets.
pub const FOUR: [Coord; 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];

/// The eight cells round one, as offsets: its sides', then its corners'.
pub const EIGHT: [Coord; 8] = [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (1, -1), (-1, 1), (-1, -1)];

/// Cells per side of the blocks a [`Grid`] is kept in.
pub const BLOCK: i32 = 8;
const AREA: usize = (BLOCK * BLOCK) as usize;

/// A hasher for block coordinates: each written word folded in by [`mix`].
#[derive(Default)]
struct Folded(u64);

impl Hasher for Folded {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = mix(self.0 ^ b as u64);
        }
    }

    fn write_i32(&mut self, i: i32) {
        self.0 = mix(self.0 ^ i as u32 as u64);
    }
}

/// Which cells of a sparse grid are held, each with the caller's slot for it (see the module
/// docs).
#[derive(Clone, Debug, Default)]
pub struct Grid {
    /// Each block's first slot in `slots`, by block coordinates.
    blocks: HashMap<Coord, u32, BuildHasherDefault<Folded>>,
    /// [`AREA`] per block, row by row: the caller's slot, [`Grid::NONE`] where no cell is held.
    slots: Vec<u32>,
    len: usize,
}

/// A cell's block, and its place in it.
#[inline]
fn split((i, j): Coord) -> (Coord, usize) {
    let block = (i.div_euclid(BLOCK), j.div_euclid(BLOCK));
    (block, (j.rem_euclid(BLOCK) * BLOCK + i.rem_euclid(BLOCK)) as usize)
}

impl Grid {
    /// No slot: what [`Grid::slot`] answers for a cell not held.
    pub const NONE: u32 = u32::MAX;

    /// Hold no cell, keeping the storage.
    pub fn clear(&mut self) {
        self.blocks.clear();
        self.slots.clear();
        self.len = 0;
    }

    /// The cells held.
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Hold `at` with `slot` (anything but [`Grid::NONE`]), in place of any slot it had.
    pub fn insert(&mut self, at: Coord, slot: u32) {
        debug_assert_ne!(slot, Grid::NONE, "NONE is no slot");
        let (block, k) = split(at);
        let next = self.slots.len() as u32;
        let base = *self.blocks.entry(block).or_insert(next);
        if base == next {
            self.slots.resize(self.slots.len() + AREA, Grid::NONE);
        }
        let held = &mut self.slots[base as usize + k];
        if *held == Grid::NONE {
            self.len += 1;
        }
        *held = slot;
    }

    /// The slot of `at`, [`Grid::NONE`] if it is not held.
    #[inline]
    pub fn slot(&self, at: Coord) -> u32 {
        let (block, k) = split(at);
        self.blocks.get(&block).map_or(Grid::NONE, |&base| self.slots[base as usize + k])
    }

    /// The slot of `at`, if it is held.
    #[inline]
    pub fn get(&self, at: Coord) -> Option<u32> {
        let slot = self.slot(at);
        (slot != Grid::NONE).then_some(slot)
    }

    /// The slots of the cells `ways` away from `at` ([`Grid::NONE`] where none is held), in the
    /// order of `ways`: the blocks they lie in looked up once each.
    pub fn around<const N: usize>(&self, at: Coord, ways: &[Coord; N]) -> [u32; N] {
        let mut last: Option<(Coord, Option<u32>)> = None;
        ways.map(|(di, dj)| {
            let (block, k) = split((at.0 + di, at.1 + dj));
            let base = match last {
                Some((b, base)) if b == block => base,
                _ => {
                    let base = self.blocks.get(&block).copied();
                    last = Some((block, base));
                    base
                }
            };
            base.map_or(Grid::NONE, |base| self.slots[base as usize + k])
        })
    }
}

/// How many steps each of `cells` (held by `grid`, cell `i` with slot `i`) lies in from the
/// set's edge, into `out` (by slot): 0 for those `edge` says lie on it, and for the rest the
/// fewest steps through the set to one of them, each step one of `ways`; [`Grid::NONE`] for a
/// cell no edge cell reaches. The same answer whatever order the edge cells are found in.
pub fn depths(grid: &Grid, cells: &[Coord], ways: &[Coord], edge: impl Fn(usize) -> bool, out: &mut Vec<u32>) {
    out.clear();
    out.resize(cells.len(), Grid::NONE);
    let mut queue: Vec<u32> = Vec::with_capacity(cells.len());
    for (i, depth) in out.iter_mut().enumerate() {
        if edge(i) {
            *depth = 0;
            queue.push(i as u32);
        }
    }
    let mut head = 0;
    while let Some(&i) = queue.get(head) {
        head += 1;
        let (at, next) = (cells[i as usize], out[i as usize] + 1);
        for (di, dj) in ways {
            let n = grid.slot((at.0 + di, at.1 + dj));
            if n != Grid::NONE && out[n as usize] == Grid::NONE {
                out[n as usize] = next;
                queue.push(n);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_grid_finds_its_cells_by_coordinates_across_blocks() {
        let mut grid = Grid::default();
        let cells: Vec<Coord> = (-20..20).flat_map(|i| (-9..9).map(move |j| (i * 3, j * 5 - 1))).collect();
        for (k, &at) in cells.iter().enumerate() {
            grid.insert(at, k as u32);
        }
        assert_eq!(grid.len(), cells.len());
        for (k, &at) in cells.iter().enumerate() {
            assert_eq!(grid.get(at), Some(k as u32), "{at:?}");
            assert_eq!(grid.get((at.0 + 1, at.1)), None);
        }
        let way = [(1, 0), (-3, 0), (0, 5), (3, -5), (-61, 0)];
        for &at in &cells {
            let found = grid.around(at, &way);
            for (k, (di, dj)) in way.iter().enumerate() {
                assert_eq!(found[k], grid.slot((at.0 + di, at.1 + dj)));
            }
        }
        grid.insert(cells[0], 7);
        assert_eq!((grid.len(), grid.get(cells[0])), (cells.len(), Some(7)), "held again, not twice");
        grid.clear();
        assert!(grid.is_empty() && grid.get(cells[3]).is_none());
    }

    #[test]
    fn depths_count_the_fewest_steps_in_from_the_edge() {
        // A 7×5 block of cells and a lone one: the block's rim is its edge.
        let mut cells: Vec<Coord> = (0..7).flat_map(|i| (0..5).map(move |j| (i - 3, j - 2))).collect();
        cells.push((40, 40));
        let mut grid = Grid::default();
        for (k, &at) in cells.iter().enumerate() {
            grid.insert(at, k as u32);
        }
        let rim = |i: usize| {
            let (x, z) = cells[i];
            x.abs() == 3 || z.abs() == 2
        };
        let mut out = Vec::new();
        depths(&grid, &cells, &EIGHT, rim, &mut out);
        for (k, &(x, z)) in cells.iter().enumerate().take(35) {
            let want = (3 - x.abs()).min(2 - z.abs()) as u32;
            assert_eq!(out[k], want, "({x}, {z})");
        }
        assert_eq!(out[35], Grid::NONE, "no edge reaches the lone cell");
        depths(&grid, &cells, &FOUR, |i| cells[i] == (-3, -2), &mut out);
        assert_eq!(out[cells.iter().position(|&c| c == (3, 2)).unwrap()], 10, "six across and four up");
    }
}
