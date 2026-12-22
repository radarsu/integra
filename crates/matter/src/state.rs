//! Matter as world state: [`Page`] rows naming content nodes, the [`Matter`] a tick reads through
//! them, and the operations that write new bricks and pages ([`Matter::apply`], [`heal`]).
//!
//! A page node's bytes list its bricks (`bx by bz` as `i32`, the tick each was last dug or
//! filled as `u64`, all little-endian, ascending by coordinate); its children are the bricks'
//! nodes in the same order. A brick node is its 4096 voxel bytes ([`crate::index`] order).

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, LazyLock, Mutex, OnceLock};

use bytemuck::{Pod, Zeroable};
use integra_kernel::content::{self, ContentHash};
use integra_kernel::math::{Aabb, Vec3};
use integra_kernel::{Component, EntityId, World};
use integra_math::hash::Fnv64;
use serde::{Deserialize, Serialize};

use crate::base::{Base, floor};
use crate::shape::Shape;
use crate::tops::Tops;
use crate::{
    BEDROCK, BRICK, BRICK_VOXELS, Bricks, MATERIALS, Occupancy, PAGE, fill, index, material, occupancy, quantize, voxel,
};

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

/// One brick a page lists.
#[derive(Clone, Debug)]
pub struct Entry {
    pub hash: ContentHash,
    /// The tick it was last dug or filled (healing waits from then).
    pub edited: u64,
    pub voxels: Arc<[u8]>,
}

/// Brick columns in a page.
const PAGE_COLUMNS: usize = (PAGE * PAGE) as usize;

/// A page node, decoded.
#[derive(Debug)]
pub struct PageIndex {
    pub bricks: BTreeMap<[i32; 3], Entry>,
    /// The same bricks by brick column, ascending by column.
    columns: Vec<EditedColumn>,
    /// Where each brick column of the page is in `columns`, plus one (0: none of its bricks is
    /// edited), by its place in the page: what every query asks first, a read. `None` for a node
    /// listing bricks of more than one page (none written here does), which is searched.
    slots: Option<[u8; PAGE_COLUMNS]>,
}

/// The edited bricks of one brick column.
#[derive(Debug)]
pub(crate) struct EditedColumn {
    at: [i32; 2],
    /// `(by, voxels)` ascending.
    pub(crate) bricks: Bricks,
    /// Each brick's [`Occupancy`], in the same order.
    occupied: Vec<Occupancy>,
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
}

/// A brick column's place in its page.
#[inline]
fn slot(bx: i32, bz: i32) -> usize {
    (bz.rem_euclid(PAGE) * PAGE + bx.rem_euclid(PAGE)) as usize
}

impl PageIndex {
    fn decode(node: &content::Node) -> Option<PageIndex> {
        const ENTRY: usize = 20;
        if node.bytes.len() != node.children.len() * ENTRY {
            return None;
        }
        let mut bricks = BTreeMap::new();
        let mut by_column: BTreeMap<[i32; 2], Bricks> = BTreeMap::new();
        for (chunk, &hash) in node.bytes.chunks_exact(ENTRY).zip(node.children.iter()) {
            let int = |at: usize| i32::from_le_bytes(chunk[at..at + 4].try_into().expect("four bytes"));
            let c = [int(0), int(4), int(8)];
            let edited = u64::from_le_bytes(chunk[12..20].try_into().expect("eight bytes"));
            let voxels = content::get(hash)?.bytes;
            if voxels.len() != BRICK_VOXELS {
                return None;
            }
            by_column.entry([c[0], c[2]]).or_default().push((c[1], voxels.clone()));
            bricks.insert(c, Entry { hash, edited, voxels });
        }
        let page = |at: [i32; 2]| [at[0].div_euclid(PAGE), at[1].div_euclid(PAGE)];
        let first = by_column.keys().next().copied().map(page);
        let mut slots = by_column.keys().all(|&at| Some(page(at)) == first).then_some([0u8; PAGE_COLUMNS]);
        let mut columns = Vec::with_capacity(by_column.len());
        for (at, mut list) in by_column {
            list.sort_by_key(|(by, _)| *by);
            let occupied = list.iter().map(|(_, v)| occupancy(v)).collect();
            columns.push(EditedColumn { at, bricks: list, occupied, tops: OnceLock::new() });
            if let Some(slots) = &mut slots {
                slots[slot(at[0], at[1])] = columns.len() as u8;
            }
        }
        Some(PageIndex { bricks, columns, slots })
    }

