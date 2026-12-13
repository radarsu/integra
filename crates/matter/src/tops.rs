//! What tops each voxel column of a brick column, kept: the floor under a point is asked many
//! times a tick, almost always from above the ground or from just inside its top, and that part
//! of a column never changes while its bricks do not.
//!
//! A [`Tops`] is a memo, not state. Each entry is a pure function of the column's voxels (the
//! bricks edited and stamped there and the land under them), worked out the first time the column
//! is asked about by reading it exactly as [`Column::under`] does, and every answer taken from it
//! is the one `Column::under` gives, to the bit ([`Top::under`] says why). The base's own columns
//! keep theirs in the [`crate::Base`]; an edited brick column keeps its own with its page
//! ([`crate::state::EditedColumn`]): a dig makes new bricks, a new page, and so new tops.

use std::sync::atomic::{AtomicU64, Ordering};

use crate::query::{Column, EPS, Under};
use crate::{BRICK, CELLS, FULL, fill};

/// Voxel columns in a brick column.
const COLUMNS: usize = (BRICK * BRICK) as usize;

/// Cells of [`crate::CELL`] × [`crate::CELL`] voxel columns in a brick column.
const GROUPS: usize = (CELLS * CELLS) as usize;

/// Marks a cell's height as worked out ([`Tops::highest`]).
const KNOWN: u64 = 1 << 32;

/// How far under a column's top voxel its solid run is followed, in voxels: a height asked about
/// deeper inside the ground than this is read voxel by voxel ([`Column::under`]).
const DEPTH: i32 = 64;

/// The [`Top`] of each voxel column of one brick column, each worked out when first asked for,
/// and by cell of [`crate::CELL`] × [`crate::CELL`] of them the height none is topped over ([`Tops::highest`]),
/// likewise.
pub(crate) struct Tops([AtomicU64; COLUMNS], [AtomicU64; GROUPS]);

impl std::fmt::Debug for Tops {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Tops")
    }
}

impl Tops {
    pub(crate) fn new() -> Box<Tops> {
        Box::new(Tops(std::array::from_fn(|_| AtomicU64::new(0)), std::array::from_fn(|_| AtomicU64::new(0))))
    }

    /// The height no voxel column of cell `(ci, ck)` (voxel columns `ci * CELL..` by
    /// `ck * CELL..`, of this brick column) is topped over, which `cell` works out from their
    /// tops: what says, for many columns at once, that none of them rises over a limit
    /// ([`crate::Matter::walls`]).
    #[inline]
    pub(crate) fn highest(&self, ci: i32, ck: i32, cell: impl FnOnce() -> f32) -> f32 {
        let slot = &self.1[(((ck & (CELLS - 1)) * CELLS) | (ci & (CELLS - 1))) as usize];
        // As for a top: racing threads work out the same value.
        match slot.load(Ordering::Relaxed) {
            0 => {
                let highest = cell();
                slot.store(KNOWN | u64::from(highest.to_bits()), Ordering::Relaxed);
                highest
            }
            bits => f32::from_bits(bits as u32),
        }
    }

    /// The top of voxel column `(i, k)` (of this brick column), which `column` reads.
    #[inline]
    pub(crate) fn top(&self, i: i32, k: i32, column: impl FnOnce() -> Top) -> Top {
        let slot = &self.0[(((k & (BRICK - 1)) << 4) | (i & (BRICK - 1))) as usize];
        // Racing threads work out the same value: whichever is stored is the answer.
        match slot.load(Ordering::Relaxed) {
            0 => {
                let top = column();
                slot.store(top.0, Ordering::Relaxed);
                top
            }
            bits => Top(bits),
        }
    }
}

/// What tops one voxel column: its highest voxel with anything in it (`j`, low 32 bits), that
/// voxel's fill (bits 32..40) and how many voxels right under it are full (bits 40..56,
/// [`Top::ALL`] when every one down to the bottom of the extent is, so bedrock follows). Bit 63
/// marks it known; bit 62 a column with nothing to stand on kept (none in it at all), always
/// read voxel by voxel.
#[derive(Clone, Copy)]
pub(crate) struct Top(u64);

