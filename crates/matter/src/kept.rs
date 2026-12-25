//! A world's edited bricks as they are read: what its pages decode to, kept with the world
//! ([`World::derived`]) and beside the nodes themselves.
//!
//! A page that changed is not read anew: a brick it lists under the name it had stays as it is,
//! and so does what is known of a brick column whose bricks all do. So a dig costs the bricks it
//! made, and a world made another those that differ.

use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use integra_kernel::World;
use integra_kernel::content::{self, ContentHash};

use crate::base::Base;
use crate::state::{Matter, Page};
use crate::tops::Tops;
use crate::{BRICK_VOXELS, Bricks, Occupancy, PAGE, occupancy, page_of};

/// One brick a page lists.
#[derive(Clone, Debug)]
pub struct Entry {
    pub hash: ContentHash,
    /// The tick it was last dug or filled (healing waits from then).
    pub edited: u64,
    pub voxels: Arc<[u8]>,
}

/// A brick as a page names it.
#[derive(Clone, Copy)]
pub(crate) struct Listed {
    pub(crate) name: ContentHash,
    pub(crate) edited: u64,
}

/// Bytes a page node has for each of its bricks.
const ENTRY: usize = 20;

/// The children and the bytes of the node of a page listing `entries` (ascending).
pub(crate) fn listed(entries: &[([i32; 3], Listed)]) -> (Vec<ContentHash>, Vec<u8>) {
    let mut bytes = Vec::with_capacity(entries.len() * ENTRY);
    for (c, brick) in entries {
        for v in c {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        bytes.extend_from_slice(&brick.edited.to_le_bytes());
    }
    (entries.iter().map(|(_, brick)| brick.name).collect(), bytes)
}

/// Brick columns in a page.
const PAGE_COLUMNS: usize = (PAGE * PAGE) as usize;

/// A brick column's place in its page.
#[inline]
fn slot(bx: i32, bz: i32) -> usize {
    (bz.rem_euclid(PAGE) * PAGE + bx.rem_euclid(PAGE)) as usize
}

/// A page node, read.
#[derive(Debug)]
pub struct PageIndex {
    /// The bricks it lists, ascending by coordinate, all of one page.
    pub bricks: Vec<([i32; 3], Entry)>,
    /// The same by brick column, those with any.
    columns: Vec<Arc<EditedColumn>>,
    /// Where each brick column of the page is in `columns`, plus one (0: none of its bricks is
    /// edited): what every query asks first, a read.
    slots: [u8; PAGE_COLUMNS],
}

/// The edited bricks of one brick column.
#[derive(Debug)]
pub(crate) struct EditedColumn {
    /// `(by, voxels)` ascending.
    pub(crate) bricks: Bricks,
    /// Each brick's node, and its [`Occupancy`], in the same order.
    pub(crate) names: Vec<ContentHash>,
    pub(crate) occupied: Vec<Occupancy>,
    /// What tops each of its voxel columns ([`crate::tops`]), over the base of this fingerprint
    /// (the first to ask: the land under the bricks and the stamps between them are the base's,
    /// which a page node does not name).
    tops: OnceLock<(u64, Box<Tops>)>,
}

impl EditedColumn {
    /// The tops kept for the column over `base`.
    #[inline]
    pub(crate) fn tops(&self, base: &Base) -> Option<&Tops> {
        let (over, tops) = self.tops.get_or_init(|| (base.fingerprint(), Tops::new()));
        (*over == base.fingerprint()).then_some(&**tops)
    }

    /// The bricks `entries` lists (of one column, ascending), those of `was` as they are there.
    fn read(entries: &[([i32; 3], Entry)], places: &[u16], was: Option<&Arc<EditedColumn>>) -> Arc<EditedColumn> {
        let bricks = || places.iter().map(|&at| &entries[usize::from(at)]).map(|([_, by, _], brick)| (*by, brick));
        if let Some(was) = was
            && was.bricks.iter().map(|(by, _)| *by).zip(was.names.iter().copied()).eq(bricks().map(|(by, b)| (by, b.hash)))
        {
            return was.clone();
        }
        let known = |by: i32, name: ContentHash| {
            let was = was?;
            let at = was.bricks.binary_search_by_key(&by, |(b, _)| *b).ok()?;
            (was.names[at] == name).then(|| was.occupied[at])
        };
        Arc::new(EditedColumn {
            bricks: bricks().map(|(by, b)| (by, b.voxels.clone())).collect(),
            names: bricks().map(|(_, b)| b.hash).collect(),
            occupied: bricks().map(|(by, b)| known(by, b.hash).unwrap_or_else(|| occupancy(&b.voxels))).collect(),
            tops: OnceLock::new(),
        })
    }
}

impl PageIndex {
    /// What `node` lists; `None` if a brick of it is not here, or it is not a page of bricks in
    /// their order. Whatever `was` lists (an earlier page of the same place) is taken from it
    /// rather than read again: the same comes out with it and without.
    fn read(node: &content::Node, was: Option<&PageIndex>) -> Option<PageIndex> {
        if node.bytes.len() != node.children.len() * ENTRY {
            return None;
        }
        let mut old = was.map_or(&[][..], |w| &w.bricks).iter().peekable();
        let mut bricks: Vec<([i32; 3], Entry)> = Vec::with_capacity(node.children.len());
        let mut places: [Vec<u16>; PAGE_COLUMNS] = [const { Vec::new() }; PAGE_COLUMNS];
        for (chunk, &hash) in node.bytes.chunks_exact(ENTRY).zip(node.children.iter()) {
            let int = |at: usize| i32::from_le_bytes(chunk[at..at + 4].try_into().expect("four bytes"));
            let c = [int(0), int(4), int(8)];
            let edited = u64::from_le_bytes(chunk[12..20].try_into().expect("eight bytes"));
            if bricks.last().is_some_and(|(last, _)| *last >= c || page_of(*last) != page_of(c)) {
                return None;
            }
            while old.next_if(|(at, _)| *at < c).is_some() {}
            let voxels = match old.peek() {
                Some((at, e)) if *at == c && e.hash == hash => e.voxels.clone(),
                _ => content::get(hash)?.bytes,
            };
            if voxels.len() != BRICK_VOXELS {
                return None;
            }
            places[slot(c[0], c[2])].push(u16::try_from(bricks.len()).ok()?);
            bricks.push((c, Entry { hash, edited, voxels }));
        }
        let mut columns = Vec::new();
        let mut slots = [0u8; PAGE_COLUMNS];
        for (slot, places) in slots.iter_mut().zip(&places) {
            let Some(&first) = places.first() else { continue };
            let [bx, _, bz] = bricks[usize::from(first)].0;
            columns.push(EditedColumn::read(&bricks, places, was.and_then(|w| w.shared(bx, bz))));
            *slot = columns.len() as u8;
        }
        Some(PageIndex { bricks, columns, slots })
    }

    #[inline]
    fn shared(&self, bx: i32, bz: i32) -> Option<&Arc<EditedColumn>> {
        self.columns.get((self.slots[slot(bx, bz)] as usize).wrapping_sub(1))
    }

    /// The edited bricks of brick column `(bx, bz)` of this page, if it lists any.
    #[inline]
    pub(crate) fn column(&self, bx: i32, bz: i32) -> Option<&EditedColumn> {
        self.shared(bx, bz).map(|c| &**c)
    }

    /// The brick at `c`, of this page, if it lists it.
    pub(crate) fn brick(&self, c: [i32; 3]) -> Option<&Entry> {
        self.bricks.binary_search_by_key(&c, |(at, _)| *at).ok().map(|n| &self.bricks[n].1)
    }
}

/// The pages of a world, read.
#[derive(Default)]
pub(crate) struct Pages {
    /// By `x`, then `z`, each with its node's name.
    pub(crate) list: Vec<([i32; 2], ContentHash, Arc<PageIndex>)>,
    /// The same, each at its place among the pages of the base's extent ([`Base::pages`]): a
    /// query's way to the page over a brick column, a read.
    pub(crate) table: Vec<Option<Arc<PageIndex>>>,
    /// Page nodes the world names that are not here.
    pub(crate) missing: Vec<ContentHash>,
}

impl Pages {
    /// The page at `at`, wherever that is.
    pub(crate) fn find(&self, at: [i32; 2]) -> Option<&([i32; 2], ContentHash, Arc<PageIndex>)> {
        self.list.binary_search_by_key(&at, |(at, ..)| *at).ok().map(|n| &self.list[n])
    }

    /// Those of `world` over `base`, with whatever is in `was` as it is there.
    fn read(world: &World, base: &Base, was: Option<&Pages>) -> Pages {
        let mut out = Pages::default();
        for (_, row) in world.iter::<Page>() {
            let at = [row.x, row.z];
            let old = was.and_then(|w| w.find(at));
            let index = match old {
                Some((_, name, index)) if *name == row.hash => Some(index.clone()),
                _ => content::decoded(row.hash, |node| PageIndex::read(node, old.map(|(.., index)| &**index))),
            };
            match index.filter(|p| p.bricks.first().is_none_or(|(c, _)| page_of(*c) == at)) {
                Some(index) => out.list.push((at, row.hash, index)),
                None => out.missing.push(row.hash),
            }
        }
        // Of two rows for one page, the last is it.
        out.list.sort_by_key(|(at, ..)| *at);
        out.list.dedup_by(|next, kept| {
            let same = next.0 == kept.0;
            if same {
                std::mem::swap(next, kept);
            }
            same
        });
        if !out.list.is_empty() {
            let places = base.pages();
            out.table.resize(places.len(), None);
            for ([x, z], _, index) in &out.list {
                if let Some(cell) = places.cell(*x, *z) {
                    out.table[cell] = Some(index.clone());
                }
            }
        }
        out
    }
}

/// What a world keeps of its matter: the last read, and the stamp of the rows it was read from.
#[derive(Default)]
struct Kept(Mutex<Option<(u64, Matter)>>);

/// The matter of `world` over `base`: what is kept, if it is still so, else read now and kept.
pub(crate) fn follow(world: &World, base: Arc<Base>) -> Matter {
    let kept = world.derived::<Kept>();
    let mut kept = kept.0.lock().unwrap_or_else(PoisonError::into_inner);
    let rows = world.stamp::<Page>();
    let was = kept.as_ref().filter(|(_, m)| m.base.fingerprint() == base.fingerprint());
    if let Some((of, matter)) = was
        // What was missing may have arrived since.
        && *of == rows
        && matter.pages.missing.is_empty()
    {
        return matter.clone();
    }
    let pages = Pages::read(world, &base, was.map(|(_, m)| &*m.pages));
    let matter = Matter { base, pages: Arc::new(pages) };
    *kept = Some((rows, matter.clone()));
    matter
}
