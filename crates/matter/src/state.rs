//! Matter as world state: [`Page`] rows naming content nodes, and the [`Matter`] a tick reads
//! through them (`kept` reads them, `ops` changes them).
//!
//! A page node's bytes list its bricks (`bx by bz` as `i32`, the tick each was last dug or
//! filled as `u64`, all little-endian, ascending by coordinate); its children are the bricks'
//! nodes in the same order. A brick node is its 4096 voxel bytes ([`crate::index`] order).

use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use integra_kernel::content::ContentHash;
use integra_kernel::math::Vec3;
use integra_kernel::{Component, World};
use integra_math::hash::Fnv64;
use serde::{Deserialize, Serialize};

use crate::base::Base;
use crate::kept::{self, EditedColumn, Entry, PageIndex, Pages};
use crate::{Occupancy, PAGE, page_of};

/// A page of a world's matter that differs from its base: page coordinates (brick columns
/// `[x·PAGE, (x+1)·PAGE)` along x, likewise z) and the content node listing its bricks.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
pub struct Page {
    pub x: i32,
    pub z: i32,
    pub hash: ContentHash,
    /// How many bricks it lists.
    pub bricks: u32,
    #[serde(skip)]
    pub _pad: u32,
}

impl Component for Page {
    const NAME: &'static str = "matter.Page";
}

/// The world's matter as a whole (a resource): which base it is edited from, how many times it
/// was, and where healing goes on from.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
pub struct Head {
    /// [`Base::fingerprint`] of the matter the pages were made over: a world whose base is no
    /// longer this build's drops them (it heals at once) rather than misreading them.
    pub base: u64,
    pub revision: u64,
    /// The last brick healing visited, packed ([`pack`]).
    pub heal_cursor: u64,
    /// Bricks changed since the world began.
    pub changed: u64,
}

impl Component for Head {
    const NAME: &'static str = "matter.Head";
}

/// The content nodes a world's matter names (for `Game::content`): its pages.
pub fn roots(world: &World) -> Vec<ContentHash> {
    world.iter::<Page>().map(|(_, p)| p.hash).collect()
}

/// A world's matter as one tick reads it: the base, and the pages of edits over it.
#[derive(Clone)]
pub struct Matter {
    pub(crate) base: Arc<Base>,
    pub(crate) pages: Arc<Pages>,
}

impl std::fmt::Debug for Matter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Matter").field("pages", &self.pages.list.len()).field("missing", &self.pages.missing).finish()
    }
}

impl Matter {
    /// The matter of `world` over `base`. Pages whose nodes are not here (they have not arrived)
    /// are read as base and listed by [`Matter::missing`].
    pub fn of(world: &World, base: Arc<Base>) -> Matter {
        kept::follow(world, base)
    }

    /// Matter with no edits.
    pub fn untouched(base: Arc<Base>) -> Matter {
        Matter { base, pages: Arc::default() }
    }

    pub fn base(&self) -> &Arc<Base> {
        &self.base
    }

    /// Page nodes the world names that this process does not have (see [`Matter::of`]).
    pub fn missing(&self) -> &[ContentHash] {
        &self.pages.missing
    }

    /// Whether anything differs from the base.
    pub fn is_edited(&self) -> bool {
        !self.pages.list.is_empty()
    }

    /// Every edited brick, page after page and each page's by coordinate.
    pub fn edited(&self) -> impl Iterator<Item = ([i32; 3], &Entry)> + '_ {
        self.pages.list.iter().flat_map(|(.., page)| page.bricks.iter().map(|(c, e)| (*c, e)))
    }

    /// The edited bricks of brick column `(bx, bz)`, `(by, voxels)` ascending.
    #[inline]
    pub fn edited_column(&self, bx: i32, bz: i32) -> &[(i32, Arc<[u8]>)] {
        self.edits(bx, bz).map_or(&[], |c| c.bricks.as_slice())
    }

    /// The [`Occupancy`] of each of [`Matter::edited_column`]'s bricks, in the same order.
    pub fn edited_occupancy(&self, bx: i32, bz: i32) -> &[Occupancy] {
        self.edits(bx, bz).map_or(&[], |c| c.occupied.as_slice())
    }

    /// What is edited in brick column `(bx, bz)`, if anything is.
    #[inline]
    pub(crate) fn edits(&self, bx: i32, bz: i32) -> Option<&EditedColumn> {
        if self.pages.list.is_empty() {
            return None;
        }
        self.page([bx.div_euclid(PAGE), bz.div_euclid(PAGE)])?.column(bx, bz)
    }

    /// The page at `at`, if it lists anything.
    #[inline]
    pub(crate) fn page(&self, at: [i32; 2]) -> Option<&PageIndex> {
        match self.base.pages().cell(at[0], at[1]) {
            // (No table where nothing is edited.)
            Some(cell) => self.pages.table.get(cell)?.as_deref(),
            // A page off the extent: nothing here writes one, a world may still name it.
            None => self.pages.find(at).map(|(.., page)| &**page),
        }
    }

    /// The brick at `c` as it is now, if it differs from the base.
    pub fn edit(&self, c: [i32; 3]) -> Option<&Entry> {
        self.page(page_of(c))?.brick(c)
    }

    /// The brick at `c` as it is now.
    pub fn brick(&self, c: [i32; 3]) -> Arc<[u8]> {
        match self.edit(c) {
            Some(e) => e.voxels.clone(),
            None => self.base.brick(c),
        }
    }

    /// A hash of the bricks of brick column `(bx, bz)` as they are now (edited or stamped),
    /// what a drawing of them is keyed by: it changes exactly when they do.
    pub fn column_key(&self, bx: i32, bz: i32) -> u64 {
        let mut h = Fnv64::default();
        h.write_u64(self.base.fingerprint());
        if let Some(column) = self.edits(bx, bz) {
            // A brick never changes and its name is a hash of it: its voxels need no hashing here.
            for ((by, _), name) in column.bricks.iter().zip(&column.names) {
                h.write_u64(*by as u64);
                h.write_u64(name.0[0]);
            }
        }
        h.finish()
    }
}

/// Where in the world a voxel's bottom corner is.
pub fn corner(base: &Base, v: [i32; 3]) -> Vec3 {
    let s = base.config.voxel;
    Vec3::new(v[0] as f32 * s, v[1] as f32 * s, v[2] as f32 * s)
}