    /// The edited bricks of brick column `(bx, bz)`, if the page lists any.
    #[inline]
    fn column(&self, bx: i32, bz: i32) -> Option<&EditedColumn> {
        match &self.slots {
            Some(slots) => match slots[slot(bx, bz)] {
                0 => None,
                n => Some(&self.columns[n as usize - 1]).filter(|c| c.at == [bx, bz]),
            },
            None => self.columns.binary_search_by_key(&[bx, bz], |c| c.at).ok().map(|n| &self.columns[n]),
        }
    }

    fn encode(entries: &BTreeMap<[i32; 3], (ContentHash, u64)>) -> (Vec<ContentHash>, Vec<u8>) {
        let mut bytes = Vec::with_capacity(entries.len() * 20);
        let mut children = Vec::with_capacity(entries.len());
        for (c, (hash, edited)) in entries {
            for v in c {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
            bytes.extend_from_slice(&edited.to_le_bytes());
            children.push(*hash);
        }
        (children, bytes)
    }
}

/// The content nodes a world's matter names (for `Game::content`): its pages.
pub fn roots(world: &World) -> Vec<ContentHash> {
    world.iter::<Page>().map(|(_, p)| p.hash).collect()
}

/// A world's matter as one tick reads it: the base, and the pages of edits over it.
#[derive(Clone)]
pub struct Matter {
    pub(crate) base: Arc<Base>,
    pub(crate) pages: BTreeMap<[i32; 2], (ContentHash, Arc<PageIndex>)>,
    /// The same pages, each at its place among the pages of the base's extent
    /// ([`Base::pages`]): a query's way to the page over a brick column, a read.
    table: Vec<Option<Arc<PageIndex>>>,
    missing: Vec<ContentHash>,
}

impl std::fmt::Debug for Matter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Matter").field("pages", &self.pages.len()).field("missing", &self.missing).finish()
    }
}

impl Matter {
    /// The matter of `world` over `base`. Pages whose nodes are not here (they have not arrived)
    /// are read as base and listed by [`Matter::missing`].
    pub fn of(world: &World, base: Arc<Base>) -> Matter {
        let mut pages = BTreeMap::new();
        let mut missing = Vec::new();
        for (_, page) in world.iter::<Page>() {
            match content::decoded(page.hash, PageIndex::decode) {
                Some(index) => {
                    pages.insert([page.x, page.z], (page.hash, index));
                }
                None => missing.push(page.hash),
            }
        }
        let mut table = Vec::new();
        if !pages.is_empty() {
            let places = base.pages();
            table.resize(places.len(), None);
            for (at, (_, index)) in &pages {
                if let Some(cell) = places.cell(at[0], at[1]) {
                    table[cell] = Some(index.clone());
                }
            }
        }
        Matter { base, pages, table, missing }
    }

    /// Matter with no edits.
    pub fn untouched(base: Arc<Base>) -> Matter {
        Matter { base, pages: BTreeMap::new(), table: Vec::new(), missing: Vec::new() }
    }

    pub fn base(&self) -> &Arc<Base> {
        &self.base
    }

    /// Page nodes the world names that this process does not have (see [`Matter::of`]).
    pub fn missing(&self) -> &[ContentHash] {
        &self.missing
    }

    /// Whether anything differs from the base.
    pub fn is_edited(&self) -> bool {
        !self.pages.is_empty()
    }

