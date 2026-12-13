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

use crate::Config;
use crate::source::{Area, Columns, Run, Source};
use integra_spatial::Hull;

/// The most floors a column keeps (the lowest ones).
pub(crate) const MOST_FLOORS: usize = 15;
/// Runs closer than this are one run (no room to stand between them), metres.
const MERGE: f32 = 0.05;
/// A gap is jumped from a floor to one no higher or lower than this, metres.
pub(crate) const JUMP_RISE: f32 = 1.0;
/// What lies in a gap is at least this far under the floor jumped from, metres (else it is
/// walked or dropped onto, not jumped over).
const JUMP_DIP: f32 = 1.0;
/// The room a jump's arc needs over the floor it leaves, metres: a gap under a wall or a ceiling
/// is no gap.
const JUMP_ARC: f32 = 1.8;

/// A floor: the top of a run, the room over it, and how far down its run goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Floor {
    pub y: f32,
    pub room: f32,
    pub base: f32,
    pub surface: u8,
}

/// A gap jumped in a straight line: from a floor of one column to one of another, `cells` columns
/// apart along x or z.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Jump {
    pub from: u32,
    pub to: u32,
    pub cells: u8,
}

/// The floors of a tile's window (its core and margin), column by column.
pub(crate) struct Tile {
    pub coord: [i32; 2],
    /// The global column of the window's first, and how many columns it is across.
    pub origin: [i32; 2],
    pub width: i32,
    /// Column `c`'s floors are `floors[starts[c]..starts[c + 1]]`, bottom up.
    pub starts: Vec<u32>,
    pub floors: Vec<Floor>,
    /// The window column each floor is on.
    pub columns: Vec<u16>,
    /// Gaps jumped from a floor of the core, each floor's jumps together, in floor order.
    pub jumps: Vec<Jump>,
    /// What it was built from (`Source::inputs` of its window).
    pub inputs: Vec<u64>,
    /// Unique in the process: what is kept for it per profile is kept under it.
    pub id: u64,
}

impl Tile {
    /// The window column of global column `(i, k)`, if it is in the window.
    pub fn local(&self, i: i32, k: i32) -> Option<u32> {
        let (u, v) = (i - self.origin[0], k - self.origin[1]);
        (u >= 0 && v >= 0 && u < self.width && v < self.width).then(|| (v * self.width + u) as u32)
    }

    /// The global column of window column `c`.
    pub fn global(&self, c: u32) -> (i32, i32) {
        let c = c as i32;
        (self.origin[0] + c % self.width, self.origin[1] + c / self.width)
    }

    /// The floors of window column `c`, as indices into [`Tile::floors`].
    pub fn column(&self, c: u32) -> std::ops::Range<u32> {
        self.starts[c as usize]..self.starts[c as usize + 1]
    }

    /// The window column floor `f` is on.
    pub fn column_of(&self, f: u32) -> u32 {
        u32::from(self.columns[f as usize])
    }
}

/// The global column `x` (or `z`) metres is in.
pub(crate) fn column_of(x: f32, cell: f32) -> i32 {
    (x / cell).floor() as i32
}

/// The middle of global column `i`, metres.
pub(crate) fn middle(i: i32, cell: f32) -> f32 {
    (i as f32 + 0.5) * cell
}

/// The area of tile `coord`'s window.
pub(crate) fn window(config: &Config, coord: [i32; 2]) -> Area {
    let (t, m, cell) = (config.tile as i32, config.margin() as i32, config.cell);
    let lo = [coord[0] * t - m, coord[1] * t - m];
    let hi = [lo[0] + t + 2 * m, lo[1] + t + 2 * m];
    Area { min: [lo[0] as f32 * cell, lo[1] as f32 * cell], max: [hi[0] as f32 * cell, hi[1] as f32 * cell] }
}

