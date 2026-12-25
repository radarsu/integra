//! A tile: the floors of a square of columns (its core) and of the band round it (its margin),
//! found from the world's solids and ground ([`build`]), and the gaps jumped across them.
//!
//! **Columns, runs and floors.** Every column is the upright line through a cell's middle. What
//! is solid on it is a list of runs (each hull's part of the line, `Hull::column`, and the
//! ground's runs, `Source::ground`), sorted and merged where they touch. A hull thinner than a
//! cell that lies between two lines (a thin wall, a rail) stands on the cell its middle is in,
//! asked at its point nearest that cell's line: nothing solid slips through the grid. Every merged run's top
//! is a floor, with the room over it up to the next run's bottom (a storey's floor and its
//! ceiling, a roof, a bridge over a road: a column has as many floors as it has runs). The
//! floors of a column are a pure function of what stands on that line alone, so the same column
//! seen from two tiles (one's core, the other's margin) has the same floors to the bit.

use crate::source::{Area, Columns, Run, Source};
use crate::{Config, Spot};
use integra_math::grid::{Coord, FOUR};
use integra_spatial::Hull;
use std::ops::{Range, RangeInclusive};

/// The most floors a column keeps (the lowest ones).
pub(crate) const MOST_FLOORS: usize = 15;
/// Runs closer than this are one run (no room to stand between them), metres.
const MERGE: f32 = 0.05;
/// A gap is jumped from a floor to one no higher or lower than this, metres.
const JUMP_RISE: f32 = 1.0;
/// What lies in a gap is at least this far under the floor jumped from, metres (else it is
/// walked or dropped onto, not jumped over).
const JUMP_DIP: f32 = 1.0;
/// The room a jump's arc needs over the floor it leaves, metres: a gap under a wall or a ceiling
/// is no gap.
const JUMP_ARC: f32 = 1.8;

/// A floor: the top of a run, the room over it, how far down its run goes, and the window column it is on
/// (`u` along x, `v` along z).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Floor {
    pub y: f32,
    pub room: f32,
    pub base: f32,
    pub surface: u8,
    pub u: u8,
    pub v: u8,
}

/// A gap jumped in a straight line: from a floor of one column to one of another, `cells` columns
/// apart along x or z.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Jump {
    pub from: u32,
    pub to: u32,
    pub cells: u32,
}

/// The floors of a tile's window (its core and margin), column by column.
pub(crate) struct Tile {
    pub coord: Coord,
    /// The global column of the window's first, and how many columns it is across.
    pub origin: Coord,
    pub width: i32,
    /// How wide a column is, metres.
    pub cell: f32,
    /// Column `c`'s floors are `floors[starts[c]..starts[c + 1]]`, bottom up.
    pub starts: Vec<u32>,
    pub floors: Vec<Floor>,
    /// Gaps jumped from a floor of the core, each floor's jumps together, in floor order.
    pub jumps: Vec<Jump>,
    /// What it was built from (`Source::inputs` of its window).
    pub inputs: Vec<u64>,
    /// Unique in the process: what is kept for it per profile is kept under it.
    pub id: u64,
}

impl Tile {
    /// The window column `(u, v)`.
    #[inline]
    pub fn column_of(&self, u: i32, v: i32) -> usize {
        (v * self.width + u) as usize
    }

    /// Whether `(u, v)` is in the window.
    #[inline]
    pub fn in_window(&self, u: i32, v: i32) -> bool {
        u >= 0 && v >= 0 && u < self.width && v < self.width
    }

    /// The floors of window column `c`, as indices into [`Tile::floors`].
    #[inline]
    pub fn column(&self, c: usize) -> Range<usize> {
        self.starts[c] as usize..self.starts[c + 1] as usize
    }

    /// The spot window floor `f` is.
    #[inline]
    pub fn spot(&self, f: usize) -> Spot {
        let at = &self.floors[f];
        let (u, v) = (i32::from(at.u), i32::from(at.v));
        let n = f as u32 - self.starts[self.column_of(u, v)];
        Spot { i: self.origin.0 + u, k: self.origin.1 + v, n: n as u8 }
    }