    /// Every edited brick, by coordinate.
    pub fn edited(&self) -> impl Iterator<Item = ([i32; 3], &Entry)> + '_ {
        self.pages.values().flat_map(|(_, p)| p.bricks.iter().map(|(c, e)| (*c, e)))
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
        if self.pages.is_empty() {
            return None;
        }
        let (x, z) = (bx.div_euclid(PAGE), bz.div_euclid(PAGE));
        let page = match self.base.pages().cell(x, z) {
            Some(cell) => self.table[cell].as_deref(),
            // A page off the extent: nothing here writes one, a world may still name it.
            None => self.pages.get(&[x, z]).map(|(_, p)| &**p),
        };
        page?.column(bx, bz)
    }

    /// The brick at `c` as it is now, if it differs from the base.
    pub fn edit(&self, c: [i32; 3]) -> Option<&Entry> {
        let page = [c[0].div_euclid(PAGE), c[2].div_euclid(PAGE)];
        self.pages.get(&page)?.1.bricks.get(&c)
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
        for (by, _) in self.edited_column(bx, bz) {
            h.write_u64(*by as u64);
            // PageIndex already verified and kept this immutable brick's content hash. Reading
            // its name avoids hashing all 4096 voxel bytes again on every drawing sync.
            let entry = self.edit([bx, *by, bz]).expect("an indexed column's brick");
            h.write_u64(entry.hash.0[0]);
        }
        h.finish()
    }

    /// Carry out `ops`, in order, on `world`'s matter (read now through `base`): new bricks and
    /// pages are made, the world's [`Page`] rows changed to name them. `tick` is when (healing
    /// waits from it). What came out and went in is returned.
    pub fn apply(world: &mut World, base: &Arc<Base>, ops: &[Op], tick: u64) -> Outcome {
        let matter = Matter::of(world, base.clone());
        let mut outcome = Outcome::default();
        // What each touched brick becomes: its voxels, or `None` when it is back to the base.
        let mut changed: BTreeMap<[i32; 3], Changed> = BTreeMap::new();
        for op in ops {
            let key = op.key(base);
            for c in op.bricks(base) {
                let input = match changed.get(&c).filter(|_| !integra_kernel::fault!("matter.ops_read_stale_brick")) {
                    Some(ch) => ch.input(),
                    None => match matter.edit(c) {
                        Some(e) => Input::Brick(e.hash),
                        None => Input::Base(c),
                    },
                };
                let load = || match input {
                    Input::Base(c) => base.brick(c).to_vec(),
                    Input::Brick(h) => match (matter.edit(c), content::get(h)) {
                        (Some(e), _) if e.hash == h => e.voxels.to_vec(),
                        (_, Some(node)) => node.bytes.to_vec(),
                        _ => base.brick(c).to_vec(),
                    },
                };
                let (output, removed, added) = run(base, c, input, key, load, |voxels| op.run(base, c, voxels));
                if output == Input::from_changed(changed.get(&c), &matter, c) {
                    continue;
                }
                for m in 0..MATERIALS {
                    outcome.removed[m] += removed[m] as f32;
                    outcome.added[m] += added[m] as f32;
                }
                changed.insert(c, Changed { output, edited: true });
            }
        }
        let unit = base.config.voxel * base.config.voxel * base.config.voxel / crate::FULL as f32;
        for m in 0..MATERIALS {
            outcome.removed[m] *= unit;
            outcome.added[m] *= unit;
        }
        outcome.bricks = changed.len() as u32;
        outcome.changed = changed.keys().copied().collect();
        write(world, &matter, changed, tick);
        outcome
    }
}

impl Matter {
    /// Remove exactly the voxels `voxels` (voxel coordinates, any order; empty ones and bedrock
    /// are left as they are) from `world`'s matter: what a collapse takes away to drop it
    /// elsewhere ([`crate::settle`]), or a hand takes out of a heap. Like [`Matter::apply`], new
    /// bricks and pages are made and what came out is returned.
    pub fn remove(world: &mut World, base: &Arc<Base>, voxels: &[[i32; 3]], tick: u64) -> Outcome {
        let matter = Matter::of(world, base.clone());
        let mut by_brick: BTreeMap<[i32; 3], Vec<usize>> = BTreeMap::new();
        for v in voxels {
            if !base.extent.contains(*v) {
                continue;
            }
            let (bx, lx) = crate::split(v[0]);
            let (by, ly) = crate::split(v[1]);
            let (bz, lz) = crate::split(v[2]);
            by_brick.entry([bx, by, bz]).or_default().push(index(lx, ly, lz));
        }
        let mut outcome = Outcome::default();
        let mut changed: BTreeMap<[i32; 3], Changed> = BTreeMap::new();
        for (c, mut at) in by_brick {
            at.sort_unstable();
            at.dedup();
            let mut key = Fnv64::default();
            key.write(b"remove");
            key.write_u64(base.fingerprint());
            for &i in &at {
                key.write_u64(i as u64);
            }
            let input = matter.edit(c).map_or(Input::Base(c), |e| Input::Brick(e.hash));
            let load = || matter.edit(c).map_or_else(|| base.brick(c).to_vec(), |e| e.voxels.to_vec());
            let (output, removed, _) = run(base, c, input, key.finish(), load, |voxels| {
                let mut removed = [0u32; MATERIALS];
                for &i in &at {
                    let v = voxels[i];
                    if fill(v) > 0 && material(v) != BEDROCK {
                        removed[material(v) as usize] += fill(v) as u32;
                        voxels[i] = 0;
                    }
                }
                (removed, [0; MATERIALS])
            });
            if output == input {
                continue;
            }
            for m in 0..MATERIALS {
                outcome.removed[m] += removed[m] as f32;
            }
            changed.insert(c, Changed { output, edited: true });
        }
        let unit = base.config.voxel * base.config.voxel * base.config.voxel / crate::FULL as f32;
        for m in 0..MATERIALS {
            outcome.removed[m] *= unit;
        }
        outcome.bricks = changed.len() as u32;
        outcome.changed = changed.keys().copied().collect();
        write(world, &matter, changed, tick);
        outcome
    }
}

