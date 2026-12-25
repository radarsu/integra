//! What operator tools ask of a world's matter: how much of it there is ([`Matter::report`]).

use crate::state::Matter;
use crate::{BRICK, BRICK_VOXELS};

/// What a world's matter holds, for an operator.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Report {
    /// Pages with edits (rows in the world).
    pub pages: usize,
    /// Bricks that differ from the base (dug, filled or healing).
    pub bricks: usize,
    /// What the edits take as content: every edited brick's voxels and every page node's list.
    pub bytes: usize,
    /// Bricks the level's stamps changed in the base (regenerated, never sent).
    pub stamped: usize,
    /// Brick columns of the base's extent, along x and z.
    pub columns: [i32; 2],
    /// Page nodes the world names that have not arrived.
    pub missing: usize,
}

impl Matter {
    /// See [`Report`].
    pub fn report(&self) -> Report {
        let e = self.base.extent;
        let (bx0, bx1) = (e.min[0].div_euclid(BRICK), (e.max[0] - 1).div_euclid(BRICK));
        let (bz0, bz1) = (e.min[2].div_euclid(BRICK), (e.max[2] - 1).div_euclid(BRICK));
        let mut stamped = 0;
        for bx in bx0..=bx1 {
            for bz in bz0..=bz1 {
                stamped += self.base.stamped(bx, bz).len();
            }
        }
        let bricks: usize = self.pages.list.iter().map(|(.., page)| page.bricks.len()).sum();
        Report {
            pages: self.pages.list.len(),
            bricks,
            // A page lists each brick in 20 bytes (see `state`).
            bytes: bricks * (BRICK_VOXELS + 20),
            stamped,
            columns: [bx1 - bx0 + 1, bz1 - bz0 + 1],
            missing: self.missing().len(),
        }
    }
}