impl Top {
    const KNOWN: u64 = 1 << 63;
    const NONE: u64 = 1 << 62;
    const ALL: u64 = 0xffff;

    /// Read from `column`, as [`Column::under`] reads it from above everything.
    pub(crate) fn of(column: &Column<'_>) -> Top {
        let bottom = column.bottom();
        // `Column::under`'s walk down from over everything, to the first voxel with any fill.
        let mut j = column.highest();
        let found = loop {
            if j < bottom {
                break None;
            }
            j = column.next_down(j);
            let f = fill(column.voxel(j));
            if f > 0 {
                break Some((j, f));
            }
            j -= 1;
        };
        let Some((j, f)) = found.filter(|&(j, _)| j >= bottom) else { return Top(Top::KNOWN | Top::NONE) };
        // How far the run goes on down, full voxel after full voxel.
        let low = (j - DEPTH).max(bottom);
        let mut under = [0u8; DEPTH as usize];
        let under = &mut under[..(j - low) as usize];
        column.voxels(low, under);
        let full = under.iter().rev().take_while(|&&v| fill(v) == FULL).count();
        let depth = if full == under.len() && low == bottom { Top::ALL } else { full as u64 };
        Top(Top::KNOWN | (depth << 40) | (u64::from(f) << 32) | u64::from(j as u32))
    }

    #[inline]
    fn voxel(self) -> i32 {
        self.0 as u32 as i32
    }

    #[inline]
    fn fill(self) -> u8 {
        (self.0 >> 32) as u8
    }

    /// The height of the column's top, as every run of [`Column::runs`] and floor of
    /// [`Column::under`] has it (`s` the voxel size); `None` for a column with nothing in it.
    #[inline]
    pub(crate) fn height(self, s: f32) -> Option<f32> {
        (self.0 & Top::NONE == 0).then(|| self.voxel() as f32 * s + self.fill() as f32 * (s / FULL as f32))
    }

    /// [`Column::under`] of the column at height `y` (`jr` its voxel, `floor(y / s)`), where the
    /// top alone says it; `None` where the column has to be read (a height under the top run:
    /// in a tunnel, under an overhang, deep in the ground).
    ///
    /// With `jt` the top voxel (the highest with any fill: every voxel over it is empty) and `f`
    /// its fill, `Column::under` does this:
    ///
    /// - `jr > jt`: over everything it starts from the highest voxel anything could be in,
    ///   otherwise it reads voxel `jr`, empty, and goes on from the one under it; either way it
    ///   walks down to the first voxel with any fill, `jt`, and answers the floor at its top.
    /// - `jr == jt`: it reads `f`; the voxel over it is empty, so the answer is that top, a floor
    ///   if it is no higher than `y` and what `y` is inside otherwise.
    /// - `jr < jt` with every voxel from `jr` to under `jt` full: voxel `jr` is full with matter
    ///   over it, so `y` is inside a run, whose top it climbs to: `jt`'s (as `Column::run_top`
    ///   computes it, which rounds differently from a floor's).
    #[inline]
    pub(crate) fn under(self, y: f32, jr: i32, s: f32) -> Option<Under> {
        if self.0 & Top::NONE != 0 {
            return None;
        }
        let (jt, f) = (self.voxel(), self.fill());
        if jr >= jt {
            let top = jt as f32 * s + f as f32 * (s / FULL as f32);
            return Some(if jr > jt || top <= y + EPS { Under::Floor(top) } else { Under::Inside(top) });
        }
        let depth = (self.0 >> 40) & Top::ALL;
        if depth == Top::ALL || i64::from(jt) - i64::from(jr) <= depth as i64 {
            return Some(Under::Inside(jt as f32 * s + f as f32 * s / FULL as f32));
        }
        None
    }
}