/// What a brick became within one [`Matter::apply`].
struct Changed {
    output: Input,
    /// Dug or filled (healing's own changes keep the brick's old edit tick).
    edited: bool,
}

impl Changed {
    fn input(&self) -> Input {
        self.output
    }
}

/// A brick's voxels by name: the base's at a coordinate, or a content node.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Input {
    Base([i32; 3]),
    Brick(ContentHash),
}

impl Input {
    fn from_changed(changed: Option<&Changed>, matter: &Matter, c: [i32; 3]) -> Input {
        match changed {
            Some(ch) => ch.output,
            None => matter.edit(c).map_or(Input::Base(c), |e| Input::Brick(e.hash)),
        }
    }
}

type Counts = [u32; MATERIALS];
type OpKey = ([i32; 3], Input, u64);
type OpResult = (Input, Counts, Counts);

/// A bounded second-chance cache. A prediction replay marks an entry used; eviction skips it
/// once. One new brick replaces one cold result instead of clearing thousands of useful ones.
#[derive(Default)]
struct OpMemo {
    entries: BTreeMap<OpKey, (OpResult, bool)>,
    order: VecDeque<OpKey>,
}

impl OpMemo {
    fn get(&mut self, key: &OpKey) -> Option<OpResult> {
        let (value, used) = self.entries.get_mut(key)?;
        *used = true;
        Some(*value)
    }

    fn insert(&mut self, key: OpKey, value: OpResult, capacity: usize) {
        if let Some(entry) = self.entries.get_mut(&key) {
            *entry = (value, false);
            return;
        }
        while self.entries.len() >= capacity.max(1) {
            let oldest = self.order.pop_front().expect("one queue entry per cached operation");
            let (_, used) = self.entries.get_mut(&oldest).expect("a queued operation");
            if std::mem::take(used) {
                self.order.push_back(oldest);
            } else {
                self.entries.remove(&oldest);
            }
        }
        self.entries.insert(key, (value, false));
        self.order.push_back(key);
    }
}

/// Brick operations already worked out: what an input brick becomes under an operation, by the
/// input's name and the operation's key. A pure function's cache: replays of a predicted tick
/// (a client steps the same carve every frame until the server confirms it) cost a lookup.
static MEMO: LazyLock<Mutex<OpMemo>> = LazyLock::new(|| Mutex::new(OpMemo::default()));
const MEMO_CAPACITY: usize = 8192;

fn run(
    base: &Base,
    c: [i32; 3],
    input: Input,
    key: u64,
    load: impl FnOnce() -> Vec<u8>,
    op: impl FnOnce(&mut [u8]) -> (Counts, Counts),
) -> OpResult {
    // A shape and healing both depend on world position, even when two edited bricks have
    // identical bytes. Their content hash alone cannot identify an operation's input.
    let memo_key = (c, input, key);
    let cached = MEMO.lock().unwrap_or_else(|p| p.into_inner()).get(&memo_key);
    if let Some((out, removed, added)) = cached
        && match out {
            Input::Brick(h) => content::touch(h),
            Input::Base(_) => true,
        }
    {
        return (out, removed, added);
    }
    let mut voxels = load();
    let (removed, added) = op(&mut voxels);
    let out = if *base.brick(c) == *voxels { Input::Base(c) } else { Input::Brick(content::put(&[], voxels)) };
    let mut memo = MEMO.lock().unwrap_or_else(|p| p.into_inner());
    memo.insert(memo_key, (out, removed, added), MEMO_CAPACITY);
    (out, removed, added)
}

