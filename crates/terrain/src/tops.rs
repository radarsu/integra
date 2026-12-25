//! How high a land's surface gets, block by block, and the march along it that asks the surface
//! only where it could be in the way.
//!
//! A line of sight between two fighters is nearly always clear, and [`grid::march`] finds that out
//! by reading the surface every half cell of it. Most of those points are well over anything the
//! land has near them: a [`Tops`] says so for a run of steps at once, and [`Tops::march`] reads the
//! surface only along the runs it cannot say it of. What it answers is `grid::march`'s answer to
//! the bit, a land's surface being a function of the land alone.

use integra_kernel::math::Vec3;

use serde::{Deserialize, Serialize};

use crate::Land;
use crate::grid::{self, Frame, Grid, Start};
use crate::num::{max, min};

/// Cells a block is across.
const BLOCK: usize = 4;

/// Steps of a march asked about at once: at the half cell a land is marched in, a block's width.
const RUN: usize = 8;

/// How far over the highest corner of its cells (and their water) a block's top is put, by the
/// metre of height and at least this much: a height between samples is a weighted mean of three
/// corners, which rounding takes a few parts in ten million over the highest of them at the most.
const OVER: f32 = 1e-4;

/// By block of [`BLOCK`] × [`BLOCK`] cells of a land, a height its surface (ground or water,
/// [`Land::surface_at`]) is nowhere over within them. A land's own, made once from it
/// ([`Tops::of`]) and wrong for any other.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tops {
    frame: Frame,
    blocks: Grid<f32>,
}

impl Tops {
    pub fn of(land: &Land) -> Tops {
        let frame = land.frame();
        let heights = &land.ground.heights;
        let (cells_x, cells_z) = (frame.nx - 1, frame.nz - 1);
        let mut blocks = Grid::new(cells_x.div_ceil(BLOCK), cells_z.div_ceil(BLOCK), f32::NEG_INFINITY);
        for j in 0..cells_z {
            for i in 0..cells_x {
                let corners = [(i, j), (i + 1, j), (i, j + 1), (i + 1, j + 1)];
                let ground = corners.iter().fold(f32::NEG_INFINITY, |top, &(a, b)| max(top, heights.get(a, b)));
                let top = land.water_in(i, j).map_or(ground, |water| max(ground, water));
                let k = blocks.index(i / BLOCK, j / BLOCK);
                blocks.data[k] = max(blocks.data[k], top);
            }
        }
        for top in &mut blocks.data {
            *top += OVER * (1.0 + top.abs());
        }
        Tops { frame, blocks }
    }

    /// Whether every point of the segment from `a` to `b` is over the surface: every point whose
    /// coordinates are each between theirs, which is every point `origin + dir · t` for `t`
    /// between the two that gave `a` and `b` (a product and a sum each keep the order of `t`,
    /// rounded or not). False where it cannot say: near the ground, and for what is not a number.
    pub fn clears(&self, a: Vec3, b: Vec3) -> bool {
        let (ia, ja, _, _) = self.frame.cell_at(a.x, a.z);
        let (ib, jb, _, _) = self.frame.cell_at(b.x, b.z);
        let (i0, i1) = (ia.min(ib) / BLOCK, ia.max(ib) / BLOCK);
        let (j0, j1) = (ja.min(jb) / BLOCK, ja.max(jb) / BLOCK);
        (j0..=j1).all(|j| {
            (i0..=i1).all(|i| {
                let top = self.blocks.get(i, j);
                a.y > top && b.y > top
            })
        })
    }

    /// [`grid::march`] along the surface of `land` (whose tops these are) in steps of `step`
    /// metres: where the ray `origin + t·dir` first goes into the ground or the water, as `t`
    /// within `max_t`, and what `start` says of one that starts under it. The same answer to the
    /// bit: the steps are the ones `grid::march` takes, and the surface goes unread only at those
    /// a block's top shows to be over it, where `grid::march` would have read it and stepped on.
    pub fn march(&self, land: &Land, origin: Vec3, dir: Vec3, max_t: f32, step: f32, start: Start) -> Option<f32> {
        let above = |p: Vec3| p.y - land.surface_at(p.x, p.z).height;
        let length = dir.length();
        let pace = step / length;
        // A march that would not end, or one of what is not a number: as it always went.
        if !(pace > 0.0 && pace.is_finite() && max_t.is_finite()) {
            return grid::march(origin, dir, max_t, |_| step, start, above);
        }
        let at = |t: f32| origin + dir * t;
        if above(at(0.0)) < 0.0 {
            return match start {
                Start::Meets => Some(0.0),
                Start::Passes => None,
            };
        }
        if max_t <= 0.0 {
            return None;
        }
        let mut t0 = 0.0;
        loop {
            // Where the next steps end, and whether the surface is under all of them.
            let (mut end, mut steps) = (t0, 0);
            while steps < RUN && end < max_t {
                end = min(end + pace, max_t);
                steps += 1;
            }
            if self.clears(at(t0), at(end)) {
                if end >= max_t {
                    return None;
                }
                t0 = end;
                continue;
            }
            for _ in 0..steps {
                let t1 = min(t0 + pace, max_t);
                if above(at(t1)) <= 0.0 {
                    return Some(grid::crossing(t0, t1, |t| above(at(t))));
                }
                if t1 >= max_t {
                    return None;
                }
                t0 = t1;
            }
        }
    }
}