    /// The window floor `spot` is, if it is in the window.
    #[inline]
    pub fn floor_of(&self, spot: Spot) -> Option<usize> {
        let (u, v) = (spot.i - self.origin.0, spot.k - self.origin.1);
        if !self.in_window(u, v) {
            return None;
        }
        let floors = self.column(self.column_of(u, v));
        let f = floors.start + usize::from(spot.n);
        (f < floors.end).then_some(f)
    }
}

/// The furthest column there is either way, some thousand kilometres off: whatever lies past it is in it, so
/// that no coordinate, however wild, is too large to reckon with.
const FURTHEST: i32 = 1 << 22;

/// The global column `x` (or `z`) metres is in.
pub(crate) fn column_at(x: f32, cell: f32) -> i32 {
    ((x / cell).floor() as i32).clamp(-FURTHEST, FURTHEST)
}

/// The middle of global column `i`, metres.
pub(crate) fn middle(i: i32, cell: f32) -> f32 {
    (i as f32 + 0.5) * cell
}

/// The global column of the first of tile `coord`'s window.
fn window_first(config: &Config, coord: Coord) -> Coord {
    let (t, m) = (config.tile as i32, config.margin() as i32);
    (coord.0 * t - m, coord.1 * t - m)
}

/// The area of tile `coord`'s window.
pub(crate) fn window(config: &Config, coord: Coord) -> Area {
    let first = window_first(config, coord);
    let (width, cell) = (config.window() as i32, config.cell);
    Area {
        min: [first.0 as f32 * cell, first.1 as f32 * cell],
        max: [(first.0 + width) as f32 * cell, (first.1 + width) as f32 * cell],
    }
}

/// What building tiles works in, kept so that building another allocates only what it keeps.
#[derive(Default)]
pub(crate) struct Quarry {
    hulls: Vec<Hull>,
    /// Every run with its window column, as found, then column by column.
    found: Vec<(u32, Run)>,
    runs: Vec<Run>,
    starts: Vec<u32>,
}

/// The columns along one axis a hull from `lo` to `hi` stands on, less `origin` and kept to the window: those
/// whose middles it spans, or, where it is thinner than a column and lies between two middles (a thin wall, a
/// rail), the one its own middle is in: nothing solid slips through between the columns' lines.
fn stood_on(lo: f32, hi: f32, origin: i32, width: i32, cell: f32) -> RangeInclusive<i32> {
    let (first, last) = ((lo / cell - 0.5).ceil() as i32, (hi / cell - 0.5).floor() as i32);
    let (first, last) = if first > last {
        let c = column_at((lo + hi) * 0.5, cell);
        (c, c)
    } else {
        (first, last)
    };
    first.saturating_sub(origin).max(0)..=last.saturating_sub(origin).min(width - 1)
}

/// `x` kept to `lo..=hi`.
fn held(x: f32, lo: f32, hi: f32) -> f32 {
    if x < lo {
        lo
    } else if x > hi {
        hi
    } else {
        x
    }
}

/// Tile `coord` of `source`, from its window's `inputs`, numbered `id`.
pub(crate) fn build(
    config: &Config,
    coord: Coord,
    source: &dyn Source,
    inputs: Vec<u64>,
    id: u64,
    q: &mut Quarry,
) -> Tile {
    let (width, cell) = (config.window() as i32, config.cell);
    let origin = window_first(config, coord);
    let columns = (width * width) as usize;
    q.hulls.clear();
    q.found.clear();
    source.solids(window(config, coord), &mut q.hulls);
    for h in &q.hulls {
        let b = &h.bounds;
        let along = stood_on(b.min.x, b.max.x, origin.0, width, cell);
        for v in stood_on(b.min.z, b.max.z, origin.1, width, cell) {
            let z = held(middle(origin.1 + v, cell), b.min.z, b.max.z);
            for u in along.clone() {
                let x = held(middle(origin.0 + u, cell), b.min.x, b.max.x);
                if let Some((bottom, top)) = h.column(x, z) {
                    q.found.push(((v * width + u) as u32, Run { bottom, top, surface: 0 }));
                }
            }
        }
    }
    source.ground(&Columns { first: origin.into(), width: width as u32, cell }, &mut q.found);
    by_column(q, columns);
    let mut starts = Vec::with_capacity(columns + 1);
    let mut floors = Vec::with_capacity(columns + columns / 4);
    for c in 0..columns {
        starts.push(floors.len() as u32);
        let (u, v) = ((c as i32 % width) as u8, (c as i32 / width) as u8);
        add_floors(&mut q.runs[q.starts[c] as usize..q.starts[c + 1] as usize], u, v, &mut floors);
    }
    starts.push(floors.len() as u32);
    let mut tile = Tile { coord, origin, width, cell, starts, floors, jumps: Vec::new(), inputs, id };
    tile.jumps = jumps(&tile, config.tile as i32, config.margin() as i32);
    tile
}