/// Write changed bricks into their pages, and the pages into the world.
fn write(world: &mut World, matter: &Matter, changed: BTreeMap<[i32; 3], Changed>, tick: u64) {
    if changed.is_empty() {
        return;
    }
    let mut by_page: BTreeMap<[i32; 2], Vec<([i32; 3], Changed)>> = BTreeMap::new();
    for (c, ch) in changed {
        by_page.entry([c[0].div_euclid(PAGE), c[2].div_euclid(PAGE)]).or_default().push((c, ch));
    }
    let rows: BTreeMap<[i32; 2], EntityId> = world.iter::<Page>().map(|(e, p)| ([p.x, p.z], e)).collect();
    let mut count = 0u64;
    for (page, changes) in by_page {
        let mut entries: BTreeMap<[i32; 3], (ContentHash, u64)> = matter
            .pages
            .get(&page)
            .map(|(_, p)| p.bricks.iter().map(|(c, e)| (*c, (e.hash, e.edited))).collect())
            .unwrap_or_default();
        for (c, ch) in changes {
            count += 1;
            match ch.output {
                Input::Base(_) => {
                    entries.remove(&c);
                }
                Input::Brick(hash) => {
                    let edited = if ch.edited { tick } else { entries.get(&c).map_or(tick, |(_, t)| *t) };
                    entries.insert(c, (hash, edited));
                }
            }
        }
        let row = rows.get(&page).copied();
        if entries.is_empty() {
            if let Some(e) = row {
                world.despawn(e);
            }
            continue;
        }
        let (children, bytes) = PageIndex::encode(&entries);
        let hash = content::put(&children, bytes);
        let value = Page { x: page[0], z: page[1], hash, bricks: entries.len() as u32, _pad: 0 };
        let e = row.unwrap_or_else(|| world.spawn());
        world.insert(e, value);
    }
    if world.get::<Head>(EntityId::WORLD).is_some() {
        let head = world.resource_mut::<Head>();
        head.revision += 1;
        head.changed += count;
    }
}

/// Something done to matter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Op {
    /// Dig out what `shape` covers wherever `strength` beats the matter's resistance. Strength
    /// falls off towards the shape's edge, so harder matter gives way over less of it: a
    /// material of resistance `r` goes within the shape shrunk to `1 - r / strength` of its size.
    Carve { shape: Shape, strength: f32 },
    /// Fill what `shape` covers with `material` where it is empty (a heap, a wall of earth).
    Fill { shape: Shape, material: u8 },
}

impl Op {
    fn key(&self, base: &Base) -> u64 {
        let mut h = Fnv64::default();
        h.write_u64(base.fingerprint());
        match *self {
            Op::Carve { shape, strength } => {
                h.write(&[1]);
                shape.hash_into(&mut h);
                h.write_f32(strength);
            }
            Op::Fill { shape, material } => {
                h.write(&[2, material]);
                shape.hash_into(&mut h);
            }
        }
        h.finish()
    }

    fn shape(&self) -> Shape {
        match *self {
            Op::Carve { shape, .. } | Op::Fill { shape, .. } => shape,
        }
    }

    /// The bricks it may touch, within the base's extent, ascending.
    fn bricks(&self, base: &Base) -> Vec<[i32; 3]> {
        let s = base.config.voxel;
        let b = self.shape().bounds();
        let e = base.extent;
        let lo = |v: f32, a: usize| floor(v / s).max(e.min[a]).div_euclid(BRICK);
        let hi = |v: f32, a: usize| floor(v / s).min(e.max[a] - 1).div_euclid(BRICK);
        let mut out = Vec::new();
        for bx in lo(b.min.x, 0)..=hi(b.max.x, 0) {
            for by in lo(b.min.y, 1)..=hi(b.max.y, 1) {
                for bz in lo(b.min.z, 2)..=hi(b.max.z, 2) {
                    out.push([bx, by, bz]);
                }
            }
        }
        out
    }