/// Tile `coord` of `source`, from its window's `inputs`, numbered `id`.
pub(crate) fn build(config: &Config, coord: [i32; 2], source: &dyn Source, inputs: Vec<u64>, id: u64) -> Tile {
    let (t, m, cell) = (config.tile as i32, config.margin() as i32, config.cell);
    let width = t + 2 * m;
    let origin = [coord[0] * t - m, coord[1] * t - m];
    let mut hulls: Vec<Hull> = Vec::new();
    source.solids(window(config, coord), &mut hulls);
    // Each hull's part of every column it reaches over, by column: the columns whose middles its
    // box spans, or, along an axis where it is thinner than a column and lies between two middles
    // (a thin wall, a rail), the column its box's middle is in, asked at the point of the hull
    // nearest that column's middle: nothing solid slips through between the columns' lines.
    let mut hull_runs: Vec<(u32, Run)> = Vec::new();
    for h in &hulls {
        let span = |lo: f32, hi: f32, o: i32| {
            let (first, last) = ((lo / cell - 0.5).ceil() as i32, (hi / cell - 0.5).floor() as i32);
            let (first, last) = if first > last {
                let c = column_of((lo + hi) * 0.5, cell);
                (c, c)
            } else {
                (first, last)
            };
            (first - o).max(0)..=(last - o).min(width - 1)
        };
        for v in span(h.bounds.min.z, h.bounds.max.z, origin[1]) {
            let z = middle(origin[1] + v, cell).clamp(h.bounds.min.z, h.bounds.max.z);
            for u in span(h.bounds.min.x, h.bounds.max.x, origin[0]) {
                let x = middle(origin[0] + u, cell).clamp(h.bounds.min.x, h.bounds.max.x);
                if let Some((bottom, top)) = h.column(x, z) {
                    hull_runs.push(((v * width + u) as u32, Run { bottom, top, surface: 0 }));
                }
            }
        }
    }
    source.ground(&Columns { first: origin, width: width as u32, cell }, &mut hull_runs);
    hull_runs.sort_by_key(|(c, _)| *c);
    let mut starts = Vec::with_capacity((width * width + 1) as usize);
    let mut floors = Vec::new();
    let mut runs: Vec<Run> = Vec::new();
    let mut next = 0;
    for c in 0..(width * width) as u32 {
        runs.clear();
        while next < hull_runs.len() && hull_runs[next].0 == c {
            runs.push(hull_runs[next].1);
            next += 1;
        }
        starts.push(floors.len() as u32);
        column_floors(&mut runs, &mut floors);
    }
    starts.push(floors.len() as u32);
    let columns = (0..starts.len() - 1).flat_map(|c| (starts[c]..starts[c + 1]).map(move |_| c as u16)).collect();
    let mut tile = Tile { coord, origin, width, starts, floors, columns, jumps: Vec::new(), inputs, id };
    tile.jumps = jumps(&tile, t, m);
    tile
}

/// The floors of one column's runs (sorted and merged first), appended to `floors`.
fn column_floors(runs: &mut [Run], floors: &mut Vec<crate::tile::Floor>) {
    runs.sort_by(|a, b| a.bottom.total_cmp(&b.bottom).then(a.top.total_cmp(&b.top)));
    let mut merged: Vec<Run> = Vec::with_capacity(runs.len());
    for r in runs.iter() {
        if r.top.is_nan() || r.bottom.is_nan() || r.top < r.bottom {
            continue;
        }
        match merged.last_mut() {
            Some(last) if r.bottom <= last.top + MERGE => {
                if r.top > last.top {
                    last.top = r.top;
                    last.surface = r.surface;
                } else if r.top == last.top {
                    last.surface &= r.surface;
                }
            }
            _ => merged.push(*r),
        }
    }
    for (j, r) in merged.iter().enumerate().take(MOST_FLOORS) {
        let room = merged.get(j + 1).map_or(f32::INFINITY, |n| n.bottom - r.top);
        floors.push(Floor { y: r.top, room, base: r.bottom, surface: r.surface });
    }
}

/// Every gap jumped from a floor of the core (`t` columns across, inside a margin `m` wide):
/// along x and z both ways, over columns whose floors all lie [`JUMP_DIP`] under it with the
/// room for an arc over them, to the first column with a floor within [`JUMP_RISE`] of it, at
/// most the margin away.
fn jumps(tile: &Tile, t: i32, m: i32) -> Vec<Jump> {
    let w = tile.width;
    let mut out = Vec::new();
    for v in m..m + t {
        for u in m..m + t {
            let c = (v * w + u) as u32;
            for f in tile.column(c) {
                let from = tile.floors[f as usize];
                for (du, dv) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                    let gap = |n: u32| {
                        tile.column(n).all(|g| {
                            let g = tile.floors[g as usize];
                            g.y < from.y - JUMP_DIP && g.y + g.room > from.y + JUMP_ARC
                        })
                    };
                    let at = |k: i32| {
                        let (uu, vv) = (u + du * k, v + dv * k);
                        (uu >= 0 && vv >= 0 && uu < w && vv < w).then(|| (vv * w + uu) as u32)
                    };
                    if !at(1).is_some_and(gap) {
                        continue;
                    }
                    for k in 2..=m {
                        let Some(n) = at(k) else { break };
                        let landing = tile.column(n).find(|&g| {
                            let g = tile.floors[g as usize];
                            (g.y - from.y).abs() <= JUMP_RISE && g.room > JUMP_ARC * 0.5
                        });
                        if let Some(g) = landing {
                            out.push(Jump { from: f, to: g, cells: k as u8 });
                            break;
                        }
                        if !gap(n) {
                            break;
                        }
                    }
                }
            }
        }
    }
    out
}