/// The runs found, column by column (a counting sort), each column's in the order they were found.
fn by_column(q: &mut Quarry, columns: usize) {
    q.starts.clear();
    q.starts.resize(columns + 1, 0);
    // Each column's end, then filled from its end back, which leaves its start.
    for (c, _) in &q.found {
        q.starts[*c as usize] += 1;
    }
    let mut end = 0;
    for start in &mut q.starts {
        end += *start;
        *start = end;
    }
    q.runs.clear();
    q.runs.resize(q.found.len(), Run { bottom: 0.0, top: 0.0, surface: 0 });
    for &(c, run) in q.found.iter().rev() {
        let at = &mut q.starts[c as usize];
        *at -= 1;
        q.runs[*at as usize] = run;
    }
}

/// The floors of column `(u, v)`, whose runs are `runs` (sorted, then merged in place), appended to `floors`.
fn add_floors(runs: &mut [Run], u: u8, v: u8, floors: &mut Vec<Floor>) {
    runs.sort_by(|a, b| a.bottom.total_cmp(&b.bottom).then(a.top.total_cmp(&b.top)));
    let mut n = 0;
    for i in 0..runs.len() {
        let r = runs[i];
        if r.top.is_nan() || r.bottom.is_nan() || r.top < r.bottom {
            continue;
        }
        match runs[..n].last_mut() {
            Some(last) if r.bottom <= last.top + MERGE => {
                if r.top > last.top {
                    last.top = r.top;
                    last.surface = r.surface;
                } else if r.top == last.top {
                    last.surface &= r.surface;
                }
            }
            _ => {
                runs[n] = r;
                n += 1;
            }
        }
    }
    for (i, r) in runs[..n].iter().enumerate().take(MOST_FLOORS) {
        let room = runs[..n].get(i + 1).map_or(f32::INFINITY, |over| over.bottom - r.top);
        floors.push(Floor { y: r.top, room, base: r.bottom, surface: r.surface, u, v });
    }
}

/// Whether every floor of column `c` lies far enough under height `y` to be jumped over from there,
/// with the room for an arc over it.
fn gap_under(tile: &Tile, c: usize, y: f32) -> bool {
    tile.floors[tile.column(c)].iter().all(|f| f.y < y - JUMP_DIP && f.y + f.room > y + JUMP_ARC)
}

/// Every gap jumped from a floor of the core (`t` columns across, inside a margin `m` wide):
/// along x and z both ways, over columns whose floors all lie [`JUMP_DIP`] under it with the
/// room for an arc over them, to the first column with a floor within [`JUMP_RISE`] of it, at
/// most the margin away.
fn jumps(tile: &Tile, t: i32, m: i32) -> Vec<Jump> {
    let mut out = Vec::new();
    for v in m..m + t {
        for u in m..m + t {
            for f in tile.column(tile.column_of(u, v)) {
                let y = tile.floors[f].y;
                for (du, dv) in FOUR {
                    let at = |k: i32| tile.column_of(u + du * k, v + dv * k);
                    if !gap_under(tile, at(1), y) {
                        continue;
                    }
                    for k in 2..=m {
                        let landing = tile.column(at(k)).find(|&g| {
                            let g = &tile.floors[g];
                            (g.y - y).abs() <= JUMP_RISE && g.room > JUMP_ARC * 0.5
                        });
                        if let Some(g) = landing {
                            out.push(Jump { from: f as u32, to: g as u32, cells: k as u32 });
                        }
                        if landing.is_some() || !gap_under(tile, at(k), y) {
                            break;
                        }
                    }
                }
            }
        }
    }
    out
}