    fn run(&self, base: &Base, c: [i32; 3], voxels: &mut [u8]) -> (Counts, Counts) {
        match *self {
            Op::Carve { shape, strength } => (carve(base, c, voxels, &shape, strength), [0; MATERIALS]),
            Op::Fill { shape, material } => ([0; MATERIALS], fill_shape(base, c, voxels, &shape, material)),
        }
    }
}

/// What [`Matter::apply`] did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outcome {
    /// Cubic metres dug out, by material.
    pub removed: [f32; MATERIALS],
    /// Cubic metres filled in, by material.
    pub added: [f32; MATERIALS],
    /// How many bricks changed.
    pub bricks: u32,
    /// Which.
    pub changed: Vec<[i32; 3]>,
}

impl Outcome {
    /// Everything dug out, cubic metres.
    pub fn removed_total(&self) -> f32 {
        self.removed.iter().sum()
    }
}

/// The middle of voxel column `(i, k)`.
fn column_middle(base: &Base, i: i32, k: i32) -> (f32, f32) {
    let s = base.config.voxel;
    ((i as f32 + 0.5) * s, (k as f32 + 0.5) * s)
}

fn carve(base: &Base, c: [i32; 3], voxels: &mut [u8], shape: &Shape, strength: f32) -> Counts {
    let s = base.config.voxel;
    let mut removed = [0u32; MATERIALS];
    let materials = &base.config.materials;
    for lz in 0..BRICK {
        for lx in 0..BRICK {
            let (x, z) = column_middle(base, c[0] * BRICK + lx, c[2] * BRICK + lz);
            // Each material's interval on this column, once.
            let mut intervals: [Option<Option<(f32, f32)>>; MATERIALS] = [None; MATERIALS];
            for ly in 0..BRICK {
                let at = index(lx, ly, lz);
                let v = voxels[at];
                let f = fill(v);
                if f == 0 {
                    continue;
                }
                let m = material(v);
                let resistance = materials.get(m as usize).map_or(f32::INFINITY, |k| k.resistance);
                if m == BEDROCK || !(strength > resistance) {
                    continue;
                }
                let interval = *intervals[m as usize]
                    .get_or_insert_with(|| shape.interval(x, z, 1.0 - resistance / strength));
                let Some((low, high)) = interval else { continue };
                let y0 = (c[1] * BRICK + ly) as f32 * s;
                let top = y0 + f as f32 * s / crate::FULL as f32;
                if high <= y0 || low >= top {
                    continue;
                }
                // A voxel is filled from its bottom, so only what is left under the carve can stay
                // as it is. What is left over it (a cut from below, or through the middle) would
                // float, and is not shifted down: the voxel keeps its bottom part when that loses
                // less than the carve takes, and is left whole otherwise. A tunnel's roof lands on
                // the nearest voxel boundary; a dug floor stays as smooth as it was.
                let below = if low > y0 { low - y0 } else { 0.0 };
                let over = if high < top { top - high } else { 0.0 };
                let taken = (top - y0) - below - over;
                let left = if over <= 0.0 || over <= taken { quantize(below / s) } else { f };
                let left = if left > f { f } else { left };
                removed[m as usize] += (f - left) as u32;
                voxels[at] = voxel(m, left);
            }
        }
    }
    removed
}

fn fill_shape(base: &Base, c: [i32; 3], voxels: &mut [u8], shape: &Shape, with: u8) -> Counts {
    let s = base.config.voxel;
    let mut added = [0u32; MATERIALS];
    for lz in 0..BRICK {
        for lx in 0..BRICK {
            let (x, z) = column_middle(base, c[0] * BRICK + lx, c[2] * BRICK + lz);
            let Some((low, high)) = shape.interval(x, z, 1.0) else { continue };
            for ly in 0..BRICK {
                let y0 = (c[1] * BRICK + ly) as f32 * s;
                if high <= y0 || low >= y0 + s {
                    continue;
                }
                let at = index(lx, ly, lz);
                let v = voxels[at];
                let f = fill(v);
                let solid = f as f32 * s / crate::FULL as f32;
                let start = if low > y0 { low - y0 } else { 0.0 };
                let end = if high < y0 + s { high - y0 } else { s };
                // Matter only grows up from what holds it: the voxel's own solid part, or its floor.
                if start > solid + 1e-4 && start >= s * 0.5 {
                    continue;
                }
                let target = quantize(end / s);
                if target <= f {
                    continue;
                }
                let m = if f > 0 && !integra_kernel::fault!("matter.top_up_recolours") { material(v) } else { with };
                added[with as usize] += (target - f) as u32;
                voxels[at] = voxel(m, target);
            }
        }
    }
    added
}

/// One step of a brick growing back towards `ground` (its base): each voxel's fill moves `step`
/// towards the base's, and takes the base's material wherever the base has any.
fn heal_brick(voxels: &mut [u8], ground: &[u8], step: u8) {
    for (v, &g) in voxels.iter_mut().zip(ground) {
        if *v == g {
            continue;
        }
        let (f, gf) = (fill(*v), fill(g));
        let nf = if f < gf {
            if gf - f > step { f + step } else { gf }
        } else if f > gf {
            if f - gf > step { f - step } else { gf }
        } else {
            f
        };
        let m = if gf > 0 { material(g) } else { material(*v) };
        *v = voxel(m, nf);
    }
}

/// Pack a brick coordinate into a `u64` (21 bits each, offset).
pub fn pack(c: [i32; 3]) -> u64 {
    let o = |v: i32| ((v + (1 << 20)) as u64) & 0x1f_ffff;
    (o(c[0]) << 42) | (o(c[1]) << 21) | o(c[2])
}

/// One healing pass over `world`'s matter: up to `budget` bricks last dug or filled at least
/// `after` ticks before `tick`, in coordinate order from where the last pass stopped, each take a
/// step of `step` back towards the base (and are dropped once they are the base again). A brick
/// `occupied` says a body is in is left for a later pass. Returns the bricks that changed. Call
/// it every so often (the config's `every_secs`); healing is as deterministic as digging.
pub fn heal(
    world: &mut World,
    base: &Arc<Base>,
    tick: u64,
    after: u64,
    step: u8,
    budget: usize,
    occupied: impl Fn(&Aabb) -> bool,
) -> Vec<[i32; 3]> {
    let matter = Matter::of(world, base.clone());
    let due: Vec<([i32; 3], ContentHash)> = matter
        .edited()
        .filter(|(_, e)| tick.saturating_sub(e.edited) >= after)
        .map(|(c, e)| (c, e.hash))
        .collect();
    if due.is_empty() {
        return Vec::new();
    }
    let cursor = world.get::<Head>(EntityId::WORLD).map_or(0, |h| h.heal_cursor);
    let start = due.iter().position(|(c, _)| pack(*c) > cursor).unwrap_or(0);
    let mut changed: BTreeMap<[i32; 3], Changed> = BTreeMap::new();
    let mut last = cursor;
    let mut key = Fnv64::default();
    key.write(b"heal");
    key.write(&[step]);
    key.write_u64(base.fingerprint());
    for n in 0..due.len().min(budget) {
        let (c, hash) = due[(start + n) % due.len()];
        last = pack(c);
        if occupied(&base.brick_bounds(c)) {
            continue;
        }
        let ground = base.brick(c);
        let load = || matter.edit(c).map_or_else(|| ground.to_vec(), |e| e.voxels.to_vec());
        let (output, _, _) = run(base, c, Input::Brick(hash), key.finish(), load, |voxels| {
            heal_brick(voxels, &ground, step);
            ([0; MATERIALS], [0; MATERIALS])
        });
        changed.insert(c, Changed { output, edited: false });
    }
    if let Some(head) = world.get_mut::<Head>(EntityId::WORLD) {
        head.heal_cursor = last;
    }
    let healed: Vec<[i32; 3]> = changed.keys().copied().collect();
    write(world, &matter, changed, tick);
    healed
}

/// Where in the world a voxel's bottom corner is.
pub fn corner(base: &Base, v: [i32; 3]) -> Vec3 {
    let s = base.config.voxel;
    Vec3::new(v[0] as f32 * s, v[1] as f32 * s, v[2] as f32 * s)
}
